//! The queue of background work that NuTasks runs, and the way the other programs hand work to it.
//!
//! A program that wants something done writes one small request file into the inbox and starts `nutasks.exe` (which is
//! already running, or becomes the one that is). So the work goes on after the program that asked for it is closed.
//! NuTasks keeps the whole queue in `queue.txt`, written after every change: after a crash, a power cut or "Quit" the
//! unfinished pictures are still listed and can be resumed.
//!
//! Folder: `%LOCALAPPDATA%\NuViewer\tasks` (`NUVIEWER_TASKS_DIR` points somewhere else, for tests).

use crate::ai_upscale;
use crate::convert::{AlphaPolicy, ConvertFormat};
use crate::power::AfterAction;
use crate::upscale::{self, Spec};
use nv_editor::convert::Out;
use nv_editor::export::SizeMode;
use nv_editor::resample::Algo;
use std::path::{Path, PathBuf};

#[derive(Clone, PartialEq, Debug)]
pub enum State {
    Waiting,
    Running,
    /// The file that was made.
    Done(PathBuf),
    /// Why not.
    Failed(String),
    Cancelled,
}

impl State {
    /// Still to be done?
    pub fn is_open(&self) -> bool {
        matches!(self, State::Waiting | State::Running)
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Item {
    pub path: PathBuf,
    pub state: State,
}

/// One batch conversion as NuTasks carries it (convert-plan §5.1): the serializable subset of
/// `crate::convert::CoreSpec` that survives `queue.txt` and a request file. The wire fields, in
/// this exact order (§5.1): format_id, quality, distance_milli, sizekind_id, size_value_milli,
/// algo_id, alpha_id, alpha_bg_hex (rrggbb), dest_kind (0 beside / 1 folder), dest_path,
/// suffix, delete_originals, apply_edits, preset_path, after_id, after_delay_s,
/// after_even_on_failure, write_log. Path/text fields go through `clean()` (tabs/newlines
/// become spaces; the same limitation as the older formats — no escaping is invented here).
/// The wire format grew four fields at the Wave-3 wiring (the line still reads `convert1`;
/// the parser accepts the old 18 fields and the new 22): colours, target_kb, remove_bg and
/// the watermark *text*. Without them a NuTasks batch would silently lose values the gallery
/// dialog offered. The rendered watermark mark is not serializable — the runner (a viewer
/// process) renders the text itself, so `core_spec()` leaves `watermark_mark` as None.
#[derive(Clone, PartialEq, Debug)]
pub struct ConvertSpec {
    pub format: ConvertFormat,
    /// Downscale only (Original/Percent/LongEdge/Width/Height); enforced in `convert_one_core`.
    pub size: SizeMode,
    pub algo: Algo,
    pub alpha: AlphaPolicy,
    /// Results folder; None = next to each source.
    pub dest: Option<PathBuf>,
    /// Added to the name before the extension ("_small").
    pub suffix: String,
    /// Recycle each original after its copy succeeded (the runner does this, §5.2).
    pub delete_originals: bool,
    pub apply_edits: bool,
    pub preset: Option<PathBuf>,
    /// After-job power action (§8); the trigger and its delay/even-on-failure ride along here
    /// and on the batch itself (`Batch::after`), so they survive a restart.
    pub after: AfterAction,
    pub after_delay_s: u32,
    pub after_even_on_failure: bool,
    pub write_log: bool,
    /// Reduce to at most this many colours (wave-3 wire append).
    pub colours: Option<u32>,
    /// Output file size target in KiB (wave-3 wire append).
    pub target_kb: Option<u32>,
    /// Plain-background removal tolerance 0..100 (wave-3 wire append).
    pub remove_bg: Option<f32>,
    /// Watermark text, rendered by the runner (wave-3 wire append).
    pub watermark: Option<String>,
    /// P5: skip a picture whose exact destination name already exists (wire append, field 23).
    pub skip_existing: bool,
}

impl Default for ConvertSpec {
    fn default() -> ConvertSpec {
        ConvertSpec {
            format: ConvertFormat::Builtin(Out::Png),
            size: SizeMode::Original,
            algo: Algo::Lanczos,
            alpha: AlphaPolicy::KeepOrPng,
            dest: None,
            suffix: String::new(),
            delete_originals: false,
            apply_edits: false,
            preset: None,
            after: AfterAction::Nothing,
            after_delay_s: 60,
            after_even_on_failure: false,
            write_log: false,
            colours: None,
            target_kb: None,
            remove_bg: None,
            watermark: None,
            skip_existing: false,
        }
    }
}

/// format_id token, quality and JXL distance (in thousandths) for the wire format.
fn format_token(format: &ConvertFormat) -> (&'static str, u32, i64) {
    match format {
        ConvertFormat::Builtin(Out::Jpeg(q)) => ("jpeg", u32::from(*q), 0),
        ConvertFormat::Builtin(Out::Png) => ("png", 0, 0),
        ConvertFormat::Builtin(Out::Webp) => ("webp", 0, 0),
        ConvertFormat::Builtin(Out::Bmp) => ("bmp", 0, 0),
        ConvertFormat::Builtin(Out::Tiff) => ("tiff", 0, 0),
        ConvertFormat::Builtin(Out::Tga) => ("tga", 0, 0),
        ConvertFormat::Builtin(Out::Qoi) => ("qoi", 0, 0),
        ConvertFormat::Avif { quality } => ("avif", u32::from(*quality), 0),
        ConvertFormat::Jxl { distance } => ("jxl", 0, if distance.is_finite() && *distance > 0.0 { (*distance * 1000.0).round() as i64 } else { 0 }),
        ConvertFormat::WebpLossy { quality } => ("webp-lossy", u32::from(*quality), 0),
    }
}

fn after_id(after: AfterAction) -> u32 {
    match after {
        AfterAction::Nothing => 0,
        AfterAction::Shutdown => 1,
        AfterAction::Restart => 2,
        AfterAction::Sleep => 3,
    }
}

fn parse_hex6(s: &str) -> Option<[u8; 3]> {
    if s.len() != 6 {
        return None;
    }
    let v = u32::from_str_radix(s, 16).ok()?;
    Some([(v >> 16) as u8, (v >> 8) as u8, v as u8])
}

impl ConvertSpec {
    /// "Convert to JPEG (quality 90), 1920 px long side".
    pub fn describe(&self) -> String {
        let fmt = self.format.clone().label();
        match self.size {
            SizeMode::Original => format!("Convert to {fmt}"),
            SizeMode::Percent(p) => format!("Convert to {fmt}, {p}%"),
            SizeMode::LongEdge(v) => format!("Convert to {fmt}, {v} px long side"),
            SizeMode::Width(v) => format!("Convert to {fmt}, {v} px wide"),
            SizeMode::Height(v) => format!("Convert to {fmt}, {v} px high"),
        }
    }

    /// The runner's core spec (§5.2): the wire fields map 1:1; the fields the wire format
    /// does not carry (see the type comment) are None/false here. `after_delay_s` and
    /// `after_even_on_failure` have no core field: the NuTasks runner (§8) reads them from
    /// this spec / `Batch::after`, not from the core.
    pub fn core_spec(&self) -> crate::convert::CoreSpec {
        crate::convert::CoreSpec {
            format: self.format.clone(),
            size: self.size,
            algo: self.algo,
            colours: self.colours,
            target_kb: self.target_kb,
            remove_bg: self.remove_bg,
            watermark_mark: None, // the runner renders `watermark` text itself (nv-win lives there)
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

    /// One-line description of the whole spec for the log header (§7): codes, not prose
    /// (mirrors the gallery dialog's summary, which the runner cannot use).
    pub fn summary(&self) -> String {
        let fmt = match &self.format {
            ConvertFormat::Builtin(Out::Jpeg(q)) => format!("jpg:q{q}"),
            ConvertFormat::Builtin(o) => o.ext().to_string(),
            ConvertFormat::Avif { quality } => format!("avif:q{quality}"),
            ConvertFormat::Jxl { distance } => format!("jxl:d{distance}"),
            ConvertFormat::WebpLossy { quality } => format!("webp-lossy:q{quality}"),
        };
        let size = match self.size {
            SizeMode::Original => "original".to_string(),
            SizeMode::Percent(p) => format!("percent:{p}"),
            SizeMode::LongEdge(v) => format!("longedge:{v}"),
            SizeMode::Width(v) => format!("width:{v}"),
            SizeMode::Height(v) => format!("height:{v}"),
        };
        let alpha = match self.alpha {
            AlphaPolicy::KeepOrPng => "keep-or-png",
            AlphaPolicy::Flatten([255, 255, 255]) => "flatten-white",
            AlphaPolicy::Flatten([0, 0, 0]) => "flatten-black",
            AlphaPolicy::Flatten(_) => "flatten-custom",
        };
        let opt = |o: &Option<u32>| o.map(|v| v.to_string()).unwrap_or_else(|| "-".into());
        let dest = self.dest.as_ref().map(|d| d.display().to_string()).unwrap_or_else(|| "beside".into());
        let preset = self.preset.as_ref().map(|p| p.display().to_string()).unwrap_or_else(|| "-".into());
        format!(
            "format={fmt} size={size} algo={} alpha={alpha} colours={} target_kb={} remove_bg={} dest={dest} suffix={} delete_originals={} apply_edits={} preset={preset} watermark={} after={:?} delay_s={} even_on_failure={} log={} skip={}",
            self.algo.label(),
            opt(&self.colours),
            opt(&self.target_kb),
            self.remove_bg.map(|v| format!("{v}")).unwrap_or_else(|| "-".into()),
            self.suffix,
            self.delete_originals as u8,
            self.apply_edits as u8,
            self.watermark.as_deref().unwrap_or("-"),
            self.after,
            self.after_delay_s,
            self.after_even_on_failure as u8,
            self.write_log as u8,
            self.skip_existing as u8,
        )
    }

    /// The wire fields of §5.1 (18, plus the wave-3 append of 4), in order
    /// (shared by the queue line and the request line).
    fn wire_fields(&self) -> Vec<String> {
        let (token, quality, distance_milli) = format_token(&self.format);
        let milli = |v: f32| if v.is_finite() && v > 0.0 { (v * 1000.0).round() as i64 } else { 0 };
        let (sizekind_id, size_value_milli) = match self.size {
            SizeMode::Original => (0, 0),
            SizeMode::Percent(p) => (1, milli(p)),
            SizeMode::LongEdge(v) => (2, i64::from(v) * 1000),
            SizeMode::Width(v) => (3, i64::from(v) * 1000),
            SizeMode::Height(v) => (4, i64::from(v) * 1000),
        };
        let (alpha_id, alpha_bg_hex) = match self.alpha {
            AlphaPolicy::KeepOrPng => (0, "ffffff".to_string()),
            AlphaPolicy::Flatten([r, g, b]) => (1, format!("{r:02x}{g:02x}{b:02x}")),
        };
        let (dest_kind, dest_path) = match &self.dest {
            None => (0, String::new()),
            Some(p) => (1, clean(&p.display().to_string())),
        };
        vec![
            token.to_string(),
            quality.to_string(),
            distance_milli.to_string(),
            sizekind_id.to_string(),
            size_value_milli.to_string(),
            self.algo.id().to_string(),
            alpha_id.to_string(),
            alpha_bg_hex,
            dest_kind.to_string(),
            dest_path,
            clean(&self.suffix),
            (self.delete_originals as u8).to_string(),
            (self.apply_edits as u8).to_string(),
            self.preset.as_ref().map(|p| clean(&p.display().to_string())).unwrap_or_default(),
            after_id(self.after).to_string(),
            self.after_delay_s.to_string(),
            (self.after_even_on_failure as u8).to_string(),
            (self.write_log as u8).to_string(),
            // Wave-3 append (fields 19-22): -1 = none for the numeric ones.
            self.colours.map(|v| v.to_string()).unwrap_or_else(|| "-1".into()),
            self.target_kb.map(|v| v.to_string()).unwrap_or_else(|| "-1".into()),
            self.remove_bg.map(|v| if v.is_finite() && v >= 0.0 { (v * 1000.0).round().to_string() } else { "-1".into() }).unwrap_or_else(|| "-1".into()),
            self.watermark.as_ref().map(|t| clean(t)).unwrap_or_default(),
            // P5 append (field 23).
            (self.skip_existing as u8).to_string(),
        ]
    }

    fn from_wire_fields(f: &[&str]) -> Option<ConvertSpec> {
        // 18 = the original §5.1 line; 22 = wave-3 append (colours, target_kb, remove_bg, watermark);
        // 23 = P5 append (skip_existing).
        if f.len() != 18 && f.len() != 22 && f.len() != 23 {
            return None;
        }
        let num = |i: usize| f[i].parse::<i64>().ok();
        let bit = |i: usize| match f[i] {
            "0" => Some(false),
            "1" => Some(true),
            _ => None,
        };
        let quality = num(1)?;
        if !(0..=255).contains(&quality) {
            return None;
        }
        let distance_milli = num(2)?;
        let size_value_milli = num(4)?;
        if distance_milli < 0 || size_value_milli < 0 {
            return None;
        }
        let format = match f[0] {
            "jpeg" => ConvertFormat::Builtin(Out::Jpeg(quality as u8)),
            "png" => ConvertFormat::Builtin(Out::Png),
            "webp" => ConvertFormat::Builtin(Out::Webp),
            "bmp" => ConvertFormat::Builtin(Out::Bmp),
            "tiff" => ConvertFormat::Builtin(Out::Tiff),
            "tga" => ConvertFormat::Builtin(Out::Tga),
            "qoi" => ConvertFormat::Builtin(Out::Qoi),
            "avif" => ConvertFormat::Avif { quality: quality as u8 },
            "jxl" => ConvertFormat::Jxl { distance: distance_milli as f32 / 1000.0 },
            "webp-lossy" => ConvertFormat::WebpLossy { quality: quality as u8 },
            _ => return None,
        };
        let px = |v: i64| u32::try_from(v / 1000).ok();
        let size = match num(3)? {
            0 => SizeMode::Original,
            1 => SizeMode::Percent(size_value_milli as f32 / 1000.0),
            2 => SizeMode::LongEdge(px(size_value_milli)?),
            3 => SizeMode::Width(px(size_value_milli)?),
            4 => SizeMode::Height(px(size_value_milli)?),
            _ => return None,
        };
        let alpha = match num(6)? {
            0 => AlphaPolicy::KeepOrPng,
            1 => AlphaPolicy::Flatten(parse_hex6(f[7])?),
            _ => return None,
        };
        let dest = match num(8)? {
            0 => None,
            1 => {
                if f[9].is_empty() {
                    return None;
                }
                Some(PathBuf::from(f[9]))
            }
            _ => return None,
        };
        let after = match num(14)? {
            0 => AfterAction::Nothing,
            1 => AfterAction::Shutdown,
            2 => AfterAction::Restart,
            3 => AfterAction::Sleep,
            _ => return None,
        };
        let opt_u32 = |i: usize| -> Option<Option<u32>> {
            let v = num(i)?;
            if v < 0 {
                Some(None)
            } else {
                u32::try_from(v).ok().map(Some)
            }
        };
        let (colours, target_kb, remove_bg, watermark) = if f.len() >= 22 {
            let remove_bg = match num(20)? {
                -1 => None,
                v if v >= 0 => Some(v as f32 / 1000.0),
                _ => return None,
            };
            (opt_u32(18)?, opt_u32(19)?, remove_bg, (!f[21].is_empty()).then(|| f[21].to_string()))
        } else {
            (None, None, None, None)
        };
        let skip_existing = if f.len() >= 23 { bit(22)? } else { false };
        Some(ConvertSpec {
            format,
            size,
            algo: Algo::from_id(f[5])?,
            alpha,
            dest,
            suffix: f[10].to_string(),
            delete_originals: bit(11)?,
            apply_edits: bit(12)?,
            preset: (!f[13].is_empty()).then(|| PathBuf::from(f[13])),
            after,
            after_delay_s: u32::try_from(num(15)?).ok()?,
            after_even_on_failure: bit(16)?,
            write_log: bit(17)?,
            colours,
            target_kb,
            remove_bg,
            watermark,
            skip_existing,
        })
    }
}

/// What is done to each picture of a batch.
#[derive(Clone, PartialEq, Debug)]
pub enum Task {
    /// Quick upscale: a resize filter alone.
    Quick(Spec),
    /// Upscale by model: an AI network, then a filter to the asked size.
    Model(ai_upscale::Spec),
    /// Batch convert (§5): one conversion for every picture.
    Convert(ConvertSpec),
}

impl Task {
    /// "2× Lanczos", "Real-ESRGAN anime 6B, 2×", "Convert to PNG".
    pub fn describe(&self) -> String {
        match self {
            Task::Quick(s) => s.describe(),
            Task::Model(s) => s.describe(),
            Task::Convert(s) => s.describe(),
        }
    }

    /// The first line of a request file.
    fn request_line(&self) -> String {
        match self {
            Task::Quick(s) => format!("upscale\t{}\t{}", upscale::factor_text(s.factor), s.algo.id()),
            Task::Model(s) => format!("model\t{}", s.text()),
            Task::Convert(s) => format!("convert1\t{}", s.wire_fields().join("\t")),
        }
    }

    fn from_request_line(line: &str) -> Option<Task> {
        match line.split('\t').collect::<Vec<_>>().as_slice() {
            ["upscale", factor, algo] => Some(Task::Quick(Spec { factor: upscale::parse_factor(factor)?, algo: Algo::from_id(algo)? })),
            ["model", spec] => Some(Task::Model(ai_upscale::Spec::parse(spec)?)),
            ["convert1", rest @ ..] => ConvertSpec::from_wire_fields(rest).map(Task::Convert),
            _ => None,
        }
    }
}

impl From<Spec> for Task {
    fn from(s: Spec) -> Task {
        Task::Quick(s)
    }
}

impl From<ai_upscale::Spec> for Task {
    fn from(s: ai_upscale::Spec) -> Task {
        Task::Model(s)
    }
}

impl From<ConvertSpec> for Task {
    fn from(s: ConvertSpec) -> Task {
        Task::Convert(s)
    }
}

/// The pending after-job power action of a batch (§8): a convert batch's own `after` fields,
/// or None for upscale batches and for `AfterAction::Nothing`.
fn batch_after(task: &Task) -> Option<(AfterAction, u32, bool)> {
    match task {
        Task::Convert(s) if s.after != AfterAction::Nothing => Some((s.after, s.after_delay_s, s.after_even_on_failure)),
        _ => None,
    }
}

/// What was asked for in one go: the same settings for every picture of it.
#[derive(Clone, PartialEq, Debug)]
pub struct Batch {
    pub id: u64,
    pub task: Task,
    pub items: Vec<Item>,
    /// The "finished" message has been shown.
    pub reported: bool,
    /// §8: the after-job power action pending on this batch, (action, delay_s,
    /// even_on_failure). Upscale batches always carry None; a convert batch carries its
    /// spec's action (mirrored here so the runner can find it without looking inside the
    /// task, and serialized with the convert batch line so it survives a restart).
    pub after: Option<(AfterAction, u32, bool)>,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Counts {
    pub waiting: usize,
    pub running: usize,
    pub done: usize,
    pub failed: usize,
    pub cancelled: usize,
}

impl Counts {
    pub fn total(&self) -> usize {
        self.waiting + self.running + self.done + self.failed + self.cancelled
    }
    /// Pictures that will not be worked on again unless asked.
    pub fn finished(&self) -> usize {
        self.done + self.failed + self.cancelled
    }
    pub fn open(&self) -> usize {
        self.waiting + self.running
    }
    pub fn add(&mut self, s: &State) {
        match s {
            State::Waiting => self.waiting += 1,
            State::Running => self.running += 1,
            State::Done(_) => self.done += 1,
            State::Failed(_) => self.failed += 1,
            State::Cancelled => self.cancelled += 1,
        }
    }
    /// "8 done, 2 failed".
    pub fn summary(&self) -> String {
        let mut parts = vec![format!("{} done", self.done)];
        if self.failed > 0 {
            parts.push(format!("{} failed", self.failed));
        }
        if self.cancelled > 0 {
            parts.push(format!("{} cancelled", self.cancelled));
        }
        if self.open() > 0 {
            parts.push(format!("{} to go", self.open()));
        }
        parts.join(", ")
    }
}

/// One picture to work on now.
#[derive(Clone, PartialEq, Debug)]
pub struct Work {
    pub batch: u64,
    pub index: usize,
    pub path: PathBuf,
    pub task: Task,
}

#[derive(Default, Clone, PartialEq, Debug)]
pub struct Queue {
    pub batches: Vec<Batch>,
    /// No new picture is started (the one being made is finished).
    pub paused: bool,
    /// Why it was paused, when the program did it by itself ("the disk is full").
    pub pause_reason: String,
    /// Request files whose pictures are in this list already but which are still in the inbox, because the list could not
    /// be written yet or the file could not be removed (see `take_requests`). They are not taken a second time. Not part
    /// of `queue.txt`.
    taken: Vec<PathBuf>,
}

impl Queue {
    pub fn add(&mut self, task: impl Into<Task>, files: Vec<PathBuf>) -> Option<u64> {
        if files.is_empty() {
            return None;
        }
        // Never a number that was used before, also after a finished batch is cleared away: a worker still giving up on a
        // cancelled picture of that batch must not report into a new one.
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
        let id = now.max(self.batches.iter().map(|b| b.id).max().unwrap_or(0) + 1);
        let items = files.into_iter().map(|path| Item { path, state: State::Waiting }).collect();
        let task = task.into();
        let after = batch_after(&task);
        self.batches.push(Batch { id, task, items, reported: false, after });
        Some(id)
    }

    pub fn counts(&self) -> Counts {
        let mut c = Counts::default();
        for i in self.batches.iter().flat_map(|b| &b.items) {
            c.add(&i.state);
        }
        c
    }

    pub fn has_open(&self) -> bool {
        self.counts().open() > 0
    }

    /// Mark the next waiting picture as being made and return it. None while paused or while one is already being made.
    pub fn start_next(&mut self) -> Option<Work> {
        if self.paused || self.counts().running > 0 {
            return None;
        }
        for b in &mut self.batches {
            if let Some((index, item)) = b.items.iter_mut().enumerate().find(|(_, i)| i.state == State::Waiting) {
                item.state = State::Running;
                return Some(Work { batch: b.id, index, path: item.path.clone(), task: b.task.clone() });
            }
        }
        None
    }

    fn item_mut(&mut self, batch: u64, index: usize) -> Option<&mut Item> {
        self.batches.iter_mut().find(|b| b.id == batch)?.items.get_mut(index)
    }

    /// The picture being made ended. A full disk also pauses the queue and leaves that picture waiting.
    pub fn finish(&mut self, batch: u64, index: usize, result: Result<PathBuf, upscale::Failure>) {
        let mut stops_all = None;
        if let Some(item) = self.item_mut(batch, index) {
            item.state = match result {
                Ok(p) => State::Done(p),
                // Cancelled while running: it was marked so already, or the program is leaving and it is still to be done.
                Err(upscale::Failure::Cancelled) => match item.state {
                    State::Cancelled => State::Cancelled,
                    _ => State::Waiting,
                },
                Err(upscale::Failure::Picture(e)) => State::Failed(e),
                // What would fail for every picture after this one too: the queue stops, the picture stays in line.
                Err(upscale::Failure::DiskFull(e)) => {
                    stops_all = Some(format!("The disk is full. Make room, then press Resume. ({e})"));
                    State::Waiting
                }
                Err(upscale::Failure::NoEngine(e)) => {
                    stops_all = Some(format!("The AI engine can't work. Put that right, then press Resume. ({e})"));
                    State::Waiting
                }
            };
        }
        if let Some(reason) = stops_all {
            self.paused = true;
            self.pause_reason = reason;
        }
    }

    pub fn cancel_item(&mut self, batch: u64, index: usize) -> bool {
        match self.item_mut(batch, index) {
            Some(i) if i.state.is_open() => {
                i.state = State::Cancelled;
                true
            }
            _ => false,
        }
    }

    pub fn cancel_all(&mut self) {
        for b in &mut self.batches {
            for i in &mut b.items {
                if i.state.is_open() {
                    i.state = State::Cancelled;
                }
            }
            b.reported = true; // the user did this: no message about it
        }
        self.resume();
    }

    /// Failed pictures are put back in line. Returns how many.
    pub fn retry_failed(&mut self) -> usize {
        let mut n = 0;
        for b in &mut self.batches {
            let mut reset = false;
            for i in &mut b.items {
                if matches!(i.state, State::Failed(_)) {
                    i.state = State::Waiting;
                    reset = true;
                    n += 1;
                }
            }
            if reset {
                b.reported = false;
                // §8: a retried batch is pending its power action again (the runner clears
                // `after` once it has fired or been blocked; a retry re-arms it from the spec).
                b.after = batch_after(&b.task);
            }
        }
        n
    }

    pub fn pause(&mut self) {
        self.paused = true;
        self.pause_reason.clear();
    }

    pub fn resume(&mut self) {
        self.paused = false;
        self.pause_reason.clear();
    }

    /// Take the batches that are over out of the list.
    pub fn clear_finished(&mut self) {
        self.batches.retain(|b| b.items.iter().any(|i| i.state.is_open()));
    }

    /// Before new work joins an idle queue: the batches with nothing left to look at (no picture waiting, none failed) go,
    /// so that "3 of 10" counts the new work. A batch with failures stays until it is retried or cleared.
    pub fn drop_settled(&mut self) {
        if !self.has_open() {
            self.batches.retain(|b| b.items.iter().any(|i| matches!(i.state, State::Failed(_))));
        }
    }

    /// What was being made when the program stopped is to be made again.
    pub fn recover(&mut self) {
        for i in self.batches.iter_mut().flat_map(|b| &mut b.items) {
            if i.state == State::Running {
                i.state = State::Waiting;
            }
        }
    }

    /// The counts of the batches that have ended since the last call, added up (for one message). None when none has.
    pub fn take_ended(&mut self) -> Option<Counts> {
        let mut c = Counts::default();
        let mut any = false;
        for b in &mut self.batches {
            if !b.reported && b.items.iter().all(|i| !i.state.is_open()) {
                b.reported = true;
                any = true;
                b.items.iter().for_each(|i| c.add(&i.state));
            }
        }
        any.then_some(c)
    }

    /// §8 decision made: forget a batch's pending power action everywhere it is recorded —
    /// `Batch::after` AND the spec inside its task. The spec copy matters: `serialize` writes
    /// the action from the spec's wire fields, so clearing only `Batch::after` would resurrect
    /// it on the next parse and could fire a second time after a restart (Wave-3 review fix).
    pub fn clear_convert_after(&mut self, batch: u64) -> bool {
        let Some(b) = self.batches.iter_mut().find(|b| b.id == batch) else { return false };
        b.after = None;
        if let Task::Convert(s) = &mut b.task {
            s.after = AfterAction::Nothing;
        }
        true
    }

    pub fn serialize(&self) -> String {
        let mut out = format!("nutasks 1\npaused\t{}\t{}\n", self.paused as u8, clean(&self.pause_reason));
        for b in &self.batches {
            out += &match &b.task {
                Task::Quick(s) => format!("batch\t{}\t{}\t{}\t{}\n", b.id, upscale::factor_text(s.factor), s.algo.id(), b.reported as u8),
                Task::Model(s) => format!("model\t{}\t{}\t{}\n", b.id, s.text(), b.reported as u8),
                // §5.1: batch, id, "convert1", the wire fields (22 since wave 3), reported.
                Task::Convert(s) => format!("batch\t{}\tconvert1\t{}\t{}\n", b.id, s.wire_fields().join("\t"), b.reported as u8),
            };
            for i in &b.items {
                let (tag, extra) = match &i.state {
                    State::Waiting => ("wait", String::new()),
                    State::Running => ("run", String::new()),
                    State::Done(p) => ("done", p.display().to_string()),
                    State::Failed(e) => ("fail", e.clone()),
                    State::Cancelled => ("cancel", String::new()),
                };
                out += &format!("item\t{tag}\t{}\t{}\n", i.path.display(), clean(&extra));
            }
        }
        out
    }

    /// A damaged or unknown line is passed over; the rest is kept.
    pub fn parse(text: &str) -> Queue {
        let mut q = Queue::default();
        if !text.starts_with("nutasks 1") {
            return q;
        }
        // False after the line of a batch that could not be read: its pictures must not join the batch before it.
        let mut known = false;
        for line in text.lines().skip(1) {
            let f: Vec<&str> = line.split('\t').collect();
            match f.as_slice() {
                ["paused", on, reason] => {
                    q.paused = *on == "1";
                    q.pause_reason = reason.to_string();
                }
                ["batch", id, factor, algo, reported] => {
                    known = false;
                    if let (Ok(id), Some(factor), Some(algo)) = (id.parse(), upscale::parse_factor(factor), Algo::from_id(algo)) {
                        q.batches.push(Batch { id, task: Task::Quick(Spec { factor, algo }), items: Vec::new(), reported: *reported == "1", after: None });
                        known = true;
                    }
                }
                ["model", id, spec, reported] => {
                    known = false;
                    if let (Ok(id), Some(spec)) = (id.parse(), ai_upscale::Spec::parse(spec)) {
                        q.batches.push(Batch { id, task: Task::Model(spec), items: Vec::new(), reported: *reported == "1", after: None });
                        known = true;
                    }
                }
                // §5.1(3): any field that does not parse drops the whole batch (known stays
                // false, so its pictures cannot slip into the batch before it).
                ["batch", id, "convert1", fields @ .., reported] => {
                    known = false;
                    if let (Ok(id), Some(spec)) = (id.parse::<u64>(), ConvertSpec::from_wire_fields(fields)) {
                        let task = Task::Convert(spec);
                        let after = batch_after(&task);
                        q.batches.push(Batch { id, task, items: Vec::new(), reported: *reported == "1", after });
                        known = true;
                    }
                }
                ["item", tag, path, extra] => {
                    let state = match *tag {
                        "wait" => State::Waiting,
                        "run" => State::Running,
                        "done" => State::Done(PathBuf::from(extra)),
                        "fail" => State::Failed(extra.to_string()),
                        "cancel" => State::Cancelled,
                        _ => continue,
                    };
                    if let Some(b) = q.batches.last_mut().filter(|_| known) {
                        b.items.push(Item { path: PathBuf::from(path), state });
                    }
                }
                _ => {}
            }
        }
        q.batches.retain(|b| !b.items.is_empty());
        q
    }
}

fn clean(s: &str) -> String {
    s.replace(['\t', '\r', '\n'], " ")
}

// ---- the folder ---------------------------------------------------------------------------------------------------

pub fn dir() -> PathBuf {
    std::env::var_os("NUVIEWER_TASKS_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("NuViewer").join("tasks"))
}

fn queue_file(dir: &Path) -> PathBuf {
    dir.join("queue.txt")
}

/// Read `queue.txt`, trying again for a moment when another program holds it (a virus scanner, a backup tool), the
/// same wait `store` does around its rename. `Ok(None)` = there is no file (an empty queue); any other error that
/// stays is returned.
fn read_queue(dir: &Path) -> std::io::Result<Option<String>> {
    let file = queue_file(dir);
    let mut tries = 0;
    loop {
        match std::fs::read_to_string(&file) {
            Ok(text) => return Ok(Some(text)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(_) if tries < 40 => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            Err(e) => return Err(e),
        }
    }
}

/// What `load_checked` read, and what happened to a queue file that could not be parsed.
#[derive(Clone, PartialEq, Debug)]
pub struct Loaded {
    pub queue: Queue,
    /// A damaged queue file was moved to this name (never deleted) before an empty queue was started.
    pub kept_bad: Option<PathBuf>,
}

/// Read the queue for the program that writes it. `NotFound` is an empty queue; a file that cannot be read even after
/// the retries is an error, and nothing is written in that case: the caller must not save over a queue it could not
/// read. A file that does not parse (not even its `nutasks 1` header, or no picture left of lines that held some) is
/// moved to `queue.bad-<time>` and an empty queue is returned with `kept_bad` naming it.
pub fn load_checked(dir: &Path) -> std::io::Result<Loaded> {
    let Some(text) = read_queue(dir)? else { return Ok(Loaded { queue: Queue::default(), kept_bad: None }) };
    let queue = Queue::parse(&text);
    let damaged = !text.starts_with("nutasks 1") || (queue.batches.is_empty() && text.lines().any(|l| l.starts_with("item\t") || l.starts_with("batch\t") || l.starts_with("model\t")));
    if !damaged {
        return Ok(Loaded { queue, kept_bad: None });
    }
    // Keep the damaged file under another name (never delete it) and start a fresh list.
    let millis = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
    let mut bad = dir.join(format!("queue.bad-{millis}"));
    let mut n = 1;
    while bad.exists() {
        bad = dir.join(format!("queue.bad-{millis}-{n}"));
        n += 1;
    }
    let mut tries = 0;
    loop {
        match std::fs::rename(queue_file(dir), &bad) {
            Err(_) if tries < 40 => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            done => {
                done?;
                break;
            }
        }
    }
    Ok(Loaded { queue: Queue::default(), kept_bad: Some(bad) })
}

/// The queue for callers that only show it. A file that cannot be read at the moment reads as empty here; the
/// program that writes the queue uses `load_checked` and never saves over it.
pub fn load(dir: &Path) -> Queue {
    read_queue(dir).ok().flatten().map(|t| Queue::parse(&t)).unwrap_or_default()
}

pub fn store(dir: &Path, q: &Queue) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let tmp = dir.join("queue.tmp");
    std::fs::write(&tmp, q.serialize())?;
    // Windows refuses to replace a file that some program holds open without letting it be replaced (a virus scanner, a
    // reader). That lasts a moment: try again for a while before calling it a failure.
    let mut tries = 0;
    loop {
        match std::fs::rename(&tmp, queue_file(dir)) {
            Err(_) if tries < 40 => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            done => return done,
        }
    }
}

/// Write one request into the inbox. It appears whole or not at all.
pub fn post(dir: &Path, task: &Task, files: &[PathBuf]) -> Result<(), String> {
    let inbox = dir.join("inbox");
    std::fs::create_dir_all(&inbox).map_err(|e| format!("{}: {e}", inbox.display()))?;
    static SEQ: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let name = format!("{stamp:039}-{}-{}", std::process::id(), SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
    let mut text = format!("{}\n", task.request_line());
    for f in files {
        text += &format!("{}\n", f.display());
    }
    let tmp = inbox.join(format!("{name}.tmp"));
    let job = inbox.join(format!("{name}.job"));
    std::fs::write(&tmp, text).and_then(|_| std::fs::rename(&tmp, &job)).map_err(|e| format!("{}: {e}", job.display()))
}

fn request_files(dir: &Path) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(dir.join("inbox")) else { return Vec::new() };
    let mut v: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "job")).collect();
    v.sort();
    v
}

pub fn has_requests(dir: &Path) -> bool {
    !request_files(dir).is_empty()
}

/// Move the waiting requests into the queue, oldest first, and save it. True if anything was added. A request file is
/// removed only after the queue that holds its pictures is on disk. Until then (a full disk) it stays in the inbox, and
/// each later call tries to write the list again without adding its pictures again.
pub fn take_requests(dir: &Path, q: &mut Queue) -> bool {
    let mut added = false;
    let fresh: Vec<PathBuf> = request_files(dir).into_iter().filter(|p| !q.taken.contains(p)).collect();
    if !fresh.is_empty() {
        q.drop_settled();
    }
    for p in fresh {
        let Ok(text) = std::fs::read_to_string(&p) else { continue };
        let mut lines = text.lines();
        if let Some(task) = lines.next().and_then(Task::from_request_line) {
            let files = lines.filter(|l| !l.trim().is_empty()).map(PathBuf::from).collect();
            added |= q.add(task, files).is_some();
        }
        q.taken.push(p); // also one that can't be understood: it would only be read again and again
    }
    if !q.taken.is_empty() && store(dir, q).is_ok() {
        // One that can't be removed yet (a virus scanner holds it) stays remembered.
        q.taken.retain(|p| std::fs::remove_file(p).is_err() && p.exists());
    }
    added
}

/// The program that runs the queue: NuViewer next to the program that asks, started with `--tasks` (`NUTASKS_EXE` for
/// tests).
pub fn agent_exe() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("NUTASKS_EXE").map(PathBuf::from).filter(|p| p.is_file()) {
        return Some(p);
    }
    let p = std::env::current_exe().ok()?.with_file_name("nuviewer.exe");
    p.is_file().then_some(p)
}

/// Ask for `files` to be upscaled in the background: write the request and make sure NuTasks is running.
pub fn submit(task: &Task, files: &[PathBuf]) -> Result<(), String> {
    send(task, files, false)
}

/// The same, with NuTasks' window opened: for work that takes long, where the user wants to see it start.
pub fn submit_shown(task: &Task, files: &[PathBuf]) -> Result<(), String> {
    send(task, files, true)
}

/// One start of NuTasks carries both the news and the wish to see the window (two starts could lose the wish).
fn send(task: &Task, files: &[PathBuf], show: bool) -> Result<(), String> {
    if files.is_empty() {
        return Err("nothing to upscale".into());
    }
    let exe = agent_exe().ok_or("nuviewer.exe is missing next to this program")?;
    post(&dir(), task, files)?;
    std::process::Command::new(&exe).arg("--tasks").args(show.then_some("--show")).spawn().map(|_| ()).map_err(|e| format!("{}: {e}", exe.display()))
}

pub fn submit_upscale(spec: &Spec, files: &[PathBuf]) -> Result<(), String> {
    submit(&Task::Quick(*spec), files)
}

/// What a program says right after it has asked.
pub fn sent_message(spec: &Spec, n: usize) -> String {
    let what = if n == 1 { "1 picture".to_string() } else { format!("{n} pictures") };
    format!("Quick upscale {} \u{2014} {what} sent to NuTasks (the icon near the clock shows the progress)", spec.describe())
}

/// The convert version of `sent_message` (§5.2): what a program says right after it has
/// handed a convert batch to NuTasks.
pub fn sent_convert_message(spec: &ConvertSpec, n: usize) -> String {
    let what = if n == 1 { "1 picture".to_string() } else { format!("{n} pictures") };
    format!("{} \u{2014} {what} sent to NuTasks (the icon near the clock shows the progress)", spec.describe())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::upscale::Failure;

    fn spec() -> Spec {
        Spec { factor: 2.5, algo: Algo::CatmullRom }
    }

    fn model_spec() -> ai_upscale::Spec {
        ai_upscale::Spec { model: ai_upscale::model("remacri").unwrap(), size: ai_upscale::Size::LongEdge(3840), algo: Algo::Mitchell }
    }

    #[test]
    fn model_batches_are_kept_and_an_engine_that_cant_work_stops_the_queue() {
        let mut q = Queue::default();
        q.add(model_spec(), paths(&["a", "b"]));
        assert_eq!(Queue::parse(&q.serialize()), q);
        // A batch of a model this version doesn't know is dropped, and its pictures don't slip into another batch.
        let text = format!("{}model\t7\tnewmodel:times:2:lanczos\t0\nitem\twait\tz\t\n", q.serialize());
        assert_eq!(Queue::parse(&text), q);
        let w = q.start_next().unwrap();
        assert_eq!(w.task.describe(), "Remacri (FoolhardyVEVO), 3840 px long side");
        q.finish(w.batch, w.index, Err(Failure::NoEngine("no card".into())));
        assert!(q.paused && q.pause_reason.contains("no card"));
        assert_eq!(q.counts().waiting, 2);
    }

    fn paths(names: &[&str]) -> Vec<PathBuf> {
        names.iter().map(PathBuf::from).collect()
    }

    #[test]
    fn one_picture_at_a_time_in_order_and_a_failure_does_not_stop_the_rest() {
        let mut q = Queue::default();
        assert_eq!(q.add(spec(), Vec::new()), None);
        let a = q.add(spec(), paths(&["1", "2"])).unwrap();
        let b = q.add(Spec::default(), paths(&["3"])).unwrap();
        let w = q.start_next().unwrap();
        assert_eq!((w.batch, w.index, w.path.to_str()), (a, 0, Some("1")));
        assert_eq!(q.start_next(), None, "one at a time");
        q.finish(w.batch, w.index, Err(Failure::Picture("broken".into())));
        assert_eq!(q.take_ended(), None, "the batch has a picture to go");
        let w = q.start_next().unwrap();
        q.finish(w.batch, w.index, Ok("2_x2.5".into()));
        let ended = q.take_ended().unwrap();
        assert_eq!((ended.done, ended.failed), (1, 1));
        assert_eq!(q.take_ended(), None, "told once");
        let w = q.start_next().unwrap();
        assert_eq!((w.batch, w.task), (b, Task::Quick(Spec::default())));
        q.finish(w.batch, w.index, Ok("3_x2".into()));
        assert!(!q.has_open());
        assert_eq!(q.counts().summary(), "2 done, 1 failed");
        assert_eq!(q.retry_failed(), 1);
        assert_eq!(q.start_next().unwrap().path.to_str(), Some("1"));
    }

    #[test]
    fn pause_cancel_and_a_full_disk() {
        let mut q = Queue::default();
        let a = q.add(spec(), paths(&["1", "2", "3"])).unwrap();
        q.pause();
        assert_eq!(q.start_next(), None);
        q.resume();
        let w = q.start_next().unwrap();
        // Cancelled while being made: it stays cancelled when the worker gives up.
        assert!(q.cancel_item(a, w.index));
        q.finish(w.batch, w.index, Err(Failure::Cancelled));
        assert_eq!(q.batches[0].items[0].state, State::Cancelled);
        assert!(!q.cancel_item(a, 0), "already over");
        let w = q.start_next().unwrap();
        q.finish(w.batch, w.index, Err(Failure::DiskFull("no room".into())));
        assert!(q.paused && q.pause_reason.contains("disk is full"));
        assert_eq!(q.batches[0].items[1].state, State::Waiting, "not lost: it is made after Resume");
        assert_eq!(q.start_next(), None);
        q.cancel_all();
        assert!(!q.has_open() && !q.paused);
        assert_eq!(q.take_ended(), None, "no message for what the user stopped");
        q.clear_finished();
        assert!(q.batches.is_empty());
    }

    #[test]
    fn giving_up_because_the_program_leaves_keeps_the_picture() {
        let mut q = Queue::default();
        q.add(spec(), paths(&["1"]));
        let w = q.start_next().unwrap();
        q.finish(w.batch, w.index, Err(Failure::Cancelled));
        assert_eq!(q.batches[0].items[0].state, State::Waiting);
    }

    #[test]
    fn the_queue_survives_the_disk_and_what_was_running_is_done_again() {
        let mut q = Queue::default();
        q.add(spec(), paths(&["C:\\p\\ภาพ 1.jpg", "C:\\p\\2.png", "C:\\p\\3.png", "C:\\p\\4.png"]));
        let w = q.start_next().unwrap();
        q.finish(w.batch, w.index, Ok("C:\\p\\ภาพ 1_x2.5.jpg".into()));
        let w = q.start_next().unwrap();
        q.finish(w.batch, w.index, Err(Failure::Picture("line one\nline\ttwo".into())));
        q.start_next().unwrap();
        let mut back = Queue::parse(&q.serialize());
        assert_eq!(back.batches[0].task, Task::Quick(spec()));
        assert_eq!(back.batches[0].items[1].state, State::Failed("line one line two".into()));
        assert_eq!(back.counts().running, 1);
        back.recover();
        assert_eq!((back.counts().running, back.counts().waiting, back.counts().done), (0, 2, 1));
        assert_eq!(Queue::parse("garbage"), Queue::default());
        assert_eq!(Queue::parse("nutasks 1\nbatch\tx\ty\tz\t0\nitem\twait\ta\t\n"), Queue::default());
    }

    #[test]
    fn a_reader_that_holds_the_list_for_a_moment_does_not_stop_the_saving() {
        use std::os::windows::fs::OpenOptionsExt;
        let d = std::env::temp_dir().join(format!("nv_jobs_held_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let mut q = Queue::default();
        q.add(Spec::default(), paths(&["a"]));
        store(&d, &q).unwrap();
        // Shared for reading only: the file can't be replaced while this is open.
        let held = std::fs::OpenOptions::new().read(true).share_mode(1).open(d.join("queue.txt")).unwrap();
        let release = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(120));
            drop(held);
        });
        q.add(Spec::default(), paths(&["b"]));
        store(&d, &q).unwrap();
        release.join().unwrap();
        assert_eq!(load(&d), q);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_request_is_taken_once_while_the_list_cant_be_written() {
        let d = std::env::temp_dir().join(format!("nv_jobs_stuck_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        // A folder in the list's place: it can't be written, as on a full disk.
        let in_the_way = d.join("queue.txt").join("x");
        std::fs::create_dir_all(&in_the_way).unwrap();
        post(&d, &Task::Quick(spec()), &paths(&["a"])).unwrap();
        let mut q = Queue::default();
        assert!(take_requests(&d, &mut q));
        for _ in 0..5 {
            assert!(!take_requests(&d, &mut q), "nothing new");
        }
        assert_eq!((q.batches.len(), q.counts().total()), (1, 1));
        assert!(has_requests(&d), "kept until the list is on disk: a crash now loses nothing");
        // Another one that comes in meanwhile is taken, once.
        post(&d, &Task::Quick(spec()), &paths(&["b"])).unwrap();
        assert!(take_requests(&d, &mut q));
        assert!(!take_requests(&d, &mut q));
        assert_eq!(q.counts().total(), 2);
        // There is room again: the list is written and the inbox is emptied, with nothing added.
        std::fs::remove_dir_all(d.join("queue.txt")).unwrap();
        assert!(!take_requests(&d, &mut q));
        assert!(!has_requests(&d));
        assert_eq!(load(&d), q);
        assert_eq!(q.counts().total(), 2);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_request_that_cant_be_removed_is_not_taken_again() {
        use std::os::windows::fs::OpenOptionsExt;
        let d = std::env::temp_dir().join(format!("nv_jobs_held_request_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        post(&d, &Task::Quick(spec()), &paths(&["a"])).unwrap();
        let job = request_files(&d).remove(0);
        // Shared for reading only: it can be read but not deleted.
        let held = std::fs::OpenOptions::new().read(true).share_mode(1).open(&job).unwrap();
        let mut q = Queue::default();
        assert!(take_requests(&d, &mut q));
        assert!(!take_requests(&d, &mut q));
        assert!(job.exists());
        assert_eq!(q.counts().total(), 1);
        drop(held);
        assert!(!take_requests(&d, &mut q));
        assert!(!job.exists());
        assert_eq!(load(&d), q);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn requests_arrive_oldest_first_and_leave_the_inbox_once_saved() {
        let d = std::env::temp_dir().join(format!("nv_jobs_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let mut q = Queue::default();
        assert!(!take_requests(&d, &mut q));
        post(&d, &Task::Quick(spec()), &paths(&["a", "b"])).unwrap();
        post(&d, &Task::Model(model_spec()), &paths(&["c"])).unwrap();
        std::fs::write(d.join("inbox").join("zzz.job"), "nonsense\n").unwrap();
        assert!(has_requests(&d));
        assert!(take_requests(&d, &mut q));
        assert!(!has_requests(&d));
        assert_eq!(q.batches.len(), 2);
        assert_eq!(q.batches[0].items.len(), 2);
        assert_eq!(q.batches[1].task, Task::Model(model_spec()), "a model request keeps its model, size and filter");
        assert_eq!(load(&d), q);
        let _ = std::fs::remove_dir_all(&d);
    }

    fn convert_spec() -> ConvertSpec {
        ConvertSpec {
            format: ConvertFormat::Jxl { distance: 2.5 },
            size: SizeMode::LongEdge(1920),
            algo: Algo::Mitchell,
            alpha: AlphaPolicy::Flatten([12, 34, 255]),
            dest: Some(PathBuf::from(r"C:\out dir\converted files")),
            suffix: "_small".into(),
            delete_originals: true,
            apply_edits: true,
            preset: Some(PathBuf::from(r"C:\pre sets\look.nupreset")),
            after: AfterAction::Shutdown,
            after_delay_s: 60,
            after_even_on_failure: false,
            write_log: true,
            colours: Some(16),
            target_kb: Some(500),
            remove_bg: Some(40.0),
            watermark: Some("hello world".into()),
            skip_existing: true,
        }
    }

    #[test]
    fn convert_queue_round_trip_with_spaces_in_paths_and_exact_field_order() {
        let spec = convert_spec();
        let mut q = Queue::default();
        q.add(spec.clone(), paths(&[r"C:\my pics\ภาพ 1.png", r"C:\p 2\b 2.png"]));
        let text = q.serialize();
        let line = text.lines().find(|l| l.contains("\tconvert1\t")).unwrap();
        let f: Vec<&str> = line.split('\t').collect();
        assert_eq!(f.len(), 27, "{line}"); // batch, id, convert1, 23 fields, reported
        assert_eq!((f[0], f[2]), ("batch", "convert1"));
        // §5.1 field order, exactly: format_id, quality, distance_milli, sizekind_id,
        // size_value_milli, algo_id, alpha_id, alpha_bg_hex, dest_kind, dest_path, suffix,
        // delete_originals, apply_edits, preset_path, after_id, after_delay_s,
        // after_even_on_failure, write_log, then the wave-3 append (colours, target_kb,
        // remove_bg_milli, watermark), the P5 append (skip_existing), then reported.
        assert_eq!(
            f[3..].join("\t"),
            "jxl\t0\t2500\t2\t1920000\tmitchell\t1\t0c22ff\t1\tC:\\out dir\\converted files\t_small\t1\t1\tC:\\pre sets\\look.nupreset\t1\t60\t0\t1\t16\t500\t40000\thello world\t1\t0",
            "{line}"
        );
        assert_eq!(Queue::parse(&text), q, "spaces in the paths survive the round trip");
        assert_eq!(q.batches[0].after, Some((AfterAction::Shutdown, 60, false)), "the §8 pending action rides on the batch");
        let w = q.start_next().unwrap();
        assert_eq!(w.task, Task::Convert(spec.clone()));
        assert!(w.task.describe().contains("JPEG XL"), "{}", w.task.describe());
        let task = Task::Convert(spec);
        assert_eq!(Task::from_request_line(&task.request_line()), Some(task), "the request line carries the same fields");
    }

    #[test]
    fn every_convert_format_round_trips_through_request_and_queue() {
        let formats = [
            ConvertFormat::Builtin(Out::Jpeg(85)),
            ConvertFormat::Builtin(Out::Png),
            ConvertFormat::Builtin(Out::Webp),
            ConvertFormat::Builtin(Out::Bmp),
            ConvertFormat::Builtin(Out::Tiff),
            ConvertFormat::Builtin(Out::Tga),
            ConvertFormat::Builtin(Out::Qoi),
            ConvertFormat::Avif { quality: 80 },
            ConvertFormat::Jxl { distance: 1.25 },
            ConvertFormat::WebpLossy { quality: 70 },
        ];
        for format in formats {
            let spec = ConvertSpec { format, ..Default::default() };
            let task = Task::Convert(spec);
            assert_eq!(Task::from_request_line(&task.request_line()), Some(task.clone()), "{task:?}");
            let mut q = Queue::default();
            q.add(task, paths(&["a b.png"]));
            assert_eq!(Queue::parse(&q.serialize()), q);
        }
        // Percent sizes go through size_value_milli too.
        let spec = ConvertSpec { size: SizeMode::Percent(50.0), ..Default::default() };
        let mut q = Queue::default();
        q.add(spec, paths(&["a.png"]));
        assert_eq!(Queue::parse(&q.serialize()), q);
    }

    #[test]
    fn an_18_field_convert_line_still_parses_with_the_new_fields_off() {
        // A queue written before the wave-3 append: the first 18 wire fields only.
        let task = Task::Convert(convert_spec());
        let line = task.request_line();
        let tokens: Vec<&str> = line.split('\t').collect();
        let old = tokens[..19].join("\t"); // convert1 + 18 fields
        let text = format!("nutasks 1\npaused\t0\t\nbatch\t3\t{old}\t0\nitem\twait\tC:\\a.png\t\n");
        let q = Queue::parse(&text);
        assert_eq!(q.batches.len(), 1);
        let Task::Convert(spec) = &q.batches[0].task else { panic!("convert batch") };
        assert_eq!(spec.colours, None);
        assert_eq!(spec.target_kb, None);
        assert_eq!(spec.remove_bg, None);
        assert_eq!(spec.watermark, None);
        assert!(!spec.skip_existing, "a line without field 23 keeps the P5 option off");
        assert_eq!(q.batches[0].after, Some((AfterAction::Shutdown, 60, false)));
    }

    #[test]
    fn clearing_after_survives_a_round_trip() {
        // The §8 decision point: clear_convert_after must persist, or the next parse would
        // resurrect the action from the spec's wire fields and fire it twice.
        let mut q = Queue::default();
        let id = q.add(convert_spec(), paths(&["a.png"])).unwrap();
        assert_eq!(Queue::parse(&q.serialize()).batches[0].after, Some((AfterAction::Shutdown, 60, false)));
        assert!(q.clear_convert_after(id));
        assert!(!q.clear_convert_after(999_999));
        let back = Queue::parse(&q.serialize());
        assert_eq!(back.batches[0].after, None);
        let Task::Convert(spec) = &back.batches[0].task else { panic!("convert batch") };
        assert_eq!(spec.after, AfterAction::Nothing);
    }

    #[test]
    fn an_old_queue_without_convert_batches_still_parses() {
        // A canned pre-convert queue.txt: one quick-upscale batch, one model batch.
        let text = "nutasks 1\npaused\t0\t\nbatch\t7\t2.5\tlanczos\t0\nitem\twait\tC:\\old a.jpg\t\nitem\tdone\tC:\\old b.jpg\tC:\\old b_x2.5.jpg\nmodel\t8\tremacri:long:3840:mitchell\t1\nitem\tfail\tC:\\old c.jpg\tbroken\n";
        let q = Queue::parse(text);
        assert_eq!(q.batches.len(), 2);
        assert_eq!(q.batches[0].task, Task::Quick(Spec { factor: 2.5, algo: Algo::Lanczos }));
        assert_eq!(q.batches[0].after, None);
        assert_eq!(q.batches[0].items.len(), 2);
        assert_eq!(q.batches[0].items[1].state, State::Done(PathBuf::from(r"C:\old b_x2.5.jpg")));
        assert_eq!(q.batches[1].task.describe(), "Remacri (FoolhardyVEVO), 3840 px long side");
        assert_eq!(q.batches[1].after, None);
        assert_eq!(Queue::parse(&q.serialize()), q, "the old lines keep their shape");
        // A damaged convert batch is dropped whole; its pictures must not slip into the batch before it.
        let bad = format!("{}batch\t9\tconvert1\tjxl\t0\t2500\t2\t1920000\tno-such-algo\t1\t0c22ff\t1\tC:\\out dir\t_small\t1\t1\tC:\\pre sets\\look.nupreset\t1\t60\t0\t1\t0\nitem\twait\tC:\\lost.png\t\n", q.serialize());
        let q2 = Queue::parse(&bad);
        assert_eq!(q2.batches.len(), 2);
        assert!(q2.batches.iter().flat_map(|b| &b.items).all(|i| i.path != PathBuf::from(r"C:\lost.png")));
    }

    #[test]
    fn a_convert1_request_is_taken_into_the_queue_once() {
        let d = std::env::temp_dir().join(format!("nv_jobs_convert_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let spec = convert_spec();
        let files = paths(&[r"C:\my pics\ภาพ 1.png", r"C:\p 2\b.png"]);
        post(&d, &Task::Convert(spec.clone()), &files).unwrap();
        let job = request_files(&d).remove(0);
        let text = std::fs::read_to_string(&job).unwrap();
        assert!(text.starts_with("convert1\tjxl\t0\t2500\t"), "{text}");
        let mut q = Queue::default();
        assert!(take_requests(&d, &mut q), "the convert1 request joins the queue");
        assert!(!take_requests(&d, &mut q), "and only once");
        assert!(!has_requests(&d));
        assert_eq!(q.batches.len(), 1);
        assert_eq!(q.batches[0].task, Task::Convert(spec));
        assert_eq!(q.batches[0].items.iter().map(|i| i.path.clone()).collect::<Vec<_>>(), files, "paths with spaces intact");
        assert_eq!(load(&d), q);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_held_queue_file_is_an_error_not_an_empty_queue_and_is_not_overwritten() {
        use std::os::windows::fs::OpenOptionsExt;
        let d = std::env::temp_dir().join(format!("nv_jobs_unreadable_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        // No file at all: a fresh start.
        let fresh = load_checked(&d).unwrap();
        assert_eq!((fresh.queue, fresh.kept_bad), (Queue::default(), None));
        let mut q = Queue::default();
        q.add(spec(), paths(&["a", "b"]));
        store(&d, &q).unwrap();
        let before = std::fs::read_to_string(d.join("queue.txt")).unwrap();
        // Held with no sharing, as a virus scanner or a backup tool can do for a moment.
        let held = std::fs::OpenOptions::new().read(true).write(true).share_mode(0).open(d.join("queue.txt")).unwrap();
        let r = load_checked(&d);
        assert!(r.is_err(), "a held file must not read as an empty queue");
        drop(held);
        assert_eq!(std::fs::read_to_string(d.join("queue.txt")).unwrap(), before, "nothing wrote over it");
        // Once it is let go the whole queue is back.
        assert_eq!(load_checked(&d).unwrap().queue, q);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_damaged_queue_is_kept_as_a_backup_before_a_fresh_one_starts() {
        let d = std::env::temp_dir().join(format!("nv_jobs_bad_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("queue.txt"), "this is not a queue\n").unwrap();
        let loaded = load_checked(&d).unwrap();
        assert!(loaded.queue.batches.is_empty());
        let bad = loaded.kept_bad.expect("the damaged file is kept");
        assert!(bad.exists());
        assert_eq!(std::fs::read_to_string(&bad).unwrap(), "this is not a queue\n");
        assert!(!d.join("queue.txt").exists(), "moved, not copied");
        // A header with only picture lines left (their batches damaged) is kept too.
        std::fs::write(d.join("queue.txt"), "nutasks 1\npaused\t0\t\nitem\twait\tC:\\a.png\t\n").unwrap();
        let loaded = load_checked(&d).unwrap();
        assert!(loaded.kept_bad.is_some());
        // A good queue is not moved anywhere.
        let mut q = Queue::default();
        q.add(spec(), paths(&["a"]));
        store(&d, &q).unwrap();
        assert_eq!(load_checked(&d).unwrap(), Loaded { queue: q, kept_bad: None });
        let _ = std::fs::remove_dir_all(&d);
    }
}
