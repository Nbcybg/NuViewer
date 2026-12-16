//! Phase 3 video convert planning (plan §6): pure arithmetic and argument
//! builders only — no process spawning, no file I/O, so every function here
//! is unit-testable on a machine without ffmpeg (INV-9).
//!
//! Two gaps in the frozen `video_pass_args` signature are worth stating
//! plainly, because they bound what that function alone can do exactly:
//! it receives neither the probe duration (needed to turn a byte target
//! into `-b:v` bps) nor the source fps (needed to tell an fps up-convert
//! from a down-convert). `video_pass_args` therefore falls back to CRF
//! and to the caller's `fps_up` choice, while
//! [`video_pass_args_with_bitrate`] takes both missing inputs and builds
//! the exact targeted args. A Phase 3 runner that has probed the source
//! should call the `_with_bitrate` variant.

use std::path::Path;

// ---- ladder constants: ONE place, tuned heuristics, not guarantees ----
// Bits-per-pixel floor per encoder family (plan §6 step 3). Below these a
// picture falls apart, so the ladder trades resolution/fps/audio to stay
// at or above them. VP9 has no constant in the plan; it reuses x264's
// deliberately conservative value (alpha WebM is usually a small clip).
pub const BPP_X264: f64 = 0.08;
pub const BPP_X265: f64 = 0.05;
pub const BPP_VP9: f64 = BPP_X264;
/// Width-equivalent rungs of the resolution ladder (plan §6 step 3),
/// after the implicit "keep source" rung. A rung is only offered when it
/// actually shrinks the source width.
pub const LADDER_WIDTHS: [u32; 7] = [3840, 2560, 1920, 1280, 960, 854, 640];
/// D9 floor: the ladder never silently scales the short side below
/// 480 px ("480p"). For 16:9 that makes 854x480 the effective floor and
/// the 640 rung reachable only for taller aspects (e.g. 640x480 4:3,
/// portrait), where the short side stays >= 480. If even the floor rung
/// misses the bpp threshold, the floor is returned with a warning note.
pub const MIN_SHORT_SIDE: u32 = 480;
/// D9 fps floor: auto mode never goes below 12 fps silently (see above).
pub const MIN_FPS: f64 = 12.0;
/// FPS ladder rungs below "keep" (plan §6 step 4); [`MIN_FPS`] is
/// appended as the last resort. Rungs >= source fps are skipped (auto
/// mode never raises fps).
pub const FPS_LADDER: [f64; 3] = [30.0, 24.0, 15.0];
/// Smallest video bitrate the planner will emit (plan §6).
pub const MIN_VIDEO_BPS: u64 = 50_000;
/// Container/reserve factor in the size-target formula: 2% of the target
/// is left for muxing overhead, so an accurate two-pass lands under it.
const SIZE_FACTOR: f64 = 0.98;
/// Audio rungs (plan §6 step 5). `Probe` carries no audio bitrate,
/// channel count or speech info, so a present audio stream is assumed
/// stereo: started at 128k, lowered only as the last ladder resort.
const AUDIO_START_BPS: u64 = 128_000;
const AUDIO_MID_BPS: u64 = 96_000;
const AUDIO_LOW_BPS: u64 = 64_000;
/// UI quality value used when the size target does not dictate bitrate;
/// maps to CRF 22 for x264/x265 (see `crf_for_quality`).
const AUTO_QUALITY: u8 = 80;
/// Epsilon for "fps unchanged" comparisons: the shorthand 23.976 differs
/// from the true 24000/1001 by ~0.000024, while 23.976 vs a true 24 fps
/// differs by 0.024 and must still count as a change.
const FPS_EPS: f64 = 0.001;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Priority {
    Compatible,
    Quality,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpMethod {
    Duplicate,
    Blend,
    Motion,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pass {
    One,
    First,
    Second,
}

#[derive(Clone, Debug, PartialEq)]
pub struct VideoTarget {
    pub container: String,
    pub video_encoder: String,
    /// 0 = keep source dimension. `auto_plan` always fills concrete
    /// dimensions (except a probe with no video); the builder treats
    /// 0 as "leave the source size alone" for manual specs.
    pub width: u32,
    pub height: u32,
    /// None = keep source fps. `auto_plan` leaves it None when the
    /// source fps is kept.
    pub fps: Option<f64>,
    pub fps_up: UpMethod,
    pub target_bytes: Option<u64>,
    pub audio_codec: String,
    pub audio_bps: u64,
    pub audio_channels: u32,
    pub quality: u8,
}

/// Raw (unfloored) video bitrate for a size target: `((target*8/duration)
/// * 0.98) - audio`, saturating at 0. A non-positive/non-finite duration
/// or a zero target cannot yield a bitrate and gives 0.
fn raw_video_bitrate(duration_s: f64, target_bytes: u64, audio_bps: u64) -> u64 {
    if !duration_s.is_finite() || duration_s <= 0.0 || target_bytes == 0 {
        return 0;
    }
    let total_bps = (target_bytes as f64 * 8.0 / duration_s) * SIZE_FACTOR;
    if !total_bps.is_finite() {
        return u64::MAX.saturating_sub(audio_bps);
    }
    // `as u64` truncates toward zero (and saturates), matching the
    // hand-computed values in the tests below.
    (total_bps as u64).saturating_sub(audio_bps)
}

/// Video bitrate that fits `target_bytes` over `duration_s` once audio
/// and the 2% muxing reserve are removed, floored at [`MIN_VIDEO_BPS`]
/// so a hopeless target still yields a usable (if overshooting) rate.
pub fn target_video_bitrate(duration_s: f64, target_bytes: u64, audio_bps: u64) -> u64 {
    raw_video_bitrate(duration_s, target_bytes, audio_bps).max(MIN_VIDEO_BPS)
}

fn gcd(mut a: i64, mut b: i64) -> i64 {
    while b != 0 {
        let t = b;
        b = a % b;
        a = t;
    }
    a.max(1)
}

/// Exact rational spelling of an fps value for ffmpeg filters:
/// 23.976 -> "24000/1001", 29.97 -> "30000/1001", 25.0 -> "25".
/// NTSC rates match within 0.01 fps (so the shorthand decimal values
/// map to the exact fractions, but a true 24 fps stays "24"); other
/// values get the best fraction with denominator <= 1001 within 1e-4,
/// else the plain decimal. Non-positive/non-finite input gives "0".
pub fn fps_rational(fps: f64) -> String {
    if !fps.is_finite() || fps <= 0.0 {
        return "0".to_string();
    }
    const NTSC: &[(f64, &str)] = &[
        (24000.0 / 1001.0, "24000/1001"),
        (30000.0 / 1001.0, "30000/1001"),
        (48000.0 / 1001.0, "48000/1001"),
        (60000.0 / 1001.0, "60000/1001"),
    ];
    for (value, text) in NTSC {
        if (fps - value).abs() <= 0.01 {
            return (*text).to_string();
        }
    }
    let rounded = fps.round();
    if rounded >= 1.0 && rounded < 1.0e9 && (fps - rounded).abs() <= 0.01 {
        return format!("{}", rounded as i64);
    }
    let mut best = (rounded as i64, 1_i64, f64::INFINITY);
    for den in 1..=1001_i64 {
        let num = (fps * den as f64).round() as i64;
        if num <= 0 {
            continue;
        }
        let err = (fps - num as f64 / den as f64).abs();
        if err < best.2 {
            best = (num, den, err);
        }
    }
    if best.2 <= 1e-4 {
        let g = gcd(best.0, best.1);
        let (num, den) = (best.0 / g, best.1 / g);
        return if den == 1 { format!("{num}") } else { format!("{num}/{den}") };
    }
    format!("{fps}")
}

/// The filter for an fps *increase* to `target`, by `spec.fps_up`.
/// Motion is offered by callers only when the build has the
/// `minterpolate` filter (plan §6); this pure builder must not probe
/// ffmpeg itself, so it always emits the string when asked.
fn up_filter(spec: &VideoTarget, target: f64) -> String {
    let r = fps_rational(target);
    match spec.fps_up {
        UpMethod::Duplicate => format!("fps={r}"),
        UpMethod::Blend => format!("framerate=fps={r}"),
        UpMethod::Motion => format!("minterpolate=fps={r}:mi_mode=mci:mc_mode=aobmc:me_mode=bidir"),
    }
}

/// Filter converting `src_fps` to `spec.fps`, or None when there is no
/// target fps or it equals the source (within [`FPS_EPS`], so the
/// shorthand 23.976 already equal to a 24000/1001 source is no change).
/// Lower targets always use `fps=`; higher targets follow `fps_up`.
/// An unknown source fps (<= 0) honours `fps_up` as the caller's intent.
pub fn fps_filter(spec: &VideoTarget, src_fps: f64) -> Option<String> {
    let target = spec.fps?;
    if !target.is_finite() || target <= 0.0 {
        return None;
    }
    if !src_fps.is_finite() || src_fps <= 0.0 {
        return Some(up_filter(spec, target));
    }
    let diff = target - src_fps;
    if diff.abs() <= FPS_EPS {
        None
    } else if diff < 0.0 {
        Some(format!("fps={}", fps_rational(target)))
    } else {
        Some(up_filter(spec, target))
    }
}

fn threshold_for(encoder: &str) -> f64 {
    match encoder {
        "libx265" => BPP_X265,
        "libvpx-vp9" => BPP_VP9,
        _ => BPP_X264,
    }
}

fn bpp(video_bps: u64, width: u32, height: u32, fps: f64) -> f64 {
    if width == 0 || height == 0 || !fps.is_finite() || fps <= 0.0 {
        return 0.0;
    }
    video_bps as f64 / (width as f64 * height as f64 * fps)
}

/// Human fps for notes: "25", "23.976" (not the rational spelling).
fn fmt_fps(fps: f64) -> String {
    if !fps.is_finite() {
        return "0".to_string();
    }
    let rounded = fps.round();
    if (fps - rounded).abs() <= 0.01 {
        return format!("{}", rounded as i64);
    }
    let text = format!("{fps:.3}");
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// `(src_w, src_h)` scaled to `target_w`, both sides rounded to even
/// (yuv420p codecs require even dimensions).
fn scaled_dims(src_w: u32, src_h: u32, target_w: u32) -> (u32, u32) {
    let h = (src_h as f64 * target_w as f64 / src_w as f64 / 2.0).round() * 2.0;
    (target_w, (h as u32).max(2))
}

struct LadderOutcome {
    width: u32,
    height: u32,
    fps: Option<f64>,
    audio_bps: u64,
    audio_channels: u32,
}

/// Resolution candidates for the ladder: source first, then each width
/// rung that shrinks the source while keeping the short side at or
/// above [`MIN_SHORT_SIDE`]. `label` is the rung width (None = keep).
fn resolution_candidates(probe: &crate::ffmpeg::Probe) -> Vec<(u32, u32, Option<u32>)> {
    let mut out = vec![(probe.width, probe.height, None)];
    for rung in LADDER_WIDTHS {
        if rung >= probe.width {
            continue;
        }
        let (w, h) = scaled_dims(probe.width, probe.height, rung);
        if w.min(h) < MIN_SHORT_SIDE {
            break; // smaller rungs only shrink the short side further
        }
        if out.last() != Some(&(w, h, Some(rung))) {
            out.push((w, h, Some(rung)));
        }
    }
    out
}

/// Ladder steps 3-5 at one encoder's threshold, appending one note per
/// applied step (resolution, then fps only if still below, then audio
/// only if still below, then a consolidated warning if still below).
/// Assumes a usable probe (video present, duration > 0, target > 0).
fn run_ladder(
    probe: &crate::ffmpeg::Probe,
    target_bytes: u64,
    encoder: &str,
    threshold: f64,
    src_fps: f64,
    notes: &mut Vec<String>,
) -> LadderOutcome {
    let mut audio_bps = if probe.has_audio { AUDIO_START_BPS } else { 0 };
    let mut audio_channels = if probe.has_audio { 2 } else { 0 };
    let video_bps = target_video_bitrate(probe.duration_s, target_bytes, audio_bps);
    let candidates = resolution_candidates(probe);
    let chosen = candidates
        .iter()
        .position(|&(w, h, _)| bpp(video_bps, w, h, src_fps) >= threshold)
        .unwrap_or(candidates.len() - 1);
    let (width, height, rung) = candidates[chosen];
    let mut below = bpp(video_bps, width, height, src_fps) < threshold;
    let res_bpp = bpp(video_bps, width, height, src_fps);
    match rung {
        None if !below => notes.push(format!(
            "Keeping source resolution {width}x{height}: at {video_bps} bps that is {res_bpp:.3} bpp, at or above the {threshold:.2} threshold for {encoder}."
        )),
        None => notes.push(format!(
            "Keeping source resolution {width}x{height}: {res_bpp:.3} bpp is below the {threshold:.2} {encoder} threshold and no smaller rung stays at or above the {MIN_SHORT_SIDE}px short-side floor; trying the fps/audio ladder."
        )),
        Some(rung) => {
            let verdict = if below { "is below" } else { "meets" };
            notes.push(format!(
                "Lowered resolution {}x{} -> {width}x{height} (ladder width {rung}): {res_bpp:.3} bpp {verdict} the {threshold:.2} {encoder} threshold.",
                probe.width, probe.height
            ));
        }
    }

    // Step 4: fps ladder, only while still below threshold.
    let mut fps_eff = src_fps;
    let mut fps_value: Option<f64> = None;
    if below {
        let mut tried: Vec<f64> = FPS_LADDER
            .iter()
            .copied()
            .filter(|&f| f < src_fps - FPS_EPS)
            .collect();
        if src_fps > MIN_FPS + FPS_EPS && !tried.iter().any(|&f| (f - MIN_FPS).abs() <= FPS_EPS) {
            tried.push(MIN_FPS);
        }
        if tried.is_empty() {
            notes.push(format!(
                "Keeping source fps {}: it is already at or below the {MIN_FPS:.0} fps floor, so the fps ladder cannot help.",
                fmt_fps(src_fps)
            ));
        } else {
            for cand in tried {
                fps_eff = cand;
                if bpp(video_bps, width, height, cand) >= threshold {
                    below = false;
                    break;
                }
            }
            fps_value = Some(fps_eff);
            notes.push(format!(
                "Lowered fps {} -> {} at {width}x{height}: {:.3} bpp{}.",
                fmt_fps(src_fps),
                fmt_fps(fps_eff),
                bpp(video_bps, width, height, fps_eff),
                if below { " is still below the threshold" } else { " now meets the threshold" }
            ));
        }
    }

    // Step 5: audio ladder, only while still below threshold.
    if !probe.has_audio {
        notes.push("Source has no audio stream: the output gets no audio track.".to_string());
    } else if below {
        let mut final_bps = video_bps;
        for (bps, channels) in [(AUDIO_MID_BPS, 2_u32), (AUDIO_LOW_BPS, 1_u32)] {
            audio_bps = bps;
            audio_channels = channels;
            final_bps = target_video_bitrate(probe.duration_s, target_bytes, audio_bps);
            if bpp(final_bps, width, height, fps_eff) >= threshold {
                below = false;
                break;
            }
        }
        notes.push(format!(
            "Lowered audio to aac {} bps, {} channel(s) (probe reports no audio bitrate/channels/speech to preserve), raising the video bitrate to {final_bps} bps: {:.3} bpp{}.",
            audio_bps,
            audio_channels,
            bpp(final_bps, width, height, fps_eff),
            if below { " is still below the threshold" } else { " now meets the threshold" }
        ));
    } else {
        notes.push(format!(
            "Audio aac {audio_bps} bps, {audio_channels} channels (assumed stereo: the probe carries no audio bitrate, channel count or speech info to preserve)."
        ));
    }

    if below {
        let raw = raw_video_bitrate(probe.duration_s, target_bytes, audio_bps);
        notes.push(format!(
            "Warning: even at the floor ({width}x{height} at {} fps, audio {} bps{}), {:.3} bpp stays below the {threshold:.2} threshold for {encoder}; the output may exceed the {target_bytes}-byte target or look poor - use a larger target or a shorter clip.",
            fmt_fps(fps_eff),
            audio_bps,
            if raw < MIN_VIDEO_BPS {
                format!(", video bitrate floored at {MIN_VIDEO_BPS} bps")
            } else {
                String::new()
            },
            bpp(target_video_bitrate(probe.duration_s, target_bytes, audio_bps), width, height, fps_eff)
        ));
    }

    LadderOutcome {
        width,
        height,
        fps: fps_value,
        audio_bps,
        audio_channels,
    }
}

/// Plan a convert of the probed clip to fit `target_bytes` (0 = no size
/// target) following the §6 ladder in order: alpha check, codec tier,
/// resolution, fps, audio, and — for `Priority::Compatible` only — a
/// final compatibility switch back to libx264 with a threshold re-run.
/// (With the tier table below, Compatible already starts at libx264, so
/// that last step is a safeguard that only fires if the tier changes;
/// an alpha source is exempt because MP4/x264 would destroy alpha.)
/// Every applied step appends an English note, in ladder order.
pub fn auto_plan(
    probe: &crate::ffmpeg::Probe,
    target_bytes: u64,
    priority: Priority,
) -> (VideoTarget, Vec<String>) {
    let mut notes: Vec<String> = Vec::new();
    let has_alpha = crate::ffmpeg::pix_fmt_has_alpha(&probe.pix_fmt);
    let (mut encoder, mut container): (&str, &str) = if has_alpha {
        // Step 1: alpha first - MP4/HEVC (x264/x265) cannot carry it.
        notes.push(format!(
            "Source pixel format '{}' carries alpha: MP4/HEVC would flatten it, so choosing WebM/libvpx-vp9 (yuva420p) to preserve transparency instead of the {} tier codec.",
            probe.pix_fmt,
            match priority {
                Priority::Compatible => "libx264",
                Priority::Quality => "libx265",
            }
        ));
        ("libvpx-vp9", "webm")
    } else {
        // Step 2: codec tier. The probe has no source codec name, so
        // the tier is always a re-encode target (ProRes/DNxHD sources
        // leave as the tier codec, never stream-copied).
        let (enc, cont, why) = match priority {
            Priority::Compatible => (
                "libx264",
                "mp4",
                "widest playback support",
            ),
            Priority::Quality => (
                "libx265",
                "mp4",
                "higher efficiency at the same bitrate, slower to encode",
            ),
        };
        notes.push(format!(
            "{} priority: {enc} in {cont} ({why}). The probe carries no source codec name, so this re-encodes any source (e.g. ProRes/DNxHD) to the tier codec.",
            match priority {
                Priority::Compatible => "Compatible",
                Priority::Quality => "Quality",
            }
        ));
        (enc, cont)
    };
    if probe.colour.bits > 8 {
        notes.push(format!(
            "Source colour is {}-bit ({}): the plan's builder encodes 8-bit yuv420p/yuva420p, which saves bits on a size target but does not preserve 10-bit fidelity.",
            probe.colour.bits, probe.pix_fmt
        ));
    }

    let finish = |encoder: &str,
                  container: &str,
                  width: u32,
                  height: u32,
                  fps: Option<f64>,
                  audio_bps: u64,
                  audio_channels: u32|
     -> VideoTarget {
        VideoTarget {
            container: container.to_string(),
            video_encoder: encoder.to_string(),
            width,
            height,
            fps,
            fps_up: UpMethod::Duplicate,
            target_bytes: if target_bytes > 0 { Some(target_bytes) } else { None },
            audio_codec: "aac".to_string(),
            audio_bps,
            audio_channels,
            quality: AUTO_QUALITY,
        }
    };

    if !probe.has_video || probe.width == 0 || probe.height == 0 {
        notes.push(
            "Warning: the probe reports no video stream, so dimensions/fps are left to the caller (0 = keep source); converting this file will likely fail."
                .to_string(),
        );
        let (bps, ch) = if probe.has_audio { (AUDIO_START_BPS, 2) } else { (0, 0) };
        return (finish(encoder, container, 0, 0, None, bps, ch), notes);
    }

    let src_fps = probe.fps as f64;
    let sized = target_bytes > 0 && probe.duration_s.is_finite() && probe.duration_s > 0.0;
    if target_bytes > 0 && !sized {
        notes.push(
            "Warning: probe duration is missing or invalid, so the size target cannot be turned into a bitrate; keeping source resolution/fps (the target is kept in the spec for the log)."
                .to_string(),
        );
    }
    if !sized {
        notes.push(format!(
            "No usable size target: keeping source resolution {}x{}.",
            probe.width, probe.height
        ));
        notes.push(if src_fps > 0.0 && src_fps.is_finite() {
            format!("Keeping source fps {}.", fmt_fps(src_fps))
        } else {
            "Probe fps is unknown (0).".to_string()
        });
        if probe.has_audio {
            notes.push(format!(
                "Audio aac {AUDIO_START_BPS} bps, 2 channels (assumed stereo: the probe carries no audio bitrate, channel count or speech info to preserve)."
            ));
        } else {
            notes.push("Source has no audio stream: the output gets no audio track.".to_string());
        }
        let (bps, ch) = if probe.has_audio { (AUDIO_START_BPS, 2) } else { (0, 0) };
        return (finish(encoder, container, probe.width, probe.height, None, bps, ch), notes);
    }

    // Sized target: ladder steps 3-5 at the tier encoder's threshold.
    let fps_for_math = if src_fps > 0.0 && src_fps.is_finite() {
        src_fps
    } else {
        notes.push(
            "Probe fps is unknown (0); assuming 25 fps for the bitrate math only (the output fps is left at the source value)."
                .to_string(),
        );
        25.0
    };
    let threshold = threshold_for(encoder);
    let outcome = run_ladder(probe, target_bytes, encoder, threshold, fps_for_math, &mut notes);

    // Step 6 (Compatible only): switch to libx264 and re-run 3-5.
    if priority == Priority::Compatible && !has_alpha && encoder != "libx264" {
        notes.push(format!(
            "Compatibility: switching {encoder} to libx264 for widest playback support and re-checking the ladder at the x264 threshold; quality may drop."
        ));
        encoder = "libx264";
        container = "mp4";
        let outcome = run_ladder(probe, target_bytes, encoder, BPP_X264, fps_for_math, &mut notes);
        return (
            finish(encoder, container, outcome.width, outcome.height, outcome.fps, outcome.audio_bps, outcome.audio_channels),
            notes,
        );
    }

    (
        finish(
            encoder,
            container,
            outcome.width,
            outcome.height,
            outcome.fps,
            outcome.audio_bps,
            outcome.audio_channels,
        ),
        notes,
    )
}

/// UI quality (1..100, 100 = best) to encoder CRF: a linear map onto
/// 42 (worst) .. 16 (best) — quality 80 (the auto default) lands on the
/// conventional CRF 22. Used only when no bitrate is supplied.
fn crf_for_quality(quality: u8) -> u32 {
    let q = quality.clamp(1, 100) as u32;
    42 - ((q - 1) * 26 / 99)
}

fn path_arg(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// Frozen-signature builder. Falls back to CRF (from `spec.quality`)
/// and to `spec.fps_up` as the fps direction, because the frozen inputs
/// carry no duration/source-fps — see the module docs. Pass 1 always
/// drops audio (`-an`) and writes to the null device `NUL`; audio args
/// appear only on the final pass (One/Second).
pub fn video_pass_args(
    spec: &VideoTarget,
    src: &Path,
    dest: &Path,
    pass: Pass,
    passlog_prefix: &Path,
) -> Vec<String> {
    build_args(spec, src, dest, pass, passlog_prefix, None, None)
}

/// Exact builder for a runner that probed the source: `src_fps` drives
/// [`fps_filter`], and `video_bps` (from [`target_video_bitrate`]) is
/// emitted as `-b:v` instead of CRF when present and > 0.
pub fn video_pass_args_with_bitrate(
    spec: &VideoTarget,
    src: &Path,
    dest: &Path,
    pass: Pass,
    passlog_prefix: &Path,
    src_fps: f64,
    video_bps: Option<u64>,
) -> Vec<String> {
    build_args(spec, src, dest, pass, passlog_prefix, Some(src_fps), video_bps)
}

fn build_args(
    spec: &VideoTarget,
    src: &Path,
    dest: &Path,
    pass: Pass,
    passlog_prefix: &Path,
    src_fps: Option<f64>,
    video_bps: Option<u64>,
) -> Vec<String> {
    let encoder = if spec.video_encoder.trim().is_empty() {
        "libx264"
    } else {
        spec.video_encoder.trim()
    };
    let mut args: Vec<String> = [
        "-y", "-hide_banner", "-loglevel", "error", "-i",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    args.push(path_arg(src));

    // Filter chain: scale first (cheaper motion interpolation on the
    // smaller picture), then fps.
    let mut filters: Vec<String> = Vec::new();
    if spec.width > 0 && spec.height > 0 {
        if spec.width % 2 == 0 && spec.height % 2 == 0 {
            filters.push(format!("scale={}:{}", spec.width, spec.height));
        } else {
            // Odd sizes cannot go into yuv420p; trim to even instead
            // of failing the encode.
            filters.push(format!(
                "scale=trunc({}/2)*2:trunc({}/2)*2",
                spec.width, spec.height
            ));
        }
    }
    let fps = match src_fps {
        Some(s) => fps_filter(spec, s),
        None => spec
            .fps
            .filter(|&t| t.is_finite() && t > 0.0)
            .map(|t| up_filter(spec, t)),
    };
    if let Some(f) = fps {
        filters.push(f);
    }
    if !filters.is_empty() {
        args.push("-vf".to_string());
        args.push(filters.join(","));
    }

    args.push("-c:v".to_string());
    args.push(encoder.to_string());
    // `slow` presets are forbidden as a default (plan §6, encode time).
    let preset: &[&str] = match encoder {
        "libx264" | "libx265" => &["-preset", "veryfast"],
        "libsvtav1" => &["-preset", "6"],
        _ => &[],
    };
    for a in preset {
        args.push(a.to_string());
    }
    match video_bps {
        Some(bps) if bps > 0 => {
            args.push("-b:v".to_string());
            args.push(bps.to_string());
        }
        _ => {
            args.push("-crf".to_string());
            args.push(crf_for_quality(spec.quality).to_string());
        }
    }
    match pass {
        Pass::One => {}
        Pass::First => {
            args.push("-pass".to_string());
            args.push("1".to_string());
            args.push("-passlogfile".to_string());
            args.push(path_arg(passlog_prefix));
        }
        Pass::Second => {
            args.push("-pass".to_string());
            args.push("2".to_string());
            args.push("-passlogfile".to_string());
            args.push(path_arg(passlog_prefix));
        }
    }
    // 8-bit output pixel format: on a size target this is the plan's
    // bit-saving choice for 10-bit sources (see the note `auto_plan`
    // emits); VP9 here is the alpha branch, hence yuva420p. Unknown
    // manual encoders get no forced format.
    let pix_fmt: Option<&str> = match encoder {
        "libvpx-vp9" => Some("yuva420p"),
        "libx264" | "libx265" | "libsvtav1" => Some("yuv420p"),
        _ => None,
    };
    if let Some(p) = pix_fmt {
        args.push("-pix_fmt".to_string());
        args.push(p.to_string());
    }
    if encoder == "libvpx-vp9" {
        // Mirrors `ffmpeg::encode_webm_alpha`: alt-ref frames break
        // transparency handling in VP9.
        args.push("-auto-alt-ref".to_string());
        args.push("0".to_string());
    }

    match pass {
        Pass::First => args.push("-an".to_string()),
        _ => {
            if spec.audio_bps > 0 && !spec.audio_codec.trim().is_empty() {
                args.push("-c:a".to_string());
                args.push(spec.audio_codec.trim().to_string());
                args.push("-b:a".to_string());
                args.push(spec.audio_bps.to_string());
                if spec.audio_channels > 0 {
                    args.push("-ac".to_string());
                    args.push(spec.audio_channels.to_string());
                }
            } else {
                args.push("-an".to_string());
            }
        }
    }

    match pass {
        Pass::First => {
            for a in ["-f", "null", "NUL"] {
                args.push(a.to_string());
            }
        }
        _ => {
            // The runner writes a `.part` sibling first (INV-1), whose
            // extension hides the real format; force it from the spec
            // only in that case, so plain `out.mp4` args stay minimal.
            let container = spec.container.trim().trim_start_matches('.').to_ascii_lowercase();
            let ext = dest
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if !container.is_empty() && ext != container {
                args.push("-f".to_string());
                args.push(container);
            }
            args.push(path_arg(dest));
        }
    }
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    fn probe(w: u32, h: u32, fps: f32, duration_s: f64, pix_fmt: &str, has_audio: bool) -> crate::ffmpeg::Probe {
        let bits = if pix_fmt.contains("10") { 10 } else { 8 };
        crate::ffmpeg::Probe {
            width: w,
            height: h,
            fps,
            duration_s,
            start_ms: 0,
            has_video: w > 0 && h > 0,
            has_audio,
            pix_fmt: pix_fmt.to_string(),
            colour: crate::videocolour::VideoColour::from_probe("", "", "", "", w, h, bits),
        }
    }

    fn spec() -> VideoTarget {
        VideoTarget {
            container: "mp4".to_string(),
            video_encoder: "libx264".to_string(),
            width: 0,
            height: 0,
            fps: None,
            fps_up: UpMethod::Duplicate,
            target_bytes: None,
            audio_codec: "aac".to_string(),
            audio_bps: 128_000,
            audio_channels: 2,
            quality: 80,
        }
    }

    fn value_after<'a>(args: &'a [String], key: &str) -> Option<&'a str> {
        args.iter()
            .position(|a| a == key)
            .and_then(|i| args.get(i + 1))
            .map(|s| s.as_str())
    }

    fn has(args: &[String], key: &str) -> bool {
        args.iter().any(|a| a == key)
    }

    #[test]
    fn bitrate_hand_calc() {
        // Hand computation (25 MiB = 25 * 1024 * 1024 = 26_214_400 bytes):
        //   bits        = 26_214_400 * 8          = 209_715_200
        //   per second  = 209_715_200 / 600       = 349_525.333...
        //   x 0.98      = 342_534.826...
        //   - audio     = 342_534.826 - 64_000    = 278_534.826...
        // Truncated to integer bps: 278_534.
        assert_eq!(target_video_bitrate(600.0, 25 * 1024 * 1024, 64_000), 278_534);
    }

    #[test]
    fn bitrate_saturates_and_floors() {
        // Audio alone exceeds the whole target: saturates at 0, floored.
        assert_eq!(target_video_bitrate(600.0, 1_000_000, 64_000), MIN_VIDEO_BPS);
        assert_eq!(target_video_bitrate(600.0, 25 * 1024 * 1024, u64::MAX), MIN_VIDEO_BPS);
        // No usable duration/target can only give the floor.
        assert_eq!(target_video_bitrate(0.0, 25 * 1024 * 1024, 64_000), MIN_VIDEO_BPS);
        assert_eq!(target_video_bitrate(-5.0, 25 * 1024 * 1024, 64_000), MIN_VIDEO_BPS);
        assert_eq!(target_video_bitrate(600.0, 0, 64_000), MIN_VIDEO_BPS);
        assert_eq!(target_video_bitrate(f64::NAN, 25 * 1024 * 1024, 64_000), MIN_VIDEO_BPS);
    }

    #[test]
    fn fps_rational_cases() {
        assert_eq!(fps_rational(23.976), "24000/1001");
        assert_eq!(fps_rational(24000.0 / 1001.0), "24000/1001");
        assert_eq!(fps_rational(29.97), "30000/1001");
        assert_eq!(fps_rational(30000.0 / 1001.0), "30000/1001");
        assert_eq!(fps_rational(59.94), "60000/1001");
        assert_eq!(fps_rational(25.0), "25");
        assert_eq!(fps_rational(30.0), "30");
        // A true 24 fps must not be captured by the 23.976 tolerance.
        assert_eq!(fps_rational(24.0), "24");
        assert_eq!(fps_rational(12.5), "25/2");
        assert_eq!(fps_rational(0.0), "0");
    }

    #[test]
    fn fps_filter_directions() {
        let mut s = spec();
        // Down: always fps=, whatever the up method says.
        s.fps = Some(23.976);
        assert_eq!(fps_filter(&s, 25.0).as_deref(), Some("fps=24000/1001"));
        s.fps_up = UpMethod::Blend;
        assert_eq!(fps_filter(&s, 25.0).as_deref(), Some("fps=24000/1001"));
        // Up: by method.
        s.fps = Some(30.0);
        s.fps_up = UpMethod::Duplicate;
        assert_eq!(fps_filter(&s, 25.0).as_deref(), Some("fps=30"));
        s.fps_up = UpMethod::Blend;
        assert_eq!(fps_filter(&s, 25.0).as_deref(), Some("framerate=fps=30"));
        s.fps_up = UpMethod::Motion;
        assert_eq!(
            fps_filter(&s, 25.0).as_deref(),
            Some("minterpolate=fps=30:mi_mode=mci:mc_mode=aobmc:me_mode=bidir")
        );
        // Equal (incl. the 23.976 shorthand vs a true NTSC source) and
        // no target: no filter.
        s.fps_up = UpMethod::Duplicate;
        s.fps = Some(25.0);
        assert_eq!(fps_filter(&s, 25.0), None);
        s.fps = Some(23.976);
        assert_eq!(fps_filter(&s, 24000.0 / 1001.0), None);
        s.fps = None;
        assert_eq!(fps_filter(&s, 25.0), None);
    }

    #[test]
    fn pass_args_one_pass_has_audio_and_dest() {
        let s = spec();
        let args = video_pass_args(&s, Path::new("in.mp4"), Path::new("out.mp4"), Pass::One, Path::new("log"));
        assert_eq!(value_after(&args, "-c:v"), Some("libx264"));
        assert_eq!(value_after(&args, "-crf"), Some("22")); // quality 80 -> CRF 22
        assert!(!has(&args, "-pass"));
        assert!(!has(&args, "-passlogfile"));
        assert!(!has(&args, "-an"));
        assert_eq!(value_after(&args, "-c:a"), Some("aac"));
        assert_eq!(value_after(&args, "-b:a"), Some("128000"));
        assert_eq!(value_after(&args, "-ac"), Some("2"));
        assert_eq!(args.last().map(|s| s.as_str()), Some("out.mp4"));
    }

    #[test]
    fn pass_args_first_pass_null_and_no_audio() {
        let s = spec();
        let args = video_pass_args(&s, Path::new("in.mp4"), Path::new("out.mp4"), Pass::First, Path::new("passlog"));
        assert_eq!(value_after(&args, "-pass"), Some("1"));
        assert_eq!(value_after(&args, "-passlogfile"), Some("passlog"));
        assert!(has(&args, "-an"));
        assert!(!has(&args, "-c:a"));
        assert_eq!(args[args.len() - 3..].join(" "), "-f null NUL");
        assert!(!args.iter().any(|a| a == "out.mp4"));
    }

    #[test]
    fn pass_args_second_pass_has_audio_and_dest() {
        let s = spec();
        let args = video_pass_args(&s, Path::new("in.mp4"), Path::new("out.mp4"), Pass::Second, Path::new("passlog"));
        assert_eq!(value_after(&args, "-pass"), Some("2"));
        assert_eq!(value_after(&args, "-passlogfile"), Some("passlog"));
        assert!(!has(&args, "-an"));
        assert_eq!(value_after(&args, "-b:a"), Some("128000"));
        assert_eq!(args.last().map(|s| s.as_str()), Some("out.mp4"));
    }

    #[test]
    fn pass_args_with_bitrate_overrides_crf() {
        let mut s = spec();
        s.target_bytes = Some(25 * 1024 * 1024);
        let args = video_pass_args_with_bitrate(
            &s,
            Path::new("in.mp4"),
            Path::new("out.mp4"),
            Pass::Second,
            Path::new("passlog"),
            25.0,
            Some(278_534),
        );
        assert_eq!(value_after(&args, "-b:v"), Some("278534"));
        assert!(!has(&args, "-crf"));
    }

    #[test]
    fn pass_args_scale_and_container_for_part() {
        let mut s = spec();
        s.width = 1920;
        s.height = 1080;
        let vf = video_pass_args(&s, Path::new("in.mp4"), Path::new("out.mp4"), Pass::One, Path::new("log"));
        assert_eq!(value_after(&vf, "-vf"), Some("scale=1920:1080"));
        assert!(!has(&vf, "-f"));
        // A `.part` dest hides the container from ffmpeg: force it.
        let part = video_pass_args(&s, Path::new("in.mp4"), Path::new("out.mp4.part"), Pass::One, Path::new("log"));
        assert_eq!(value_after(&part, "-f"), Some("mp4"));
        // Odd manual dimensions are trimmed to even for yuv420p.
        s.width = 1919;
        s.height = 1079;
        let odd = video_pass_args(&s, Path::new("in.mp4"), Path::new("out.mp4"), Pass::One, Path::new("log"));
        assert_eq!(value_after(&odd, "-vf"), Some("scale=trunc(1919/2)*2:trunc(1079/2)*2"));
    }

    #[test]
    fn auto_plan_alpha_never_mp4() {
        let p = probe(1280, 720, 25.0, 60.0, "yuva420p", true);
        let (t, notes) = auto_plan(&p, 5 * 1024 * 1024, Priority::Compatible);
        assert_eq!(t.container, "webm");
        assert_eq!(t.video_encoder, "libvpx-vp9");
        assert!(notes.iter().any(|n| n.contains("alpha") && n.contains("WebM")));
        assert!(notes.iter().all(|n| !n.contains("libx264 in mp4")));
    }

    #[test]
    fn auto_plan_6k_quality_lands_1080p() {
        // 6016x3384 ProRes-style (10-bit), 25 fps, 60 s, 25 MiB, Quality:
        // video = 3_425_348 - 128_000 = 3_297_348 bps; x265 threshold
        // 0.05 is first met at 1920x1080 (bpp 0.064).
        let p = probe(6016, 3384, 25.0, 60.0, "yuv422p10le", true);
        let (t, notes) = auto_plan(&p, 25 * 1024 * 1024, Priority::Quality);
        assert_eq!(t.video_encoder, "libx265");
        assert_eq!(t.container, "mp4");
        assert_eq!((t.width, t.height), (1920, 1080));
        assert_eq!(t.fps, None);
        assert_eq!(t.audio_bps, 128_000);
        assert!(notes.iter().any(|n| n.contains("Lowered resolution")));
        assert!(notes.iter().any(|n| n.contains("10-bit")));
    }

    #[test]
    fn auto_plan_6k_compatible_lands_720p() {
        // Same clip, Compatible: x264 threshold 0.08 rejects 1080p
        // (bpp 0.064) and first passes at 1280x720 (bpp 0.143).
        let p = probe(6016, 3384, 25.0, 60.0, "yuv422p10le", true);
        let (t, _) = auto_plan(&p, 25 * 1024 * 1024, Priority::Compatible);
        assert_eq!(t.video_encoder, "libx264");
        assert_eq!((t.width, t.height), (1280, 720));
    }

    #[test]
    fn auto_plan_1080p_200mib_compatible_lands_720p() {
        // 1920x1080, 25 fps, 600 s, 200 MiB, Compatible:
        // video = 2_740_278 - 128_000 = 2_612_278 bps; 1080p bpp 0.050
        // fails the x264 threshold 0.08, 720p bpp 0.113 passes.
        let p = probe(1920, 1080, 25.0, 600.0, "yuv420p", true);
        let (t, notes) = auto_plan(&p, 200 * 1024 * 1024, Priority::Compatible);
        assert_eq!(t.video_encoder, "libx264");
        assert_eq!((t.width, t.height), (1280, 720));
        assert_eq!(t.fps, None);
        assert_eq!(t.audio_bps, 128_000);
        assert!(notes.iter().any(|n| n.contains("Lowered resolution")));
    }

    #[test]
    fn auto_plan_no_target_keeps_source() {
        let p = probe(1920, 1080, 25.0, 600.0, "yuv420p", true);
        let (t, notes) = auto_plan(&p, 0, Priority::Quality);
        assert_eq!(t.video_encoder, "libx265");
        assert_eq!((t.width, t.height), (1920, 1080));
        assert_eq!(t.fps, None);
        assert_eq!(t.target_bytes, None);
        assert!(notes.iter().any(|n| n.contains("keeping source resolution")));
    }

    #[test]
    fn auto_plan_generous_target_keeps() {
        let p = probe(1920, 1080, 25.0, 60.0, "yuv420p", false);
        let (t, notes) = auto_plan(&p, 500 * 1024 * 1024, Priority::Compatible);
        assert_eq!((t.width, t.height), (1920, 1080));
        assert_eq!(t.audio_bps, 0);
        assert!(notes.iter().any(|n| n.contains("Keeping source resolution")));
        assert!(notes.iter().any(|n| n.contains("no audio")));
    }

    #[test]
    fn auto_plan_fps_ladder_after_resolution_floor() {
        // 1920x1080 @60, 600 s, 90 MiB, Compatible: video = 1_105_125 bps
        // fails every resolution rung at 60 fps (floor 854x480: 0.045),
        // then 30 fps at the floor passes (0.090 >= 0.08); audio stays.
        let p = probe(1920, 1080, 60.0, 600.0, "yuv420p", true);
        let (t, notes) = auto_plan(&p, 90 * 1024 * 1024, Priority::Compatible);
        assert_eq!((t.width, t.height), (854, 480));
        assert_eq!(t.fps, Some(30.0));
        assert_eq!(t.audio_bps, 128_000);
        assert!(notes.iter().any(|n| n.contains("Lowered fps")));
    }

    #[test]
    fn auto_plan_audio_ladder_rescues_after_fps_floor() {
        // 1920x1080 @60, 600 s, 36 MiB, Compatible: at the 854x480 floor
        // even 12 fps gives 0.074 bpp with 128k audio (video 365_250);
        // dropping audio to 96k raises video to 397_250 -> 0.081 bpp.
        let p = probe(1920, 1080, 60.0, 600.0, "yuv420p", true);
        let (t, notes) = auto_plan(&p, 36 * 1024 * 1024, Priority::Compatible);
        assert_eq!((t.width, t.height), (854, 480));
        assert_eq!(t.fps, Some(12.0));
        assert_eq!((t.audio_bps, t.audio_channels), (96_000, 2));
        assert!(notes.iter().any(|n| n.contains("Lowered audio")));
        assert!(notes.iter().all(|n| !n.contains("Warning")));
    }

    #[test]
    fn auto_plan_tiny_target_floors_with_warning() {
        // 1 MiB over an hour: the video bitrate floors at 50_000 bps and
        // even 854x480 @12 fps stays far below threshold. The ladder
        // must stop at the floors (480p short side / 12 fps) and warn,
        // with audio fully lowered as the last resort.
        let p = probe(1920, 1080, 25.0, 3600.0, "yuv420p", true);
        let (t, notes) = auto_plan(&p, 1024 * 1024, Priority::Compatible);
        assert_eq!((t.width, t.height), (854, 480));
        assert_eq!(t.fps, Some(12.0));
        assert_eq!((t.audio_bps, t.audio_channels), (64_000, 1));
        assert!(notes.iter().any(|n| n.contains("Warning")));
        assert!(notes.iter().any(|n| n.contains("Lowered resolution")));
        assert!(notes.iter().any(|n| n.contains("Lowered fps")));
        assert!(notes.iter().any(|n| n.contains("Lowered audio")));
    }

    #[test]
    fn auto_plan_no_video_no_panic() {
        let p = probe(0, 0, 0.0, 0.0, "", false);
        let (t, notes) = auto_plan(&p, 1024 * 1024, Priority::Compatible);
        assert_eq!((t.width, t.height), (0, 0));
        assert!(notes.iter().any(|n| n.contains("no video stream")));
    }
}
