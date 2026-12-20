//! What the commands do: open in the viewer, rename, delete, copy / cut / paste, move / copy to, print, compress,
//! convert, quick edit. Short things run on the UI thread (the shell shows its own progress for copies); anything that
//! reads or writes many files runs as a *job* on a worker thread with a progress line and Esc to cancel.

use crate::app::{same_dir, Active, App, Focus, Job, JobResult, Msg};
use crate::input::TextInput;
use crate::menus::{Preset, QuickOp};
use nv_core::convert::{AlphaPolicy, ConvertFormat};
use nv_core::convert_log::ConvertLog;
use nv_core::fileops;
use nv_core::power::AfterAction;
use nv_core::settings::Settings;
use nv_editor::export::SizeMode;
#[cfg(test)]
use nv_editor::export::Mark;
use nv_editor::resample::Algo;
#[cfg(test)]
use nv_editor::watermark::Place;
use nv_editor::{convert::Out, save};
#[cfg(test)]
use nv_editor::Pixels;
use nv_win::files::{self, Op};
use nv_win::shell;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// When the settings file was last written (None: there is none yet).
pub fn settings_written() -> Option<std::time::SystemTime> {
    std::fs::metadata(Settings::path()).and_then(|m| m.modified()).ok()
}

/// The files of a copy or move that are not already in `dest`: a collection or a search gathers files from many
/// folders, so each file's own folder decides (not the listing's).
pub fn transfer_targets(paths: Vec<PathBuf>, dest: &Path) -> Vec<PathBuf> {
    paths.into_iter().filter(|p| p.parent().map(|d| !same_dir(d, dest)).unwrap_or(true)).collect()
}

/// The viewer's executable: next to this one.
pub fn viewer_exe() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("NUVIEWER_EXE").map(PathBuf::from).filter(|p| p.is_file()) {
        return Some(p);
    }
    let exe = std::env::current_exe().ok()?;
    let sibling = exe.with_file_name("nuviewer.exe");
    sibling.is_file().then_some(sibling)
}

/// "Quick upscale (2× Lanczos)": the menu line says what a click will do (the settings are read now, they may have just changed).
pub fn quick_upscale_label() -> String {
    format!("{} ({})", nv_core::i18n::t("menu.quick_upscale"), nv_core::settings::Settings::load().upscale.describe())
}

/// The pictures NuTasks says it has made in `dir`.
fn upscaled_files(dir: &Path) -> std::collections::HashSet<PathBuf> {
    nv_core::jobs::load(&nv_core::jobs::dir())
        .batches
        .into_iter()
        .flat_map(|b| b.items)
        .filter_map(|i| match i.state {
            nv_core::jobs::State::Done(p) if p.parent().is_some_and(|d| same_dir(d, dir)) => Some(p),
            _ => None,
        })
        .collect()
}

/// Where originals are kept before a picture is rewritten (the same place the viewer uses, so its clean-up covers it).
pub fn backup_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    base.join("NuViewer").join("undo")
}

/// How a conversion is done (the gallery's thin wrapper over the §4.1 core spec, §4.6).
#[derive(Clone)]
pub struct ConvertSpec {
    pub format: ConvertFormat,
    /// How the size is chosen (downscale only; see `effective_size`).
    pub size_mode: SizeMode,
    pub alpha: AlphaPolicy,
    /// Power action after the batch (§8).
    pub after: AfterAction,
    /// Run the power action even when some files failed (§8 trigger rule).
    pub after_even_on_failure: bool,
    /// Countdown before a delayed power action (seconds; sleep ignores it).
    pub after_delay_s: u32,
    /// Write one log file for the run (§7).
    pub write_log: bool,
    /// Folder for the results (None: next to each original).
    pub dest: Option<PathBuf>,
    /// Added to the name before the extension ("_small").
    pub suffix: String,
    /// Send the originals to the Recycle Bin once their copy exists.
    pub delete_originals: bool,
    /// Apply each picture's pair file (the edits made in NuEditor) to its copy.
    pub apply_edits: bool,
    /// A NuEditor preset (.nupreset) whose look every copy gets.
    pub preset: Option<PathBuf>,
    /// How the picture is resampled when it changes size.
    pub algo: Algo,
    pub colours: Option<u32>,
    pub target_kb: Option<u32>,
    pub remove_bg: Option<f32>,
    /// Text stamped in the bottom right corner.
    pub watermark: Option<String>,
    /// P5: skip a picture whose exact destination name already exists.
    pub skip_existing: bool,
}

impl ConvertSpec {
    /// A plain conversion: format, longest side, folder, name suffix; nothing else.
    /// The signature is kept from before (§4.6): `max_edge` maps to `SizeMode::LongEdge`.
    /// Alpha is `Flatten` on white here on purpose: the quick presets built on `simple()` keep
    /// their exact old behaviour (transparent pictures flattened over white), while the batch
    /// dialog offers `KeepOrPng` (the §4.4 default). `write_log`/after-action likewise stay off
    /// for the one-click presets.
    pub fn simple(out: Out, max_edge: Option<u32>, dest: Option<PathBuf>, suffix: String, delete_originals: bool) -> ConvertSpec {
        ConvertSpec {
            format: ConvertFormat::Builtin(out),
            size_mode: match max_edge {
                Some(m) if m > 0 => SizeMode::LongEdge(m),
                _ => SizeMode::Original,
            },
            alpha: AlphaPolicy::Flatten([255, 255, 255]),
            after: AfterAction::Nothing,
            after_even_on_failure: false,
            after_delay_s: 60,
            write_log: false,
            dest,
            suffix,
            delete_originals,
            apply_edits: false,
            preset: None,
            algo: Algo::Lanczos,
            colours: None,
            target_kb: None,
            remove_bg: None,
            watermark: None,
            skip_existing: false,
        }
    }

    /// The nv-core core spec for this gallery spec (Wave 2 merge): every field maps 1:1,
    /// except the watermark — the text is rendered here (the gallery may use `nv_win`) and
    /// the resulting stamp travels as a `Mark`, which is all the core ever sees.
    /// Only the tests below use it now: a stills batch goes to NuTasks as an
    /// `nv_core::jobs::ConvertSpec`.
    #[cfg(test)]
    pub fn core_spec(&self) -> nv_core::convert::CoreSpec {
        let watermark_mark = self.watermark.as_ref().and_then(|text| nv_win::text::watermark_bitmap(text)).map(|(w, h, rgba)| Mark { image: Pixels::new(w, h, rgba), place: Place::BottomRight, width_frac: 0.25, opacity: 0.7 });
        nv_core::convert::CoreSpec {
            format: self.format.clone(),
            size: self.size_mode,
            algo: self.algo,
            colours: self.colours,
            target_kb: self.target_kb,
            remove_bg: self.remove_bg,
            watermark_mark,
            apply_edits: self.apply_edits,
            preset: self.preset.clone(),
            dest: self.dest.clone(),
            suffix: self.suffix.clone(),
            delete_originals: self.delete_originals,
            alpha: self.alpha,
            write_log: self.write_log,
            after: self.after,
            strip_metadata: false,
            skip_existing: self.skip_existing,
        }
    }

}

/// The dialog's size-kind combo (index) plus its value box → a `SizeMode` (§4.5/§4.6).
/// Kinds: 0 off (original size), 1 by percent, 2 to a long edge, 3 to a width, 4 to a height
/// (the editor panel's labels). An empty or unusable value means "keep the size"; percent is
/// clamped to 1..=100 (downscale only, §4.5) and pixel sizes to 1..=65535.
pub fn size_mode_from(kind: usize, value: &str) -> SizeMode {
    let value = value.trim();
    match kind {
        1 => match value.parse::<f32>() {
            Ok(p) if p > 0.0 => SizeMode::Percent(p.clamp(1.0, 100.0)),
            _ => SizeMode::Original,
        },
        2 | 3 | 4 => match value.parse::<i64>() {
            Ok(v) if v > 0 => {
                let px = v.min(65_535) as u32;
                match kind {
                    2 => SizeMode::LongEdge(px),
                    3 => SizeMode::Width(px),
                    _ => SizeMode::Height(px),
                }
            }
            _ => SizeMode::Original,
        },
        _ => SizeMode::Original,
    }
}

/// The JXL distance box → a distance (§4.6): empty/unusable means 1.0, clamped to 0..=15
/// (0 is lossless; `ffmpeg::still_args` rejects NaN, so it can never reach the encoder).
pub fn parse_distance(text: &str) -> f32 {
    match text.trim().parse::<f32>() {
        Ok(d) if d.is_finite() => d.clamp(0.0, 15.0),
        _ => 1.0,
    }
}

/// The §8 trigger rule, in one place: an after-action runs only when the batch is terminal
/// (the caller is at the end of the job), it is not `Nothing`, and either nothing failed or
/// the user asked for it even so.
pub fn after_should_run(after: AfterAction, failed: usize, even_on_failure: bool) -> bool {
    after != AfterAction::Nothing && (failed == 0 || even_on_failure)
}

/// Plain wording of one core conversion failure for the log line and the toast (the tests below).
#[cfg(test)]
fn failure_text(e: &nv_core::upscale::Failure) -> String {
    match e {
        nv_core::upscale::Failure::Cancelled => "cancelled".into(),
        nv_core::upscale::Failure::DiskFull(s) | nv_core::upscale::Failure::NoEngine(s) | nv_core::upscale::Failure::Picture(s) => s.clone(),
    }
}

/// Convert one picture; returns the new file. Thin wrapper over the nv-core runner
/// (`nv_core::convert::convert_one_core`, Wave 2 merge): the gallery only maps its
/// `ConvertSpec` to a `CoreSpec` (rendering the watermark here, where `nv_win` lives)
/// and turns the core failure into the plain string this API has always returned.
/// Only the tests below use it now (the batch path is NuTasks).
#[cfg(test)]
pub fn convert_one(src: &Path, spec: &ConvertSpec) -> Result<PathBuf, String> {
    let core = spec.core_spec();
    nv_core::convert::convert_one_core(src, &core, &AtomicBool::new(false)).map(|o| o.dest).map_err(|e| failure_text(&e))
}

// ---- video convert (plan §6): the gallery job runner (`spawn_job` + `ConvertLog` +
// `AwakeGuard` + the §8 after-action in `convert_video_selected` below; no parallel
// log/power system). Stills batches go to NuTasks since the wave-3 wiring; video stays
// here for now. Downscale is the plan's width/height, never an upscale in Auto —
// Manual values are used verbatim per §6.)

/// What the video dialog gathered (§6): Auto lets `nv_core::convert_plan::auto_plan` decide
/// per file from its probe; Manual carries the user's `VideoTarget` verbatim. `trim_ms` is the
/// viewer marks range `(start, end)` in milliseconds when the dialog was opened from the viewer.
#[derive(Clone)]
pub struct VideoConvertSpec {
    /// Manual mode's target; None in Auto mode.
    pub manual_target: Option<nv_core::convert_plan::VideoTarget>,
    /// Auto mode only (ignored when `manual_target` is Some).
    pub priority: nv_core::convert_plan::Priority,
    /// Auto mode's "at most N MB" target; Manual keeps its target in `manual_target.target_bytes`.
    pub target_bytes: Option<u64>,
    /// Folder for the results (None: next to each original).
    pub dest: Option<PathBuf>,
    /// Added to the name before the extension.
    pub suffix: String,
    /// Send the originals to the Recycle Bin once their copy exists (the stills rule).
    pub delete_originals: bool,
    /// Write one log file for the run (§7).
    pub write_log: bool,
    /// Power action after the batch (§8).
    pub after: AfterAction,
    /// Run the power action even when some files failed (§8 trigger rule).
    pub after_even_on_failure: bool,
    /// Countdown before a delayed power action (seconds; sleep ignores it).
    pub after_delay_s: u32,
    /// Viewer marks to trim to, as `(start_ms, end_ms)`; None converts the whole file.
    pub trim_ms: Option<(u64, u64)>,
}

impl VideoConvertSpec {
    /// One-line description of the whole spec for the log header (§7), mirroring
    /// `ConvertSpec::summary`.
    pub fn summary(&self) -> String {
        let mode = match &self.manual_target {
            Some(t) => format!(
                "manual codec={} container={} {}x{} fps={} up={:?} quality={} audio={}/{}bps/{}ch",
                t.video_encoder,
                t.container,
                t.width,
                t.height,
                t.fps.map(|f| format!("{f}")).unwrap_or_else(|| "source".into()),
                t.fps_up,
                t.quality,
                t.audio_codec,
                t.audio_bps,
                t.audio_channels
            ),
            None => format!("auto priority={:?}", self.priority),
        };
        let target = self
            .manual_target
            .as_ref()
            .and_then(|t| t.target_bytes)
            .or(self.target_bytes)
            .map(|b| b.to_string())
            .unwrap_or_else(|| "-".into());
        let dest = self.dest.as_ref().map(|d| d.display().to_string()).unwrap_or_else(|| "beside".into());
        let trim = self.trim_ms.map(|(s, e)| format!("{s}-{e}")).unwrap_or_else(|| "-".into());
        format!(
            "video {mode} target_bytes={target} dest={dest} suffix={} delete_originals={} trim_ms={trim} after={:?} delay_s={} even_on_failure={} log={}",
            self.suffix,
            self.delete_originals as u8,
            self.after,
            self.after_delay_s,
            self.after_even_on_failure as u8,
            self.write_log as u8,
        )
    }
}

/// The "at most N MB" box → bytes (MiB, like `convert_plan`'s bitrate math): empty, unusable
/// or non-positive means no limit. The dialog checks the empty-vs-unusable distinction itself.
pub fn parse_target_mb(text: &str) -> Option<u64> {
    let mb: f64 = text.trim().parse().ok()?;
    if !mb.is_finite() || mb <= 0.0 {
        return None;
    }
    let bytes = (mb * 1024.0 * 1024.0) as u64;
    (bytes > 0).then_some(bytes)
}

/// The §6 minimal codec/container matrix: VP9 only into WebM, AV1 into MP4/MKV/WebM,
/// x264/x265 into MP4/MKV. An encoder outside the list is ffmpeg's business, not warned here.
pub fn codec_container_ok(video_encoder: &str, container: &str) -> bool {
    let enc = video_encoder.trim().to_ascii_lowercase();
    let cont = container.trim().trim_start_matches('.').to_ascii_lowercase();
    match enc.as_str() {
        "libvpx-vp9" => cont == "webm",
        "libsvtav1" => matches!(cont.as_str(), "mp4" | "mkv" | "webm"),
        "libx264" | "libx265" => matches!(cont.as_str(), "mp4" | "mkv"),
        _ => true,
    }
}

fn video_bpp_threshold(video_encoder: &str) -> f64 {
    match video_encoder.trim() {
        "libx265" => nv_core::convert_plan::BPP_X265,
        "libvpx-vp9" => nv_core::convert_plan::BPP_VP9,
        _ => nv_core::convert_plan::BPP_X264,
    }
}

/// Manual-mode preflight (§6): warnings only — the dialog blocks a codec/container mismatch
/// itself, but a low bits-per-pixel target may still be started on purpose. `duration_s` is
/// the effective (possibly trimmed) duration the size target is spread over.
pub fn video_preflight(target: &nv_core::convert_plan::VideoTarget, probe: &nv_core::ffmpeg::Probe, duration_s: f64) -> Vec<String> {
    let mut warnings = Vec::new();
    if !codec_container_ok(&target.video_encoder, &target.container) {
        warnings.push(format!(
            "{} cannot go into a .{} container (VP9 needs WebM, AV1 needs MP4/MKV/WebM, x264/x265 need MP4/MKV): ffmpeg will refuse or mislabel the file",
            target.video_encoder,
            target.container.trim().trim_start_matches('.')
        ));
    }
    if nv_core::ffmpeg::pix_fmt_has_alpha(&probe.pix_fmt) && matches!(target.video_encoder.trim(), "libx264" | "libx265" | "libsvtav1") {
        warnings.push(format!(
            "the source pixel format '{}' carries alpha, which {} into .{} would flatten: use the WebM/VP9 branch to keep transparency",
            probe.pix_fmt,
            target.video_encoder,
            target.container.trim().trim_start_matches('.')
        ));
    }
    if let Some(target_bytes) = target.target_bytes {
        let (w, h) = if target.width > 0 && target.height > 0 { (target.width, target.height) } else { (probe.width, probe.height) };
        let fps = target.fps.unwrap_or(probe.fps as f64);
        if w > 0 && h > 0 && fps.is_finite() && fps > 0.0 && duration_s.is_finite() && duration_s > 0.0 {
            let video_bps = nv_core::convert_plan::target_video_bitrate(duration_s, target_bytes, target.audio_bps);
            let bpp = video_bps as f64 / (w as f64 * h as f64 * fps);
            let threshold = video_bpp_threshold(&target.video_encoder);
            if bpp < threshold {
                warnings.push(format!(
                    "low bits-per-pixel ({bpp:.3} < {threshold:.2} for {}) at {w}x{h} and {fps:.3} fps: the picture may look poor - lower the resolution/fps or raise the size target",
                    target.video_encoder
                ));
            }
        }
    }
    warnings
}

/// A viewer-marks trim clamped to the probed duration (the `nv_media::trim` rule): the end
/// must come after the start, and a start past the end of the file is refused.
pub fn trim_span_ms(duration_ms: u64, trim: (u64, u64)) -> Result<(u64, u64), String> {
    let (start, mut end) = trim;
    if end <= start {
        return Err("The end of the trim range must come after its start".into());
    }
    if duration_ms > 0 {
        if start >= duration_ms {
            return Err("The trim start is past the end of the file".into());
        }
        end = end.min(duration_ms);
    }
    if end <= start {
        return Err("The trim range is empty".into());
    }
    Ok((start, end))
}

/// Seconds with milliseconds, in the `nv_media::trim` fallback's spelling ("2.000").
fn ms_stamp(ms: u64) -> String {
    format!("{}.{:03}", ms / 1000, ms % 1000)
}

/// Put a trim range into args built by `convert_plan::video_pass_args(_with_bitrate)` — whose
/// frozen signature has no trim input (plan §6) — as an **output seek**: `-ss start` right
/// after `-i <src>`, then `-t <end-start>` as the output-side duration limit (the `nv_media::
/// trim` fallback's time spelling and `-t` rule, at the output-seek position the plan asks
/// for, frame-accurate with re-encoding). No trim (or no `-i`) leaves the args untouched.
pub fn apply_trim_output_seek(args: &mut Vec<String>, trim: Option<(u64, u64)>) {
    let Some((start, end)) = trim else { return };
    if end <= start {
        return;
    }
    let Some(i) = args.iter().position(|a| a == "-i") else { return };
    let at = (i + 2).min(args.len());
    let seek: Vec<String> = ["-ss".to_string(), ms_stamp(start), "-t".to_string(), ms_stamp(end - start)].into_iter().collect();
    args.splice(at..at, seek);
}

/// A manual width/height against the source: both given verbatim (§6 Manual), one given
/// keeps the aspect ratio, neither keeps the source size.
pub fn resolve_video_dims(target: &nv_core::convert_plan::VideoTarget, probe: &nv_core::ffmpeg::Probe) -> (u32, u32) {
    match (target.width > 0, target.height > 0) {
        (true, true) => (target.width, target.height),
        (true, false) if probe.width > 0 && probe.height > 0 => {
            let h = (probe.height as f64 * target.width as f64 / probe.width as f64).round() as u32;
            (target.width, h.max(2))
        }
        (false, true) if probe.width > 0 && probe.height > 0 => {
            let w = (probe.width as f64 * target.height as f64 / probe.height as f64).round() as u32;
            (w.max(2), target.height)
        }
        _ => (probe.width, probe.height),
    }
}

fn is_disk_full_text(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("no space left") || lower.contains("disk full")
}

/// One ffmpeg pass (INV-6 pattern from `make_proxy`/`extract_frames`): no shell, argument
/// arrays, CREATE_NO_WINDOW, the cancel flag kills the child. "cancelled" is the sentinel
/// the caller breaks the batch on, like `nv_media::trim`.
fn run_ffmpeg(ff: &Path, args: &[String], cancel: &AtomicBool) -> Result<(), String> {
    use std::io::Read;
    use std::os::windows::process::CommandExt;
    let mut cmd = std::process::Command::new(ff);
    cmd.args(args).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::piped()).creation_flags(0x0800_0000);
    let mut child = cmd.spawn().map_err(|e| format!("could not start ffmpeg: {e}"))?;
    loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            return Err("cancelled".into());
        }
        match child.try_wait().map_err(|e| e.to_string())? {
            Some(s) if s.success() => return Ok(()),
            Some(_) => {
                let mut err = String::new();
                if let Some(mut pipe) = child.stderr.take() {
                    let _ = pipe.read_to_string(&mut err);
                }
                let last = err.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("ffmpeg failed").trim().to_string();
                return Err(last);
            }
            None => std::thread::sleep(std::time::Duration::from_millis(100)),
        }
    }
}

/// Convert one video/audio file to a new file beside the original (or in `spec.dest`),
/// never overwriting (INV-1: written to a `.part` sibling, renamed on success, removed on
/// any failure/cancel). Auto plans each file from its own probe (§6); a size target encodes
/// two-pass (§6: pass files under `%TEMP%\NuViewer\convpass\<pid>-<stamp>`, always removed).
/// The returned `Outcome` is the stills log's shape, so `ConvertLog::file_line` is reused
/// unchanged; `note` carries the plan/preflight lines for the log.
pub fn convert_video_one(src: &Path, spec: &VideoConvertSpec, cancel: &AtomicBool) -> Result<nv_core::convert::Outcome, String> {
    use nv_core::convert_plan::{auto_plan, target_video_bitrate, video_pass_args_with_bitrate, Pass, UpMethod};
    if cancel.load(Ordering::Relaxed) {
        return Err("cancelled".into());
    }
    let ff = nv_core::ffmpeg::find().ok_or_else(|| "ffmpeg is not installed (it is an optional add-on; Settings says where to get it)".to_string())?;
    let probe = nv_core::ffmpeg::probe(src)?;
    if !probe.has_video {
        return Err("no video stream found in this file".into());
    }
    let duration_ms = if probe.duration_s > 0.0 { (probe.duration_s * 1000.0).round() as u64 } else { 0 };
    let trim = match spec.trim_ms {
        Some(t) => Some(trim_span_ms(duration_ms, t)?),
        None => None,
    };
    let effective_s = match trim {
        Some((s, e)) => (e - s) as f64 / 1000.0,
        None => probe.duration_s,
    };
    let (mut target, mut notes) = match &spec.manual_target {
        Some(m) => {
            let mut t = m.clone();
            let (w, h) = resolve_video_dims(&t, &probe);
            t.width = w;
            t.height = h;
            let warnings = video_preflight(m, &probe, effective_s);
            (t, warnings)
        }
        None => {
            // The ladder's bitrate math must spread the target over the trimmed length.
            let mut planned_probe = probe.clone();
            if trim.is_some() {
                planned_probe.duration_s = effective_s;
            }
            auto_plan(&planned_probe, spec.target_bytes.unwrap_or(0), spec.priority)
        }
    };
    if !nv_core::ffmpeg::has_encoder(&target.video_encoder) {
        return Err(nv_text::tf("convert.ffmpeg_missing_encoders", &[&target.video_encoder]));
    }
    let src_fps = probe.fps as f64;
    if target.fps_up == UpMethod::Motion {
        if let Some(tf) = target.fps {
            if src_fps > 0.0 && tf > src_fps && !nv_core::ffmpeg::has_filter("minterpolate") {
                return Err("motion interpolation needs the minterpolate filter, which this ffmpeg build does not have".into());
            }
        }
    }
    let dir = spec.dest.clone().or_else(|| src.parent().map(Path::to_path_buf)).unwrap_or_else(|| PathBuf::from("."));
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let ext = {
        let c = target.container.trim().trim_start_matches('.').to_ascii_lowercase();
        if c.is_empty() {
            if target.video_encoder == "libvpx-vp9" { "webm".to_string() } else { "mp4".to_string() }
        } else {
            c
        }
    };
    target.container = ext.clone();
    let stem = src.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "video".to_string());
    let want = format!("{stem}{}.{ext}", spec.suffix);
    let dest_final = fileops::unique_path(&dir, std::ffi::OsStr::new(&want));
    let part = {
        let mut name = dest_final.file_name().unwrap_or_default().to_os_string();
        name.push(".part");
        dir.join(name)
    };
    let video_bps = target.target_bytes.map(|tb| target_video_bitrate(effective_s, tb, target.audio_bps));
    let run_pass = |pass: Pass, dest: &Path, prefix: &Path| -> Result<(), String> {
        let mut args = video_pass_args_with_bitrate(&target, src, dest, pass, prefix, src_fps, video_bps);
        apply_trim_output_seek(&mut args, trim);
        run_ffmpeg(&ff, &args, cancel)
    };
    let encoded = if target.target_bytes.is_some() {
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let pass_dir = std::env::temp_dir().join("NuViewer").join("convpass").join(format!("{}-{stamp}", std::process::id()));
        match std::fs::create_dir_all(&pass_dir) {
            Ok(()) => {
                let prefix = pass_dir.join("ffmpeg2pass");
                let result = run_pass(Pass::First, &part, &prefix).and_then(|()| run_pass(Pass::Second, &part, &prefix));
                let _ = std::fs::remove_dir_all(&pass_dir);
                result
            }
            Err(e) => Err(format!("{}: {e}", pass_dir.display())),
        }
    } else {
        run_pass(Pass::One, &part, Path::new(""))
    };
    if let Err(e) = encoded {
        let _ = std::fs::remove_file(&part);
        return Err(e);
    }
    let dst_bytes = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
    if dst_bytes == 0 {
        let _ = std::fs::remove_file(&part);
        return Err("ffmpeg made an empty file".into());
    }
    if let Some(tb) = target.target_bytes {
        if let Some(bps) = video_bps {
            notes.push(format!("two-pass video bitrate {bps} bps for a {tb}-byte target"));
        }
        if dst_bytes > (tb as f64 * 1.02) as u64 {
            notes.push(format!("Warning: the output is {dst_bytes} bytes, over the {tb}-byte target by more than 2%"));
        }
    }
    let out_probe = nv_core::ffmpeg::probe(&part).ok().filter(|p| p.has_video);
    let (dst_w, dst_h) = out_probe.as_ref().map(|p| (p.width, p.height)).unwrap_or((target.width, target.height));
    // D2: transparency must not be flattened silently. The auto alpha branch picks WebM/VP9
    // for exactly this reason, but some ffmpeg builds' libvpx-vp9 drops the alpha chunk even
    // when handed yuva420p (verified with the ffmpeg CLI on the 9.1 Gyan build): if the output
    // probe has no alpha, say so in the note and record `alpha=flattened`, never `kept`.
    let mut alpha_result = nv_core::convert::AlphaResult::Kept;
    if nv_core::ffmpeg::pix_fmt_has_alpha(&probe.pix_fmt) {
        if let Some(op) = &out_probe {
            if !nv_core::ffmpeg::pix_fmt_has_alpha(&op.pix_fmt) {
                alpha_result = nv_core::convert::AlphaResult::Flattened;
                notes.push(format!(
                    "Warning: the source carries alpha ({}) but the {} output is {} - the transparency was lost by this ffmpeg build's encoder, not kept",
                    probe.pix_fmt, target.video_encoder, op.pix_fmt
                ));
            }
        }
    }
    // Never overwrite, even if the name was taken while ffmpeg ran (INV-1).
    let final_dest = if dest_final.exists() { fileops::unique_path(&dir, std::ffi::OsStr::new(&want)) } else { dest_final };
    if let Err(e) = std::fs::rename(&part, &final_dest) {
        let _ = std::fs::remove_file(&part);
        return Err(format!("could not rename the finished file into place: {e}"));
    }
    Ok(nv_core::convert::Outcome {
        dest: final_dest,
        alpha_result,
        src_w: probe.width,
        src_h: probe.height,
        dst_w,
        dst_h,
        src_bytes: std::fs::metadata(src).map(|m| m.len()).unwrap_or(0),
        dst_bytes,
        note: notes.join(" "),
        encoder: target.video_encoder.clone(),
        skipped: false,
    })
}
/// Turn / flip a JPEG or PNG in place (the original goes to the backup folder first). The file's date is kept.
pub fn quick_edit_one(path: &Path, op: QuickOp) -> Result<(), String> {
    nv_core::quick_edit::rewrite(path, op).map(|_| ())
}

/// Remove metadata from one file (JPEG, PNG, WebP), keeping its date. Ok(None): there was nothing to remove; Ok(Some((picture,
/// backup))): it was changed and the original is in the backup folder. The original goes there first; without that copy the
/// file is left as it is.
pub fn strip_one(path: &Path, keep_orientation: bool) -> Result<Option<(PathBuf, PathBuf)>, String> {
    strip_into(path, keep_orientation, &backup_dir())
}

fn strip_into(path: &Path, keep_orientation: bool, backups: &Path) -> Result<Option<(PathBuf, PathBuf)>, String> {
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let data = std::fs::read(path).map_err(|e| e.to_string())?;
    match nv_codecs::metastrip::strip(&data, &ext, keep_orientation)? {
        None => Ok(None),
        Some(s) => {
            let times = nv_core::batch::read_file_times(path);
            let backup = save::backup_copy(path, backups).map_err(|e| format!("no backup possible ({e}), so the file was left as it is"))?;
            if let Err(e) = save::write_atomic(path, &s.bytes) {
                let _ = std::fs::remove_file(&backup);
                return Err(e.to_string());
            }
            if let Some((_, modified)) = times {
                let _ = nv_core::batch::set_file_times(path, modified, nv_core::batch::WhichTimes { created: false, modified: true, accessed: false });
            }
            // The journal is what Ctrl+Z (here and in the viewer / NuEditor) restores from.
            let _ = nv_editor::journal::add(backups, path, &backup);
            Ok(Some((path.to_path_buf(), backup)))
        }
    }
}

impl App {
    /// The selected entries' paths (or the focused item's).
    /// A folded image sequence stands for all its frames: deleting, copying or moving its tile does that to every frame.
    /// Ctrl+Shift+H / "Share to...": the selected files (folders are left out; a RAW + JPG pair goes as both) to the Windows share sheet.
    pub fn share_selected(&mut self) {
        let files = nv_win::share::shareable(&self.picked_paths());
        match nv_win::share::share_files(self.hwnd, &files) {
            Ok(()) => {}
            Err(e) => self.toast(e),
        }
    }

    /// Ctrl+Shift+F / "Extract frames...": every selected video, animation, PDF and 3D model becomes a folder of pictures next to it (or in
    /// the snapshot folder). Settings > Video snapshot decide the format; the answer says what came out and whether transparency was kept.
    pub fn extract_frames_selected(&mut self) {
        let files: Vec<PathBuf> = self.sel.entries(&self.listing).into_iter().filter(|e| !e.is_dir()).map(|e| e.path.clone()).collect();
        if files.is_empty() {
            return;
        }
        let opts = nv_core::frames::Options::from_prefs(&self.settings.more);
        let first = files[0].file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let results = nv_win::progress::run("Extract frames", &first, move |cancel, report| {
            nv_core::frames::extract_many(&files, &opts, cancel, &mut |i, n, name, done, total| {
                report.set(done, total);
                report.line(&if n > 1 { format!("{name}   ({} of {n})", i + 1) } else { name.to_string() });
            })
        });
        if let Some(results) = results {
            nv_win::shell::message(&nv_core::frames::summary_many(&results));
            if let Some(first) = nv_core::frames::first_output(&results) {
                nv_win::shell::reveal_in_explorer(&first);
            }
        }
    }

    pub fn picked_paths(&self) -> Vec<PathBuf> {
        let mut out = Vec::new();
        for e in self.sel.entries(&self.listing) {
            // every frame of a folded sequence, and the RAW of a grouped pair with each picture
            for shot in self.listing.shots(e) {
                out.extend(shot.files().cloned());
            }
        }
        out
    }

    /// The pictures that making copies (convert, upscale) works from: every frame of a folded sequence; the RAW of a
    /// grouped pair is left alone.
    pub fn picked_pictures(&self) -> Vec<PathBuf> {
        self.sel.entries(&self.listing).into_iter().filter(|e| e.viewable()).flat_map(|e| self.listing.shots(e)).map(|s| s.front).collect()
    }

    fn picked_files(&self) -> Vec<PathBuf> {
        self.sel.entries(&self.listing).into_iter().filter(|e| !e.is_dir()).map(|e| e.path.clone()).collect()
    }

    // ---- the viewer ------------------------------------------------------------------------------------

    /// Show `path` in NuViewer (it comes up in front; Esc there returns here with that picture selected).
    pub fn launch_viewer(&mut self, path: &Path, slideshow: bool) {
        let Some(exe) = viewer_exe() else {
            // No viewer next to us: let Windows decide.
            if let Err(e) = files::open_default(self.hwnd, path) {
                self.toast(nv_text::tf("toast.cant_open", &[&e]));
            }
            return;
        };
        let mut cmd = std::process::Command::new(exe);
        cmd.arg(path).arg("--from-gallery");
        if slideshow {
            cmd.arg("--slideshow");
        }
        if let Some(seed) = self.shuffle_seed {
            cmd.arg("--shuffle").arg(seed.to_string());
        }
        match cmd.spawn() {
            Ok(child) => {
                self.viewer_started = true;
                nv_win::instance::allow_foreground(child.id());
                // A viewer that is already up takes the front now (the new process only forwards the request to it).
                if let Some(v) = nv_win::instance::visible_window(nv_win::instance::Program::Viewer) {
                    nv_win::instance::hand_over(self.hwnd, v);
                }
            }
            Err(e) => self.toast(nv_text::tf("toast.start_viewer_failed", &[&e])),
        }
    }

    /// F4 / "Edit in NuEditor": open the selected picture in the editor. The gallery stays behind; when the editor closes it
    /// comes back to this window on that picture (`--from gallery`).
    pub fn launch_editor(&mut self) {
        // A text, Markdown, JSON ... file goes to NuNote.
        if let Some(t) = self.sel.entries(&self.listing).first().filter(|e| !e.is_dir() && nv_core::textfiles::is_text_path(&e.path)).map(|e| e.path.clone()) {
            if let Err(e) = nv_core::textfiles::open_in_notepad(&t) {
                self.toast(e);
            }
            return;
        }
        let Some(entry) = self.sel.entries(&self.listing).first().filter(|e| !e.is_dir() && e.viewable()).map(|e| (*e).clone()) else { return };
        // RAW + JPG shown as one tile (grouped): the edit is made on the RAW (its sensor data and the camera's own values). With the
        // two as separate tiles each file is edited as itself, so the JPG can be edited on its own.
        let path = self.listing.pair_files(entry.id).into_iter().find(|p| p.is_file()).unwrap_or_else(|| entry.path.clone());
        // A video, a PDF, a 3D model or an animation that is not a GIF: NuEditor gets its first frame / page / default view as a picture, saved the
        // way Settings > Video snapshot say (a GIF is edited as a whole). Open it in NuViewer first to pick another frame.
        let ext = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
        let path = {
            use nv_core::frames::{self, Pick, Source};
            let pick = match frames::source_of(&path) {
                Source::Video => Some(Pick::Video { ms: 0, first_ms: 0, shown: None }),
                Source::Pdf => Some(Pick::Page(1)),
                Source::Model => Some(Pick::Model { orbit: Default::default(), style: self.settings.model, size: (1600, 1200) }),
                Source::Animation if ext != "gif" => Some(Pick::Animation(0)),
                _ => None,
            };
            match pick {
                None => path,
                Some(pick) => match frames::frame_for_editing(&path, pick, &self.settings.more) {
                    Ok((p, _)) => p,
                    Err(e) => {
                        self.toast(nv_text::tf("toast.frame_edit_failed", &[&e]));
                        return;
                    }
                },
            }
        };
        let Some(exe) = std::env::current_exe().ok().map(|e| e.with_file_name("nueditor.exe")).filter(|p| p.is_file()) else {
            self.toast("NuEditor isn't installed next to NuGallery");
            return;
        };
        nv_win::remember_window(self.hwnd); // the editor opens as a window / fullscreen like this one, in the same place
        match std::process::Command::new(exe).arg(&path).arg("--from").arg("gallery").spawn() {
            Ok(child) => {
                self.editor_started = true;
                nv_win::instance::allow_foreground(child.id());
                // An editor that is already up takes the front now (the new process only forwards the request).
                if let Some(e) = nv_win::instance::visible_window(nv_win::instance::Program::Editor) {
                    nv_win::instance::hand_over(self.hwnd, e);
                }
            }
            Err(e) => self.toast(nv_text::tf("toast.editor_start_failed", &[&e])),
        }
    }

    /// RAW + JPG of one shot: one tile for the pair (the JPG; delete, move, copy and drag act on both files) or two separate tiles
    /// (Ctrl+Shift+G, View menu). The viewer uses the same setting.
    pub fn toggle_pairs(&mut self) {
        self.settings.pair_group = !self.settings.pair_group;
        nv_core::rawpair::set_group(self.settings.pair_group);
        let on = self.settings.pair_group;
        let _ = Settings::change(|s| s.pair_group = on);
        self.listing.pairs = self.settings.pair_group;
        self.rearrange_keeping_focus();
        self.toast(if self.settings.pair_group { "RAW + JPG grouped: one tile for each pair (delete, move and copy act on both)" } else { "RAW and JPG listed separately" });
    }

    /// Group numbered pictures into image sequences (one tile each) or show every picture (Ctrl+G, View menu). The viewer
    /// uses the same setting, so a sequence opened from here plays there.
    pub fn toggle_sequences(&mut self) {
        self.settings.sequences = !self.settings.sequences;
        let on = self.settings.sequences;
        let _ = Settings::change(|s| s.sequences = on);
        self.listing.fold = self.settings.sequences.then_some(self.settings.sequence_min as usize);
        self.rearrange_keeping_focus();
        self.toast(if self.settings.sequences { nv_text::tf("toast.sequences_grouped", &[&self.settings.sequence_min]) } else { "Every picture shown separately".to_string() });
    }

    /// The settings file was written by another program (the Settings window is one): what the gallery uses of it takes
    /// effect now. Looked at on a timer and never on a click, so a list does not move under the pointer as it is pressed.
    /// The gallery keeps its own sort order, and a new language waits for the next start.
    pub fn follow_settings(&mut self) {
        let stamp = settings_written();
        if stamp == self.settings_stamp {
            return;
        }
        self.settings_stamp = stamp;
        // A file that can't be read changes nothing (loading it would give the factory settings).
        if Settings::read_file().is_err() {
            return;
        }
        let old = std::mem::replace(&mut self.settings, Settings::load());
        let s = &self.settings;
        if old.keys != s.keys {
            // A remap made in the viewer's Settings applies here at once, and the menus show the new keys.
            self.keys = crate::keys::GalleryKeys::new(&s.keys);
            nv_win::invalidate(self.hwnd);
        }
        let pairs = old.pair_group != s.pair_group;
        let sequences = (old.sequences, old.sequence_min) != (s.sequences, s.sequence_min);
        let watch_changed = old.more.watch_folder != s.more.watch_folder;
        let colour = |s: &Settings| (s.icc, s.icc_output, s.icc_output_file.clone(), s.icc_untagged, s.icc_untagged_file.clone(), s.cmyk, s.cmyk_file.clone(), s.intent, s.bpc, s.raw_mode, s.raw_thumbs, s.editor_show_pair);
        let colour_changed = colour(&old) != colour(s);
        let thumbs_differ = (old.raw_thumbs != s.raw_thumbs) || (s.raw_thumbs && old.raw_mode != s.raw_mode);
        nv_codecs::set_model_textures(s.model_textures);
        if old.plugins != s.plugins {
            nv_core::plugins::load(s.plugins);
        }
        if pairs {
            nv_core::rawpair::set_group(s.pair_group);
            self.listing.pairs = s.pair_group;
        }
        if sequences {
            self.listing.fold = s.sequences.then_some(s.sequence_min as usize);
        }
        if colour_changed {
            if crate::colour::apply(&self.settings, Some(self.hwnd)).is_err() {
                crate::colour::apply_at_startup(&self.settings);
            }
            self.hist.clear();
            self.pv_drop_textures();
            self.preview_id = None;
            self.info_for = None;
            if thumbs_differ {
                self.rebuild_thumbs();
            }
            self.load_info();
        }
        if pairs || sequences {
            self.rearrange_keeping_focus();
        }
        if watch_changed {
            let dir = self.listing.dir.clone();
            self.sync_watch(&dir);
        }
        nv_win::invalidate(self.hwnd);
    }

    /// Tools > Import photos…: NuImporter next to this program.
    pub fn launch_importer(&mut self) {
        let Some(exe) = std::env::current_exe().ok().map(|e| e.with_file_name("nuimporter.exe")).filter(|p| p.is_file()) else {
            self.toast("NuImporter isn't installed next to NuGallery");
            return;
        };
        nv_win::remember_window(self.hwnd);
        let into = self.real_dir().unwrap_or_else(|| self.listing.dir.clone());
        match std::process::Command::new(exe).arg("--from").arg("gallery").arg("--into").arg(into).spawn() {
            Ok(child) => {
                nv_win::instance::allow_foreground(child.id());
                // An importer that is already up takes the front now (the new process only forwards the request).
                if let Some(i) = nv_win::instance::visible_window(nv_win::instance::Program::Importer) {
                    nv_win::instance::hand_over(self.hwnd, i);
                }
            }
            Err(e) => self.toast(nv_text::tf("toast.start_importer_failed", &[&e])),
        }
    }

    pub fn launch_viewer_settings(&mut self) {
        match viewer_exe() {
            Some(exe) => {
                // The Settings window runs in another process: it gets how watching is doing here so the
                // page can say it (on, off, or not possible for this folder) next to the switch.
                let _ = std::process::Command::new(exe).arg("--settings").env("NUVIEWER_WATCH_STATE", self.watch_state.id()).spawn();
            }
            None => self.toast("NuViewer isn't next to NuGallery, so its settings can't be opened"),
        }
    }

    /// Space / double click / middle click / Open: a folder is entered, a picture is shown in the viewer, anything else
    /// opens with its own program.
    pub fn open_selected(&mut self, slideshow: bool) {
        let Some(e) = self.sel.entries(&self.listing).first().map(|e| (e.path.clone(), e.is_dir(), e.viewable())) else { return };
        let (path, is_dir, viewable) = e;
        if is_dir {
            if !slideshow {
                self.go(path, Vec::new(), true);
            }
        } else if nv_core::collections::is_list_path(&path) && !slideshow {
            self.open_collection(path, Vec::new(), true);
        } else if path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("cbz")) && !slideshow {
            self.open_cbz(path);
        } else if nv_core::archive_tools::is_archive(&path) && !slideshow {
            self.open_archive(path, None);
        } else if viewable {
            self.launch_viewer(&path, slideshow);
        } else if let Err(err) = files::open_default(self.hwnd, &path) {
            self.toast(nv_text::tf("toast.cant_open", &[&err]));
        }
    }

    /// Open the selected file(s) with the program picked in the Open with menu.
    pub fn open_with_app(&mut self, id: &str) {
        for p in self.picked_files().iter().take(10) {
            if let Err(e) = nv_win::openwith::open(p, id) {
                self.toast(nv_text::tf("toast.cant_open", &[&e]));
                break;
            }
        }
    }

    /// Windows' "How do you want to open this file?" window for the first selected file.
    pub fn open_with_choose(&mut self) {
        if let Some(p) = self.picked_files().first() {
            if let Err(e) = nv_win::openwith::choose(self.hwnd, p) {
                self.toast(nv_text::tf("toast.cant_open", &[&e]));
            }
        }
    }

    /// Explorer's Properties window: of the first selected item, or of this folder when nothing is selected.
    pub fn show_properties(&mut self) {
        let p = self.picked_paths().first().cloned().unwrap_or_else(|| self.listing.dir.clone());
        if let Err(e) = files::properties(self.hwnd, &p) {
            self.toast(nv_text::tf("toast.cant_properties", &[&e]));
        }
    }

    pub fn show_location(&mut self) {
        if let Some(p) = self.picked_paths().first() {
            shell::reveal_in_explorer(p);
        }
    }

    pub fn edit_with(&mut self, index: Option<usize>) {
        let command = match index {
            Some(i) => match self.settings.external.get(i) {
                Some(e) => e.command.clone(),
                None => return,
            },
            None => match shell::pick_program(self.hwnd) {
                Some(p) => format!("\"{}\"", p.display()),
                None => return,
            },
        };
        let paths = self.picked_files();
        for p in paths.iter().take(10) {
            if let Err(e) = shell::run_external(&command, p) {
                self.toast(e);
                break;
            }
        }
    }

    // ---- rename / new folder -------------------------------------------------------------------------------

    pub fn start_rename(&mut self) {
        let Some(e) = self.sel.cursor.and_then(|c| self.listing.get(c)).map(|e| (e.path.clone(), e.name.clone(), e.is_dir())) else { return };
        let ti = if e.2 { TextInput::selected(&e.1) } else { TextInput::name_selected(&e.1) };
        self.active = Some(Active { focus: Focus::Rename(e.0), ti, error: None });
        nv_win::invalidate(self.hwnd);
    }

    pub fn finish_rename(&mut self, path: PathBuf, text: &str, mut active: Active) {
        let name = text.trim();
        if name == path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default() {
            return;
        }
        let result = if path.is_dir() {
            fileops::rename_file(&path, name).map(|new| if new == path { Vec::new() } else { vec![(path.clone(), new)] })
        } else {
            // The RAW of a grouped pair takes the new name too, so the pair stays a pair: both are renamed or neither.
            let companions = if self.listing.pairs { nv_core::rawpair::companions_of(&path) } else { Vec::new() };
            nv_core::batch::rename_with_companions(&path, name, &companions)
        };
        match result {
            Ok(moved) => {
                let new = moved.first().map(|(_, to)| to.clone()).unwrap_or_else(|| path.clone());
                let old: Vec<PathBuf> = moved.iter().map(|(from, _)| from.clone()).collect();
                self.push_undo(crate::undo::Step::Moved(moved)); // nothing, when the name stayed
                self.collection_note_missing(&old, true);
                self.toast(nv_text::tf("toast.renamed", &[&name]));
                if let Some(parent) = path.parent() {
                    self.tree_reload(parent);
                }
                // Renaming the folder the view is in (or above): the view follows it.
                match crate::treeui::renamed_view(&self.listing.dir, &path, &new) {
                    Some(now) => self.go(now, Vec::new(), false),
                    // A hit renamed in a search: its line follows instead of running the whole search again.
                    None if self.listing.is_search() => self.rename_hit(&path, &new),
                    None => self.refresh(vec![new]),
                }
            }
            Err(e) => {
                active.error = Some(e);
                self.active = Some(active);
            }
        }
    }

    pub fn new_folder(&mut self) {
        if self.listing.is_collection() {
            self.toast("A collection has no folder of its own: open a folder to make one");
            return;
        }
        if self.listing.is_search() {
            // The hits come from many folders: which one would the new folder go in?
            self.toast("A search has no folder of its own: open one to make a folder");
            return;
        }
        let dir = self.listing.dir.clone();
        if dir.as_os_str().is_empty() {
            return;
        }
        self.active = Some(Active { focus: Focus::NewFolder(dir), ti: TextInput::selected("New folder"), error: None });
        nv_win::invalidate(self.hwnd);
    }

    pub fn finish_new_folder(&mut self, dir: PathBuf, text: &str, mut active: Active) {
        let name = text.trim();
        if let Err(e) = fileops::valid_file_name(name) {
            active.error = Some(e);
            self.active = Some(active);
            return;
        }
        let path = dir.join(name);
        if path.exists() {
            active.error = Some("a file or folder with that name already exists".into());
            self.active = Some(active);
            return;
        }
        match std::fs::create_dir(&path) {
            Ok(()) => {
                self.toast(nv_text::tf("toast.folder_created", &[&name]));
                self.tree_reload(&dir);
                if let Some(i) = self.tree.nodes.iter().position(|n| !n.header && crate::app::same_dir(&n.path, &dir)) {
                    if !self.tree.nodes[i].expanded {
                        self.tree.expand(i);
                    }
                }
                if crate::app::same_dir(&dir, &self.listing.dir) {
                    self.refresh(vec![path]);
                }
            }
            Err(e) => {
                active.error = Some(e.to_string());
                self.active = Some(active);
            }
        }
    }

    // ---- delete / clipboard / copy to / move to -----------------------------------------------------------

    pub fn delete_selected(&mut self, permanent: bool) {
        let paths = self.picked_paths();
        self.cursor_hint = self.sel.cursor;
        self.delete_paths(paths, permanent);
    }

    // ---- undo ------------------------------------------------------------------------------------------

    pub fn push_undo(&mut self, step: crate::undo::Step) {
        if step.count() == 0 {
            return;
        }
        self.undo.push(step);
        if self.undo.len() > crate::undo::LIMIT {
            self.undo.remove(0);
        }
    }

    /// Remember what a move / copy of `paths` into `dest` did, so Ctrl+Z can reverse it.
    pub fn record_transfer(&mut self, paths: &[PathBuf], dest: &Path, moved: bool, existed: &[String]) {
        let step = if moved { crate::undo::Step::Moved(crate::undo::moved_pairs(paths, dest)) } else { crate::undo::Step::Copied(crate::undo::copied_files(paths, dest, existed)) };
        self.push_undo(step);
        if moved {
            // A collection keeps its lines; the files that left are flagged, not dropped behind its back.
            self.collection_note_missing(paths, true);
        }
    }

    /// The menu text for Edit > Undo.
    pub fn undo_label(&self) -> String {
        self.undo.last().map(|s| s.label()).unwrap_or_else(|| "Undo".to_string())
    }

    /// "Undo edit": put back the original of the focused picture from the shared burn-in journal (a burn-in made in NuEditor was
    /// never a step of this window's own undo list).
    pub fn undo_edit(&mut self) {
        let Some(path) = self.sel.cursor.and_then(|c| self.listing.get(c)).filter(|e| !e.is_dir()).map(|e| e.path.clone()) else { return };
        let dir = backup_dir();
        let Some(entry) = nv_editor::journal::last_for(&dir, &path) else {
            self.toast("There is no edit backup to restore");
            return;
        };
        match nv_editor::journal::restore(&dir, &entry) {
            Ok(()) => {
                nv_core::thumbs::forget(&path);
                self.refresh(Vec::new());
                self.toast("Original restored from the edit backup");
            }
            Err(e) => self.toast(nv_text::tf("toast.undo_failed", &[&e])),
        }
    }

    /// Ctrl+Z: take back the last delete, move, rename or copy.
    pub fn undo_last(&mut self) {
        use crate::undo::Step;
        let Some(step) = self.undo.pop() else {
            // Nothing of this session's own: a burn-in made in NuEditor (the journal is shared) can still be taken back, for the
            // focused picture. One step per press; failures stay in the journal so another press tries again.
            let focused = self.sel.cursor.and_then(|c| self.listing.get(c)).filter(|e| !e.is_dir()).map(|e| e.path.clone());
            if let Some(path) = focused {
                let dir = backup_dir();
                if let Some(entry) = nv_editor::journal::last_for(&dir, &path) {
                    match nv_editor::journal::restore(&dir, &entry) {
                        Ok(()) => {
                            nv_core::thumbs::forget(&path);
                            self.refresh(Vec::new());
                            self.toast("Original restored from the edit backup");
                        }
                        Err(e) => self.toast(nv_text::tf("toast.undo_failed", &[&e])),
                    }
                    return;
                }
            }
            self.toast("Nothing to undo");
            return;
        };
        let (mut done, mut failed) = (0usize, Vec::new());
        let mut select = Vec::new();
        let rename = step.is_rename();
        // Of a rename: the ones that could not be taken back, and the ones that got a number because their name is taken.
        let (mut left, mut aside) = (Vec::new(), Vec::new());
        match &step {
            Step::Deleted(paths) => {
                for p in paths {
                    match shell::recycle_restore(p) {
                        Ok(()) => {
                            done += 1;
                            select.push(p.clone());
                        }
                        Err(e) => failed.push(e),
                    }
                }
            }
            // All at once: after a renumbering or a swap, one file's old name is another's until that one has moved too.
            Step::Moved(pairs) if rename => {
                for (pair, back) in pairs.iter().zip(nv_core::batch::rename_back(pairs)) {
                    match back {
                        Ok(at) => {
                            done += 1;
                            if at != pair.0 {
                                aside.push(at.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
                            }
                            select.push(at);
                        }
                        Err(e) => {
                            failed.push(e);
                            left.push(pair.clone());
                        }
                    }
                }
            }
            Step::Moved(pairs) => {
                for (from, to) in pairs {
                    // Back under its old name, or beside what has that name now; its rating and edit files with it.
                    match fileops::put_back(to, from) {
                        Ok(p) => {
                            done += 1;
                            select.push(p);
                        }
                        Err(e) => failed.push(e),
                    }
                }
            }
            Step::Copied(copies) => {
                // The copies' rating and edit files go with them.
                let mut all = copies.clone();
                all.extend(nv_core::sidecars::belonging(copies));
                match files::run(self.hwnd, Op::Recycle, &all, None, false) {
                    Ok(()) => done = copies.len(),
                    Err(e) => failed.push(e),
                }
            }
            Step::Stripped(pairs) => {
                for (picture, backup) in pairs {
                    match std::fs::read(backup).map_err(|e| e.to_string()).and_then(|bytes| save::write_atomic(picture, &bytes).map_err(|e| e.to_string())) {
                        Ok(()) => {
                            let _ = std::fs::remove_file(backup);
                            nv_editor::journal::forget(&backup_dir(), picture, backup);
                            done += 1;
                            select.push(picture.clone());
                        }
                        Err(e) => failed.push(format!("{}: {e}", picture.display())),
                    }
                }
            }
            Step::Rated(items) => {
                for (file, meta) in items {
                    match nv_core::xmp::write(file, meta) {
                        Ok(_) => {
                            done += 1;
                            select.push(file.clone());
                        }
                        Err(e) => failed.push(format!("{}: {e}", file.display())),
                    }
                }
            }
        }
        // Folders came back or went away: the tree follows.
        let parents: Vec<PathBuf> = select.iter().filter_map(|p| p.parent().map(Path::to_path_buf)).collect();
        for p in &parents {
            self.tree_reload(p);
        }
        if let Step::Moved(pairs) = &step {
            for (from, _) in pairs {
                if let Some(par) = from.parent() {
                    self.tree_reload(par);
                }
            }
        }
        if failed.is_empty() {
            match aside.as_slice() {
                [] => self.toast(nv_text::tf("toast.step_done", &[&step.label()])),
                [one] => self.toast(nv_text::tf("toast.step_done_renamed", &[&step.label(), one])),
                // (Not "so many old names are taken": a RAW gets the number its JPEG had to take.)
                [first, ..] => self.toast(nv_text::tf("toast.step_done_renamed_many", &[&step.label(), &aside.len(), first])),
            }
        } else {
            if done == 0 {
                self.toast(nv_text::tf("toast.undo_failed", &[&failed[0]]));
            } else {
                self.toast(nv_text::tf("toast.undone_partial", &[&done, &step.count(), &failed[0]]));
            }
            if rename {
                // What is still there can be tried again; a file that has gone must not stand in the way of older steps.
                left.retain(|(_, now)| now.exists());
                self.push_undo(Step::Moved(left));
            } else if done == 0 {
                // Keep the step so the user can try again (or restore from the Recycle Bin by hand).
                self.undo.push(step);
            }
        }
        // What came back is in a collection again (a deleted file restored, a moved one put back).
        self.collection_note_missing(&select, false);
        self.refresh(select);
    }

    pub fn copy_files(&mut self, cut: bool) {
        let paths = self.picked_paths();
        if paths.is_empty() {
            return;
        }
        // One copied picture goes along as pixels too, for programs that take a picture but no file (Paint, many chats).
        let picture = match paths.as_slice() {
            [one] if !cut => crate::tools::clipboard_pixels(one),
            _ => None,
        };
        let result = match picture {
            Some(img) => shell::clipboard_copy_image_and_file(self.hwnd, &paths[0], img.0, img.1, &img.2),
            None => files::clipboard_set_files(self.hwnd, &paths, cut),
        };
        match result {
            Ok(()) => {
                self.cut = if cut { paths.clone() } else { Vec::new() };
                let message = if cut { nv_text::tf("toast.cut_items_paste", &[&paths.len()]) } else { nv_text::tf("toast.copied_items_paste", &[&paths.len()]) };
                self.toast(message);
            }
            Err(e) => self.toast(nv_text::tf("toast.clipboard_failed", &[&e])),
        }
    }

    pub fn copy_path(&mut self) {
        let paths = self.picked_paths();
        if paths.is_empty() {
            return;
        }
        let text = paths.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join("\r\n");
        match shell::clipboard_copy_text(self.hwnd, &text) {
            Ok(()) => self.toast(if paths.len() == 1 { "Path copied".to_string() } else { nv_text::tf("toast.paths_copied", &[&paths.len()]) }),
            Err(e) => self.toast(nv_text::tf("toast.clipboard_failed", &[&e])),
        }
    }

    pub fn copy_image(&mut self) {
        let Some(path) = self.sel.entries(&self.listing).into_iter().find(|e| e.viewable()).map(|e| e.path.clone()) else { return };
        // The pixels include the picture's NuEditor edits; the file half of "Copy file" is still the original on disk.
        match nv_core::quick::decode_for_copy(&path) {
            Ok(img) => {
                let img = img.finish_for_cpu();
                let mut bgra = img.rgba.clone();
                for px in bgra.chunks_exact_mut(4) {
                    px.swap(0, 2);
                }
                match files::clipboard_set_image(self.hwnd, img.width, img.height, &bgra) {
                    Ok(()) => self.toast("Picture copied"),
                    Err(e) => self.toast(nv_text::tf("toast.clipboard_failed", &[&e])),
                }
            }
            Err(e) => self.toast(nv_text::tf("toast.cant_read_picture", &[&nv_codecs::errors::plain(&e)])),
        }
    }

    pub fn paste(&mut self) {
        if self.listing.is_collection() {
            self.toast("Paste works in a folder: a collection only gathers paths");
            return;
        }
        if self.listing.is_search() {
            // A search lists files from many folders: there is no one folder to paste into.
            self.toast("Paste works in a folder: open one first");
            return;
        }
        let dir = self.listing.dir.clone();
        self.paste_into(dir);
    }

    pub fn transfer_selected(&mut self, mv: bool) {
        let mut paths = self.picked_paths();
        if paths.is_empty() {
            return;
        }
        let title = if mv { "Move to" } else { "Copy to" };
        let here = self.real_dir();
        let Some(dest) = shell::pick_folder(self.hwnd, title, self.last_dest.as_deref().or(here.as_deref())) else { return };
        self.last_dest = Some(dest.clone());
        if self.listing.is_collection() || self.listing.is_search() {
            // Files from many folders: the ones already in the destination are skipped, and only when that is all
            // of them is there nothing to do.
            paths = transfer_targets(paths, &dest);
            if paths.is_empty() {
                self.toast("That is the folder you are in");
                return;
            }
        } else if same_dir(&dest, &self.listing.dir) {
            self.toast("That is the folder you are in");
            return;
        }
        let (result, existed, notes) = self.shell_transfer(if mv { Op::Move } else { Op::Copy }, &paths, &dest, false);
        match result {
            Ok(()) => {
                self.record_transfer(&paths, &dest, mv, &existed);
                let done = if mv { nv_text::tf("toast.moved_items_to_notes", &[&paths.len(), &dest.display().to_string(), &notes]) } else { nv_text::tf("toast.copied_items_to_notes", &[&paths.len(), &dest.display().to_string(), &notes]) };
                self.toast(done);
                self.tree_reload(&dest);
                if mv {
                    // Every folder a file came from (a collection or a search gathers them from many).
                    let mut from: Vec<PathBuf> = paths.iter().filter_map(|p| p.parent().map(Path::to_path_buf)).collect();
                    from.dedup();
                    for p in from {
                        self.tree_reload(&p);
                    }
                }
                self.refresh(Vec::new());
            }
            Err(e) if e == "cancelled" => self.refresh(Vec::new()),
            Err(e) => {
                let message = if mv { nv_text::tf("toast.move_failed_notes", &[&e, &notes]) } else { nv_text::tf("toast.copy_failed_notes", &[&e, &notes]) };
                self.toast(message);
            }
        }
    }

    /// Copy or move with the Windows shell (its own questions and progress), then bring each picture's rating and edit
    /// files after it: the shell only knows the files it was given. Returns the shell's result, the names that were in
    /// `dest` before (lower case), and what to add to the message when such a file could not follow.
    pub fn shell_transfer(&mut self, op: Op, paths: &[PathBuf], dest: &Path, keep_both: bool) -> (Result<(), String>, Vec<String>, String) {
        let before = crate::undo::look(paths, dest);
        let result = files::run(self.hwnd, op, paths, Some(dest), keep_both);
        // Also after a cancel or an error: what the shell had done by then stays done.
        let notes = crate::undo::bring_notes(paths, &before, dest, op == Op::Move);
        (result, before.names, notes.words())
    }

    pub fn print_selected(&mut self) {
        let paths: Vec<PathBuf> = self.sel.entries(&self.listing).into_iter().filter(|e| e.viewable()).map(|e| e.path.clone()).collect();
        if paths.is_empty() {
            return;
        }
        if paths.len() > 3 && !shell::confirm(self.hwnd, &format!("Open the print window for each of the {} files?", paths.len())) {
            return;
        }
        for p in paths.iter().take(20) {
            if let Err(e) = files::print(self.hwnd, p) {
                self.toast(nv_text::tf("toast.cant_print", &[&p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), &e]));
                break;
            }
        }
    }

    /// The pointer left an item with the button down: drag the selected files out to Explorer or another program.
    pub fn start_drag(&mut self) {
        let paths = self.picked_paths();
        // A collection gathers files from many folders (and so does a search): their paths do not share listing.dir.
        if paths.is_empty() || (!self.listing.is_collection() && !self.listing.is_search() && paths.iter().any(|p| p.parent().map(|d| !same_dir(d, &self.listing.dir)).unwrap_or(true))) {
            return;
        }
        nv_win::release_capture();
        let n = paths.len();
        let fullscreen = nv_win::is_fullscreen();
        if fullscreen {
            nv_win::set_taskbar_hidden(self.hwnd, false);
        }
        let result = files::drag_files(&paths);
        if fullscreen {
            nv_win::set_taskbar_hidden(self.hwnd, true);
        }
        match result {
            Ok(files::DragEnd::Moved) => {
                self.collection_note_missing(&paths, true);
                self.toast(nv_text::tf("toast.moved_items", &[&n]));
                self.refresh(Vec::new());
            }
            Ok(files::DragEnd::Copied) => self.toast(nv_text::tf("toast.copied_items", &[&n])),
            Ok(_) => {}
            Err(e) => self.toast(nv_text::tf("toast.drag_failed", &[&e])),
        }
        self.rubber = None;
        self.drag_from = None;
        nv_win::invalidate(self.hwnd);
    }

    /// RAW files: the camera's own look (its embedded JPEG) <-> the sensor data. The picture in the details panel is made
    /// again; thumbnails only when they are developed from the sensor data too (Settings > Camera RAW).
    pub fn toggle_raw_look(&mut self) {
        self.settings.raw_mode = self.settings.raw_mode.flipped();
        let mode = self.settings.raw_mode;
        let _ = Settings::change(|s| s.raw_mode = mode);
        nv_codecs::set_raw_mode(self.settings.raw_mode);
        self.hist.clear();
        self.pv_drop_textures();
        self.preview_id = None;
        self.info_for = None;
        if self.settings.raw_thumbs {
            self.rebuild_thumbs();
        }
        self.load_info();
        self.toast(self.settings.raw_mode.look_name());
        nv_win::invalidate(self.hwnd);
    }

    /// Make the thumbnails of the files in this folder again.
    pub fn rebuild_thumbs(&mut self) {
        for e in self.listing.all.iter().filter(|e| e.has_thumb()) {
            nv_core::thumbs::forget(&e.path);
        }
        if let Some(r) = self.renderer.as_mut() {
            r.retain_thumbs(|_| false);
        }
        self.staged.clear();
        self.thumb_failed.clear();
        self.preview_id = None;
        self.timing.visible_ready_ms = None;
        self.timing.nav_start = Some(std::time::Instant::now());
        self.request_thumbs();
        self.toast("Thumbnails are being made again");
    }

    // ---- jobs ------------------------------------------------------------------------------------------------

    /// Run `work` on a thread. It gets a `progress` function (text for the progress line; returns false once the user
    /// pressed Esc) and the job's cancel flag (the same flag Esc sets), and returns what to tell the user and
    /// what to select afterwards.
    pub fn spawn_job<F>(&mut self, label: &str, work: F)
    where
        F: FnOnce(&dyn Fn(String) -> bool, &AtomicBool) -> JobResult + Send + 'static,
    {
        if self.job.is_some() {
            self.toast("Another operation is still running");
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.job = Some(Job { cancel: cancel.clone(), label: label.to_string() });
        self.job_text = "starting…".into();
        let (tx, wake) = (self.tx.clone(), self.wake.clone());
        std::thread::spawn(move || {
            let progress = {
                let (tx, wake, cancel) = (tx.clone(), wake.clone(), cancel.clone());
                move |text: String| {
                    let _ = tx.send(Msg::JobProgress(text));
                    wake();
                    !cancel.load(Ordering::Relaxed)
                }
            };
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(&progress, &cancel))).unwrap_or(JobResult { message: "The operation stopped unexpectedly".into(), refresh: true, select: Vec::new() });
            let _ = tx.send(Msg::JobDone(result));
            wake();
        });
        nv_win::invalidate(self.hwnd);
    }

    pub fn quick_convert(&mut self, p: Preset) {
        let suffix = match p {
            Preset::Resize(n) => format!("_{n}px"),
            _ => String::new(),
        };
        let spec = ConvertSpec::simple(p.target(), p.max_edge(), None, suffix, false);
        self.convert_selected(spec);
    }

    /// Hand the stills batch to NuTasks (wave-3 wiring, plan §5): the job then runs in the
    /// background process — it survives this window closing, resumes after a restart, and
    /// owns the log file and the after-job power action. Every dialog field travels on the
    /// wire now (colours/target/remove-bg/watermark included, wave-3 append), so nothing
    /// the user picked is dropped. One-click presets come through here too.
    pub fn convert_selected(&mut self, spec: ConvertSpec) {
        let paths = self.picked_pictures();
        if paths.is_empty() {
            return;
        }
        let wire = nv_core::jobs::ConvertSpec {
            format: spec.format.clone(),
            size: spec.size_mode,
            algo: spec.algo,
            alpha: spec.alpha,
            dest: spec.dest.clone(),
            suffix: spec.suffix.clone(),
            delete_originals: spec.delete_originals,
            apply_edits: spec.apply_edits,
            preset: spec.preset.clone(),
            after: spec.after,
            after_delay_s: spec.after_delay_s,
            after_even_on_failure: spec.after_even_on_failure,
            write_log: spec.write_log,
            colours: spec.colours,
            target_kb: spec.target_kb,
            remove_bg: spec.remove_bg,
            watermark: spec.watermark.clone(),
            skip_existing: spec.skip_existing,
        };
        match nv_core::jobs::submit(&nv_core::jobs::Task::Convert(wire.clone()), &paths) {
            Ok(()) => {
                self.toast(nv_core::jobs::sent_convert_message(&wire, paths.len()));
                self.watch_for_upscaled();
            }
            Err(e) => self.toast(nv_text::tf("convert.sent_failed", &[&e])),
        }
    }
    /// The picked videos through the same gallery job runner as stills (`convert_selected`):
    /// `ConvertLog` when asked, the §8 awake guard and after-action, recycle-originals after
    /// each success, one failure never stops the batch except a cancel or a disk-full error.
    pub fn convert_video_selected(&mut self, spec: VideoConvertSpec) {
        let paths = self.picked_pictures();
        if paths.is_empty() {
            return;
        }
        let hwnd_val = self.hwnd.0 as isize;
        self.spawn_job("Converting video", move |progress, cancel| {
            let total = paths.len();
            let started = std::time::Instant::now();
            let mut log: Option<ConvertLog> = if spec.write_log { ConvertLog::create(&spec.summary(), nv_core::convert_log::ffmpeg_description().as_deref()).ok() } else { None };
            let log_path = log.as_ref().map(|l| l.path().to_path_buf());
            let _awake = nv_core::power::AwakeGuard::new();
            let (mut ok, mut failed) = (Vec::new(), Vec::new());
            let mut originals = Vec::new();
            for (i, p) in paths.iter().enumerate() {
                if !progress(format!("{} / {total}  {}", i + 1, p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default())) {
                    break;
                }
                let t0 = std::time::Instant::now();
                match convert_video_one(p, &spec, cancel) {
                    Ok(done) => {
                        if let Some(l) = log.as_mut() {
                            l.file_line(i + 1, total, p, &done, t0.elapsed());
                        }
                        ok.push(done.dest);
                        originals.push(p.clone());
                    }
                    Err(e) if e == "cancelled" || cancel.load(Ordering::Relaxed) => break,
                    Err(e) => {
                        let plain = nv_codecs::errors::plain(&e);
                        if let Some(l) = log.as_mut() {
                            l.file_error(i + 1, total, p, &plain);
                        }
                        let disk_full = is_disk_full_text(&e);
                        failed.push(format!("{}: {}", p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), plain));
                        if disk_full {
                            break;
                        }
                    }
                }
            }
            if spec.delete_originals && !originals.is_empty() {
                let hwnd = windows_hwnd(hwnd_val);
                let _ = files::run(hwnd, Op::Recycle, &originals, None, false);
            }
            let skipped = total - ok.len() - failed.len();
            if let Some(l) = log.as_mut() {
                l.finish(ok.len(), failed.len(), skipped, started.elapsed());
            }
            if after_should_run(spec.after, failed.len(), spec.after_even_on_failure) {
                let scheduled = nv_core::power::schedule(spec.after, spec.after_delay_s);
                match &scheduled {
                    Ok(()) => {
                        if let Some(l) = log.as_mut() {
                            l.power_line(&format!("power: {:?} scheduled in {}s", spec.after, spec.after_delay_s));
                        }
                    }
                    Err(e) => {
                        if let Some(l) = log.as_mut() {
                            l.power_line(&format!("power: scheduling failed: {e}"));
                        }
                    }
                }
                if scheduled.is_ok() && matches!(spec.after, AfterAction::Shutdown | AfterAction::Restart) && spec.after_delay_s > 0 {
                    power_countdown(spec.after, spec.after_delay_s, &mut log);
                }
            }
            let mut message = format!("Converted {} of {} video file{}", ok.len(), total, if total == 1 { "" } else { "s" });
            if let Some(f) = failed.first() {
                message += &format!(" — {} failed ({f})", failed.len());
            }
            if let Some(lp) = &log_path {
                message += &format!(" — {}", lp.display());
            }
            JobResult { message, refresh: true, select: ok }
        });
    }

    /// The picked pictures an upscale works on. A folded image sequence stands for all its frames; the RAW of a grouped
    /// pair is left alone. None (with a message) inside an archive.
    fn picked_to_upscale(&mut self) -> Option<Vec<PathBuf>> {
        if self.archive.is_some() {
            self.toast("Unpack the archive first: what is made inside it would be lost when it is closed");
            return None;
        }
        let mut paths = Vec::new();
        for e in self.sel.entries(&self.listing) {
            if e.is_dir() || !e.viewable() {
                continue;
            }
            match self.listing.sequence_files(e.id) {
                Some(frames) => paths.extend(frames),
                None => paths.push(e.path.clone()),
            }
        }
        paths.retain(|p| nv_core::upscale::can_upscale(p));
        if paths.is_empty() {
            self.toast("Upscaling works on still pictures");
            return None;
        }
        Some(paths)
    }

    /// Anything NuTasks (or the window that will send to it) makes in this folder is listed as it appears.
    fn watch_for_upscaled(&mut self) {
        self.upscale_seen = upscaled_files(&self.listing.dir);
        nv_win::set_timer(self.hwnd, crate::app::TIMER_UPSCALE, 1500);
    }

    /// Right-click > Upscale by model: the window for the picked pictures (a process of its own).
    pub fn upscale_by_model(&mut self) {
        let Some(paths) = self.picked_to_upscale() else { return };
        match nv_core::ai_upscale::open_window(&paths) {
            Ok(()) => {
                self.upscale_window_since = Some(std::time::Instant::now());
                self.watch_for_upscaled();
            }
            Err(e) => self.toast(nv_text::tf("toast.upscale_model_failed", &[&e])),
        }
    }

    /// Right-click > Quick upscale: every picked picture goes to NuTasks, which works in the background (also after the
    /// gallery is closed).
    pub fn quick_upscale(&mut self) {
        let Some(paths) = self.picked_to_upscale() else { return };
        let spec = nv_core::settings::Settings::load().upscale;
        match nv_core::jobs::submit_upscale(&spec, &paths) {
            Ok(()) => {
                self.toast(nv_core::jobs::sent_message(&spec, paths.len()));
                self.watch_for_upscaled();
            }
            Err(e) => self.toast(nv_text::tf("toast.quick_upscale_failed", &[&e])),
        }
    }

    /// While NuTasks has work: show its new pictures in the folder on screen as they appear.
    pub fn upscale_watch_tick(&mut self) {
        let dir = nv_core::jobs::dir();
        let made = upscaled_files(&self.listing.dir);
        if made.iter().any(|p| !self.upscale_seen.contains(p)) && self.job.is_none() && self.loading.is_none() && self.active.is_none() {
            self.upscale_seen = made;
            self.refresh(Vec::new());
        }
        let busy = nv_core::jobs::has_requests(&dir) || {
            let q = nv_core::jobs::load(&dir);
            q.has_open() && !q.paused
        };
        let all_shown = upscaled_files(&self.listing.dir).iter().all(|p| self.upscale_seen.contains(p));
        // After the window was opened the work may start any time later: keep looking for a while.
        let window_open = self.upscale_window_since.is_some_and(|t| t.elapsed() < std::time::Duration::from_secs(30 * 60));
        if busy {
            self.upscale_window_since = None; // from here the queue says when it is over
        }
        if !busy && all_shown && !window_open {
            nv_win::kill_timer(self.hwnd, crate::app::TIMER_UPSCALE);
        }
    }

    /// Right-click > Convert to PNG / JPEG: every picked picture, next to itself, no questions.
    pub fn quick_to(&mut self, target: nv_core::quick::Target) {
        let paths = self.picked_pictures();
        if paths.is_empty() {
            return;
        }
        self.spawn_job(nv_core::i18n::t("menu.converting"), move |progress, _cancel| {
            let report = nv_core::quick::convert_many(&paths, target, |i, n| progress(format!("{} / {n}", i + 1)));
            JobResult { message: report.summary(target), refresh: true, select: report.made.clone() }
        });
    }

    pub fn quick_edit(&mut self, op: QuickOp) {
        // Every frame of a folded sequence, not just the one the tile shows.
        let paths: Vec<PathBuf> = self.picked_pictures();
        if paths.is_empty() {
            return;
        }
        if self.job.is_some() {
            self.toast("Another operation is still running");
            return;
        }
        // These files change under us: when the job is done, whatever was drawn from the old pixels (thumbnail, preview,
        // histogram, info) is thrown away so the picture on screen follows the file.
        self.rewritten = paths.clone();
        self.spawn_job(op.label(), move |progress, _cancel| {
            let total = paths.len();
            let (mut done, mut first_error) = (0, None);
            for (i, p) in paths.iter().enumerate() {
                if !progress(format!("{} / {total}", i + 1)) {
                    break;
                }
                match quick_edit_one(p, op) {
                    Ok(()) => done += 1,
                    Err(e) => {
                        first_error.get_or_insert(format!("{}: {e}", p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()));
                    }
                }
            }
            let name = nv_text::tr(op.label()).into_owned();
            let mut message = nv_text::tf("toast.op_done_of", &[&name, &done, &total]);
            if let Some(e) = first_error {
                message = nv_text::tf("toast.op_done_of_error", &[&name, &done, &total, &e]);
            }
            JobResult { message, refresh: true, select: paths.clone() }
        });
    }
}

fn windows_hwnd(v: isize) -> nv_win::WindowHandle {
    nv_win::WindowHandle(v as *mut std::ffi::c_void)
}

/// The §8 countdown question after a delayed power action was scheduled (Phase 1 site: the end of
/// the gallery convert job, on the job thread): **Cancel** runs `power::cancel()`, **Now** cancels
/// and reschedules with no delay, closing the window leaves Windows' own countdown running
/// (cancel it there with `shutdown /a`). Every choice is written to the log when there is one.
fn power_countdown(after: AfterAction, delay_s: u32, log: &mut Option<ConvertLog>) {
    let action = match after {
        AfterAction::Shutdown => nv_text::tr("Shutdown"),
        AfterAction::Restart => nv_text::tr("Restart"),
        _ => return,
    };
    let title = nv_text::t("power.countdown_title").to_string();
    let Ok(form) = nv_win::ui::Form::new(&title, 420, 190) else { return };
    form.label_id(40, 14, 16, 392, 54, &nv_text::tf("power.scheduled", &[&action, &delay_s.to_string()]));
    form.label(14, 76, 392, 36, "Windows also counts down — cancel there with: shutdown /a");
    form.button(41, 180, 128, 100, 28, nv_text::t("power.cancel"), false);
    form.button(42, 292, 128, 100, 28, nv_text::t("power.now"), false);
    form.run(&mut |_f: &nv_win::ui::Form, id: u16| match id {
        41 => {
            match nv_core::power::cancel() {
                Ok(()) => {
                    if let Some(l) = log.as_mut() {
                        l.power_line("power: cancelled by user");
                    }
                }
                Err(e) => {
                    if let Some(l) = log.as_mut() {
                        l.power_line(&format!("power: cancel failed: {e}"));
                    }
                }
            }
            true
        }
        42 => {
            let _ = nv_core::power::cancel();
            match nv_core::power::schedule(after, 0) {
                Ok(()) => {
                    if let Some(l) = log.as_mut() {
                        l.power_line("power: run now");
                    }
                }
                Err(e) => {
                    if let Some(l) = log.as_mut() {
                        l.power_line(&format!("power: scheduling failed: {e}"));
                    }
                }
            }
            true
        }
        nv_win::ui::ID_CANCEL => {
            if let Some(l) = log.as_mut() {
                l.power_line("power: countdown dialog closed; Windows countdown continues");
            }
            true
        }
        _ => false,
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn temp_dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("nv_gal_ops_{tag}_{}_{}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        fs::create_dir_all(&d).unwrap();
        d
    }

    /// A small 3-colour PNG: the left half red, the right half blue.
    fn write_png(path: &Path, w: u32, h: u32) {
        let mut rgba = Vec::new();
        for _ in 0..h {
            for x in 0..w {
                rgba.extend(if x < w / 2 { [255, 0, 0, 255] } else { [0, 0, 255, 255] });
            }
        }
        let bytes = save::encode(&Pixels::new(w, h, rgba), save::Format::Png, None).unwrap();
        fs::write(path, bytes).unwrap();
    }

    #[test]
    fn converting_makes_a_new_file_and_keeps_the_original() {
        let d = temp_dir("conv");
        let src = d.join("pic.png");
        write_png(&src, 40, 20);
        let spec = ConvertSpec::simple(Out::Jpeg(90), Some(20), None, "_small".into(), false);
        let dst = convert_one(&src, &spec).unwrap();
        assert_eq!(dst.file_name().unwrap().to_string_lossy(), "pic_small.jpg");
        assert!(src.exists());
        let img = nv_codecs::decode_file(&dst).unwrap().finish_for_cpu();
        assert_eq!((img.width, img.height), (20, 10), "longest side 20");
        assert!(img.rgba[0] > 200 && img.rgba[2] < 60, "left half still red");
        // Converting again never overwrites.
        let again = convert_one(&src, &spec).unwrap();
        assert_ne!(again, dst);
        // Into another folder, as PNG -> WebP.
        let other = d.join("out");
        fs::create_dir_all(&other).unwrap();
        let w = convert_one(&src, &ConvertSpec::simple(Out::Webp, None, Some(other.clone()), String::new(), false)).unwrap();
        assert_eq!(w, other.join("pic.webp"));
        let _ = fs::remove_dir_all(&d);
    }

    /// A PNG whose right half is transparent, the left half opaque red.
    fn write_png_alpha(path: &Path, w: u32, h: u32) {
        let mut rgba = Vec::new();
        for _ in 0..h {
            for x in 0..w {
                rgba.extend(if x < w / 2 { [255, 0, 0, 255] } else { [0, 0, 255, 0] });
            }
        }
        let bytes = save::encode(&Pixels::new(w, h, rgba), save::Format::Png, None).unwrap();
        fs::write(path, bytes).unwrap();
    }

    /// A dialog-style JPEG spec: same as `simple()` but with the §4.4 alpha default.
    fn jpeg_spec(alpha: AlphaPolicy) -> ConvertSpec {
        let mut s = ConvertSpec::simple(Out::Jpeg(90), None, None, String::new(), false);
        s.alpha = alpha;
        s
    }

    /// Run one conversion through the nv-core runner (the path `convert_one` delegates to).
    fn convert_done(src: &Path, spec: &ConvertSpec) -> nv_core::convert::Outcome {
        nv_core::convert::convert_one_core(src, &spec.core_spec(), &AtomicBool::new(false)).unwrap()
    }

    #[test]
    fn simple_keeps_the_quick_presets_behaviour() {
        let spec = ConvertSpec::simple(Out::Jpeg(92), None, None, String::new(), false);
        assert_eq!(spec.format, ConvertFormat::Builtin(Out::Jpeg(92)));
        assert_eq!(spec.size_mode, SizeMode::Original);
        // The one-click presets flatten on white exactly as before; the dialog offers KeepOrPng.
        assert_eq!(spec.alpha, AlphaPolicy::Flatten([255, 255, 255]));
        assert_eq!(spec.after, AfterAction::Nothing);
        assert!(!spec.write_log);
        let small = ConvertSpec::simple(Out::Jpeg(88), Some(2000), None, "_2000px".into(), false);
        assert_eq!(small.size_mode, SizeMode::LongEdge(2000), "max_edge maps to LongEdge (the old wiring)");
    }

    #[test]
    fn size_kinds_and_values_map_like_the_dialog() {
        assert_eq!(size_mode_from(0, "1920"), SizeMode::Original);
        assert_eq!(size_mode_from(1, "50"), SizeMode::Percent(50.0));
        assert_eq!(size_mode_from(1, "150"), SizeMode::Percent(100.0), "percent is downscale-only");
        assert_eq!(size_mode_from(1, ""), SizeMode::Original);
        assert_eq!(size_mode_from(1, "abc"), SizeMode::Original);
        assert_eq!(size_mode_from(2, "1920"), SizeMode::LongEdge(1920));
        assert_eq!(size_mode_from(3, "800"), SizeMode::Width(800));
        assert_eq!(size_mode_from(4, "600"), SizeMode::Height(600));
        assert_eq!(size_mode_from(2, "0"), SizeMode::Original);
        assert_eq!(size_mode_from(4, "-5"), SizeMode::Original);
        assert_eq!(parse_distance("2.5"), 2.5);
        assert_eq!(parse_distance(""), 1.0);
        assert_eq!(parse_distance("99"), 15.0);
        assert_eq!(parse_distance("-1"), 0.0);
    }

    #[test]
    fn transparent_picture_to_jpeg_falls_back_to_png() {
        let d = temp_dir("alpha");
        let src = d.join("t.png");
        write_png_alpha(&src, 40, 20);
        let done = convert_done(&src, &jpeg_spec(AlphaPolicy::KeepOrPng));
        assert_eq!(done.dest.extension().map(|e| e.to_string_lossy()), Some("png".into()), "transparent goes to PNG, not a flattened JPEG");
        assert_eq!(done.alpha_result, nv_core::convert::AlphaResult::ForcedPng);
        assert!(done.note.contains("Saved as PNG"), "the note: {}", done.note);
        let img = nv_codecs::decode_file(&done.dest).unwrap().finish_for_cpu();
        let at = |x: usize, y: usize| img.rgba[(y * 40 + x) * 4 + 3];
        assert_eq!(at(5, 10), 255, "the opaque half stays opaque");
        assert_eq!(at(35, 10), 0, "the transparent half keeps its transparency");
        // An opaque picture to JPEG stays a JPEG.
        let opaque = d.join("o.png");
        write_png(&opaque, 40, 20);
        let done = convert_done(&opaque, &jpeg_spec(AlphaPolicy::KeepOrPng));
        assert_eq!(done.dest.extension().map(|e| e.to_string_lossy()), Some("jpg".into()));
        assert_eq!(done.alpha_result, nv_core::convert::AlphaResult::Kept);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn flatten_on_white_keeps_the_jpeg_and_whitens_transparency() {
        let d = temp_dir("flatten");
        let src = d.join("t.png");
        write_png_alpha(&src, 40, 20);
        let done = convert_done(&src, &jpeg_spec(AlphaPolicy::Flatten([255, 255, 255])));
        assert_eq!(done.dest.extension().map(|e| e.to_string_lossy()), Some("jpg".into()));
        assert_eq!(done.alpha_result, nv_core::convert::AlphaResult::Flattened);
        let img = nv_codecs::decode_file(&done.dest).unwrap().finish_for_cpu();
        let white = &img.rgba[(10 * 40 + 35) * 4..(10 * 40 + 35) * 4 + 3];
        assert!(white.iter().all(|v| *v > 235), "the transparent half became white: {white:?}");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn percent_resizes_and_a_bigger_long_edge_does_not() {
        let d = temp_dir("sizes");
        let src = d.join("p.png");
        write_png(&src, 40, 20);
        let mut spec = jpeg_spec(AlphaPolicy::KeepOrPng);
        spec.size_mode = SizeMode::Percent(50.0);
        let done = convert_done(&src, &spec);
        assert_eq!((done.dst_w, done.dst_h), (20, 10));
        let mut spec = jpeg_spec(AlphaPolicy::KeepOrPng);
        spec.size_mode = SizeMode::LongEdge(8000);
        let done = convert_done(&src, &spec);
        assert_eq!((done.dst_w, done.dst_h), (40, 20), "never upscale in Convert");
        assert!(done.note.contains("not resized"), "{}", done.note);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn the_after_rule() {
        assert!(!after_should_run(AfterAction::Nothing, 0, true));
        assert!(after_should_run(AfterAction::Shutdown, 0, false));
        assert!(!after_should_run(AfterAction::Shutdown, 2, false), "a failure blocks it by default");
        assert!(after_should_run(AfterAction::Shutdown, 2, true), "unless even-on-failure was ticked");
        assert!(after_should_run(AfterAction::Sleep, 0, false));
    }

    #[test]
    fn the_summary_names_format_size_and_after() {
        // The log header line is now built by the NuTasks runner from the jobs spec (wave-3 wiring).
        let s = nv_core::jobs::ConvertSpec { format: ConvertFormat::Jxl { distance: 2.0 }, size: SizeMode::LongEdge(1920), after: AfterAction::Shutdown, write_log: true, ..Default::default() };
        let text = s.summary();
        assert!(text.contains("format=jxl:d2"), "{text}");
        assert!(text.contains("size=longedge:1920"), "{text}");
        assert!(text.contains("after=Shutdown"), "{text}");
        assert!(text.contains("log=1"), "{text}");
    }

    #[test]
    fn ffmpeg_still_formats_encode_when_ffmpeg_is_there() {
        if nv_core::ffmpeg::find().is_none() {
            return; // no ffmpeg on this machine: the dialog disables these formats instead
        }
        let d = temp_dir("ffmpeg");
        let src = d.join("p.png");
        write_png_alpha(&src, 24, 16);
        let cases: [(ConvertFormat, &str, &[&str]); 3] = [
            (ConvertFormat::WebpLossy { quality: 80 }, "webp", &["libwebp"]),
            (ConvertFormat::Jxl { distance: 1.0 }, "jxl", &["libjxl"]),
            (ConvertFormat::Avif { quality: 80 }, "avif", &["libsvtav1", "libaom-av1"]),
        ];
        for (format, ext, encoders) in cases {
            if !encoders.iter().any(|e| nv_core::ffmpeg::has_encoder(e)) {
                continue; // this build has no encoder for it; encode_still would say so per file
            }
            let mut s = ConvertSpec::simple(Out::Png, None, Some(d.clone()), String::new(), false);
            s.format = format.clone();
            s.alpha = AlphaPolicy::KeepOrPng;
            let done = convert_done(&src, &s);
            assert_eq!(done.dest.extension().map(|e| e.to_string_lossy()), Some(ext.into()), "{format:?}");
            assert!(done.dest.is_file() && done.dst_bytes > 0, "{format:?} made {}", done.dest.display());
            assert_eq!((done.dst_w, done.dst_h), (24, 16), "{format:?}");
            assert!(!done.dest.with_extension(format!("{ext}.part")).exists(), "no .part left behind");
        }
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn quick_edit_turns_the_picture_and_backs_up_the_original() {
        let d = temp_dir("edit");
        let f = d.join("a.png");
        write_png(&f, 40, 20);
        let before = fs::read(&f).unwrap();
        quick_edit_one(&f, QuickOp::RotateRight).unwrap();
        let img = nv_codecs::decode_file(&f).unwrap().finish_for_cpu();
        assert_eq!((img.width, img.height), (20, 40), "turned a quarter");
        // Rotated clockwise: the left (red) half is now on top.
        assert!(img.rgba[0] > 200 && img.rgba[2] < 60, "top is red");
        let last = (img.width * img.height * 4) as usize - 4;
        assert!(img.rgba[last] < 60 && img.rgba[last + 2] > 200, "bottom is blue");
        quick_edit_one(&f, QuickOp::RotateLeft).unwrap();
        let back = nv_codecs::decode_file(&f).unwrap().finish_for_cpu();
        assert_eq!((back.width, back.height), (40, 20));
        assert_ne!(before.len(), 0);
        assert!(quick_edit_one(&d.join("x.tga"), QuickOp::FlipH).is_err());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn metadata_stripping_rewrites_only_when_there_is_something_to_remove() {
        let d = temp_dir("strip");
        let f = d.join("t.png");
        write_png(&f, 8, 8);
        let backups = d.join("backups"); // not the user's own backup folder
        assert!(matches!(strip_into(&f, true, &backups), Ok(None)), "nothing to remove");
        // Add a text chunk after IHDR by hand.
        let mut bytes = fs::read(&f).unwrap();
        let mut chunk = Vec::new();
        let data = b"Comment\0secret";
        chunk.extend((data.len() as u32).to_be_bytes());
        chunk.extend(b"tEXt");
        chunk.extend(data);
        let mut crc = flate2_crc(b"tEXt", data);
        chunk.extend(crc.to_be_bytes());
        crc = 0;
        let _ = crc;
        bytes.splice(33..33, chunk);
        fs::write(&f, &bytes).unwrap();
        let before = nv_core::batch::read_file_times(&f).unwrap().1;
        // A backup folder that can't be made (a file is in its place, as with a full disk): nothing is rewritten.
        let blocked = d.join("blocked");
        fs::write(&blocked, b"a file, not a folder").unwrap();
        let err = strip_into(&f, true, &blocked).unwrap_err();
        assert!(err.contains("no backup possible"), "{err}");
        assert_eq!(fs::read(&f).unwrap(), bytes, "without a backup the file is not touched");
        let (picture, backup) = strip_into(&f, true, &backups).unwrap().expect("something to remove");
        assert_eq!(picture, f);
        assert!(backup.is_file(), "the backup the journal points at exists");
        assert!(!fs::read(&f).unwrap().windows(4).any(|w| w == b"tEXt"));
        assert_eq!(nv_core::batch::read_file_times(&f).unwrap().1, before, "the date is kept");
        // The backup, and the journal entry that lets Ctrl+Z put it back (the journal is not a backup itself).
        let kept: Vec<_> = fs::read_dir(&backups).unwrap().flatten().filter(|e| e.file_name() != "burn-in-journal.tsv").map(|e| fs::read(e.path()).unwrap()).collect();
        assert_eq!(kept, vec![bytes], "the original is in the backup folder");
        let entry = nv_editor::journal::last_for(&backups, &f).expect("the journal knows the original");
        assert_eq!(entry.backup, backup);
        assert!(strip_into(&d.join("n.bmp"), true, &backups).is_err());
        let _ = fs::remove_dir_all(&d);
    }

    // ---- video convert (plan §6) -------------------------------------------------------------

    fn video_probe(w: u32, h: u32, fps: f32, duration_s: f64, pix_fmt: &str, has_audio: bool) -> nv_core::ffmpeg::Probe {
        let bits = if pix_fmt.contains("10") { 10 } else { 8 };
        nv_core::ffmpeg::Probe {
            width: w,
            height: h,
            fps,
            duration_s,
            start_ms: 0,
            has_video: w > 0 && h > 0,
            has_audio,
            pix_fmt: pix_fmt.to_string(),
            colour: nv_core::videocolour::VideoColour::from_probe("", "", "", "", w, h, bits),
        }
    }

    fn manual_video_target() -> nv_core::convert_plan::VideoTarget {
        nv_core::convert_plan::VideoTarget {
            container: "mp4".into(),
            video_encoder: "libx264".into(),
            width: 0,
            height: 0,
            fps: None,
            fps_up: nv_core::convert_plan::UpMethod::Duplicate,
            target_bytes: None,
            audio_codec: String::new(),
            audio_bps: 0,
            audio_channels: 0,
            quality: 80,
        }
    }

    fn manual_video_spec(target: nv_core::convert_plan::VideoTarget, suffix: &str) -> VideoConvertSpec {
        VideoConvertSpec {
            manual_target: Some(target),
            priority: nv_core::convert_plan::Priority::Compatible,
            target_bytes: None,
            dest: None,
            suffix: suffix.into(),
            delete_originals: false,
            write_log: false,
            after: AfterAction::Nothing,
            after_even_on_failure: false,
            after_delay_s: 60,
            trim_ms: None,
        }
    }

    #[test]
    fn video_mb_box_parses_or_means_no_limit() {
        assert_eq!(parse_target_mb(""), None);
        assert_eq!(parse_target_mb(" 2.5 "), Some((2.5 * 1024.0 * 1024.0) as u64));
        assert_eq!(parse_target_mb("abc"), None);
        assert_eq!(parse_target_mb("0"), None);
        assert_eq!(parse_target_mb("-1"), None);
    }

    #[test]
    fn video_disk_full_text_is_recognised() {
        assert!(is_disk_full_text("Conversion failed: No space left on device"), "a full disk stops the batch");
        assert!(!is_disk_full_text("Invalid argument"), "other failures only fail their file");
    }

    #[test]
    fn video_codec_container_matrix_and_preflight() {
        assert!(codec_container_ok("libvpx-vp9", "webm"));
        assert!(!codec_container_ok("libvpx-vp9", "mp4"));
        assert!(codec_container_ok("libsvtav1", "mp4") && codec_container_ok("libsvtav1", "mkv") && codec_container_ok("libsvtav1", "webm"));
        assert!(!codec_container_ok("libsvtav1", "mov"));
        assert!(codec_container_ok("libx264", "mp4") && codec_container_ok("libx265", "mkv"));
        assert!(!codec_container_ok("libx264", "webm"));

        let probe = video_probe(1920, 1080, 25.0, 60.0, "yuv420p", true);
        let mut tiny = manual_video_target();
        tiny.target_bytes = Some(1024 * 1024);
        tiny.audio_codec = "aac".into();
        tiny.audio_bps = 128_000;
        tiny.audio_channels = 2;
        let warnings = video_preflight(&tiny, &probe, 60.0);
        assert!(warnings.iter().any(|w| w.contains("bits-per-pixel")), "{warnings:?}");

        let mut vp9_mp4 = manual_video_target();
        vp9_mp4.video_encoder = "libvpx-vp9".into();
        let warnings = video_preflight(&vp9_mp4, &probe, 60.0);
        assert!(warnings.iter().any(|w| w.contains("cannot go into")), "{warnings:?}");

        let alpha_probe = video_probe(1280, 720, 25.0, 10.0, "yuva420p", false);
        let warnings = video_preflight(&manual_video_target(), &alpha_probe, 10.0);
        assert!(warnings.iter().any(|w| w.contains("alpha")), "{warnings:?}");
        // A generous target on a plain clip warns about nothing.
        let mut fine = manual_video_target();
        fine.target_bytes = Some(500 * 1024 * 1024);
        assert!(video_preflight(&fine, &video_probe(640, 360, 25.0, 10.0, "yuv420p", false), 10.0).is_empty());
    }

    #[test]
    fn video_trim_span_and_output_seek_args() {
        assert_eq!(trim_span_ms(10_000, (2000, 5000)), Ok((2000, 5000)));
        assert_eq!(trim_span_ms(10_000, (2000, 99_000)), Ok((2000, 10_000)), "clamped to the file");
        assert!(trim_span_ms(10_000, (5000, 5000)).is_err());
        assert!(trim_span_ms(10_000, (20_000, 30_000)).is_err());

        let target = manual_video_target();
        let mut args = nv_core::convert_plan::video_pass_args(&target, Path::new("in.mp4"), Path::new("out.mp4"), nv_core::convert_plan::Pass::One, Path::new("log"));
        let before = args.clone();
        apply_trim_output_seek(&mut args, None);
        assert_eq!(args, before, "no trim leaves the frozen builder's args untouched");
        apply_trim_output_seek(&mut args, Some((2000, 5000)));
        let at = |s: &str| args.iter().position(|a| a == s).expect(s);
        assert!(at("-ss") > at("-i"), "output seek: -ss after the input: {args:?}");
        assert_eq!(args[at("-ss") + 1], "2.000");
        assert_eq!(args[at("-t") + 1], "3.000", "the written duration like the trim fallback");
    }

    #[test]
    fn video_manual_dims_keep_aspect_when_one_side_given() {
        let probe = video_probe(1920, 1080, 25.0, 10.0, "yuv420p", false);
        let mut t = manual_video_target();
        assert_eq!(resolve_video_dims(&t, &probe), (1920, 1080));
        t.width = 960;
        assert_eq!(resolve_video_dims(&t, &probe), (960, 540));
        t.width = 0;
        t.height = 720;
        assert_eq!(resolve_video_dims(&t, &probe), (1280, 720));
        t.width = 800;
        t.height = 600;
        assert_eq!(resolve_video_dims(&t, &probe), (800, 600), "both sides verbatim");
    }

    fn ffmpeg_run(args: &[&str]) {
        use std::os::windows::process::CommandExt;
        let ff = nv_core::ffmpeg::find().expect("ffmpeg present (checked by caller)");
        let out = std::process::Command::new(&ff)
            .args(["-y", "-v", "error"])
            .args(args)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .creation_flags(0x0800_0000)
            .output()
            .unwrap();
        assert!(out.status.success(), "ffmpeg {args:?} failed: {}", String::from_utf8_lossy(&out.stderr));
    }

    /// Frame count, exact-distinct count and the share of consecutive pairs that are
    /// near-identical (pair MAD < 0.5): a 25->30 duplicate repeats a frame in roughly
    /// every third slot, so those pairs stand out even though a lossy re-encode keeps
    /// them from being bit-identical (the plan's lossless experiment counted exact
    /// duplicates; the shipped builder encodes CRF, so this is the honest measure).
    fn frames_and_unique(path: &Path, w: u32, h: u32) -> (usize, usize, f64) {
        use std::os::windows::process::CommandExt;
        let ffprobe = nv_core::ffmpeg::ffprobe().expect("ffprobe present");
        let out = std::process::Command::new(&ffprobe)
            .args(["-v", "error", "-count_frames", "-select_streams", "v:0", "-show_entries", "stream=nb_read_frames", "-of", "csv=p=0"])
            .arg(path)
            .stdin(std::process::Stdio::null())
            .creation_flags(0x0800_0000)
            .output()
            .unwrap();
        let total: usize = String::from_utf8_lossy(&out.stdout).trim().parse().unwrap_or(0);
        let ff = nv_core::ffmpeg::find().unwrap();
        let raw = std::process::Command::new(&ff)
            .args(["-v", "error", "-i"])
            .arg(path)
            .args(["-f", "rawvideo", "-pix_fmt", "gray", "-"])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .creation_flags(0x0800_0000)
            .output()
            .unwrap();
        let frame = (w * h) as usize;
        let frames: Vec<&[u8]> = raw.stdout.chunks_exact(frame).collect();
        let mut seen = std::collections::HashSet::new();
        for chunk in &frames {
            let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
            for b in chunk.iter() {
                hash ^= *b as u64;
                hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
            }
            seen.insert(hash);
        }
        let mad = if frames.len() >= 2 {
            let mut near = 0usize;
            let mut pairs = 0usize;
            for w in frames.windows(2) {
                let diff: u64 = w[0].iter().zip(w[1].iter()).map(|(a, b)| a.abs_diff(*b) as u64).sum();
                if (diff as f64 / frame as f64) < 0.5 {
                    near += 1;
                }
                pairs += 1;
            }
            near as f64 / pairs.max(1) as f64
        } else {
            0.0
        };
        (total, seen.len(), mad)
    }

    #[test]
    fn video_fps_matrix_and_trim_when_ffmpeg_is_there() {
        if nv_core::ffmpeg::find().is_none() || !nv_core::ffmpeg::has_encoder("libx264") {
            return;
        }
        let d = temp_dir("fps");
        let src = d.join("src.mp4");
        ffmpeg_run(&["-f", "lavfi", "-i", "testsrc2=size=320x180:rate=25:duration=3", "-c:v", "libx264", "-preset", "ultrafast", "-crf", "18", "-pix_fmt", "yuv420p", src.to_str().unwrap()]);
        let cases: [(f64, nv_core::convert_plan::UpMethod, usize); 3] = [
            (23.0, nv_core::convert_plan::UpMethod::Duplicate, 69),
            (30.0, nv_core::convert_plan::UpMethod::Duplicate, 90),
            (30.0, nv_core::convert_plan::UpMethod::Blend, 90),
        ];
        let mut measured: Vec<(usize, usize, f64)> = Vec::new();
        for (i, (fps, up, want_frames)) in cases.iter().enumerate() {
            let mut t = manual_video_target();
            t.fps = Some(*fps);
            t.fps_up = *up;
            let done = convert_video_one(&src, &manual_video_spec(t, &format!("_f{i}")), &AtomicBool::new(false)).unwrap();
            assert!(done.dest.is_file(), "{}", done.dest.display());
            let (frames, unique, mad) = frames_and_unique(&done.dest, 320, 180);
            assert!((want_frames - 1..=want_frames + 1).contains(&frames), "fps {fps} {up:?}: {frames} frames, want ~{want_frames}");
            let made = nv_core::ffmpeg::probe(&done.dest).unwrap();
            assert!((made.duration_s - 3.0).abs() <= 0.15, "duration {} after fps {fps}", made.duration_s);
            measured.push((frames, unique, mad));
        }
        // 25->23 drops frames: everything left is a distinct source frame.
        assert_eq!(measured[0].1, measured[0].0, "23 fps: every frame distinct, got {}/{}", measured[0].1, measured[0].0);
        // 25->30 Duplicate repeats a picture in about every third slot (near-identical
        // consecutive pairs even after the lossy encode); Blend's frames are all
        // different blends, so almost no consecutive pair is near-identical.
        // 90 slots from 75 source frames means exactly 15 repeats (~17% of pairs).
        assert!(measured[1].2 > 0.10, "duplicate repeats visible (near-identical share {}): {}/{} exact-distinct", measured[1].2, measured[1].1, measured[1].0);
        assert_eq!(measured[2].1, measured[2].0, "30 fps Blend: every frame distinct, got {}/{}", measured[2].1, measured[2].0);
        assert!(measured[2].2 < 0.05, "blend must not repeat pictures (near-identical share {}): {} vs duplicate {}", measured[2].2, measured[2].2, measured[1].2);
        // Trim through the same runner: output-seek 1.0s..2.5s comes out as ~1.5s.
        let mut spec = manual_video_spec(manual_video_target(), "_trim");
        spec.trim_ms = Some((1000, 2500));
        let done = convert_video_one(&src, &spec, &AtomicBool::new(false)).unwrap();
        let made = nv_core::ffmpeg::probe(&done.dest).unwrap();
        assert!((1.25..=1.75).contains(&made.duration_s), "trimmed duration {}", made.duration_s);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn video_target_size_two_pass_when_ffmpeg_is_there() {
        if nv_core::ffmpeg::find().is_none() || !nv_core::ffmpeg::has_encoder("libx264") {
            return;
        }
        let d = temp_dir("size");
        let src = d.join("ten.mp4");
        ffmpeg_run(&["-f", "lavfi", "-i", "testsrc2=size=640x360:rate=25:duration=10", "-c:v", "libx264", "-preset", "ultrafast", "-crf", "18", "-pix_fmt", "yuv420p", src.to_str().unwrap()]);
        let mut t = manual_video_target();
        t.target_bytes = Some(256 * 1024);
        let done = convert_video_one(&src, &manual_video_spec(t, "_small"), &AtomicBool::new(false)).unwrap();
        let bytes = std::fs::metadata(&done.dest).unwrap().len();
        // The target is a cap ("at most", D7): overshoot beyond ~2% is the failure, and
        // x264 two-pass ABR at the plan's veryfast preset undershoots on this content
        // (measured 245,973 bytes here by hand with the same args; the plan's ±2% figure
        // was its own experiment clip). Assert the cap plus a sanity floor, not ±2%.
        assert!(bytes as usize <= 256 * 1024 * 102 / 100, "two-pass overshot the cap: {bytes} bytes for a 256 KiB target");
        assert!(bytes as usize >= 256 * 1024 * 90 / 100, "two-pass undershot badly: {bytes} bytes for a 256 KiB target");
        assert!(done.note.contains("two-pass"), "{}", done.note);
        assert!(fs::read_dir(&d).unwrap().flatten().all(|e| !e.file_name().to_string_lossy().ends_with(".part")), "no .part left");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn video_auto_ladder_and_alpha_when_ffmpeg_is_there() {
        if nv_core::ffmpeg::find().is_none() {
            return;
        }
        let d = temp_dir("auto");
        if nv_core::ffmpeg::has_encoder("prores_ks") && nv_core::ffmpeg::has_encoder("libx264") {
            // The plan's ProRes-like case at a testable size: 1080p ProRes with a
            // 1 MiB/2s target — x264 bpp at 1080p25 is below the 0.08 floor, so the
            // ladder must lower resolution.
            let src = d.join("big.mov");
            ffmpeg_run(&["-f", "lavfi", "-i", "testsrc2=size=1920x1080:rate=25:duration=2", "-c:v", "prores_ks", "-pix_fmt", "yuv422p10le", src.to_str().unwrap()]);
            let spec = VideoConvertSpec {
                manual_target: None,
                priority: nv_core::convert_plan::Priority::Compatible,
                target_bytes: Some(1024 * 1024),
                dest: None,
                suffix: "_auto".into(),
                delete_originals: false,
                write_log: false,
                after: AfterAction::Nothing,
                after_even_on_failure: false,
                after_delay_s: 60,
                trim_ms: None,
            };
            let done = convert_video_one(&src, &spec, &AtomicBool::new(false)).unwrap();
            assert_eq!((done.dst_w, done.dst_h), (1280, 720), "{}", done.note);
            let codec_note = done.note.find("libx264").expect("codec step in the note");
            let res_note = done.note.find("Lowered resolution").expect("resolution step in the note");
            assert!(codec_note < res_note, "ladder order codec before resolution: {}", done.note);
        }
        if nv_core::ffmpeg::has_encoder("libvpx-vp9") && nv_core::ffmpeg::has_encoder("libwebp") {
            // An alpha source must refuse the MP4 branch. The source is an animated WebP
            // with a transparent half (probe pix_fmt `argb`): lavfi-generated VP9 alpha
            // does not survive this ffmpeg build's encoder negotiation, while WebP does.
            let raw = d.join("alpha.rgba");
            let mut frames = Vec::new();
            for f in 0..25u32 {
                for y in 0..180u32 {
                    for x in 0..320u32 {
                        let _ = y;
                        frames.extend([255u8, 0, 0, if x < (f * 10) % 320 { 0 } else { 255 }]);
                    }
                }
            }
            fs::write(&raw, &frames).unwrap();
            let src = d.join("alpha.webp");
            ffmpeg_run(&["-f", "rawvideo", "-pix_fmt", "rgba", "-s", "320x180", "-r", "25", "-i", raw.to_str().unwrap(), "-c:v", "libwebp", "-lossless", "1", src.to_str().unwrap()]);
            let src_probe = nv_core::ffmpeg::probe(&src).unwrap();
            assert!(nv_core::ffmpeg::pix_fmt_has_alpha(&src_probe.pix_fmt), "the generated source carries alpha: {}", src_probe.pix_fmt);
            let spec = VideoConvertSpec {
                manual_target: None,
                priority: nv_core::convert_plan::Priority::Quality,
                target_bytes: Some(5 * 1024 * 1024),
                dest: None,
                suffix: "_auto".into(),
                delete_originals: false,
                write_log: false,
                after: AfterAction::Nothing,
                after_even_on_failure: false,
                after_delay_s: 60,
                trim_ms: None,
            };
            let done = convert_video_one(&src, &spec, &AtomicBool::new(false)).unwrap();
            assert_eq!(done.dest.extension().map(|e| e.to_string_lossy()), Some("webm".into()), "{}", done.note);
            assert_eq!(done.encoder, "libvpx-vp9", "{}", done.note);
            assert!(done.note.contains("alpha"), "{}", done.note);
            // Whether the VP9 alpha chunk survives depends on the ffmpeg build's libvpx
            // (the 9.1 Gyan build on the dev machine drops it even for hand-built yuva
            // args — see the session report); assert it only when the output carries it.
            let made = nv_core::ffmpeg::probe(&done.dest).unwrap();
            if made.pix_fmt.contains("yuva") {
                assert_eq!(done.alpha_result, nv_core::convert::AlphaResult::Kept, "{}", done.note);
            } else {
                // This ffmpeg build's libvpx-vp9 drops the alpha chunk even for hand-built
                // yuva420p args (lead-verified with the ffmpeg CLI, 2026-12-16): the runner
                // must say so (D2: never flatten silently) instead of reporting alpha=kept.
                assert_eq!(done.alpha_result, nv_core::convert::AlphaResult::Flattened, "{}", done.note);
                assert!(done.note.contains("transparency was lost"), "{}", done.note);
            }
        }
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn video_cancel_leaves_no_partial_file() {
        if nv_core::ffmpeg::find().is_none() || !nv_core::ffmpeg::has_encoder("libx264") {
            return;
        }
        let d = temp_dir("cancelvid");
        let src = d.join("src.mp4");
        ffmpeg_run(&["-f", "lavfi", "-i", "testsrc2=size=320x180:rate=25:duration=3", "-c:v", "libx264", "-preset", "ultrafast", "-crf", "18", "-pix_fmt", "yuv420p", src.to_str().unwrap()]);
        let err = convert_video_one(&src, &manual_video_spec(manual_video_target(), "_x"), &AtomicBool::new(true)).unwrap_err();
        assert_eq!(err, "cancelled");
        assert!(src.is_file(), "the original is untouched");
        assert!(fs::read_dir(&d).unwrap().flatten().all(|e| !e.file_name().to_string_lossy().ends_with(".part")), "no .part left anywhere");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_hit_of_a_subfolder_can_move_into_the_start_folder() {
        let from_sub = PathBuf::from(r"C:\root\sub\a.jpg");
        let in_root = PathBuf::from(r"C:\root\b.jpg");
        assert_eq!(transfer_targets(vec![from_sub.clone(), in_root], Path::new(r"C:\root")), vec![from_sub], "only the one already there is skipped");
        assert!(transfer_targets(vec![PathBuf::from(r"C:\root\c.jpg")], Path::new(r"C:\root")).is_empty(), "all already there: nothing to do");
    }

    fn flate2_crc(kind: &[u8], data: &[u8]) -> u32 {
        // CRC-32 of kind + data, bitwise (the tests of nv-codecs use flate2; this crate doesn't depend on it).
        let mut crc = 0xFFFF_FFFFu32;
        for &b in kind.iter().chain(data) {
            crc ^= b as u32;
            for _ in 0..8 {
                crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
            }
        }
        !crc
    }
}
