//! The importer window, drawn by hand: top bar, a source tab bar under it (Screen / Clipboard / Files / SD-External / Camera),
//! source panel on the left (its contents follow the tab; the output and activity sections stay below them),
//! preview in the middle, choices on the right and a status bar along the bottom. Layout is recomputed from the
//! window size on every frame, in dip (logical) units scaled by the DPI, panels fixed, centre flexible.
//!
//! The sources and the settings are wired up here (scanner/camera through WIA, screenshot, clipboard, tether
//! watch, container files, folders; what-happens-next with the format cycle, quality and the two toggles), with
//! the same behaviour as the old Form window. `--shot` asks for a screenshot at once; a second launch that asks
//! for one forwards the request to this window (see `SHOT_FORWARD_PREFIX`). Pictures that arrived are kept in
//! `session`; the selected one is shown in the preview (decoded on a thread, then uploaded) with its details in
//! the info bar, and the centre buttons act on it. Below, the film strip shows the session oldest to newest
//! (it follows the newest picture unless an older one is picked), and the left panel logs the arrivals.

use crate::gfx::{self, rgb, Text};
use crate::widgets::{self, BtnKind, Icon};
use nv_core::importer::{self, After, Source};
use nv_core::prefs::Prefs;
use nv_core::settings::Settings;
use nv_core::textinput::{Clip, Outcome, TextInput};
use nv_editor::raster::Pixels;
use nv_editor::resample::{resize, Algo};
use nv_render::{GpuDevice, Renderer};
use nv_win::capture::{self, Shot};
use nv_win::{invalidate, Event, WindowHandle};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};

/// Prefix of a forwarded launch request carried in `OpenRequest.path`: a second `nuimporter --shot ...` launch
/// hands the mode (and an optional `--into` folder on the second line) to the running window instead of opening
/// a second window.
pub const SHOT_FORWARD_PREFIX: &str = "\u{1}nuimporter-shot=";

const THUMB_ID_BASE: u64 = 1_000_000;

pub enum Msg {
    /// The tether watcher thread ticks (its own 600 ms poll, woken through the channel).
    Tick,
    /// A saved picture was decoded for the preview on a thread (`gen` says which selection it answers):
    /// the whole `Image` (orientation and ICC kept for the GPU), already capped at a 4096 edge.
    Preview { gen: u64, idx: usize, dims: Option<(u32, u32)>, image: Option<nv_codecs::Image> },
    /// The cameras the enumeration thread found (WIA names, plus gphoto2 names with their
    /// `usb:` ports where known), for the Camera tab and the camera selector.
    Cameras(Vec<(String, Option<String>)>),
    /// Media Foundation video capture devices a probe thread found (names), for UVC live view.
    UvcDevices(Vec<String>),
    /// The first WIA camera's reported exposure values, for the Camera card (anything missing
    /// stays a dash there).
    CamProps(CamValues),
    /// One live UVC frame (already shrunk), for `upload_live` at about 15 fps.
    UvcFrame(nv_codecs::Image),
    /// The UVC capture thread ended (stopped, or the device went away / would not start).
    UvcStopped,
    /// A recording finished and was finalised to this file (with its frame size).
    RecordingDone(PathBuf, u32, u32),
    /// Starting or writing the recording failed.
    RecordingFailed(String),
    /// One live preview frame from the gphoto2 worker (already decoded).
    GphotoFrame(nv_codecs::Image),
    /// Full-size files a gphoto2 capture downloaded into the worker's temp folder.
    GphotoFiles(Vec<PathBuf>),
    /// One gphoto2 config widget's current value and choices, for the Camera Control card.
    GphotoConfig { key: String, current: String, choices: Vec<String> },
    /// A note from the gphoto2 worker (usually its error text), shown in the status bar.
    GpNote(String),
    /// The drives an enumeration thread found for the SD / External tab (label, free space and
    /// picture count already asked there, so the UI thread never touches a sleeping disk).
    Drives(Vec<DriveInfo>),
    /// A card scan finished for a transfer checklist (`gen` answers the Build request);
    /// `initial` is each destination's starting per-file state (already-identical files are
    /// Done, differing destination files are Conflict unless overwriting is on), `folders`
    /// the card's folders with whether each existed at each destination.
    TransferPlanBuilt { gen: u64, source: PathBuf, dests: Vec<TransferDestCfg>, files: Vec<importer::CardFile>, initial: Vec<Vec<CheckState>>, folders: Vec<PlanFolder> },
    /// A worker started copying one file (empty rel = it stopped / finished that file);
    /// the checklist shows that file's live percent from the size landing at the destination,
    /// and stamps its start at the moment this arrives (the same moment the file's line is
    /// written to the log — ROBOCOPY's /TS dates are the source files' own times, not the
    /// copy's, so they are not used as start times).
    TransferCurrent { gen: u64, dest: usize, rel: String },
    /// Files a transfer worker ticked off (done, failed, or conflict) at one destination.
    TransferProgress { gen: u64, dest: usize, done: Vec<String>, failed: Vec<String>, conflicts: Vec<String> },
    /// A destination's run state changed (running, paused, done, failed, cancelled).
    TransferDestState { gen: u64, dest: usize, state: DestRunState },
    /// The transfer worker ended (finished, cancelled, or every destination failed to start).
    TransferDone { gen: u64, cancelled: bool },
    /// Half-second heartbeat while a transfer runs (the elapsed/ETA clocks repaint from it).
    TransferTick { gen: u64 },
    /// The clipboard-history read finished (`transfer::clipboard_history` on a thread):
    /// the new items it found, or why Windows would not hand them over.
    ClipHistory(Result<Vec<nv_win::transfer::HistoryItemData>, String>),
}

/// What one paste-to location takes: everything, one kind of media, an extension list to
/// take, or an extension list to leave out (the card-to-disk transfer filters).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DestFilter {
    All,
    Pictures,
    Video,
    Audio,
    Include,
    Exclude,
}

impl DestFilter {
    const CYCLE: [DestFilter; 6] = [
        DestFilter::All,
        DestFilter::Pictures,
        DestFilter::Video,
        DestFilter::Audio,
        DestFilter::Include,
        DestFilter::Exclude,
    ];

    fn id(self) -> &'static str {
        match self {
            DestFilter::All => "all",
            DestFilter::Pictures => "pictures",
            DestFilter::Video => "video",
            DestFilter::Audio => "audio",
            DestFilter::Include => "include",
            DestFilter::Exclude => "exclude",
        }
    }

    fn from_id(s: &str) -> DestFilter {
        DestFilter::CYCLE.iter().copied().find(|f| f.id() == s).unwrap_or(DestFilter::All)
    }

    fn next(self) -> DestFilter {
        let i = DestFilter::CYCLE.iter().position(|f| *f == self).unwrap_or(0);
        DestFilter::CYCLE[(i + 1) % DestFilter::CYCLE.len()]
    }

    fn key(self) -> &'static str {
        match self {
            DestFilter::All => "transfer.filter_all",
            DestFilter::Pictures => "transfer.filter_pictures",
            DestFilter::Video => "transfer.filter_video",
            DestFilter::Audio => "transfer.filter_audio",
            DestFilter::Include => "transfer.filter_include",
            DestFilter::Exclude => "transfer.filter_exclude",
        }
    }

    fn uses_exts(self) -> bool {
        matches!(self, DestFilter::Include | DestFilter::Exclude)
    }
}

/// How a transfer spreads over its destinations: finish one location at a time, run all
/// locations at once, or one file at a time to every location.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum TransferMode {
    ByLocation,
    Parallel,
    ByFile,
}

impl TransferMode {
    const CYCLE: [TransferMode; 3] = [TransferMode::ByLocation, TransferMode::Parallel, TransferMode::ByFile];

    fn id(self) -> &'static str {
        match self {
            TransferMode::ByLocation => "location",
            TransferMode::Parallel => "parallel",
            TransferMode::ByFile => "file",
        }
    }

    fn from_id(s: &str) -> TransferMode {
        TransferMode::CYCLE.iter().copied().find(|m| m.id() == s).unwrap_or(TransferMode::ByLocation)
    }

    fn next(self) -> TransferMode {
        let i = TransferMode::CYCLE.iter().position(|m| *m == self).unwrap_or(0);
        TransferMode::CYCLE[(i + 1) % TransferMode::CYCLE.len()]
    }

    fn key(self) -> &'static str {
        match self {
            TransferMode::ByLocation => "transfer.mode_location",
            TransferMode::Parallel => "transfer.mode_parallel",
            TransferMode::ByFile => "transfer.mode_file",
        }
    }
}

/// One paste-to location as configured in the window (the editable form).
#[derive(Clone)]
struct DestCfg {
    path_ti: TextInput,
    filter: DestFilter,
    ext_ti: TextInput,
    enabled: bool,
}

impl DestCfg {
    fn new(path: &str) -> DestCfg {
        DestCfg { path_ti: TextInput::new(path), filter: DestFilter::All, ext_ti: TextInput::new(""), enabled: true }
    }

    fn root(&self) -> PathBuf {
        PathBuf::from(self.path_ti.text().trim())
    }

    fn exts(&self) -> Vec<String> {
        importer::parse_ext_list(&self.ext_ti.text())
    }
}

/// One paste-to location as frozen into a checklist (what the worker copies to).
#[derive(Clone)]
pub struct TransferDestCfg {
    root: PathBuf,
    filter: DestFilter,
    exts: Vec<String>,
    enabled: bool,
}

/// A destination's state in the current run, painted on its card and kept in the checklist header.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DestRunState {
    Idle,
    Running,
    Paused,
    Done,
    Failed,
    Cancelled,
}

impl DestRunState {
    fn key(self) -> &'static str {
        match self {
            DestRunState::Idle => "transfer.state_idle",
            DestRunState::Running => "transfer.state_running",
            DestRunState::Paused => "transfer.state_paused",
            DestRunState::Done => "transfer.state_done",
            DestRunState::Failed => "transfer.state_failed",
            DestRunState::Cancelled => "transfer.state_cancelled",
        }
    }
}

/// One checklist cell. `Conflict` is a file that already exists at the destination with
/// different size or time — never silently treated as done or overwritten (unless the
/// overwrite switch is on).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CheckState {
    Pending,
    Done,
    Failed,
    Conflict,
}

/// One folder of the card: its relative path and, per destination, whether it already
/// existed there when the checklist was built (a folder that did not is a new folder).
#[derive(Clone, Debug)]
pub struct PlanFolder {
    rel: String,
    existed: Vec<bool>,
}

/// The frozen transfer plan: the card's files, the destinations, and per destination per
/// file whether it has been copied. This is what the checklist file on disk mirrors.
struct TransferPlan {
    source: PathBuf,
    dests: Vec<TransferDestCfg>,
    entries: Vec<importer::CardFile>,
    folders: Vec<PlanFolder>,
    states: Vec<Vec<CheckState>>,
    /// Per destination per file, where it stood at build time: 0 new here, 1 already
    /// identical here, 2 different file already here (drives the checklist's new/old dots).
    origin: Vec<Vec<u8>>,
    /// Files already identical at their destination when the plan was built/loaded: the
    /// "skipped" count ROBOCOPY would also report.
    skipped_at_start: usize,
    /// Per destination per file: when its copy started / finished (`HH:MM:SS`, from the
    /// ROBOCOPY log timestamps when available), shown in the checklist's time column.
    file_start: Vec<Vec<Option<String>>>,
    file_finish: Vec<Vec<Option<String>>>,
    /// The file each destination is copying right now (its % comes from the size landing).
    current: Vec<Option<String>>,
    /// Wall-clock stamps shown in the summary (`2026-12-14 22:33:43` shaped).
    started_wall: Option<String>,
    finished_wall: Option<String>,
    dest_started_wall: Vec<Option<String>>,
    dest_finished_wall: Vec<Option<String>>,
    run_states: Vec<DestRunState>,
    created: String,
    /// Wall-clock timing (this run segment; a resumed plan starts its clocks afresh):
    /// per destination and overall — when it started, how long it has spent paused
    /// (excluded from the rates), and when it finished.
    dest_started: Vec<Option<std::time::Instant>>,
    dest_paused_total: Vec<std::time::Duration>,
    dest_pause_since: Vec<Option<std::time::Instant>>,
    dest_finished: Vec<Option<std::time::Instant>>,
    started: Option<std::time::Instant>,
    paused_total: std::time::Duration,
    pause_since: Option<std::time::Instant>,
    finished: Option<std::time::Instant>,
}

/// Whether `dest` takes the file `entry` (its category and extension against the filter).
fn dest_takes(dest: &TransferDestCfg, entry: &importer::CardFile) -> bool {
    if !dest.enabled {
        return false;
    }
    let ext = entry.rel.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match dest.filter {
        DestFilter::All => true,
        DestFilter::Pictures => importer::file_category(&ext) == importer::FileCat::Pictures,
        DestFilter::Video => importer::file_category(&ext) == importer::FileCat::Video,
        DestFilter::Audio => importer::file_category(&ext) == importer::FileCat::Audio,
        DestFilter::Include => dest.exts.contains(&ext),
        DestFilter::Exclude => !dest.exts.contains(&ext),
    }
}

impl TransferPlan {
    fn dest_total(&self, d: usize) -> usize {
        match self.dests.get(d) {
            Some(dest) if dest.enabled => self.entries.iter().filter(|e| dest_takes(dest, e)).count(),
            _ => 0,
        }
    }

    fn dest_done(&self, d: usize) -> usize {
        self.states.get(d).map(|row| row.iter().filter(|s| **s == CheckState::Done).count()).unwrap_or(0)
    }

    fn dest_bytes(&self, d: usize) -> u64 {
        match self.dests.get(d) {
            Some(dest) if dest.enabled => self.entries.iter().filter(|e| dest_takes(dest, e)).map(|e| e.size).sum(),
            _ => 0,
        }
    }

    fn total_to_copy(&self) -> usize {
        (0..self.dests.len()).map(|d| self.dest_total(d)).sum()
    }

    fn total_done(&self) -> usize {
        (0..self.dests.len()).map(|d| self.dest_done(d)).sum()
    }

    fn is_complete(&self) -> bool {
        (0..self.dests.len()).all(|d| !self.dests[d].enabled || self.dest_done(d) >= self.dest_total(d))
    }

    fn dest_done_bytes(&self, d: usize) -> u64 {
        match (self.dests.get(d), self.states.get(d)) {
            (Some(dest), Some(row)) => self
                .entries
                .iter()
                .zip(row.iter())
                .filter(|(e, s)| **s == CheckState::Done && dest_takes(dest, e))
                .map(|(e, _)| e.size)
                .sum(),
            _ => 0,
        }
    }

    fn total_done_bytes(&self) -> u64 {
        (0..self.dests.len()).map(|d| self.dest_done_bytes(d)).sum()
    }

    fn total_bytes(&self) -> u64 {
        (0..self.dests.len()).map(|d| self.dest_bytes(d)).sum()
    }

    /// Active copying time of one destination (paused spans excluded, frozen at its finish).
    fn dest_elapsed(&self, d: usize, now: std::time::Instant) -> Option<std::time::Duration> {
        let started = self.dest_started.get(d).copied().flatten()?;
        let end = self.dest_finished.get(d).copied().flatten().unwrap_or(now);
        let mut paused = self.dest_paused_total.get(d).copied().unwrap_or_default();
        if let Some(since) = self.dest_pause_since.get(d).copied().flatten() {
            paused += end.saturating_duration_since(since);
        }
        Some(end.saturating_duration_since(started).saturating_sub(paused))
    }

    /// Active copying time of the whole operation (all locations).
    fn overall_elapsed(&self, now: std::time::Instant) -> Option<std::time::Duration> {
        let started = self.started?;
        let end = self.finished.unwrap_or(now);
        let mut paused = self.paused_total;
        if let Some(since) = self.pause_since {
            paused += end.saturating_duration_since(since);
        }
        Some(end.saturating_duration_since(started).saturating_sub(paused))
    }

    fn mark(&mut self, dest: usize, rel: &str, state: CheckState) {
        if let Some(i) = self.entries.iter().position(|e| e.rel == rel) {
            if let Some(row) = self.states.get_mut(dest) {
                if i < row.len() {
                    row[i] = state;
                }
            }
        }
    }
}

/// Pause/stop signals and the ROBOCOPY child pids, shared between the window and the
/// transfer worker thread (pausing kills the running copy; ROBOCOPY resumes by skipping
/// what is already identical at the destination).
struct TransferShared {
    pause: AtomicBool,
    stop: AtomicBool,
    done: AtomicBool,
    children: std::sync::Mutex<Vec<u32>>,
}

impl TransferShared {
    fn new() -> TransferShared {
        TransferShared { pause: AtomicBool::new(false), stop: AtomicBool::new(false), done: AtomicBool::new(false), children: std::sync::Mutex::new(Vec::new()) }
    }

    fn register(&self, pid: u32) {
        if let Ok(mut v) = self.children.lock() {
            v.push(pid);
        }
    }

    fn unregister(&self, pid: u32) {
        if let Ok(mut v) = self.children.lock() {
            v.retain(|p| *p != pid);
        }
    }

    fn kill_children(&self) {
        let pids: Vec<u32> = self.children.lock().map(|v| v.clone()).unwrap_or_default();
        for pid in pids {
            use std::os::windows::process::CommandExt;
            let _ = std::process::Command::new("taskkill.exe").args(["/PID", &pid.to_string(), "/F"]).creation_flags(0x0800_0000).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status();
        }
    }
}

/// One drive of the SD / External tab: its letter, what Windows calls it, what kind it is, how
/// much room is free and how many pictures `importer::drive_picture_files` would take from it.
#[derive(Clone, Debug)]
pub struct DriveInfo {
    root: PathBuf,
    kind: nv_win::files::DriveKind,
    label: Option<String>,
    free_gb: Option<f32>,
    pics: usize,
    readable: bool,
}

impl DriveInfo {
    fn kind_key(&self) -> &'static str {
        match self.kind {
            nv_win::files::DriveKind::Removable => "importer.drive_kind_removable",
            nv_win::files::DriveKind::Fixed => "importer.drive_kind_fixed",
            nv_win::files::DriveKind::Network => "importer.drive_kind_network",
            nv_win::files::DriveKind::Optical => "importer.drive_kind_optical",
            nv_win::files::DriveKind::Other => "importer.drive_kind_other",
        }
    }
}

/// Commands for the gphoto2 worker thread, which alone talks to the camera (one claim at a
/// time): live preview on/off, focus drive steps, autofocus, spot autofocus, captures with
/// burst/timer, and config reads/writes for the Camera Control card.
#[derive(Clone, Debug)]
enum GpCmd {
    Live(bool),
    /// Manual focus drive: -2 big in, -1 small in, +1 small out, +2 big out.
    FocusStep(i32),
    AutoFocus,
    /// Spot autofocus at preview fractions (0..1); bodies without an AF-point setting fall
    /// back to centre autofocus in the worker.
    SpotAf(f32, f32),
    /// Capture burst frames (with an optional pre-shot timer delay in ms); with `bracket`
    /// (count, step in tenths of a stop) it instead shoots exposure brackets by stepping the
    /// shutter speed in Manual mode.
    Shoot { burst: u32, delay_ms: u32, bracket: Option<(u32, i32)>, dest: importer::CaptureSaveTo },
    /// Record the live-view stream (`gphoto2 --capture-movie`) to this MP4 path until the shared
    /// stop flag is set (checked between frames); the worker answers with
    /// `RecordingDone` / `RecordingFailed` like the UVC thread does.
    MovieStart(PathBuf),
    SetConfig(String, String),
    GetConfig(String),
    Quit,
}

/// Where shutter captures are saved (Shoot Mode card): downloaded to this PC only (the long-time
/// behaviour), kept on the camera's card only, or both. Session state like the other shoot-mode
/// values; the UVC frame grab and the folder watch have no card side to offer.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum CapDest {
    Host,
    Card,
    Both,
}

impl CapDest {
    fn key(self) -> &'static str {
        match self {
            CapDest::Host => "importer.dest_host",
            CapDest::Card => "importer.dest_card",
            CapDest::Both => "importer.dest_both",
        }
    }
    fn cycle(self, dir: i32) -> CapDest {
        let all = [CapDest::Host, CapDest::Card, CapDest::Both];
        let i = all.iter().position(|d| *d == self).unwrap_or(0) as i32;
        all[(i + dir).rem_euclid(3) as usize]
    }
    fn to_core(self) -> importer::CaptureSaveTo {
        match self {
            CapDest::Host => importer::CaptureSaveTo::Host,
            CapDest::Card => importer::CaptureSaveTo::Card,
            CapDest::Both => importer::CaptureSaveTo::Both,
        }
    }
}

/// Composition guides laid over the preview (the Overlay card cycles them; `G` does too, and
/// `Shift+G` / `Ctrl+G` flip the guide's sides). Session state, like the overlay stills.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Guide {
    Off,
    Thirds,
    Golden,
    GoldenTriangles,
    Harmonious,
    SpiralSection,
    GoldenSpiral,
    Center,
    Diagonal,
    Bow,
    SShape,
    Circle,
    Radial,
}

impl Guide {
    const CYCLE: [Guide; 13] = [
        Guide::Off,
        Guide::Thirds,
        Guide::Golden,
        Guide::GoldenTriangles,
        Guide::Harmonious,
        Guide::SpiralSection,
        Guide::GoldenSpiral,
        Guide::Center,
        Guide::Diagonal,
        Guide::Bow,
        Guide::SShape,
        Guide::Circle,
        Guide::Radial,
    ];

    fn next(self) -> Guide {
        let i = Self::CYCLE.iter().position(|g| *g == self).unwrap_or(0);
        Self::CYCLE[(i + 1) % Self::CYCLE.len()]
    }

    fn key(self) -> &'static str {
        match self {
            Guide::Off => "importer.guide_off",
            Guide::Thirds => "importer.guide_thirds",
            Guide::Golden => "importer.guide_golden",
            Guide::GoldenTriangles => "importer.guide_golden_triangles",
            Guide::Harmonious => "importer.guide_harmonious",
            Guide::SpiralSection => "importer.guide_spiral_section",
            Guide::GoldenSpiral => "importer.guide_golden_spiral",
            Guide::Center => "importer.guide_center",
            Guide::Diagonal => "importer.guide_diagonal",
            Guide::Bow => "importer.guide_bow",
            Guide::SShape => "importer.guide_sshape",
            Guide::Circle => "importer.guide_circle",
            Guide::Radial => "importer.guide_radial",
        }
    }
}

/// One guide as line segments in the unit square (curves sampled into short segments), with the
/// side flips applied — the drawing maps them onto the fitted picture rect.
fn guide_segments(guide: Guide, flip_h: bool, flip_v: bool) -> Vec<(f32, f32, f32, f32)> {
    const PHI1: f32 = 0.381_966; // 1 - 1/φ
    const PHI2: f32 = 0.618_034; // 1/φ
    let mut segs: Vec<(f32, f32, f32, f32)> = Vec::new();
    macro_rules! seg {
        ($x1:expr, $y1:expr, $x2:expr, $y2:expr) => {
            segs.push(($x1, $y1, $x2, $y2))
        };
    }
    match guide {
        Guide::Off => {}
        Guide::Thirds => {
            for f in [1.0 / 3.0, 2.0 / 3.0] {
                seg!(f, 0.0, f, 1.0);
                seg!(0.0, f, 1.0, f);
            }
        }
        Guide::Golden => {
            for f in [PHI1, PHI2] {
                seg!(f, 0.0, f, 1.0);
                seg!(0.0, f, 1.0, f);
            }
        }
        Guide::GoldenTriangles => {
            seg!(0.0, 0.0, 1.0, 1.0);
            seg!(1.0, 0.0, 0.0, 1.0);
            seg!(0.0, 1.0, PHI2, 0.0);
            seg!(1.0, 0.0, PHI1, 1.0);
        }
        Guide::Harmonious => {
            seg!(0.0, 0.0, 1.0, 1.0);
            seg!(0.0, 2.0 * PHI1, 2.0 * PHI1, 0.0);
            seg!(2.0 * PHI2 - 1.0, 1.0, 1.0, 2.0 * PHI2 - 1.0);
            seg!(1.0, 0.0, PHI2, PHI2);
            seg!(0.0, 1.0, PHI1, PHI1);
        }
        Guide::SpiralSection | Guide::GoldenSpiral => {
            // The golden-rectangle partition: repeatedly cut the long side at the golden ratio.
            let (mut x, mut y, mut w, mut h) = (0.0f32, 0.0f32, 1.0f32, 1.0f32);
            for _ in 0..6 {
                if w > h {
                    let nx = x + w * PHI2;
                    seg!(nx, y, nx, y + h);
                    w = x + w - nx;
                    x = nx;
                } else {
                    let ny = y + h * PHI2;
                    seg!(x, ny, x + w, ny);
                    h = y + h - ny;
                    y = ny;
                }
                if w.min(h) < 0.02 {
                    break;
                }
            }
            if guide == Guide::GoldenSpiral {
                // A logarithmic spiral growing by φ per quarter turn, centred on the frame.
                let turns = 2.0f32;
                let total = turns * std::f32::consts::TAU;
                let steps = 72;
                let mut prev: Option<(f32, f32)> = None;
                for i in 0..=steps {
                    let th = total * i as f32 / steps as f32;
                    let quarters_left = (total - th) / (std::f32::consts::FRAC_PI_2);
                    let r = 0.5 * (1.0 / 1.618_034f32).powf(quarters_left);
                    let p = (0.5 + r * th.cos(), 0.5 + r * th.sin());
                    if let Some(q) = prev {
                        seg!(q.0, q.1, p.0, p.1);
                    }
                    prev = Some(p);
                }
            }
        }
        Guide::Center => {
            seg!(0.0, 0.5, 1.0, 0.5);
            seg!(0.5, 0.0, 0.5, 1.0);
            seg!(0.44, 0.44, 0.56, 0.44);
            seg!(0.56, 0.44, 0.56, 0.56);
            seg!(0.56, 0.56, 0.44, 0.56);
            seg!(0.44, 0.56, 0.44, 0.44);
        }
        Guide::Diagonal => seg!(0.0, 0.0, 1.0, 1.0),
        Guide::Bow => {
            seg!(0.0, 0.0, 1.0, 1.0);
            seg!(1.0, 0.0, 0.0, 1.0);
            seg!(0.0, 0.5, 1.0, 0.5);
        }
        Guide::SShape => {
            // One S: a cubic Bézier from top-centre to bottom-centre, bowing right then left.
            let (p0, p1, p2, p3) = ((0.5f32, 0.03f32), (0.9, 0.3), (0.1, 0.6), (0.5, 0.97));
            let steps = 40;
            let mut prev: Option<(f32, f32)> = None;
            for i in 0..=steps {
                let t = i as f32 / steps as f32;
                let u = 1.0 - t;
                let pt = (
                    u * u * u * p0.0 + 3.0 * u * u * t * p1.0 + 3.0 * u * t * t * p2.0 + t * t * t * p3.0,
                    u * u * u * p0.1 + 3.0 * u * u * t * p1.1 + 3.0 * u * t * t * p2.1 + t * t * t * p3.1,
                );
                if let Some(q) = prev {
                    seg!(q.0, q.1, pt.0, pt.1);
                }
                prev = Some(pt);
            }
        }
        Guide::Circle => {
            let steps = 48;
            for i in 0..steps {
                let a1 = std::f32::consts::TAU * i as f32 / steps as f32;
                let a2 = std::f32::consts::TAU * (i + 1) as f32 / steps as f32;
                seg!(0.5 + 0.5 * a1.cos(), 0.5 + 0.5 * a1.sin(), 0.5 + 0.5 * a2.cos(), 0.5 + 0.5 * a2.sin());
            }
        }
        Guide::Radial => {
            for k in 0..8 {
                let a = std::f32::consts::FRAC_PI_4 * k as f32;
                let (dx, dy) = (a.cos(), a.sin());
                let tx = if dx.abs() > 1e-6 { 0.5 / dx.abs() } else { f32::INFINITY };
                let ty = if dy.abs() > 1e-6 { 0.5 / dy.abs() } else { f32::INFINITY };
                let t = tx.min(ty);
                seg!(0.5, 0.5, 0.5 + dx * t, 0.5 + dy * t);
            }
        }
    }
    if flip_h || flip_v {
        for s in &mut segs {
            if flip_h {
                s.0 = 1.0 - s.0;
                s.2 = 1.0 - s.2;
            }
            if flip_v {
                s.1 = 1.0 - s.1;
                s.3 = 1.0 - s.3;
            }
        }
    }
    segs
}

/// A guide line as a chain of small squares (the renderer only has rectangles).
fn draw_guide_line(r: &mut Renderer, x1: f32, y1: f32, x2: f32, y2: f32, th: f32, color: [f32; 4]) {
    let (dx, dy) = (x2 - x1, y2 - y1);
    let steps = ((dx.abs().max(dy.abs()) / th.max(1.5)).ceil() as i32).max(1);
    for i in 0..=steps {
        let f = i as f32 / steps as f32;
        let (x, y) = (x1 + dx * f, y1 + dy * f);
        let _ = r.fill_rect([x - th / 2.0, y - th / 2.0, x + th / 2.0, y + th / 2.0], color);
    }
}

/// How an overlay still is blended over the live frame (stop-motion onion skinning).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum OverlayMode {
    Xor,
    Add,
    Screen,
    Multiply,
    Normal,
}

impl OverlayMode {
    fn label(self) -> &'static str {
        match self {
            OverlayMode::Xor => "XOR",
            OverlayMode::Add => "ADD",
            OverlayMode::Screen => "SCR",
            OverlayMode::Multiply => "MUL",
            OverlayMode::Normal => "NORM",
        }
    }
    /// The (mode, how many stills) states the overlay button cycles through, then off.
    const CYCLE: [(OverlayMode, u32); 6] = [
        (OverlayMode::Xor, 1),
        (OverlayMode::Xor, 3),
        (OverlayMode::Add, 1),
        (OverlayMode::Screen, 1),
        (OverlayMode::Multiply, 1),
        (OverlayMode::Normal, 1),
    ];
}

const ID_PREVIEW: u64 = 1;
/// The live UVC texture, next to the session preview's.
const ID_LIVE: u64 = 2;
/// The scope bitmap texture (waveform / parade / vector), next to the previews'.
const ID_SCOPE: u64 = 3;

/// Timer id (per-window) for the hover tooltip: it fires once the pointer has rested.
const TIMER_TIP: u32 = 7;
/// Timer id that repaints while the autofocus spot marker is showing, so it can fade on time.
const TIMER_AF_SPOT: u32 = 8;
/// How long the pointer rests before its tooltip shows (the gallery's hints use the same rest).
const TIP_DELAY_MS: u32 = 450;
/// How long the clicked autofocus spot stays marked on the live picture.
const AF_SPOT_SECS: u64 = 3;

/// A hover tooltip: what is hovered (`key`, stable while the pointer stays) and its lines.
#[derive(Clone, Debug)]
struct Tip {
    key: u64,
    lines: Vec<String>,
    at: (f32, f32),
}

/// Which measuring display the Exposure card shows.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ScopeMode {
    Hist,
    Wave,
    Parade,
    Vector,
}

/// gphoto2 config widgets the Camera Control card edits and the info bar reads.
const CFG_KEYS: &[&str] = &[
    "/main/capturesettings/autoexposuremode",
    "/main/capturesettings/aperture",
    "/main/capturesettings/shutterspeed",
    "/main/imgsettings/iso",
    "/main/imgsettings/whitebalance",
    "/main/imgsettings/colortemperature",
    "/main/capturesettings/focusmode",
    "/main/status/batterylevel",
    "/main/status/lensname",
    "/main/status/availableshots",
    "/main/status/shuttercounter",
    "/main/status/cameramodel",
    "/main/settings/popupflash",
    "/main/settings/ownername",
    "/main/settings/artist",
    "/main/settings/copyright",
];

/// Titles of the Camera tab's right-panel cards, in order.
const CARD_TITLES: [&str; 10] = [
    "importer.card_exposure",
    "importer.tab_camera",
    "importer.card_focus",
    "importer.card_settings",
    "importer.card_naming",
    "importer.card_location",
    "importer.card_adjustments",
    "importer.card_overlay",
    "importer.card_shootmode",
    "importer.card_camcontrol",
];

/// Camera Control card rows: (gphoto2 config key, label text key). Row 6 in the UI is Kelvin.
const CFG_ROWS: [(&str, &str); 6] = [
    ("/main/capturesettings/autoexposuremode", "importer.cam_mode"),
    ("/main/capturesettings/aperture", "importer.cam_aperture"),
    ("/main/capturesettings/shutterspeed", "importer.cam_shutter"),
    ("/main/imgsettings/iso", "importer.cam_iso"),
    ("/main/imgsettings/whitebalance", "importer.cam_wb"),
    ("/main/capturesettings/focusmode", "importer.focus_mode"),
];

impl ScopeMode {
    fn from_index(i: usize) -> Self {
        match i {
            1 => ScopeMode::Wave,
            2 => ScopeMode::Parade,
            3 => ScopeMode::Vector,
            _ => ScopeMode::Hist,
        }
    }
    fn label(self) -> &'static str {
        match self {
            ScopeMode::Hist => "HIST",
            ScopeMode::Wave => "WAVE",
            ScopeMode::Parade => "RGB",
            ScopeMode::Vector => "VEC",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Hit {
    Back,
    Close,
    Tab(usize),
    ShotRegion,
    ShotFull,
    ClipBtn,
    FileBtn,
    FolderBtn,
    ScannerBtn,
    /// A drive row of the SD / External tab (index into the enumerated drives).
    DriveRow(usize),
    DriveRefresh,
    SrcBrowse,
    DriveAddDest,
    DriveOrderCycle,
    DriveModeCycle,
    DriveBuild,
    DriveStart,
    DrivePause,
    DriveCancel,
    DriveExport,
    DriveOpenLogs,
    DriveOverwrite,
    /// A destination card on the SD / External tab (centre): path field, browse, remove,
    /// filter cycle, extension field, on/off toggle, drag grip, show-in-Explorer.
    DestDrag(usize),
    DestExplorer(usize),
    ChecklistFilter,
    DestBrowse(usize),
    DestRemove(usize),
    DestFilter(usize),
    DestToggle(usize),
    CamShoot,
    CamWatch,
    BrowseTether,
    BrowseFolder,
    FolderField,
    NameField,
    QualityField,
    TetherField,
    After(usize),
    FormatCycle,
    ToggleEdit,
    ToggleRaw,
    ShowFolder,
    ToggleLeft,
    ToggleRight,
    LiveBadge,
    FloatShutter,
    CardHead(usize),
    ScopeBtn(usize),
    /// Camera view control bar button (index into the bar's buttons).
    VcBtn(usize),
    /// Camera selector step on the Camera card (-1 / +1).
    CamCycle(i32),
    /// Camera Control card row step (row index into CFG_ROWS, 6 = Kelvin; dir -1/+1).
    CfgBtn(usize, i32),
    /// Shoot Mode card stepper (index: row*2 + (0 minus, 1 plus)).
    ShootBtn(usize),
    /// "Install WinUSB driver" button on the Camera card.
    WinUsbBtn,
    /// Left panel section header (0 metadata, 1 keywords, 2 image information).
    LeftHead(usize),
    /// Metadata editor field (0 title, 1 description, 2 creator, 3 copyright, 4 keywords).
    MetaField(usize),
    /// "From camera" button in the metadata header.
    MetaFromCam,
    ShutterCard,
    VideoCard,
    FocusBtn(usize),
    GuideCycle,
    GuideFlipH,
    GuideFlipV,
    ToggleUvc,
    UvcNext,
    ZoomOut,
    ZoomPct,
    ZoomIn,
    Film(usize),
    /// Clipboard tab staging actions: save every staged item to the destination folder, the
    /// same plus clearing them from the session, the name-mode cycle, and clearing the session.
    StageSave,
    StageSaveClear,
    StageNameMode,
    StageClear,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Field {
    Folder,
    Name,
    Quality,
    Tether,
    MetaTitle,
    MetaDesc,
    MetaCreator,
    MetaCopyright,
    Keywords,
    /// A destination's folder path (index into the destinations).
    DestPath(usize),
    /// A destination's extension list (index into the destinations).
    DestExt(usize),
    /// The transfer source folder field (SD / External tab; any folder, not only a drive root).
    SrcFolder,
}

/// The source tabs under the title bar. The tab is session-only: every start opens on Screen, and a
/// forwarded `--shot` works from whichever tab is showing.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum SrcTab {
    Screen,
    Clipboard,
    File,
    Drive,
    Camera,
}

const TAB_KEYS: [&str; 5] = ["importer.tab_screen", "importer.tab_clipboard", "importer.tab_files", "importer.tab_drive", "importer.tab_camera"];
const TAB_ICONS: [Icon; 5] = [Icon::Full, Icon::Clipboard, Icon::Folder, Icon::Drive, Icon::Camera];

/// Exposure values a WIA camera reported about itself (each `None` until the device says so).
#[derive(Clone, Default, Debug, PartialEq)]
pub struct CamValues {
    mode: Option<String>,
    shutter: Option<String>,
    aperture: Option<String>,
    iso: Option<String>,
    ev: Option<String>,
    wb: Option<String>,
    format: Option<String>,
}

impl CamValues {
    fn any(&self) -> bool {
        self.mode.is_some() || self.shutter.is_some() || self.aperture.is_some() || self.iso.is_some() || self.ev.is_some() || self.wb.is_some() || self.format.is_some()
    }
}

/// Map `name|value` property lines (device properties first, then item properties) onto the
/// Camera card's fields by property name. The first value for a field wins (device over item);
/// a purely numeric "format" is a WIA intent code and a `{...}` format is a WIA format GUID:
/// neither is a name a person can read, so both are skipped.
fn parse_cam_props(out: &str) -> CamValues {
    let mut v = CamValues::default();
    for line in out.lines() {
        let Some((raw_name, raw_val)) = line.split_once('|') else { continue };
        let name = raw_name.strip_prefix("item:").unwrap_or(raw_name).trim().to_lowercase();
        let val = raw_val.trim();
        if val.is_empty() {
            continue;
        }
        let set = |slot: &mut Option<String>| {
            if slot.is_none() {
                *slot = Some(val.to_string());
            }
        };
        if name.contains("exposure compensation") || name == "ev" {
            set(&mut v.ev);
        } else if name.contains("iso") {
            set(&mut v.iso);
        } else if name.contains("white balance") {
            set(&mut v.wb);
        } else if name.contains("f-number") || name.contains("fnumber") || name.contains("aperture") {
            set(&mut v.aperture);
        } else if name.contains("exposure time") || name.contains("shutter") {
            set(&mut v.shutter);
        } else if name.contains("capture mode") || name == "mode" {
            set(&mut v.mode);
        } else if name.contains("format") && val.chars().any(|c| c.is_alphabetic()) && !val.starts_with('{') {
            set(&mut v.format);
        }
    }
    v
}

/// Focus control state shared with the capture thread: whether the device reported a manual
/// focus range, and the nudge (in hardware steps) the buttons asked for.
#[derive(Clone, Default)]
struct FocusShared {
    supported: bool,
    min: i32,
    max: i32,
    step: i32,
    delta: i32,
}

/// One focus nudge: `steps` hardware steps from `current`, clamped to the device range.
fn focus_relative(current: i32, steps: i32, step: i32, min: i32, max: i32) -> i32 {
    let step = if step == 0 { 1 } else { step };
    (current.saturating_add(steps.saturating_mul(step))).clamp(min, max)
}

/// Recording intent shared with the capture thread: the UI asks, the thread (which owns the
/// sink writer) starts/finalises and answers with `RecordingDone` / `RecordingFailed`.
#[derive(Default)]
struct RecShared {
    wanted: bool,
    path: Option<String>,
}

/// What the Clipboard tab reports about the clipboard right now.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ClipStatus {
    Image(u32, u32),
    Files(usize),
    /// Something pasteable is there (a virtual file from another program) that is neither a
    /// picture nor a plain file list the cheap checks above can see.
    Other,
    None,
}

/// A source the tests ask for at start-up through `NUIMPORTER_TEST_ACTION` (the window has no command
/// messages to post to, so the e2e scripts ask this way instead; the value is read once, at start).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum TestAction {
    Clipboard,
    /// Like Clipboard, plus a bulk save as soon as the history read lands (the e2e clipboard
    /// scenario's way to observe the RAM items reaching the destination folder).
    ClipboardSave,
    File,
    Watch,
    Drive,
}

/// Where a session picture's small image comes from: the file it was saved as (decoded on demand), or the
/// pixels it arrived as, already shrunk to at most 640 px on the long edge.
#[derive(Clone)]
enum Thumb {
    Path(PathBuf),
    Pixels(Arc<Pixels>),
}

/// One thing that arrived (the preview, the film strip and the activity log read these).
struct SessionItem {
    source: Source,
    label: String,
    time: String,
    /// The picture's own size (0 until a saved file has been decoded once).
    width: u32,
    height: u32,
    saved_path: Option<PathBuf>,
    thumb: Thumb,
    /// A clipboard-history picture held in RAM as its encoded bytes (nothing is written to
    /// disk for it until the user bulk-saves). `None` for arrivals that came in as files.
    ram_bytes: Option<Vec<u8>>,
    /// A real file a clipboard-history item points at (copied in Explorer, or a history
    /// storage item): its bytes are read when saved, never copied beforehand.
    src_path: Option<PathBuf>,
    /// The name the picture had where it was copied from (an Explorer file, a browser download);
    /// the bulk-save "original name" mode saves under it.
    orig_name: String,
    /// Kept by the user: bulk save + clear (and Clear session) leave kept items in the strip.
    kept: bool,
}

/// The item's file on disk, if it has one: its saved destination, else the real file a
/// clipboard-history item points at.
fn item_file(it: &SessionItem) -> Option<PathBuf> {
    it.saved_path.clone().or_else(|| it.src_path.clone())
}

/// A clipboard-history item held for management in RAM (bytes) or by reference (a real file):
/// bulk-save / clear / keep / delete all act on these.
fn is_ram_item(it: &SessionItem) -> bool {
    it.ram_bytes.is_some() || it.src_path.is_some()
}

/// A cheap identity for held bytes (length + FNV-1a): history reads and bulk saves dedup by
/// it, so re-reading the same clipboard content never duplicates a strip item.
fn bytes_key(b: &[u8]) -> (usize, u64) {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for &x in b {
        h ^= x as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01B3);
    }
    (b.len(), h)
}

/// The item's bytes for saving: held in RAM, or read from its file.
fn item_bytes(it: &SessionItem) -> Option<Vec<u8>> {
    match &it.ram_bytes {
        Some(b) => Some(b.clone()),
        None => it.src_path.as_ref().and_then(|p| std::fs::read(p).ok()),
    }
}

/// One thing that arrived, still to be saved / copied / opened.
enum Incoming {
    Pixels(Shot),
    /// A picture file's bytes and the name it had (inside a container, or on disk).
    File(String, Vec<u8>),
}

/// One destination card in the centre of the SD / External tab (no picture preview there:
/// the destinations and the checklist are the content).
#[derive(Clone, Copy)]
struct DestCardLayout {
    card: [f32; 4],
    toggle: [f32; 4],
    grip: [f32; 4],
    explorer: [f32; 4],
    remove: [f32; 4],
    path: [f32; 4],
    browse: [f32; 4],
    filter_btn: [f32; 4],
    ext_field: [f32; 4],
}

struct Layout {
    top: [f32; 4],
    bottom: [f32; 4],
    tab_bar: [f32; 4],
    tab_btns: Vec<[f32; 4]>,
    left: [f32; 4],
    right: [f32; 4],
    back_btn: [f32; 4],
    close_btn: [f32; 4],
    btn_shot_region: [f32; 4],
    btn_shot_full: [f32; 4],
    screen_hint: [f32; 4],
    btn_clipboard: [f32; 4],
    clip_status: [f32; 4],
    /// Clipboard temp-session rows under the status line: usage, bulk save, bulk save + clear,
    /// the name-mode cycle and clear-session buttons.
    stage_info: [f32; 4],
    btn_stage_save: [f32; 4],
    btn_stage_save_clear: [f32; 4],
    btn_stage_name: [f32; 4],
    btn_stage_clear: [f32; 4],
    btn_file: [f32; 4],
    btn_folder: [f32; 4],
    btn_scanner: [f32; 4],
    drive_head: [f32; 4],
    btn_drive_refresh: [f32; 4],
    src_field: [f32; 4],
    btn_src_browse: [f32; 4],
    drive_list: [f32; 4],
    /// Visible drive rows as (drive index, rect); rows past what fits are simply not here.
    drive_rows: Vec<(usize, [f32; 4])>,
    btn_drive_add_dest: [f32; 4],
    btn_drive_order: [f32; 4],
    btn_drive_mode: [f32; 4],
    btn_drive_build: [f32; 4],
    btn_drive_start: [f32; 4],
    btn_drive_pause: [f32; 4],
    btn_drive_cancel: [f32; 4],
    btn_drive_export: [f32; 4],
    btn_drive_open_logs: [f32; 4],
    drive_hint: [f32; 4],
    /// Centre of the SD / External tab: destination cards and the checklist under them.
    dest_cards: Vec<DestCardLayout>,
    drive_summary: [f32; 4],
    btn_drive_overwrite: [f32; 4],
    drive_log: [f32; 4],
    btn_checklist_filter: [f32; 4],
    checklist_rect: [f32; 4],
    checklist_head: [f32; 4],
    checklist_max_scroll: f32,
    btn_cam_shoot: [f32; 4],
    btn_watch: [f32; 4],
    tether_label: [f32; 4],
    tether_field: [f32; 4],
    browse_tether_btn: [f32; 4],
    cam_head: [f32; 4],
    cam_list: [f32; 4],
    folder_field: [f32; 4],
    browse_btn: [f32; 4],
    name_field: [f32; 4],
    quality_field: [f32; 4],
    after_btns: Vec<[f32; 4]>,
    format_btn: [f32; 4],
    toggle_edit: [f32; 4],
    toggle_raw: [f32; 4],
    show_folder_btn: [f32; 4],
    preview: [f32; 4],
    info_bar: [f32; 4],
    vc_bar: [f32; 4],
    vc_btns: Vec<[f32; 4]>,
    zoom_out_btn: [f32; 4],
    zoom_pct_btn: [f32; 4],
    zoom_in_btn: [f32; 4],
    right_max_scroll: f32,
    card_rects: Vec<[f32; 4]>,
    card_heads: Vec<[f32; 4]>,
    card_bodies: Vec<[f32; 4]>,
    hist_rect: [f32; 4],
    scope_btns: Vec<[f32; 4]>,
    cfg_btns: Vec<[f32; 4]>,
    shoot_btns: Vec<[f32; 4]>,
    cam_cycle_btns: Vec<[f32; 4]>,
    winusb_btn: [f32; 4],
    btn_shutter_card: [f32; 4],
    btn_video_card: [f32; 4],
    focus_btns: Vec<[f32; 4]>,
    quality_field_adj: [f32; 4],
    guide_btn: [f32; 4],
    guide_fliph_btn: [f32; 4],
    guide_flipv_btn: [f32; 4],
    toggle_uvc: [f32; 4],
    uvc_cycle_btn: [f32; 4],
    toggle_left_btn: [f32; 4],
    toggle_right_btn: [f32; 4],
    live_badge: [f32; 4],
    float_shutter: [f32; 4],
    film_strip: [f32; 4],
    /// Visible slots as (session index, rect); the strip scrolls, so only the ones on screen are here.
    film_slots: Vec<(usize, [f32; 4])>,
    film_scroll: f32,
    film_max_scroll: f32,
    // Headings / labels whose rectangles the drawing needs every frame.
    count_rect: [f32; 4],
    head_output: [f32; 4],
    meta_head: [f32; 4],
    meta_fields: Vec<[f32; 4]>,
    meta_cam_btn: [f32; 4],
    kw_head: [f32; 4],
    kw_field: [f32; 4],
    info_head: [f32; 4],
    info_rect: [f32; 4],
    name_hint: [f32; 4],
    head_activity: [f32; 4],
    head_after: [f32; 4],
    head_format: [f32; 4],
    quality_label: [f32; 4],
}

pub struct App {
    hwnd: WindowHandle,
    size: (u32, u32),
    dpi: f32,
    gpu_rx: mpsc::Receiver<Result<GpuDevice, String>>,
    tx: mpsc::Sender<Msg>,
    rx: mpsc::Receiver<Msg>,
    wake: Arc<dyn Fn() + Send + Sync>,
    renderer: Option<Renderer>,
    text: Text,
    hot: Option<Hit>,
    start_dir: PathBuf,
    #[allow(dead_code)]
    from_gallery: bool,
    status_top: String,
    status_bottom: String,
    folder_ti: TextInput,
    name_ti: TextInput,
    quality_ti: TextInput,
    tether_ti: TextInput,
    active_tab: SrcTab,
    /// Panels collapsed to their 12-dip grab edge (session only; both open at start).
    left_collapsed: bool,
    right_collapsed: bool,
    /// Camera-tab right panel: which of the eight cards are open, its scroll, and the thirds grid.
    card_open: [bool; 10],
    right_scroll: f32,
    guide: Guide,
    guide_flip_h: bool,
    guide_flip_v: bool,
    /// Histogram of the previewed picture (index, data), measured when its preview was uploaded.
    hist: Option<(usize, nv_editor::scopes::Hist)>,
    /// Which of the two quality boxes (Naming / Adjustments cards) the focus is in.
    quality_focus_rect: [f32; 4],
    /// Caches so a frame never re-asks the disk or re-derives the next file name.
    free_cache: Option<(String, String)>,
    next_name_cache: Option<(String, String)>,
    clip_status: ClipStatus,
    clip_checked: std::time::Instant,
    /// Bulk-save naming for clipboard-history items: true = keep each item's original file
    /// name, false = use the name pattern (`import_name`, with `{original}` supported).
    stage_name_original: bool,
    /// Clipboard-history fetch state: a read is on a thread, the sequence number last read,
    /// the history timestamps already taken into the strip, and when the last read started
    /// (auto-reads are rate-limited; the button and entering the tab always read).
    clip_fetching: bool,
    clip_seq: u32,
    clip_seen: std::collections::HashSet<i64>,
    last_clip_fetch: std::time::Instant,
    /// The next history read should announce an empty clipboard (the Paste button asked).
    clip_fetch_announce: bool,
    /// Test hook (`NUIMPORTER_TEST_ACTION=clipboard-save`): bulk-save as soon as the history
    /// read lands.
    pending_clip_bulk: bool,
    cam_names: Vec<String>,
    cam_loading: bool,
    cam_loaded: bool,
    /// SD / External tab: the drives found, whether an enumeration is running / done, and the
    /// selected row (the first readable drive with pictures, else the first drive).
    drives: Vec<DriveInfo>,
    drives_loading: bool,
    drives_loaded: bool,
    drive_sel: Option<usize>,
    /// SD / External transfer: the destinations being edited, the file order and the copy
    /// strategy, the frozen checklist plan (if built / resumed), and the running worker.
    dests: Vec<DestCfg>,
    /// May ROBOCOPY overwrite a destination file whose size/time differ from the card's?
    /// Off (the default): differing files are conflicts, left untouched and flagged.
    overwrite: bool,
    transfer_order: importer::TransferOrder,
    transfer_mode: TransferMode,
    transfer_src_pref: Option<PathBuf>,
    plan: Option<TransferPlan>,
    plan_gen: u64,
    plan_building: bool,
    transfer_gen: u64,
    transfer_running: bool,
    transfer_shared: Option<Arc<TransferShared>>,
    checklist_scroll: f32,
    last_checklist_write: std::time::Instant,
    /// A destination field's text when it was focused, so leaving it unchanged keeps the plan.
    dest_text_before: Option<String>,
    /// The transfer source as a folder path (a drive root or any folder inside one), typed or
    /// browsed; the drive rows above are shortcuts that fill it.
    src_ti: TextInput,
    /// Dragging a destination card to reorder it: (destination, press y, current y).
    dest_drag: Option<(usize, f32, f32)>,
    /// Checklist row filter: 0 all, 1 failed+conflicts, 2 pending, 3 done, 4 copying now.
    checklist_filter: usize,
    /// Latest log lines for the summary panel, cached by the log file's (len, modified secs).
    log_tail: Vec<String>,
    log_tail_key: (u64, i64),
    cam_values: CamValues,
    cam_props_loading: bool,
    /// UVC (Media Foundation capture) live view: devices found, whether the stream thread is up,
    /// whether its texture has a frame, and its latest full frame for the shutter.
    uvc_devices: Vec<String>,
    uvc_enumerated: bool,
    uvc_loading: bool,
    uvc_active: bool,
    uvc_ready: bool,
    uvc_device: Option<String>,
    uvc_stop: Option<Arc<AtomicBool>>,
    uvc_index: usize,
    uvc_enabled: bool,
    uvc_latest: Arc<std::sync::Mutex<Option<Shot>>>,
    uvc_focus: Arc<std::sync::Mutex<FocusShared>>,
    uvc_rec: Arc<std::sync::Mutex<RecShared>>,
    recording: bool,
    /// The running recording belongs to the gphoto2 worker (not the UVC thread): stopping sets
    /// `gp_rec_stop`, which that worker checks between movie frames.
    rec_is_gp: bool,
    gp_rec_stop: Arc<AtomicBool>,
    /// Whether a gphoto2 tool exists at all (looked up once at start, like `gphoto2_exe`):
    /// the video button looks live only then (or with a UVC stream up).
    gp_tool: bool,
    /// The F1 help page (shortcuts) over the preview.
    show_help: bool,
    /// The keyboard bindings in force (defaults plus the user's `key.importer.*` overrides from
    /// the shared settings file, read at start like the viewer's and the gallery's).
    keys: nv_core::keys::ImporterKeymap,
    /// Hover tooltip state (see `tip_at` / `draw_tip`): what is shown, what the pointer is
    /// resting on, and where it rests.
    tip: Option<Tip>,
    tip_wait: u64,
    last_mouse: (i32, i32),
    /// The last right-click autofocus spot as fractions of the displayed live picture, and when:
    /// drawn as a bracket marker while fresh.
    af_spot: Option<(f32, f32, std::time::Instant)>,
    live_hist: Option<nv_editor::scopes::Hist>,
    /// Which measuring display the Exposure card shows (session only).
    scope_mode: ScopeMode,
    /// A small copy of the previewed/live picture's pixels for waveform/parade/vector scopes.
    scope_src: Option<Pixels>,
    /// Bumped whenever `scope_src` is replaced (the scope bitmap cache key).
    scope_src_gen: u64,
    /// (scope_src_gen, mode) the uploaded scope bitmap answers.
    scope_cache: Option<(u64, ScopeMode)>,
    /// The gphoto2 worker thread's command sender (created on first use).
    gp_tx: Option<mpsc::Sender<GpCmd>>,
    /// Live preview requested through the view control bar.
    gp_live_req: bool,
    /// A gphoto2 live frame has been uploaded since live was turned on.
    gp_ready: bool,
    /// The gphoto2 port (`usb:001,005`) of the selected camera, shared with the worker.
    gp_port: Arc<std::sync::Mutex<Option<String>>>,
    /// Preview view transforms from the view control bar: quarter turns clockwise and flips.
    view_rot: i32,
    view_fliph: bool,
    view_flipv: bool,
    /// Digital zoom and pan of the live frame (wheel / drag), zoom 1 = whole frame.
    live_zoom: f32,
    live_pan: (f32, f32),
    /// Onion-skin overlay: blend mode and how many stills (1, or 3 around the selected).
    overlay: Option<(OverlayMode, u32)>,
    /// The film-strip picture chosen as the overlay still.
    overlay_still: Option<usize>,
    /// Decoded overlay stills by session index (capped at a 1024 edge).
    overlay_cache: std::collections::HashMap<usize, Pixels>,
    /// Double-click info bar over the live preview (model/battery/flash/...).
    show_cam_info: bool,
    /// gphoto2 config values by key: (current, choices) for the Camera Control card.
    cam_cfg: std::collections::HashMap<String, (String, Vec<String>)>,
    /// Which enumerated camera the controls/shutter address.
    cam_index: usize,
    /// gphoto2 ports parallel to `cam_names` (None for WIA-only entries).
    cam_ports: Vec<Option<String>>,
    /// Metadata editor fields (written into saved files on import) and their section toggles.
    meta_title_ti: TextInput,
    meta_desc_ti: TextInput,
    meta_creator_ti: TextInput,
    meta_copyright_ti: TextInput,
    keywords_ti: TextInput,
    meta_open: bool,
    tags_open: bool,
    info_open: bool,
    /// Selected picture's EXIF/file rows, cached by (path, size, modified secs).
    info_cache: Option<(PathBuf, u64, i64, Vec<(String, String)>)>,
    /// Physically next to each other in the Shoot Mode card; the worker applies them.
    burst_count: u32,
    timer_secs: u32,
    bracket_count: u32,
    bracket_step: i32,
    cap_dest: CapDest,
    focus: Option<Field>,
    field_drag: bool,
    format_idx: usize,
    after_idx: usize,
    edit_after: bool,
    raw_look: bool,
    pictures: Option<PathBuf>,
    watch: Option<(PathBuf, importer::Watch, Arc<AtomicBool>)>,
    temp_seq: u32,
    pending_shot: Option<bool>,
    pending_action: Option<TestAction>,
    session: Vec<SessionItem>,
    /// Index into `session` of the picture in the preview (the newest, unless the user pinned an older one).
    selected: Option<usize>,
    /// The still picture the preview is pinned to (`None` = following: the newest picture, or in the
    /// Camera tab the newest camera picture, which is the LIVE state).
    preview_pin: Option<usize>,
    preview_gen: u64,
    preview_loading: Option<(u64, usize)>,
    preview_ready: Option<(usize, nv_codecs::Image)>,
    /// Preview zoom: `None` = fit the area, `Some(pct)` = absolute percent (100 = image px per client px).
    zoom_pct: Option<f32>,
    /// Preview pan in client px from the area centre (only meaningful zoomed past fit).
    pan: (f32, f32),
    pan_drag: Option<(f32, f32)>,
    preview_uploaded: Option<usize>,
    preview_failed: Option<usize>,
    /// Film strip scroll (client px) when not following the newest picture, and whether it follows.
    strip_scroll: f32,
    follow_strip: bool,
    thumb_failed: std::collections::HashSet<usize>,
}

const AFTER_KEYS: [&str; 3] = ["importer.after_save", "importer.after_confirm", "importer.after_clipboard"];
const AFTER_IDS: [&str; 3] = ["save", "confirm", "clipboard"];

/// A stable identity for "the thing under the pointer" (tooltip timing, like the gallery's hints).
fn key_of(parts: &[&str]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    parts.hash(&mut h);
    h.finish() | 1
}

fn utc() -> i32 {
    nv_win::utc_offset_minutes()
}

fn now_time() -> String {
    let (_, _, _, h, m, s) = nv_core::batch::civil_from_unix(nv_core::batch::unix_of(std::time::SystemTime::now()), utc());
    format!("{h:02}:{m:02}:{s:02}")
}

/// `HH:MM:SS` of a unix time (a staged file's mtime when the session is restored).
fn time_of(unix: i64) -> String {
    let (_, _, _, h, m, s) = nv_core::batch::civil_from_unix(unix, utc());
    format!("{h:02}:{m:02}:{s:02}")
}

/// Bulk-save RAM-held clipboard-history items to the destination folder. Original-name mode
/// copies each item as it was; pattern mode runs it through `importer::save_file` with the
/// user's name pattern (with `{original}` replaced by the item's original stem). Sets each
/// saved item's `saved_path` and returns (saved, failed, saved indices).
fn bulk_save_items(items: &mut [SessionItem], targets: &[usize], prefs: &nv_core::prefs::Prefs, pictures: Option<PathBuf>, original_names: bool, utc_off: i32) -> (usize, usize, Vec<usize>) {
    let (mut saved, mut failed, mut done) = (0usize, 0usize, Vec::new());
    for &i in targets {
        let Some(it) = items.get(i) else { continue };
        if !is_ram_item(it) {
            continue;
        }
        let orig = if it.orig_name.is_empty() {
            it.src_path.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "picture.png".into())
        } else {
            it.orig_name.clone()
        };
        let source = it.source;
        let Some(bytes) = item_bytes(it) else {
            failed += 1;
            continue;
        };
        let result = if original_names {
            let mut p = prefs.clone();
            p.import_format = "same".to_string();
            importer::save_file(&p, pictures.clone(), source, &orig, &bytes, utc_off)
        } else {
            let mut p = prefs.clone();
            let stem = Path::new(&orig).file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            p.import_name = p.import_name.replace("{original}", &stem);
            importer::save_file(&p, pictures.clone(), source, &orig, &bytes, utc_off)
        };
        match result {
            Ok(dst) => {
                items[i].saved_path = Some(dst);
                saved += 1;
                done.push(i);
            }
            Err(_) => failed += 1,
        }
    }
    (saved, failed, done)
}

impl App {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        hwnd: WindowHandle,
        size: (u32, u32),
        dpi: f32,
        wake: Arc<dyn Fn() + Send + Sync>,
        gpu_rx: mpsc::Receiver<Result<GpuDevice, String>>,
        tx: mpsc::Sender<Msg>,
        rx: mpsc::Receiver<Msg>,
        from_gallery: bool,
        start_dir: PathBuf,
        shot_mode: Option<String>,
    ) -> App {
        let settings = Settings::load();
        let raw_look = settings.raw_mode.is_camera_look();
        let keys = nv_core::keys::ImporterKeymap::new(&settings.keys);
        let prefs = settings.more;
        let mut app = App {
            hwnd,
            size,
            dpi,
            gpu_rx,
            tx,
            rx,
            wake,
            renderer: None,
            text: Text::default(),
            hot: None,
            start_dir,
            from_gallery,
            status_top: nv_text::t("importer.ready_short").to_string(),
            status_bottom: nv_text::t("importer.ready").to_string(),
            folder_ti: TextInput::new(&importer::folder_for(&prefs, nv_win::files::known_folder("pictures")).display().to_string()),
            name_ti: TextInput::new(&prefs.import_name),
            quality_ti: TextInput::new(&prefs.import_quality.to_string()),
            tether_ti: TextInput::new(&prefs.tether_dir),
            active_tab: SrcTab::Screen,
            left_collapsed: false,
            right_collapsed: false,
            card_open: [true, true, true, false, true, true, true, false, false, true],
            right_scroll: 0.0,
            guide: Guide::Off,
            guide_flip_h: false,
            guide_flip_v: false,
            hist: None,
            quality_focus_rect: [0.0, 0.0, 0.0, 0.0],
            free_cache: None,
            next_name_cache: None,
            clip_status: ClipStatus::None,
            clip_checked: std::time::Instant::now().checked_sub(std::time::Duration::from_secs(2)).unwrap_or_else(std::time::Instant::now),
            stage_name_original: true,
            clip_fetching: false,
            clip_seq: 0,
            clip_seen: std::collections::HashSet::new(),
            last_clip_fetch: std::time::Instant::now().checked_sub(std::time::Duration::from_secs(5)).unwrap_or_else(std::time::Instant::now),
            clip_fetch_announce: false,
            pending_clip_bulk: false,
            cam_names: Vec::new(),
            cam_loading: false,
            cam_loaded: false,
            drives: Vec::new(),
            drives_loading: false,
            drives_loaded: false,
            drive_sel: None,
            dests: Vec::new(),
            overwrite: false,
            transfer_order: importer::TransferOrder::Card,
            transfer_mode: TransferMode::ByLocation,
            transfer_src_pref: None,
            plan: None,
            plan_gen: 0,
            plan_building: false,
            transfer_gen: 0,
            transfer_running: false,
            transfer_shared: None,
            checklist_scroll: 0.0,
            last_checklist_write: std::time::Instant::now(),
            dest_text_before: None,
            src_ti: TextInput::new(""),
            dest_drag: None,
            checklist_filter: 0,
            log_tail: Vec::new(),
            log_tail_key: (0, 0),
            cam_values: CamValues::default(),
            cam_props_loading: false,
            uvc_devices: Vec::new(),
            uvc_enumerated: false,
            uvc_loading: false,
            uvc_active: false,
            uvc_ready: false,
            uvc_device: None,
            uvc_stop: None,
            uvc_index: 0,
            uvc_enabled: true,
            uvc_latest: Arc::new(std::sync::Mutex::new(None)),
            uvc_focus: Arc::new(std::sync::Mutex::new(FocusShared::default())),
            uvc_rec: Arc::new(std::sync::Mutex::new(RecShared::default())),
            recording: false,
            rec_is_gp: false,
            gp_rec_stop: Arc::new(AtomicBool::new(false)),
            gp_tool: Self::gphoto2_exe().is_some(),
            show_help: false,
            keys,
            tip: None,
            tip_wait: 0,
            last_mouse: (0, 0),
            af_spot: None,
            live_hist: None,
            scope_mode: ScopeMode::Hist,
            scope_src: None,
            scope_src_gen: 0,
            scope_cache: None,
            gp_tx: None,
            gp_live_req: false,
            gp_ready: false,
            gp_port: Arc::new(std::sync::Mutex::new(None)),
            view_rot: 0,
            view_fliph: false,
            view_flipv: false,
            live_zoom: 1.0,
            live_pan: (0.0, 0.0),
            overlay: None,
            overlay_still: None,
            overlay_cache: std::collections::HashMap::new(),
            show_cam_info: false,
            cam_cfg: std::collections::HashMap::new(),
            cam_index: 0,
            cam_ports: Vec::new(),
            meta_title_ti: TextInput::new(""),
            meta_desc_ti: TextInput::new(""),
            meta_creator_ti: TextInput::new(""),
            meta_copyright_ti: TextInput::new(""),
            keywords_ti: TextInput::new(""),
            meta_open: false,
            tags_open: false,
            info_open: false,
            info_cache: None,
            burst_count: 1,
            cap_dest: CapDest::Host,
            timer_secs: 0,
            bracket_count: 1,
            bracket_step: 0,
            focus: None,
            field_drag: false,
            format_idx: importer::FORMATS.iter().position(|f| f.0 == prefs.import_format).unwrap_or(0),
            after_idx: AFTER_IDS.iter().position(|a| *a == prefs.import_after).unwrap_or(1),
            edit_after: prefs.import_edit,
            raw_look,
            pictures: nv_win::files::known_folder("pictures"),
            watch: None,
            temp_seq: 0,
            pending_shot: shot_mode.map(|m| m == "region"),
            pending_action: match std::env::var("NUIMPORTER_TEST_ACTION").ok().as_deref() {
                Some("clipboard") => Some(TestAction::Clipboard),
                Some("clipboard-save") => Some(TestAction::ClipboardSave),
                Some("file") => Some(TestAction::File),
                Some("watch") => Some(TestAction::Watch),
                Some("drive") => Some(TestAction::Drive),
                _ => None,
            },
            session: Vec::new(),
            selected: None,
            preview_pin: None,
            preview_gen: 0,
            preview_loading: None,
            preview_ready: None,
            zoom_pct: None,
            pan: (0.0, 0.0),
            pan_drag: None,
            preview_uploaded: None,
            preview_failed: None,
            strip_scroll: 0.0,
            follow_strip: true,
            thumb_failed: std::collections::HashSet::new(),
        };
        app.load_transfer_cfg();
        app
    }

    // ---------------------------------------------------------------------------------------------- settings

    /// The choices in the window, as settings (and saved: the next start has them).
    fn prefs_of(&self) -> Prefs {
        let mut p = Settings::load().more;
        p.import_after = AFTER_IDS[self.after_idx.min(2)].to_string();
        p.import_format = importer::FORMATS[self.format_idx.min(importer::FORMATS.len() - 1)].0.to_string();
        p.import_quality = self
            .quality_ti
            .text()
            .trim()
            .parse::<u8>()
            .ok()
            .filter(|q| (30..=100).contains(q))
            .unwrap_or(p.import_quality);
        p.import_dir = self.folder_ti.text().trim().to_string();
        let name = self.name_ti.text();
        if !name.trim().is_empty() {
            p.import_name = name.trim().to_string();
        }
        p.import_edit = self.edit_after;
        p.tether_dir = self.tether_ti.text().trim().to_string();
        p
    }

    fn persist(&self) {
        let more = self.prefs_of();
        let _ = Settings::change(|s| s.more = more);
    }

    fn set_status(&mut self, text: &str) {
        self.status_bottom = text.to_string();
        invalidate(self.hwnd);
    }

    /// A failure status with its NV code at the end (the suite's toast style: "… [NV-9004]"), so a
    /// problem can be named in one word when reporting it.
    fn fail(&mut self, code: u16, text: &str) {
        self.set_status(&format!("{} [{}]", text, nv_codecs::errors::label(code)));
    }

    /// Stop a gphoto2 movie recording (the worker checks the shared flag between frames and then
    /// finalises the file, answering with `RecordingDone` / `RecordingFailed`).
    fn stop_gp_recording(&self) {
        if self.rec_is_gp {
            self.gp_rec_stop.store(true, Ordering::Relaxed);
        }
    }

    /// Run one bound key command (see `nv_core::keys::ImporterAction`): the one place the
    /// importer's keys turn into commands, so a remap in Settings needs no code change here.
    /// Only reached while no text field is focused and the help page is closed; the camera-only
    /// commands do nothing off the Camera tab.
    fn run_importer(&mut self, a: nv_core::keys::ImporterAction) {
        use nv_core::keys::ImporterAction as Ia;
        let cam = self.active_tab == SrcTab::Camera;
        match a {
            Ia::TabScreen => self.select_tab(SrcTab::Screen),
            Ia::TabClipboard => self.select_tab(SrcTab::Clipboard),
            Ia::TabFiles => self.select_tab(SrcTab::File),
            Ia::TabDrive => self.select_tab(SrcTab::Drive),
            Ia::TabCamera => self.select_tab(SrcTab::Camera),
            Ia::Help => {
                self.show_help = !self.show_help;
                invalidate(self.hwnd);
            }
            Ia::ShotRegion => self.screenshot(true),
            Ia::ShotFull => self.screenshot(false),
            Ia::ImportFile => self.from_file(),
            Ia::ImportClipboard => self.from_clipboard(),
            Ia::EditSelected => match self.selected_saved_path() {
                Some(p) => open_in_editor(&p, None),
                None => self.set_status(nv_text::t("importer.no_file")),
            },
            Ia::PrimaryEnter => {
                if self.active_tab == SrcTab::Drive {
                    if self.plan.is_none() {
                        self.build_transfer_plan();
                    } else {
                        self.start_transfer();
                    }
                } else if let Some(p) = self.selected_saved_path() {
                    open_in_viewer(&p);
                } else if cam {
                    self.press_shutter();
                } else if self.selected.is_some() {
                    self.set_status(nv_text::t("importer.no_file"));
                }
            }
            Ia::ToggleLeftPanel => {
                self.left_collapsed = !self.left_collapsed;
                invalidate(self.hwnd);
            }
            Ia::ToggleRightPanel => {
                self.right_collapsed = !self.right_collapsed;
                invalidate(self.hwnd);
            }
            Ia::ZoomIn => self.zoom_step(1.25, None),
            Ia::ZoomOut => self.zoom_step(0.8, None),
            Ia::ZoomFit => {
                self.reset_zoom();
                invalidate(self.hwnd);
            }
            Ia::Prev | Ia::Next | Ia::First | Ia::Last => {
                if let Some(sel) = self.selected {
                    self.strip_scroll = self.layout().film_scroll;
                    match a {
                        Ia::Prev if sel > 0 => self.pin_to(sel - 1),
                        Ia::Next if sel + 1 < self.session.len() => self.pin_to(sel + 1),
                        Ia::First => self.pin_to(0),
                        Ia::Last => {
                            if cam {
                                self.back_to_live();
                            } else if !self.session.is_empty() {
                                let last = self.session.len() - 1;
                                self.pin_to(last);
                            }
                        }
                        _ => {}
                    }
                }
            }
            Ia::Shutter if cam => self.press_shutter(),
            Ia::RecordVideo if cam => self.toggle_video(),
            Ia::LiveToggle if cam => self.vc_press(0),
            Ia::CentreAf if cam => {
                self.gp_send(GpCmd::AutoFocus);
            }
            Ia::FocusNearSmall if cam => self.vc_press(6),
            Ia::FocusFarSmall if cam => self.vc_press(8),
            Ia::FocusNearBig if cam => self.vc_press(5),
            Ia::FocusFarBig if cam => self.vc_press(9),
            Ia::OverlayCycle if cam => self.vc_press(10),
            Ia::GuideCycle => {
                self.guide = self.guide.next();
                invalidate(self.hwnd);
            }
            Ia::GuideFlipH => {
                self.guide_flip_h = !self.guide_flip_h;
                invalidate(self.hwnd);
            }
            Ia::GuideFlipV => {
                self.guide_flip_v = !self.guide_flip_v;
                invalidate(self.hwnd);
            }
            _ => {}
        }
    }

    /// The video button (Camera card) and the V key: start/stop recording the live stream to an
    /// MP4 in the output folder — the UVC stream for a webcam, the gphoto2 worker's movie stream
    /// for a cable camera. The finished clip joins the film strip like a picture.
    fn toggle_video(&mut self) {
        if self.recording {
            if self.rec_is_gp {
                self.stop_gp_recording();
            } else if let Ok(mut g) = self.uvc_rec.lock() {
                g.wanted = false;
            }
            self.set_status(nv_text::t("importer.recording_now"));
            return;
        }
        if self.uvc_active {
            let prefs = self.prefs_of();
            let dir = importer::folder_for(&prefs, self.pictures.clone());
            let _ = std::fs::create_dir_all(&dir);
            let unix = nv_core::batch::unix_of(std::time::SystemTime::now());
            let name = importer::file_name(&prefs.import_name, Source::Camera.name(), unix, utc(), 1, "mp4");
            let path = nv_core::fileops::unique_path(&dir, std::ffi::OsStr::new(&name));
            if let Ok(mut g) = self.uvc_rec.lock() {
                g.wanted = true;
                g.path = Some(path.display().to_string());
            }
            self.recording = true;
            self.rec_is_gp = false;
            self.set_status(nv_text::t("importer.recording_now"));
            return;
        }
        if self.gp_tool {
            let prefs = self.prefs_of();
            let dir = importer::folder_for(&prefs, self.pictures.clone());
            let _ = std::fs::create_dir_all(&dir);
            let unix = nv_core::batch::unix_of(std::time::SystemTime::now());
            let name = importer::file_name(&prefs.import_name, Source::Camera.name(), unix, utc(), 1, "mp4");
            let path = nv_core::fileops::unique_path(&dir, std::ffi::OsStr::new(&name));
            self.gp_rec_stop.store(false, Ordering::Relaxed);
            if self.gp_send(GpCmd::MovieStart(path)) {
                self.recording = true;
                self.rec_is_gp = true;
                self.set_status(nv_text::t("importer.recording_now"));
            }
            return;
        }
        let s = nv_text::t("importer.video_none").to_string();
        self.fail(9007, &s);
    }

    // ---------------------------------------------------------------------------------------------- tooltips

    /// The pointer moved: forget a hint that no longer fits, and wait for the pointer to rest on
    /// whatever is under it now (the gallery's hints work the same way).
    fn tip_move(&mut self, x: i32, y: i32) {
        let key = self.tip_at(x, y).map(|t| t.0).unwrap_or(0);
        if key != 0 && self.tip.as_ref().map(|t| t.key) == Some(key) {
            return;
        }
        self.tip_hide();
        self.tip_wait = key;
        if key != 0 {
            nv_win::set_timer(self.hwnd, TIMER_TIP, TIP_DELAY_MS);
        }
    }

    fn tip_hide(&mut self) {
        nv_win::kill_timer(self.hwnd, TIMER_TIP);
        self.tip_wait = 0;
        if self.tip.take().is_some() {
            invalidate(self.hwnd);
        }
    }

    /// The pointer has rested: show the hint of what is under it.
    fn tip_tick(&mut self) {
        nv_win::kill_timer(self.hwnd, TIMER_TIP);
        let (x, y) = self.last_mouse;
        if let Some((key, lines)) = self.tip_at(x, y) {
            if key == self.tip_wait {
                self.tip = Some(Tip { key, lines, at: (x as f32, y as f32) });
                invalidate(self.hwnd);
            }
        }
    }

    /// What the pointer is on, if it has a hint: a stable key and the lines to show.
    fn tip_at(&self, x: i32, y: i32) -> Option<(u64, Vec<String>)> {
        if self.show_help {
            return None;
        }
        let l = self.layout();
        let (fx, fy) = (x as f32, y as f32);
        // A film-strip slot: the picture's name and its facts (its hit would say the same, but the
        // fingerprinted lines are the useful part).
        if let Some((idx, _)) = l.film_slots.iter().find(|(_, r)| gfx::contains(*r, fx, fy)) {
            if let Some(it) = self.session.get(*idx) {
                let mut facts = it.source.name().to_string();
                if it.width > 0 && it.height > 0 {
                    facts = format!("{} · {}x{}", facts, it.width, it.height);
                }
                facts = format!("{} · {}", facts, it.time);
                let lines = vec![it.label.clone(), facts];
                return Some((key_of(&["film", &it.label]), lines));
            }
        }
        if self.active_tab == SrcTab::Drive && gfx::contains(l.src_field, fx, fy) {
            let lines = vec![nv_text::t("transfer.src_folder").to_string(), self.src_ti.text()];
            return Some((key_of(&["src"]), lines));
        }
        match self.hit_at(x, y) {
            Some(hit) => {
                let lines = self.tip_for_hit(hit);
                if lines.is_empty() {
                    None
                } else {
                    Some((key_of(&[&format!("{hit:?}")]), lines))
                }
            }
            None => {
                if self.active_tab != SrcTab::Drive && gfx::contains(l.preview, fx, fy) {
                    let key = if self.live_active() { "prev-live" } else { "prev-still" };
                    let txt = if self.live_active() { "importer.tip_preview_live" } else { "importer.tip_preview_still" };
                    Some((key_of(&[key]), vec![nv_text::t(txt).to_string()]))
                } else {
                    None
                }
            }
        }
    }

    /// The tooltip lines for one hit target: its name (or what it does) and, where it has one, its key.
    fn tip_for_hit(&self, hit: Hit) -> Vec<String> {
        use nv_core::keys::ImporterAction as IA;
        let t = nv_text::t;
        let mut v: Vec<String> = Vec::new();
        macro_rules! line {
            ($first:expr, $key:expr) => {{
                v = vec![$first.to_string()];
                if !$key.is_empty() {
                    v.push($key.to_string());
                }
            }};
        }
        match hit {
            Hit::Back => line!(t("importer.back"), ""),
            Hit::Close => line!(t("importer.close"), "Esc"),
            Hit::Tab(i) => {
                let tabs = [IA::TabScreen, IA::TabClipboard, IA::TabFiles, IA::TabDrive, IA::TabCamera];
                let h = self.keys.hint(tabs[i.min(4)]);
                line!(t(TAB_KEYS[i.min(4)]), &h)
            }
            Hit::ShotRegion => line!(t("importer.shot_region"), &self.keys.hint(IA::ShotRegion)),
            Hit::ShotFull => line!(t("importer.shot_full"), &self.keys.hint(IA::ShotFull)),
            Hit::ClipBtn => line!(t("importer.clipboard"), &self.keys.hint(IA::ImportClipboard)),
            Hit::StageSave => line!(t("importer.stage_save"), ""),
            Hit::StageSaveClear => line!(t("importer.stage_save_clear"), ""),
            Hit::StageNameMode => line!(t(if self.stage_name_original { "importer.stage_name_original" } else { "importer.stage_name_pattern" }), ""),
            Hit::StageClear => line!(t("importer.stage_clear"), ""),
            Hit::FileBtn => line!(t("importer.from_file"), &self.keys.hint(IA::ImportFile)),
            Hit::FolderBtn => line!(t("importer.from_folder"), ""),
            Hit::ScannerBtn => line!(t("importer.scanner"), ""),
            Hit::DriveRow(i) => {
                if let Some(d) = self.drives.get(i) {
                    let mut facts = t(d.kind_key()).to_string();
                    if let Some(g) = d.free_gb {
                        facts = format!("{} · {}", facts, nv_text::tf("importer.drive_free", &[&format!("{g:.0}")]));
                    }
                    facts = format!("{} · {}", facts, nv_text::tf("importer.drive_pictures", &[&d.pics]));
                    v = vec![d.root.display().to_string(), facts];
                }
            }
            Hit::DriveRefresh => line!(t("importer.drive_refresh"), ""),
            Hit::SrcBrowse | Hit::DestBrowse(_) | Hit::BrowseFolder | Hit::BrowseTether => line!(t("importer.browse"), ""),
            Hit::DriveAddDest => line!(t("transfer.add_location"), ""),
            Hit::DriveOrderCycle => {
                let k = match self.transfer_order {
                    importer::TransferOrder::Card => "transfer.order_card",
                    importer::TransferOrder::Name => "transfer.order_name",
                    importer::TransferOrder::Size => "transfer.order_size",
                    importer::TransferOrder::Type => "transfer.order_type",
                };
                line!(&nv_text::tf("transfer.order_label", &[&t(k)]), "");
            }
            Hit::DriveModeCycle => line!(&nv_text::tf("transfer.mode_label", &[&t(self.transfer_mode.key())]), ""),
            Hit::DriveBuild => line!(t("transfer.build"), &self.keys.hint(IA::PrimaryEnter)),
            Hit::DriveStart => line!(t(if self.plan.is_some() { "transfer.resume" } else { "transfer.start" }), &self.keys.hint(IA::PrimaryEnter)),
            Hit::DrivePause => line!(t("transfer.pause"), ""),
            Hit::DriveCancel => line!(t("transfer.cancel"), ""),
            Hit::DriveExport => line!(t("transfer.export"), ""),
            Hit::DriveOpenLogs => line!(t("transfer.open_logs"), ""),
            Hit::DriveOverwrite => line!(t(if self.overwrite { "transfer.overwrite_on" } else { "transfer.overwrite_off" }), ""),
            Hit::ChecklistFilter => {
                let names = ["transfer.rows_all", "transfer.rows_problem", "transfer.state_pending", "transfer.state_done", "transfer.rows_current"];
                line!(t(names[self.checklist_filter.min(4)]), "");
            }
            Hit::DestDrag(i) => v = vec![t("importer.tip_dest_grip").to_string(), nv_text::tf("transfer.dest_n", &[&(i + 1)])],
            Hit::DestExplorer(i) => {
                v = vec![t("importer.tip_dest_explorer").to_string()];
                if let Some(d) = self.dests.get(i) {
                    v.push(d.root().display().to_string());
                }
            }
            Hit::DestRemove(_) => line!(t("importer.tip_dest_remove"), ""),
            Hit::DestFilter(i) => {
                if let Some(d) = self.dests.get(i) {
                    line!(&nv_text::tf("importer.tip_dest_filter", &[&t(d.filter.key())]), "");
                }
            }
            Hit::DestToggle(_) => line!(t("importer.tip_dest_toggle"), ""),
            Hit::CamShoot => line!(t("importer.cam_shoot"), &self.keys.hint(IA::Shutter)),
            Hit::CamWatch => line!(t(if self.watch.is_some() { "importer.cam_stop" } else { "importer.cam_watch" }), ""),
            Hit::TetherField => v = vec![t("importer.tip_tether").to_string(), self.tether_ti.text()],
            Hit::FolderField => v = vec![t("importer.tip_folder_field").to_string(), self.folder_ti.text()],
            Hit::NameField => line!(t("importer.names_hint"), ""),
            Hit::QualityField => line!(t("importer.quality"), ""),
            Hit::After(i) => line!(t(AFTER_KEYS[i.min(2)]), ""),
            Hit::FormatCycle => {
                let label = importer::FORMATS[self.format_idx.min(importer::FORMATS.len() - 1)].1;
                v = vec![t("importer.format").to_string(), label.to_string()];
            }
            Hit::ToggleEdit => line!(t("importer.open_editor"), ""),
            Hit::ToggleRaw => line!(t("importer.raw_look"), ""),
            Hit::ShowFolder => line!(t("importer.show_folder"), ""),
            Hit::ToggleLeft => line!(t("importer.tip_panel_left"), &self.keys.hint(IA::ToggleLeftPanel)),
            Hit::ToggleRight => line!(t("importer.tip_panel_right"), &self.keys.hint(IA::ToggleRightPanel)),
            Hit::LiveBadge => line!(t("importer.back_live"), ""),
            Hit::FloatShutter | Hit::ShutterCard => {
                if self.folder_only() {
                    line!(t("importer.live_shoot_at_camera"), "")
                } else {
                    line!(t("importer.cam_shoot"), &self.keys.hint(IA::Shutter))
                }
            }
            Hit::CardHead(i) => v = vec![t(CARD_TITLES[i.min(9)]).to_string(), t("importer.tip_showhide").to_string()],
            Hit::ScopeBtn(i) => line!(t("importer.tip_scope"), ["HIST", "WAVE", "RGB", "VEC"].get(i).copied().unwrap_or("")),
            Hit::VcBtn(i) => {
                let keys = [
                    "importer.tip_vc_live",
                    "importer.tip_vc_rotl",
                    "importer.tip_vc_rotr",
                    "importer.tip_vc_fliph",
                    "importer.tip_vc_flipv",
                    "importer.tip_vc_fbigin",
                    "importer.tip_vc_fsmallin",
                    "importer.tip_vc_af",
                    "importer.tip_vc_fsmallout",
                    "importer.tip_vc_fbigout",
                    "importer.tip_vc_overlay",
                    "importer.tip_vc_shoot",
                ];
                let hint = match i {
                    0 => self.keys.hint(IA::LiveToggle),
                    5 => self.keys.hint(IA::FocusNearBig),
                    6 => self.keys.hint(IA::FocusNearSmall),
                    7 => self.keys.hint(IA::CentreAf),
                    8 => self.keys.hint(IA::FocusFarSmall),
                    9 => self.keys.hint(IA::FocusFarBig),
                    10 => self.keys.hint(IA::OverlayCycle),
                    11 => self.keys.hint(IA::Shutter),
                    _ => String::new(),
                };
                if i < keys.len() {
                    line!(t(keys[i]), &hint);
                }
            }
            Hit::CamCycle(_) => {
                v = vec![t("importer.tip_cam_cycle").to_string()];
                if let Some(n) = self.cam_names.get(self.cam_index) {
                    v.push(n.clone());
                }
            }
            Hit::CfgBtn(row, _) => {
                v = vec![t(CFG_ROWS[row.min(5)].1).to_string()];
                let cur = CFG_ROWS[row.min(5)].0;
                let val = self.cam_cfg.get(cur).map(|(c, _)| c.clone()).filter(|s| !s.is_empty()).unwrap_or_else(|| "\u{2014}".to_string());
                v.push(format!("{}: {}", t("importer.tip_cfg"), val));
            }
            Hit::ShootBtn(idx) => {
                let labels = ["importer.shoot_timer", "importer.shoot_burst", "importer.shoot_brackets", "importer.shoot_brstep", "importer.shoot_dest"];
                let vals = [self.timer_secs.to_string(), self.burst_count.to_string(), self.bracket_count.to_string(), self.bracket_step.to_string(), nv_text::t(self.cap_dest.key()).to_string()];
                let row = (idx / 2).min(4);
                v = vec![t(labels[row]).to_string(), format!("{}: {}", t("importer.tip_shoot_step"), vals[row])];
            }
            Hit::WinUsbBtn => v = vec![t("importer.winusb_driver").to_string(), t("importer.winusb_hint").to_string()],
            Hit::LeftHead(i) => v = vec![t(["importer.meta_editor", "importer.keywords", "importer.image_info"][i.min(2)]).to_string(), t("importer.tip_showhide").to_string()],
            Hit::MetaField(i) => {
                let labels = ["importer.meta_title", "importer.meta_desc", "importer.meta_creator", "importer.meta_copyright", "importer.keywords_ph"];
                v = vec![t(labels[i.min(4)]).to_string()];
            }
            Hit::MetaFromCam => line!(t("importer.from_camera"), ""),
            Hit::VideoCard => {
                if self.recording {
                    line!(t("importer.tip_video_stop"), &self.keys.hint(IA::RecordVideo))
                } else if self.uvc_active || self.gp_tool {
                    line!(t("importer.tip_video"), &self.keys.hint(IA::RecordVideo))
                } else {
                    v = vec![t("importer.tip_video").to_string(), t("importer.video_none").to_string()];
                }
            }
            Hit::FocusBtn(i) => {
                let keys = ["importer.tip_vc_fbigin", "importer.tip_vc_fsmallin", "importer.tip_vc_fsmallout", "importer.tip_vc_fbigout"];
                let acts = [IA::FocusNearBig, IA::FocusNearSmall, IA::FocusFarSmall, IA::FocusFarBig];
                let h = self.keys.hint(acts[i.min(3)]);
                line!(t(keys[i.min(3)]), &h);
            }
            Hit::GuideCycle => {
                let h = self.keys.hint(IA::GuideCycle);
                v = vec![t(self.guide.key()).to_string(), t("importer.guide_cycle_tip").to_string()];
                if !h.is_empty() {
                    v.push(h);
                }
            }
            Hit::GuideFlipH => line!(t("importer.guide_fliph"), &self.keys.hint(IA::GuideFlipH)),
            Hit::GuideFlipV => line!(t("importer.guide_flipv"), &self.keys.hint(IA::GuideFlipV)),
            Hit::ToggleUvc => line!(t("importer.tip_live_switch"), ""),
            Hit::UvcNext => {
                v = vec![t("importer.tip_uvc_next").to_string()];
                if let Some(n) = self.uvc_device.clone() {
                    v.push(n);
                }
            }
            Hit::ZoomOut => line!(t("importer.tip_zoom_out"), &self.keys.hint(IA::ZoomOut)),
            Hit::ZoomPct => line!(t("importer.tip_zoom_fit"), &self.keys.hint(IA::ZoomFit)),
            Hit::ZoomIn => line!(t("importer.tip_zoom_in"), &self.keys.hint(IA::ZoomIn)),
            Hit::Film(_) => {}
        }
        v
    }

    /// Draw the tooltip (the last thing in the frame, before the text flush). An associated
    /// function over disjoint fields, so `draw` can call it while holding the renderer borrow.
    fn draw_tip_box(r: &mut Renderer, text: &mut Text, tip: &Tip, w: f32, h: f32, d: f32) {
        let font = (12.0 * d).round() as i32;
        let lh = gfx::line_h(font);
        let tw = tip.lines.iter().map(|l| text.width(l, font)).max().unwrap_or(0) as f32 + 20.0 * d;
        let th = tip.lines.len() as f32 * lh + 12.0 * d;
        let mut x = tip.at.0 + 14.0 * d;
        let mut y = tip.at.1 + 20.0 * d;
        if x + tw > w - 4.0 * d {
            x = (w - tw - 4.0 * d).max(4.0 * d);
        }
        if y + th > h - 4.0 * d {
            y = (tip.at.1 - th - 8.0 * d).max(4.0 * d);
        }
        let rect = [x, y, x + tw, y + th];
        let _ = r.fill_rect([rect[0] + 2.0 * d, rect[1] + 3.0 * d, rect[2] + 2.0 * d, rect[3] + 3.0 * d], rgb(0x000000, 0.35));
        widgets::outline_rounded(r, rect, 7.0 * d, (1.0 * d).max(1.0), widgets::col(0x3A3A40), widgets::col(0x161618));
        for (i, l) in tip.lines.iter().enumerate() {
            let c = if i == 0 { widgets::col(widgets::TEXT_MAIN) } else { widgets::col(widgets::TEXT_DIM) };
            text.draw(r, l, font, rect[0] + 10.0 * d, rect[1] + 6.0 * d + i as f32 * lh, c);
        }
    }

    /// The F1 page's lines, wrapped to the window width.
    fn help_lines(text: &mut Text, w: f32, d: f32) -> Vec<String> {
        let font = (12.0 * d).round() as i32;
        let max_w = ((w * 0.72) as i32).min((640.0 * d) as i32).max((240.0 * d) as i32);
        let mut lines: Vec<String> = Vec::new();
        for seg in nv_text::t("importer.help").split('\n') {
            if seg.trim().is_empty() {
                lines.push(String::new());
            } else {
                lines.extend(wrap_all(text, seg, font, max_w));
            }
        }
        lines
    }

    /// The F1 page: the shortcuts, over the middle of the window (any key or click puts it away).
    fn draw_help_box(r: &mut Renderer, text: &mut Text, lines: &[String], w: f32, h: f32, d: f32) {
        let font = (12.0 * d).round() as i32;
        let lh = gfx::line_h(font);
        let tw = lines.iter().map(|l| text.width(l, font)).max().unwrap_or(0) as f32 + 32.0 * d;
        let th = lines.len() as f32 * lh + 28.0 * d;
        let x = ((w - tw) / 2.0).max(4.0 * d);
        let y = ((h - th) / 2.0).max(4.0 * d);
        let rect = [x, y, x + tw.min(w - 8.0 * d), y + th.min(h - 8.0 * d)];
        let _ = r.fill_rect([0.0, 0.0, w, h], rgb(0x000000, 0.45));
        let _ = r.fill_rect([rect[0] + 3.0 * d, rect[1] + 4.0 * d, rect[2] + 3.0 * d, rect[3] + 4.0 * d], rgb(0x000000, 0.4));
        widgets::outline_rounded(r, rect, 10.0 * d, (1.0 * d).max(1.0), widgets::col(0x3A3A40), widgets::col(0x141416));
        for (i, l) in lines.iter().enumerate() {
            let c = if i == 0 { widgets::col(widgets::TEXT_MAIN) } else { widgets::col(widgets::TEXT_DIM) };
            text.draw(r, l, font, rect[0] + 16.0 * d, rect[1] + 14.0 * d + i as f32 * lh, c);
        }
    }

    /// Switch the source tab (session-only, never persisted). Entering the Camera tab starts the WIA
    /// enumeration (once, or again while nothing was found), re-reads nothing else, and is always LIVE:
    /// the preview follows the watched folder's newest frame. Entering another tab follows the newest
    /// arrival again. The Camera tab then stays put: delivering a picture never switches it back.
    fn select_tab(&mut self, tab: SrcTab) {
        if self.active_tab == tab {
            if tab == SrcTab::Camera {
                self.ensure_cameras();
                self.ensure_cam_props();
                self.ensure_uvc();
                self.back_to_live();
            }
            return;
        }
        self.commit_field(true);
        self.active_tab = tab;
        if tab != SrcTab::Camera {
            self.stop_gp_recording();
            self.stop_uvc_stream();
        }
        self.preview_pin = None;
        self.follow_strip = true;
        let target = self.live_index();
        self.apply_selection(target);
        match tab {
            SrcTab::Clipboard => self.refresh_clip_status(true),
            SrcTab::Drive => self.ensure_drives(false),
            SrcTab::Camera => {
                self.ensure_cameras();
                self.ensure_cam_props();
                self.ensure_uvc();
                self.start_uvc_stream();
                self.refresh_cam_cfg();
            }
            _ => {}
        }
        invalidate(self.hwnd);
    }

    /// What the Clipboard tab says about the clipboard now, and whether it changed. Cheap by
    /// construction: the clipboard sequence number is one call with no open and no copy, the
    /// picture size comes from its header alone (never a decode), and a history read only
    /// starts when the sequence actually moved (forced on entering the tab).
    fn refresh_clip_status(&mut self, force: bool) {
        if !force && self.clip_checked.elapsed() < std::time::Duration::from_millis(700) {
            return;
        }
        let seq = capture::clipboard_sequence();
        if !force && seq != 0 && seq == self.clip_seq {
            self.clip_checked = std::time::Instant::now();
            return;
        }
        self.clip_checked = std::time::Instant::now();
        self.clip_seq = seq;
        if let Some((w, h)) = capture::clipboard_image_size(self.hwnd) {
            self.clip_status = ClipStatus::Image(w, h);
        } else {
            let files = capture::clipboard_files(self.hwnd).into_iter().filter(|p| p.is_file()).count();
            self.clip_status = if files > 0 {
                ClipStatus::Files(files)
            } else if nv_win::transfer::clipboard_has_content() {
                ClipStatus::Other
            } else {
                ClipStatus::None
            };
        }
        if self.active_tab == SrcTab::Clipboard {
            self.ensure_clip_history(false);
        }
    }

    fn clip_status_line(&self) -> String {
        match self.clip_status {
            ClipStatus::Image(w, h) => nv_text::tf("importer.clip_has", &[&w, &h]),
            ClipStatus::Files(n) => nv_text::tf("importer.clip_files", &[&n]),
            ClipStatus::Other => nv_text::t("importer.clip_other").to_string(),
            ClipStatus::None => nv_text::t("importer.clip_none").to_string(),
        }
    }

    /// Enumerate the cameras on a thread (WIA via `wia_list_script`, one `camera|name` line per
    /// camera, plus libgphoto2's `--auto-detect` when a gphoto2 tool is available — under a
    /// WinUSB driver WIA sees nothing while gphoto2 still enumerates the camera), so opening
    /// the Camera tab never waits. A finished empty result is retried on the next entry (a
    /// camera may have been plugged in meanwhile); a non-empty one is kept for the session.
    fn ensure_cameras(&mut self) {
        if self.cam_loading || (self.cam_loaded && !self.cam_names.is_empty()) {
            return;
        }
        self.cam_loading = true;
        self.cam_loaded = false;
        let (tx, wake) = (self.tx.clone(), self.wake.clone());
        std::thread::spawn(move || {
            use std::os::windows::process::CommandExt;
            let out = std::process::Command::new("powershell.exe")
                .args(["-NoProfile", "-STA", "-ExecutionPolicy", "Bypass", "-Command", importer::wia_list_script()])
                .creation_flags(0x0800_0000)
                .output()
                .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
                .unwrap_or_default();
            let mut names: Vec<(String, Option<String>)> = out
                .lines()
                .filter_map(|l| l.trim().split_once('|').filter(|(kind, _)| *kind == "camera").map(|(_, name)| (name.trim().to_string(), None)))
                .filter(|(n, _)| !n.is_empty())
                .collect();
            if let Some((exe, root)) = Self::gphoto2_exe() {
                let det = Self::gphoto2_cmd(&exe, &root, &["--auto-detect"], None).output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned() + &String::from_utf8_lossy(&o.stderr)).unwrap_or_default();
                for (n, p) in importer::parse_gphoto2_detect_ports(&det) {
                    if let Some(e) = names.iter_mut().find(|(x, _)| x.eq_ignore_ascii_case(&n)) {
                        if e.1.is_none() {
                            e.1 = Some(p);
                        }
                    } else {
                        names.push((n, Some(p)));
                    }
                }
            }
            let _ = tx.send(Msg::Cameras(names));
            wake();
        });
    }

    /// The newest picture a LIVE preview follows: in the Camera tab only camera pictures count
    /// (the watched folder's latest frame); elsewhere simply the newest arrival.
    fn live_index(&self) -> Option<usize> {
        if self.active_tab == SrcTab::Camera {
            self.session.iter().rposition(|it| it.source == Source::Camera)
        } else {
            self.session.len().checked_sub(1)
        }
    }

    fn is_live(&self) -> bool {
        self.active_tab == SrcTab::Camera && self.preview_pin.is_none()
    }

    fn is_still(&self) -> bool {
        self.active_tab == SrcTab::Camera && self.preview_pin.is_some()
    }

    /// Point the preview at `idx` (or nothing), dropping whatever it was showing.
    fn apply_selection(&mut self, idx: Option<usize>) {
        if self.selected != idx {
            self.selected = idx;
            self.preview_gen += 1;
            self.preview_loading = None;
            self.preview_ready = None;
            self.preview_uploaded = None;
            self.preview_failed = None;
            self.reset_zoom();
        }
        invalidate(self.hwnd);
    }

    fn reset_zoom(&mut self) {
        self.zoom_pct = None;
        self.pan = (0.0, 0.0);
        self.pan_drag = None;
    }

    /// The previewed picture's displayed size and its fit scale for the current layout.
    fn preview_disp(&self, l: &Layout) -> Option<((u32, u32), f32)> {
        let (dw, dh) = self.renderer.as_ref()?.image_size_of(ID_PREVIEW)?;
        if dw == 0 || dh == 0 {
            return None;
        }
        let inset = 12.0 * self.dpi;
        let aw = (l.preview[2] - l.preview[0] - 2.0 * inset).max(1.0);
        let ah = (l.preview[3] - l.preview[1] - 2.0 * inset).max(1.0);
        Some(((dw, dh), (aw / dw as f32).min(ah / dh as f32)))
    }

    fn clamp_pan(&mut self, l: &Layout, disp: (u32, u32), scale: f32) {
        let inset = 12.0 * self.dpi;
        let aw = (l.preview[2] - l.preview[0] - 2.0 * inset).max(1.0);
        let ah = (l.preview[3] - l.preview[1] - 2.0 * inset).max(1.0);
        let (w, h) = (disp.0 as f32 * scale, disp.1 as f32 * scale);
        if w <= aw && h <= ah {
            self.pan = (0.0, 0.0);
            return;
        }
        let bx = ((w + aw) / 2.0 - 24.0 * self.dpi).max(0.0);
        let by = ((h + ah) / 2.0 - 24.0 * self.dpi).max(0.0);
        self.pan.0 = self.pan.0.clamp(-bx, bx);
        self.pan.1 = self.pan.1.clamp(-by, by);
    }

    /// Set an absolute zoom percent, keeping the image point under `anchor` (client px) stationary
    /// when one is given (wheel / double-click), around the centre otherwise (the +/- buttons).
    fn set_zoom_pct(&mut self, pct: f32, anchor: Option<(f32, f32)>) {
        let l = self.layout();
        let Some(((dw, dh), fit)) = self.preview_disp(&l) else { return };
        if self.preview_uploaded != self.selected {
            return;
        }
        let old_scale = self.zoom_pct.map(|p| p / 100.0).unwrap_or(fit);
        let new_pct = pct.clamp(5.0, 800.0);
        let new_scale = new_pct / 100.0;
        if let Some((ax, ay)) = anchor {
            let pcx = (l.preview[0] + l.preview[2]) / 2.0;
            let pcy = (l.preview[1] + l.preview[3]) / 2.0;
            let px = (ax - (pcx + self.pan.0)) / old_scale;
            let py = (ay - (pcy + self.pan.1)) / old_scale;
            self.pan = (ax - px * new_scale - pcx, ay - py * new_scale - pcy);
        }
        self.zoom_pct = Some(new_pct);
        self.clamp_pan(&l, (dw, dh), new_scale);
        invalidate(self.hwnd);
    }

    fn zoom_step(&mut self, factor: f32, anchor: Option<(f32, f32)>) {
        let l = self.layout();
        let Some((_, fit)) = self.preview_disp(&l) else { return };
        let cur = self.zoom_pct.unwrap_or(fit * 100.0);
        self.set_zoom_pct(cur * factor, anchor);
    }

    /// Back to following new arrivals (LIVE in the Camera tab): the preview jumps to the live picture.
    fn back_to_live(&mut self) {
        self.preview_pin = None;
        self.follow_strip = true;
        let target = self.live_index();
        self.apply_selection(target);
    }

    /// Pin the preview on one still picture: new arrivals keep arriving (and fill the strip) but do
    /// not steal the preview. Outside the Camera tab the newest picture itself is not a pin.
    fn pin_to(&mut self, idx: usize) {
        if idx >= self.session.len() {
            return;
        }
        if self.active_tab == SrcTab::Camera {
            self.preview_pin = Some(idx);
        } else {
            let newest = self.session.len() - 1;
            self.preview_pin = if idx == newest { None } else { Some(idx) };
        }
        self.follow_strip = self.preview_pin.is_none();
        self.apply_selection(Some(idx));
    }

    /// A click on a film-strip thumbnail: pin that still (in the Camera tab clicking the pinned
    /// thumbnail again releases it back to LIVE).
    fn click_thumb(&mut self, idx: usize) {
        if self.overlay.is_some() {
            // Overlay mode: a film-strip click chooses the still ghosted over the live frame
            // instead of pinning the preview on it.
            self.overlay_still = Some(idx);
            invalidate(self.hwnd);
            return;
        }
        if self.active_tab == SrcTab::Camera && self.preview_pin == Some(idx) {
            self.back_to_live();
        } else {
            self.pin_to(idx);
        }
    }

    /// Enumerate the drives on a thread (labels, free space and a shallow picture count all
    /// touch the disk — a sleeping external disk or an empty card slot must never stall the
    /// window). Removable drives come first, then fixed ones that are not the system drive,
    /// then network, the system drive and optical ones. A finished list is kept for the
    /// session; `Refresh` asks again (a card may have been swapped meanwhile).
    fn ensure_drives(&mut self, force: bool) {
        if self.drives_loading || (self.drives_loaded && !force) {
            return;
        }
        self.drives_loading = true;
        self.drives_loaded = false;
        let (tx, wake) = (self.tx.clone(), self.wake.clone());
        std::thread::spawn(move || {
            use nv_win::files::DriveKind;
            let system = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into()).to_ascii_lowercase();
            let rank = |root: &Path, kind: DriveKind| -> u8 {
                let letter = root.to_string_lossy().to_ascii_lowercase();
                match kind {
                    DriveKind::Removable => 0,
                    DriveKind::Fixed if !letter.starts_with(&system) => 1,
                    DriveKind::Network => 2,
                    DriveKind::Fixed => 3,
                    DriveKind::Optical => 4,
                    DriveKind::Other => 5,
                }
            };
            let mut found: Vec<DriveInfo> = nv_win::files::drives()
                .into_iter()
                .map(|(root, kind)| {
                    let readable = root.is_dir();
                    DriveInfo {
                        pics: if readable { importer::drive_picture_files(&root, 1000).len() } else { 0 },
                        free_gb: nv_codecs::resources::free_disk(&root).map(|b| b as f32 / 1_000_000_000.0),
                        label: nv_win::files::volume_label(&root),
                        root,
                        kind,
                        readable,
                    }
                })
                .collect();
            found.sort_by_key(|d| (rank(&d.root, d.kind), d.root.clone()));
            let _ = tx.send(Msg::Drives(found));
            wake();
        });
        invalidate(self.hwnd);
    }

    /// The drive the SD / External tab acts on (the selected row, if any).
    fn selected_drive(&self) -> Option<DriveInfo> {
        self.drive_sel.and_then(|i| self.drives.get(i)).cloned()
    }

    // ---------------------------------------------------------------------------------------------- card-to-disk transfer
    //
    // The SD / External tab is a transfer planner, not a picture importer: pick the card, add
    // paste-to locations (each with its own filter), build a checklist, then let ROBOCOPY copy.
    // The checklist (`transfers\current-transfer.tsv`) is rewritten as files finish, so a pause,
    // a crash or a full disk keeps track of what is done and Resume continues from there. The
    // destinations / order / strategy persist apart from the shared settings in
    // `transfers\card-transfer.ini`.

    /// The transfer source: the folder typed/browsed in the source field when there is one
    /// (any folder — a drive root or a folder inside a drive), else the selected drive row.
    fn transfer_source(&self) -> Option<PathBuf> {
        let t = self.src_ti.text();
        let t = t.trim();
        if !t.is_empty() {
            return Some(PathBuf::from(t));
        }
        self.selected_drive().map(|d| d.root)
    }

    /// Point the source at `path` (typed, browsed, or a drive row clicked): the field shows
    /// it, the matching drive row (if the path is a drive root) becomes the selection, and
    /// the frozen plan no longer matches.
    fn set_source_path(&mut self, path: PathBuf) {
        self.src_ti = TextInput::new(&path.display().to_string());
        self.transfer_src_pref = Some(path.clone());
        self.drive_sel = self.drives.iter().position(|d| d.root == path);
        self.invalidate_plan();
        self.save_transfer_cfg();
    }

    /// Leaving the source field: take its text as the source (an emptied field goes back to
    /// the selected drive instead of meaning "nowhere").
    fn sync_source_from_field(&mut self) {
        let t = self.src_ti.text();
        let t = t.trim();
        if t.is_empty() {
            if let Some(d) = self.selected_drive() {
                self.src_ti = TextInput::new(&d.root.display().to_string());
            }
            return;
        }
        let path = PathBuf::from(t);
        if self.transfer_src_pref.as_ref() != Some(&path) || self.transfer_source().as_ref() != Some(&path) {
            self.set_source_path(path);
        }
    }

    /// Show the selected drive in the source field (drive row click, fresh enumeration).
    fn sync_src_field_from_selection(&mut self) {
        if let Some(d) = self.selected_drive() {
            self.src_ti = TextInput::new(&d.root.display().to_string());
        }
    }

    fn load_transfer_cfg(&mut self) {
        let dir = transfers_dir();
        let _ = std::fs::create_dir_all(&dir);
        let mut dests: Vec<DestCfg> = Vec::new();
        if let Ok(text) = std::fs::read_to_string(transfer_cfg_path()) {
            let mut by_index: std::collections::BTreeMap<usize, DestCfg> = std::collections::BTreeMap::new();
            for line in text.lines() {
                let Some((k, v)) = line.split_once('=') else { continue };
                match k {
                    "src" if !v.trim().is_empty() => self.transfer_src_pref = Some(PathBuf::from(v.trim())),
                    "order" => self.transfer_order = importer::TransferOrder::from_id(v.trim()),
                    "overwrite" => self.overwrite = v.trim() == "1",
                    "mode" => self.transfer_mode = TransferMode::from_id(v.trim()),
                    _ => {
                        // dest.<n>.<field>
                        let parts: Vec<&str> = k.split('.').collect();
                        if parts.len() == 3 && parts[0] == "dest" {
                            if let Ok(n) = parts[1].parse::<usize>() {
                                let d = by_index.entry(n).or_insert_with(|| DestCfg::new(""));
                                match parts[2] {
                                    "path" => d.path_ti = TextInput::new(v),
                                    "filter" => d.filter = DestFilter::from_id(v.trim()),
                                    "ext" => d.ext_ti = TextInput::new(v),
                                    "enabled" => d.enabled = v.trim() == "1",
                                    _ => {}
                                }
                            }
                        }
                    }
                }
            }
            dests = by_index.into_values().collect();
        }
        if dests.is_empty() {
            dests.push(DestCfg::new(""));
        }
        self.dests = dests;
        // A checklist left by an interrupted run is the plan to resume: take its destinations
        // back into the editors so there is only one truth, and offer Resume.
        if let Some((plan, order)) = read_checklist(&transfer_checklist_path()) {
            self.transfer_order = order;
            self.transfer_src_pref = Some(plan.source.clone());
            if !plan.dests.is_empty() {
                self.dests = plan
                    .dests
                    .iter()
                    .map(|d| {
                        let mut c = DestCfg::new(&d.root.display().to_string());
                        c.filter = d.filter;
                        c.ext_ti = TextInput::new(&d.exts.join(", "));
                        c.enabled = d.enabled;
                        c
                    })
                    .collect();
            }
            self.status_bottom = nv_text::t(if plan.is_complete() { "transfer.plan_ready" } else { "transfer.resumed_ready" }).to_string();
            self.plan = Some(plan);
        }
        if let Some(p) = &self.transfer_src_pref {
            self.src_ti = TextInput::new(&p.display().to_string());
        }
    }

    fn save_transfer_cfg(&self) {
        let mut s = String::new();
        let src = self.transfer_source().or_else(|| self.transfer_src_pref.clone());
        if let Some(p) = src {
            s.push_str(&format!("src={}\n", p.display()));
        }
        s.push_str(&format!("order={}\nmode={}\noverwrite={}\n", self.transfer_order.id(), self.transfer_mode.id(), if self.overwrite { 1 } else { 0 }));
        for (i, d) in self.dests.iter().enumerate() {
            s.push_str(&format!("dest.{i}.path={}\n", d.path_ti.text()));
            s.push_str(&format!("dest.{i}.filter={}\n", d.filter.id()));
            s.push_str(&format!("dest.{i}.ext={}\n", d.ext_ti.text()));
            s.push_str(&format!("dest.{i}.enabled={}\n", if d.enabled { 1 } else { 0 }));
        }
        let _ = write_text_atomic(&transfer_cfg_path(), &s);
    }

    /// Any edit to the source, a destination, a filter or the order unfreezes the plan: the
    /// checklist no longer matches the settings, so it must be built again before copying.
    fn invalidate_plan(&mut self) {
        if self.transfer_running {
            return;
        }
        if self.plan.is_some() {
            self.plan = None;
            self.checklist_scroll = 0.0;
            self.set_status(nv_text::t("transfer.config_changed"));
        }
    }

    fn checklist_text(&self) -> Option<String> {
        let plan = self.plan.as_ref()?;
        let mut s = String::new();
        s.push_str("# NuViewer card transfer checklist v1\n");
        s.push_str(&format!("# source\t{}\n", plan.source.display()));
        s.push_str(&format!("# created\t{}\n", plan.created));
        s.push_str(&format!("# order\t{}\n", self.transfer_order.id()));
        if let Some(w) = &plan.started_wall {
            s.push_str(&format!("# started\t{w}\n"));
        }
        if let Some(w) = &plan.finished_wall {
            s.push_str(&format!("# finished\t{w}\n"));
        }
        for (i, d) in plan.dests.iter().enumerate() {
            s.push_str(&format!(
                "# dest\t{}\t{}\t{}\t{}\t{}\n",
                i,
                if d.enabled { 1 } else { 0 },
                d.filter.id(),
                d.exts.join(","),
                d.root.display()
            ));
        }
        for f in &plan.folders {
            let mask: String = f.existed.iter().map(|b| if *b { '1' } else { '0' }).collect();
            s.push_str(&format!("# folder\t{mask}\t{}\n", f.rel));
        }
        for (di, dest) in plan.dests.iter().enumerate() {
            if !dest.enabled {
                continue;
            }
            for (ei, e) in plan.entries.iter().enumerate() {
                if !dest_takes(dest, e) {
                    continue;
                }
                let word = match plan.states[di][ei] {
                    CheckState::Pending => "PENDING",
                    CheckState::Done => "DONE",
                    CheckState::Failed => "FAILED",
                    CheckState::Conflict => "CONFLICT",
                };
                let fs = plan.file_start[di][ei].as_deref().unwrap_or("");
                let ff = plan.file_finish[di][ei].as_deref().unwrap_or("");
                s.push_str(&format!("{di}\t{word}\t{}\t{}\t{}\t{fs}\t{ff}\n", e.size, e.modified_secs, e.rel));
            }
        }
        Some(s)
    }

    /// Write the checklist file (throttled unless forced): this file is the crash/pause memory.
    fn write_checklist(&mut self, force: bool) {
        if self.plan.is_none() {
            return;
        }
        if !force && self.last_checklist_write.elapsed() < std::time::Duration::from_millis(1500) {
            return;
        }
        if let Some(text) = self.checklist_text() {
            let _ = write_text_atomic(&transfer_checklist_path(), &text);
            self.last_checklist_write = std::time::Instant::now();
        }
    }

    /// A finished transfer becomes history: move checklist + log into `transfers\history\`
    /// with a timestamp, so the current files start clean for the next card.
    fn archive_history(&self) {
        let hist = transfers_dir().join("history");
        if std::fs::create_dir_all(&hist).is_err() {
            return;
        }
        let stamp = stamp_file();
        let cur = transfer_checklist_path();
        if cur.is_file() {
            let _ = std::fs::rename(&cur, hist.join(format!("transfer-{stamp}.tsv"))).or_else(|_| std::fs::copy(&cur, hist.join(format!("transfer-{stamp}.tsv"))).map(|_| ()).map_err(|e| e));
            let _ = std::fs::remove_file(&cur);
        }
        let log = transfer_log_path();
        if log.is_file() {
            // Copied, not moved: the summary's log tail keeps showing this run until the
            // next checklist build truncates the current log.
            let _ = std::fs::copy(&log, hist.join(format!("transfer-{stamp}.log")));
        }
    }

    fn transfer_snapshot(&self) -> Vec<TransferDestCfg> {
        self.dests
            .iter()
            .map(|d| TransferDestCfg { root: d.root(), filter: d.filter, exts: d.exts(), enabled: d.enabled })
            .collect()
    }

    /// Freeze the current source + destinations + order into a checklist (the card is scanned
    /// on a thread; its files become the rows).
    fn build_transfer_plan(&mut self) {
        if self.transfer_running || self.plan_building {
            return;
        }
        let Some(source) = self.transfer_source() else {
            return self.set_status(nv_text::t("transfer.no_source"));
        };
        if !source.is_dir() {
            return self.set_status(nv_text::t("importer.drive_unreadable"));
        }
        let dests = self.transfer_snapshot();
        if !dests.iter().any(|d| d.enabled && !d.root.as_os_str().is_empty()) {
            return self.set_status(nv_text::t("transfer.no_dest"));
        }
        self.commit_field(false);
        self.save_transfer_cfg();
        self.plan_gen += 1;
        let gen = self.plan_gen;
        self.plan_building = true;
        self.set_status(nv_text::t("transfer.building"));
        let (tx, wake) = (self.tx.clone(), self.wake.clone());
        let order = self.transfer_order;
        let overwrite_at_build = self.overwrite;
        std::thread::spawn(move || {
            let files = importer::scan_card_files(&source, order);
            // Preflight each destination: an identical file there is already done (a
            // resumed copy), a different file at the same path is a conflict to surface
            // now — not a silent overwrite later.
            let initial: Vec<Vec<CheckState>> = dests
                .iter()
                .map(|d| {
                    files
                        .iter()
                        .map(|e| {
                            if !dest_takes(d, e) {
                                CheckState::Pending
                            } else if dest_matches(e, &d.root) {
                                CheckState::Done
                            } else if dest_exists_differs(e, &d.root) && !overwrite_at_build {
                                CheckState::Conflict
                            } else {
                                CheckState::Pending
                            }
                        })
                        .collect()
                })
                .collect();
            let folders: Vec<PlanFolder> = importer::scan_card_folders(&source)
                .into_iter()
                .map(|rel| PlanFolder {
                    existed: dests.iter().map(|d| d.root.join(&rel).is_dir()).collect(),
                    rel,
                })
                .collect();
            let _ = tx.send(Msg::TransferPlanBuilt { gen, source, dests, files, initial, folders });
            wake();
        });
        invalidate(self.hwnd);
    }

    /// Start (or resume) copying the frozen plan with ROBOCOPY on a worker thread.
    fn start_transfer(&mut self) {
        if self.transfer_running {
            if self.transfer_shared.as_ref().is_some_and(|s| s.pause.load(Ordering::Relaxed)) {
                self.resume_transfer();
            }
            return;
        }
        self.commit_field(false);
        let Some(plan) = self.plan.as_ref() else {
            let why = if self.transfer_source().is_none() {
                "transfer.no_source"
            } else if !self.dests.iter().any(|d| d.enabled && !d.path_ti.text().trim().is_empty()) {
                "transfer.no_dest"
            } else {
                "transfer.config_changed"
            };
            return self.set_status(nv_text::t(why));
        };
        if plan.is_complete() {
            return self.set_status(&nv_text::tf("transfer.done_all", &[&plan.total_done(), &plan.dests.iter().filter(|d| d.enabled).count()]));
        }
        if !plan.source.is_dir() {
            return self.set_status(nv_text::t("importer.drive_unreadable"));
        }
        for d in plan.dests.iter().filter(|d| d.enabled) {
            if d.root.as_os_str().is_empty() {
                return self.set_status(nv_text::t("transfer.no_dest"));
            }
            if std::fs::create_dir_all(&d.root).is_err() {
                return self.set_status(&nv_text::tf("importer.read_failed", &[&d.root.display()]));
            }
        }
        self.save_transfer_cfg();
        self.transfer_gen += 1;
        let gen = self.transfer_gen;
        let shared = Arc::new(TransferShared::new());
        self.transfer_shared = Some(shared.clone());
        self.transfer_running = true;
        let (job_source, job_dests, job_entries, job_states, done_n, total_n) = (plan.source.clone(), plan.dests.clone(), plan.entries.clone(), plan.states.clone(), plan.total_done(), plan.total_to_copy());
        if let Some(p) = self.plan.as_mut() {
            for s in p.run_states.iter_mut().filter(|s| **s != DestRunState::Done) {
                *s = DestRunState::Idle;
            }
            if p.started.is_none() {
                p.started = Some(std::time::Instant::now());
                p.started_wall = Some(now_stamp());
            }
            p.finished = None;
            p.finished_wall = None;
        }
        self.set_status(&nv_text::tf("transfer.running", &[&0, &done_n, &total_n]));
        let job = TransferJob {
            gen,
            source: job_source,
            dests: job_dests,
            entries: Arc::new(job_entries),
            states: Arc::new(job_states),
            overwrite: self.overwrite,
            mode: self.transfer_mode,
            order: self.transfer_order,
            shared,
            tx: self.tx.clone(),
            wake: self.wake.clone(),
            log_path: transfer_log_path(),
        };
        std::thread::spawn(move || run_transfer_job(&job));
        // Heartbeat for the elapsed/ETA clocks (they are computed from the wall clock at
        // draw time, so this only repaints).
        let (tick_shared, tick_tx, tick_wake) = (self.transfer_shared.clone().unwrap(), self.tx.clone(), self.wake.clone());
        std::thread::spawn(move || {
            while !tick_shared.done.load(Ordering::Relaxed) {
                std::thread::sleep(std::time::Duration::from_millis(500));
                if tick_shared.done.load(Ordering::Relaxed) {
                    break;
                }
                let _ = tick_tx.send(Msg::TransferTick { gen });
                tick_wake();
            }
        });
        invalidate(self.hwnd);
    }

    fn pause_transfer(&mut self) {
        if let Some(s) = &self.transfer_shared {
            s.pause.store(true, Ordering::Relaxed);
            s.kill_children();
        }
        if let Some(p) = self.plan.as_mut() {
            if p.pause_since.is_none() && p.started.is_some() {
                p.pause_since = Some(std::time::Instant::now());
            }
        }
        self.set_status(nv_text::t("transfer.paused_run"));
    }

    fn resume_transfer(&mut self) {
        if let Some(s) = &self.transfer_shared {
            s.pause.store(false, Ordering::Relaxed);
        }
        if let Some(p) = self.plan.as_mut() {
            if let Some(since) = p.pause_since.take() {
                p.paused_total += std::time::Instant::now().saturating_duration_since(since);
            }
        }
        invalidate(self.hwnd);
    }

    fn toggle_pause_transfer(&mut self) {
        let paused = self.transfer_shared.as_ref().is_some_and(|s| s.pause.load(Ordering::Relaxed));
        if paused {
            self.resume_transfer();
        } else {
            self.pause_transfer();
        }
    }

    fn cancel_transfer(&mut self) {
        if let Some(s) = &self.transfer_shared {
            s.stop.store(true, Ordering::Relaxed);
            s.pause.store(false, Ordering::Relaxed);
            s.kill_children();
        }
    }

    /// Refresh the cached last log lines for the summary panel (only re-reads when the log
    /// file changed size or time; reads at most the last 64 KB).
    fn refresh_log_tail(&mut self) {
        if self.active_tab != SrcTab::Drive {
            return;
        }
        let path = transfer_log_path();
        let Ok(md) = std::fs::metadata(&path) else {
            if !self.log_tail.is_empty() {
                self.log_tail.clear();
                self.log_tail_key = (0, 0);
            }
            return;
        };
        let modified = md.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64).unwrap_or(0);
        let key = (md.len(), modified);
        if key == self.log_tail_key {
            return;
        }
        self.log_tail_key = key;
        use std::io::{Read, Seek, SeekFrom};
        let Ok(mut f) = std::fs::File::open(&path) else { return };
        let start = md.len().saturating_sub(65_536);
        if f.seek(SeekFrom::Start(start)).is_err() {
            return;
        }
        let mut buf = Vec::new();
        if f.read_to_end(&mut buf).is_err() {
            return;
        }
        let text = String::from_utf8_lossy(&buf);
        let mut lines: Vec<String> = text.lines().skip(if start > 0 { 1 } else { 0 }).map(|s| s.to_string()).collect();
        if lines.len() > 16 {
            lines.drain(..lines.len() - 16);
        }
        self.log_tail = lines;
    }

    /// Export the checklist and the log to a folder of the user's choice (for checking a job
    /// afterwards, or when something went wrong).
    fn export_transfer(&mut self) {
        let Some(folder) = nv_win::shell::pick_folder(self.hwnd, nv_text::t("transfer.export"), Some(&transfers_dir())) else { return };
        let stamp = stamp_file();
        let mut wrote = String::new();
        if let Some(text) = self.checklist_text() {
            let p = folder.join(format!("card-transfer-{stamp}.tsv"));
            if write_text_atomic(&p, &text).is_ok() {
                wrote = p.display().to_string();
            }
        }
        let log = transfer_log_path();
        if log.is_file() {
            let p = folder.join(format!("card-transfer-{stamp}.log"));
            if std::fs::copy(&log, &p).is_ok() && wrote.is_empty() {
                wrote = p.display().to_string();
            }
        }
        if wrote.is_empty() {
            self.set_status(nv_text::t("importer.no_pictures"));
        } else {
            self.set_status(&wrote);
        }
    }

    /// Ask the first WIA camera what it reports about exposure, on a thread. Retried on a later
    /// visit to the Camera tab while it still said nothing (a camera may have appeared meanwhile).
    fn ensure_cam_props(&mut self) {
        if self.cam_props_loading || self.cam_values.any() {
            return;
        }
        self.cam_props_loading = true;
        let (tx, wake) = (self.tx.clone(), self.wake.clone());
        std::thread::spawn(move || {
            use std::os::windows::process::CommandExt;
            let script = "$ErrorActionPreference='SilentlyContinue'\n$mgr = New-Object -ComObject WIA.DeviceManager\n$info = $mgr.DeviceInfos | Where-Object { $_.Type -eq 2 } | Select-Object -First 1\nif ($info -eq $null) { exit 0 }\n$dev = $info.Connect()\nforeach ($p in $dev.Properties) { Write-Output ($p.Name + '|' + $p.Value) }\nforeach ($it in $dev.Items) { foreach ($p in $it.Properties) { Write-Output ('item:' + $p.Name + '|' + $p.Value) } }\n";
            let out = std::process::Command::new("powershell.exe")
                .args(["-NoProfile", "-STA", "-ExecutionPolicy", "Bypass", "-Command", script])
                .creation_flags(0x0800_0000)
                .output()
                .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
                .unwrap_or_default();
            let _ = tx.send(Msg::CamProps(parse_cam_props(&out)));
            wake();
        });
    }

    /// Enumerate Media Foundation video capture devices on a thread (once; the result is kept).
    /// A machine without a capture device simply gets an empty list back.
    fn ensure_uvc(&mut self) {
        if self.uvc_enumerated || self.uvc_loading {
            return;
        }
        self.uvc_loading = true;
        let (tx, wake) = (self.tx.clone(), self.wake.clone());
        std::thread::spawn(move || {
            let names = uvc_enumerate_names();
            let _ = tx.send(Msg::UvcDevices(names));
            wake();
        });
    }

    /// Start streaming the first UVC device on its capture thread (already running: nothing).
    /// Frames arrive as `Msg::UvcFrame` (throttled in the thread); the thread also keeps the
    /// latest full frame here for the shutter.
    fn start_uvc_stream(&mut self) {
        if self.uvc_active || !self.uvc_enabled || self.uvc_devices.is_empty() {
            return;
        }
        self.uvc_index = self.uvc_index.min(self.uvc_devices.len() - 1);
        let index = self.uvc_index;
        self.uvc_active = true;
        self.uvc_ready = false;
        self.uvc_device = self.uvc_devices.get(index).cloned();
        self.uvc_latest = Arc::new(std::sync::Mutex::new(None));
        self.uvc_focus = Arc::new(std::sync::Mutex::new(FocusShared::default()));
        self.uvc_rec = Arc::new(std::sync::Mutex::new(RecShared::default()));
        let stop = Arc::new(AtomicBool::new(false));
        self.uvc_stop = Some(stop.clone());
        let latest = self.uvc_latest.clone();
        let focus = self.uvc_focus.clone();
        let rec = self.uvc_rec.clone();
        let (tx, wake) = (self.tx.clone(), self.wake.clone());
        std::thread::spawn(move || {
            uvc_capture_loop(tx.clone(), wake.clone(), latest, stop, index, focus, rec);
            let _ = tx.send(Msg::UvcStopped);
            wake();
        });
    }

    /// Ask the capture thread to stop (it is never joined: a blocked read must not hang closing).
    fn stop_uvc_stream(&mut self) {
        if let Some(stop) = self.uvc_stop.take() {
            stop.store(true, Ordering::Relaxed);
        }
        self.uvc_active = false;
        self.uvc_ready = false;
        self.live_hist = None;
    }

    /// The preview is showing the UVC stream (Camera tab, not pinned on a still, frame uploaded).
    fn is_uvc_live(&self) -> bool {
        self.active_tab == SrcTab::Camera && self.preview_pin.is_none() && self.uvc_active && self.uvc_ready
    }

    /// Only the watched folder feeds the preview: a watch is running, the finished WIA enumeration
    /// found no camera to shoot with, and no UVC stream is up, so the shutter lives on the camera.
    fn folder_only(&self) -> bool {
        self.watch.is_some() && self.cam_loaded && self.cam_names.is_empty() && !self.uvc_active
    }

    /// Write the metadata editor's fields and keywords into a saved file (shell property
    /// system, so formats with a property handler carry them: JPEG/TIFF and a few more).
    fn apply_meta(&self, path: &Path) {
        use nv_win::props::Field as Pf;
        for (f, v) in [
            (Pf::Title, self.meta_title_ti.text()),
            (Pf::Comment, self.meta_desc_ti.text()),
            (Pf::Author, self.meta_creator_ti.text()),
            (Pf::Copyright, self.meta_copyright_ti.text()),
        ] {
            let v = v.trim();
            if !v.is_empty() {
                let _ = nv_win::props::write(path, f, v);
            }
        }
        let kw = self.keywords_ti.text().replace(',', ";");
        let kw = kw.trim().trim_matches(';').trim();
        if !kw.is_empty() {
            let _ = nv_win::props::write(path, Pf::Keywords, kw);
        }
    }

    /// EXIF/file rows for the selected picture (Image information section), cached by file.
    fn image_info_rows(&mut self) -> Vec<(String, String)> {
        let Some(path) = self.selected_saved_path() else { return Vec::new() };
        let meta = std::fs::metadata(&path).ok();
        let len = meta.as_ref().map(|m| m.len()).unwrap_or(0);
        let mtime = meta.and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::SystemTime::UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64).unwrap_or(0);
        if let Some((p, l, t, rows)) = &self.info_cache {
            if *p == path && *l == len && *t == mtime {
                return rows.clone();
            }
        }
        let rows = nv_codecs::metadata::describe(&path, utc());
        self.info_cache = Some((path, len, mtime, rows.clone()));
        rows
    }

    /// Labels for the camera view control bar (between the preview and the film strip):
    /// live view, rotate -/+90, flips, focus steps, autofocus, overlay cycle, shoot.
    fn vc_labels(&self) -> Vec<String> {
        let ovl = match self.overlay {
            Some((m, c)) => format!("{}x{}", m.label(), c),
            None => "OVL".to_string(),
        };
        vec![
            "LIVE".to_string(),
            "-90".to_string(),
            "+90".to_string(),
            "FH".to_string(),
            "FV".to_string(),
            "\u{00AB}\u{00AB}".to_string(),
            "\u{00AB}".to_string(),
            "AF".to_string(),
            "\u{00BB}".to_string(),
            "\u{00BB}\u{00BB}".to_string(),
            ovl,
            "SHOOT".to_string(),
        ]
    }

    /// A view transform changed: the still preview must be re-uploaded through the new transform.
    fn transforms_changed(&mut self) {
        self.preview_uploaded = None;
        self.preview_ready = None;
        self.preview_gen += 1;
        self.scope_cache = None;
        invalidate(self.hwnd);
    }

    /// One camera view control bar button.
    fn vc_press(&mut self, i: usize) {
        match i {
            0 => {
                self.gp_live_req = !self.gp_live_req;
                if self.gp_live_req {
                    if self.gp_send(GpCmd::Live(true)) {
                        self.gp_ready = false;
                        self.refresh_cam_cfg();
                    } else {
                        self.gp_live_req = false;
                    }
                } else {
                    self.gp_send(GpCmd::Live(false));
                    self.gp_ready = false;
                }
                invalidate(self.hwnd);
            }
            1 => {
                self.view_rot = (self.view_rot + 3) % 4;
                self.transforms_changed();
            }
            2 => {
                self.view_rot = (self.view_rot + 1) % 4;
                self.transforms_changed();
            }
            3 => {
                self.view_fliph = !self.view_fliph;
                self.transforms_changed();
            }
            4 => {
                self.view_flipv = !self.view_flipv;
                self.transforms_changed();
            }
            5 => {
                self.gp_send(GpCmd::FocusStep(-2));
            }
            6 => {
                self.gp_send(GpCmd::FocusStep(-1));
            }
            7 => {
                self.gp_send(GpCmd::AutoFocus);
            }
            8 => {
                self.gp_send(GpCmd::FocusStep(1));
            }
            9 => {
                self.gp_send(GpCmd::FocusStep(2));
            }
            10 => {
                self.overlay = match self.overlay {
                    None => Some(OverlayMode::CYCLE[0]),
                    Some(cur) => {
                        let idx = OverlayMode::CYCLE.iter().position(|x| *x == cur).unwrap_or(OverlayMode::CYCLE.len() - 1);
                        if idx + 1 < OverlayMode::CYCLE.len() { Some(OverlayMode::CYCLE[idx + 1]) } else { None }
                    }
                };
                if self.overlay.is_some() && self.overlay_still.is_none() {
                    self.overlay_still = self.live_index().or(self.selected);
                }
                invalidate(self.hwnd);
            }
            11 => self.press_shutter(),
            _ => {}
        }
    }

    /// The shutter (the Camera tab's shoot button, the card's big circle, and the floating one when
    /// the right panel is collapsed): with a UVC stream up it grabs the latest frame as a still into
    /// the strip; a WIA camera shoots as before; folder-only it cannot be pressed from here, and
    /// says so instead of failing silently.
    fn press_shutter(&mut self) {
        if self.gp_live_req {
            // Live view (gphoto2) is up: shoot through the worker (burst/timer applied there).
            let bracket = if self.bracket_count >= 3 { Some((self.bracket_count, self.bracket_step)) } else { None };
            if self.gp_send(GpCmd::Shoot { burst: self.burst_count, delay_ms: self.timer_secs.saturating_mul(1000), bracket, dest: self.cap_dest.to_core() }) {
                self.set_status(nv_text::t("importer.cam_working"));
            }
            return;
        }
        if self.uvc_active {
            let shot = self.uvc_latest.lock().ok().and_then(|g| g.as_ref().map(|s| Shot { width: s.width, height: s.height, rgba: s.rgba.clone() }));
            return match shot {
                Some(s) => self.deliver(Source::Camera, vec![Incoming::Pixels(s)]),
                None => self.set_status(nv_text::t("importer.cam_working")),
            };
        }
        if self.folder_only() {
            self.set_status(nv_text::t("importer.live_shoot_at_camera"));
            return;
        }
        self.scan(true);
    }

    /// Example of the next saved file's name (Naming card): the current pattern at the current time,
    /// de-duplicated in the output folder exactly as the saver would. Cached per (pattern, format,
    /// folder, minute) so a frame never re-derives it.
    fn next_name_example(&mut self) -> String {
        let prefs = self.prefs_of();
        let dir = importer::folder_for(&prefs, self.pictures.clone());
        let ext = if prefs.import_format == "same" { "png".to_string() } else { prefs.import_format.clone() };
        let unix = nv_core::batch::unix_of(std::time::SystemTime::now());
        let key = format!("{}|{}|{}|{}", prefs.import_name, ext, dir.display(), unix / 60);
        if let Some((k, v)) = &self.next_name_cache {
            if *k == key {
                return v.clone();
            }
        }
        let name = importer::file_name(&prefs.import_name, Source::Camera.name(), unix, utc(), 1, &ext);
        let unique = nv_core::fileops::unique_path(&dir, std::ffi::OsStr::new(&name));
        let value = unique.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or(name);
        self.next_name_cache = Some((key, value.clone()));
        value
    }

    /// Free space on the output folder's drive, in GB (Location card), cached per folder. A drive
    /// that cannot be asked shows the dash, never a guessed number.
    fn free_space_line(&mut self) -> String {
        let folder = self.folder_ti.text();
        if let Some((k, v)) = &self.free_cache {
            if *k == folder {
                return v.clone();
            }
        }
        let value = match nv_codecs::resources::free_disk(Path::new(folder.trim())) {
            Some(bytes) => nv_text::tf("importer.free_space", &[&format!("{:.1}", bytes as f64 / 1_000_000_000.0)]),
            None => "\u{2014}".to_string(),
        };
        self.free_cache = Some((folder, value.clone()));
        value
    }

    fn push_session(&mut self, source: Source, label: String, width: u32, height: u32, saved_path: Option<PathBuf>, thumb: Thumb) {
        self.session.push(SessionItem { source, label, time: now_time(), width, height, saved_path, thumb, ram_bytes: None, src_path: None, orig_name: String::new(), kept: false });
        if self.preview_pin.is_none() {
            // Following: in the Camera tab only a camera arrival becomes the new LIVE frame (the
            // preview tracks the watched folder at once); elsewhere every arrival is followed.
            self.follow_strip = true;
            if self.active_tab != SrcTab::Camera || source == Source::Camera {
                let idx = self.session.len() - 1;
                self.apply_selection(Some(idx));
            }
        }
    }

    fn thumb_id(idx: usize) -> u64 {
        THUMB_ID_BASE + idx as u64
    }

    /// Thumbnails for the slots on screen, made on demand and kept only for the visible range (the GPU cache
    /// is bounded by what the strip shows): a saved file through `decode_for_thumbnail` shrunk to the slot,
    /// floating pixels from the small copy kept in the session. A picture that will not decode is remembered
    /// so it is not retried every frame.
    fn ensure_thumbs(&mut self, slots: &[(usize, [f32; 4])]) {
        if self.renderer.is_none() {
            return;
        }
        let edge = slots.first().map(|(_, r)| (((r[2] - r[0]) * 2.0).ceil() as u32).max(96)).unwrap_or(220);
        let mut made: Vec<(usize, nv_codecs::Image)> = Vec::new();
        for &(idx, _) in slots {
            let has = self.renderer.as_ref().is_some_and(|r| r.has_thumb(Self::thumb_id(idx)));
            if has || self.thumb_failed.contains(&idx) {
                continue;
            }
            let Some(thumb) = self.session.get(idx).map(|it| it.thumb.clone()) else { continue };
            let img = match thumb {
                Thumb::Path(path) => nv_codecs::decode_for_thumbnail(&path).ok().map(|full| {
                    let mut small = nv_codecs::downscale(&full, edge).finish_for_thumb();
                    small.srgb_to_output();
                    small
                }),
                Thumb::Pixels(pixels) => {
                    let long = pixels.w.max(pixels.h);
                    let p = if long > edge && long > 0 {
                        let s = edge as f32 / long as f32;
                        let small = resize(&pixels, ((pixels.w as f32 * s).round() as u32).max(1), ((pixels.h as f32 * s).round() as u32).max(1), Algo::Area);
                        small
                    } else {
                        (*pixels).clone()
                    };
                    let mut img = nv_codecs::Image::new(p.w, p.h, p.rgba);
                    img.srgb_to_output();
                    Some(img)
                }
            };
            match img {
                Some(img) => made.push((idx, img)),
                None => {
                    self.thumb_failed.insert(idx);
                }
            }
        }
        if let Some(r) = self.renderer.as_mut() {
            for (idx, img) in &made {
                if r.upload_thumb(Self::thumb_id(*idx), img).is_err() {
                    // Marked failed below, once the renderer borrow ends.
                    self.thumb_failed.insert(*idx);
                }
            }
            match (slots.first(), slots.last()) {
                (Some((first, _)), Some((last, _))) => {
                    let (lo, hi) = (*first, *last);
                    r.retain_thumbs(|id| {
                        let i = id.wrapping_sub(THUMB_ID_BASE);
                        id >= THUMB_ID_BASE && (i as usize) >= lo && (i as usize) <= hi
                    });
                }
                _ => r.retain_thumbs(|_| false),
            }
        }
    }

    fn selected_saved_path(&self) -> Option<PathBuf> {
        self.selected.and_then(|i| self.session.get(i)).and_then(item_file)
    }

    /// The files the picture commands work on: the selected picture's file, else every file saved this session.
    fn action_files(&self) -> Vec<PathBuf> {
        if let Some(p) = self.selected_saved_path() {
            return vec![p];
        }
        self.session.iter().filter_map(item_file).collect()
    }

    /// What a right-click on picture `idx` (or on the preview, `None` = the selected one) acts on:
    /// that picture's file when it has one, else every file saved this session.
    fn ctx_files(&self, idx: Option<usize>) -> Vec<PathBuf> {
        if let Some(p) = idx.and_then(|i| self.session.get(i)).and_then(item_file) {
            return vec![p];
        }
        if idx.is_none() {
            return self.action_files();
        }
        self.session.iter().filter_map(item_file).collect()
    }

    fn extract_frames_of(&mut self, files: Vec<PathBuf>) {
        if files.is_empty() {
            return nv_win::shell::message(nv_text::t("importer.no_pictures"));
        }
        let opts = nv_core::frames::Options::from_prefs(&Settings::load().more);
        if let Some(results) = nv_win::progress::run(nv_text::t("importer.frames"), "", move |cancel, report| {
            nv_core::frames::extract_many(&files, &opts, cancel, &mut |i, n, name, done, total| {
                report.set(done, total);
                report.line(&if n > 1 { format!("{name}   ({} of {n})", i + 1) } else { name.to_string() });
            })
        }) {
            nv_win::shell::message(&nv_core::frames::summary_many(&results));
        }
    }

    /// Write a RAM-held item to a temp file when a command needs a real path (open, edit,
    /// share, show in Explorer): the only disk touch a history item ever gets before saving,
    /// and only on that command. The file then serves as the item's source path.
    fn materialize(&mut self, idx: usize) -> Option<PathBuf> {
        if let Some(p) = self.session.get(idx).and_then(item_file).filter(|p| p.is_file()) {
            return Some(p);
        }
        let (bytes, name) = {
            let it = self.session.get(idx)?;
            (it.ram_bytes.clone()?, if it.orig_name.is_empty() { "picture.png".to_string() } else { it.orig_name.clone() })
        };
        let dir = std::env::temp_dir().join("NuViewer").join("importer-ram");
        std::fs::create_dir_all(&dir).ok()?;
        let dst = nv_core::fileops::unique_path(&dir, std::ffi::OsStr::new(&name));
        std::fs::write(&dst, &bytes).ok()?;
        if let Some(it) = self.session.get_mut(idx) {
            it.src_path = Some(dst.clone());
        }
        Some(dst)
    }

    /// Copy a picture to the clipboard: decoded from its file (saved destination or the real
    /// file it points at) when it has one, else from the bytes held in RAM, else the pixels
    /// it arrived as (the small copy kept for the preview).
    fn copy_picture(&mut self, idx: usize) {
        let Some(item) = self.session.get(idx) else { return };
        let shot = if let Some(p) = item_file(item).filter(|p| p.is_file()) {
            match nv_codecs::decode_file_first_frame(&p).map(|im| im.finish_for_cpu()) {
                Ok(img) => Some(Shot { width: img.width, height: img.height, rgba: img.rgba }),
                Err(_) => None,
            }
        } else if let Some(bytes) = &item.ram_bytes {
            let ext = Path::new(&item.orig_name).extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_else(|| "png".into());
            nv_codecs::decode_bytes_hint(bytes, &ext).ok().map(|im| {
                let im = im.finish_for_cpu();
                Shot { width: im.width, height: im.height, rgba: im.rgba }
            })
        } else {
            match &item.thumb {
                Thumb::Pixels(p) => Some(Shot { width: p.w, height: p.h, rgba: p.rgba.clone() }),
                Thumb::Path(_) => None,
            }
        };
        match shot {
            Some(s) => match capture::clipboard_set_image(self.hwnd, &s) {
                Ok(()) => self.set_status(nv_text::t("importer.on_clipboard")),
                Err(e) => self.set_status(&nv_codecs::errors::tag(7006, &e)),
            },
            None => self.set_status(nv_text::t("importer.cant_read")),
        }
    }

    /// The right-click menu on a thumbnail or on the preview (client `x`, `y`): the same entries both
    /// ways, acting on the clicked picture (or the previewed one). Entries that cannot act on that
    /// picture are shown dimmed, never hidden.
    fn context_menu(&mut self, x: i32, y: i32) {
        let l = self.layout();
        let (fx, fy) = (x as f32, y as f32);
        let ctx: Option<usize> = match l.film_slots.iter().find(|(_, r)| gfx::contains(*r, fx, fy)) {
            Some((i, _)) => Some(*i),
            None if gfx::contains(l.preview, fx, fy) => self.selected,
            None => return,
        };
        let item = ctx.and_then(|i| self.session.get(i));
        let has_file = item.is_some_and(|it| item_file(it).is_some_and(|p| p.is_file()) || it.ram_bytes.is_some());
        let files = self.ctx_files(ctx);
        let any_files = !files.is_empty();
        let has_pic = item.is_some();
        let is_ram = item.is_some_and(is_ram_item);
        let prev_ok = ctx.is_some_and(|i| i > 0);
        let next_ok = ctx.is_some_and(|i| i + 1 < self.session.len());
        let live_ok = self.is_still();
        use nv_win::menu::Entry as Item;
        let keep_label = if item.is_some_and(|it| it.kept) { nv_text::t("importer.stage_unkeep") } else { nv_text::t("importer.stage_keep") };
        let menu = vec![
            Item::item(1, nv_text::t("importer.open_viewer")).enabled(has_file),
            Item::item(2, "Edit in NuEditor").enabled(has_file),
            Item::item(3, nv_text::t("importer.share")).enabled(any_files),
            Item::item(4, nv_text::t("importer.frames")).enabled(any_files),
            Item::Separator,
            Item::item(5, "Copy picture").enabled(has_pic),
            Item::item(6, "Copy file path").enabled(has_file),
            Item::item(7, "Show in Explorer").enabled(has_file),
            Item::Separator,
            Item::item(11, keep_label).enabled(is_ram),
            Item::item(12, nv_text::t("importer.stage_remove")).enabled(has_pic),
            Item::Separator,
            Item::item(8, "Previous picture").enabled(prev_ok),
            Item::item(9, "Next picture").enabled(next_ok),
            Item::item(10, nv_text::t("importer.back_live")).enabled(live_ok),
        ];
        let Some(choice) = nv_win::menu::popup(self.hwnd, x, y, &menu) else { return };
        match choice {
            1 => match ctx.and_then(|i| self.materialize(i)).filter(|p| p.is_file()) {
                Some(p) => open_in_viewer(&p),
                None => self.set_status(nv_text::t("importer.no_file")),
            },
            2 => {
                if let Some(p) = ctx.and_then(|i| self.materialize(i).filter(|p| p.is_file())) {
                    open_in_editor(&p, None);
                }
            }
            3 => {
                if let Err(e) = nv_win::share::share_files(self.hwnd, &files) {
                    nv_win::shell::message(&e);
                }
            }
            4 => self.extract_frames_of(files),
            5 => {
                if let Some(i) = ctx {
                    self.copy_picture(i);
                }
            }
            6 => {
                if let Some(p) = ctx.and_then(|i| self.materialize(i).filter(|p| p.is_file())) {
                    match nv_win::shell::clipboard_copy_text(self.hwnd, &p.display().to_string()) {
                        Ok(()) => self.set_status(nv_text::t("importer.copied_path")),
                        Err(e) => self.set_status(&nv_codecs::errors::tag(7006, &e)),
                    }
                }
            }
            7 => {
                if let Some(p) = ctx.and_then(|i| self.materialize(i).filter(|p| p.is_file())) {
                    nv_win::shell::reveal_in_explorer(&p);
                }
            }
            8 => {
                if let Some(i) = ctx.filter(|_| prev_ok) {
                    self.strip_scroll = self.layout().film_scroll;
                    self.pin_to(i - 1);
                }
            }
            9 => {
                if let Some(i) = ctx.filter(|_| next_ok) {
                    self.strip_scroll = self.layout().film_scroll;
                    self.pin_to(i + 1);
                }
            }
            10 => self.back_to_live(),
            11 => {
                if let Some(i) = ctx {
                    self.toggle_keep(i);
                }
            }
            12 => {
                if let Some(i) = ctx {
                    self.remove_session_item(i);
                }
            }
            _ => {}
        }
        invalidate(self.hwnd);
    }

    // ---------------------------------------------------------------------------------------------- preview

    /// Make sure the selected picture's preview is on its way / on the GPU. Called at the top of every frame;
    /// for a saved file the decode runs on a thread (`Msg::Preview`), for pixels it arrived as the small copy
    /// kept in the session is uploaded straight away.
    fn ensure_preview(&mut self) {
        let Some(idx) = self.selected else { return };
        if self.preview_uploaded == Some(idx) || self.preview_failed == Some(idx) {
            return;
        }
        if matches!(self.preview_ready, Some((i, _)) if i == idx) {
            if self.renderer.is_none() {
                return; // the GPU is not up yet; the next frame retries
            }
            let (_, image) = self.preview_ready.take().unwrap();
            self.upload_preview(idx, image);
            return;
        }
        let Some(thumb) = self.session.get(idx).map(|it| it.thumb.clone()) else { return };
        match thumb {
            Thumb::Pixels(pixels) => {
                if self.renderer.is_some() {
                    self.upload_preview(idx, nv_codecs::Image::new(pixels.w, pixels.h, pixels.rgba.clone()));
                }
            }
            Thumb::Path(path) => {
                if matches!(self.preview_loading, Some((_, i)) if i == idx) {
                    return;
                }
                self.preview_gen += 1;
                let gen = self.preview_gen;
                self.preview_loading = Some((gen, idx));
                let (tx, wake) = (self.tx.clone(), self.wake.clone());
                std::thread::spawn(move || {
                    // The whole first frame as an `Image` (orientation/ICC kept for the GPU, like the
                    // viewer), capped at a 4096 edge; flattening to pixels here would lose the EXIF
                    // orientation and show portrait pictures sideways.
                    let (dims, image) = match nv_codecs::decode_file_first_frame(&path) {
                        Ok(img) => {
                            let shown = img.display_size();
                            let dims = match img.reduced_from {
                                Some((rw, rh)) if img.orientation >= 5 => (rh, rw),
                                Some(r) => r,
                                None => shown,
                            };
                            let image = if img.width.max(img.height) > 4096 {
                                nv_codecs::downscale(&img, 4096)
                            } else {
                                img
                            };
                            (Some(dims), Some(image))
                        }
                        Err(_) => (None, None),
                    };
                    let _ = tx.send(Msg::Preview { gen, idx, dims, image });
                    wake();
                });
            }
        }
    }

    /// Make sure the scope bitmap (waveform / parade / vector) for the current scope source and
    /// mode is uploaded under ID_SCOPE. The histogram mode draws directly and needs none of this.
    fn ensure_scope(&mut self, hr: [f32; 4]) {
        if self.scope_mode == ScopeMode::Hist {
            return;
        }
        if self.scope_cache == Some((self.scope_src_gen, self.scope_mode)) {
            return;
        }
        let Some(src) = self.scope_src.clone() else { return };
        let wpx = ((hr[2] - hr[0]).ceil() as usize).max(16);
        let hpx = ((hr[3] - hr[1]).ceil() as usize).max(16);
        let bmp = match self.scope_mode {
            ScopeMode::Wave => nv_editor::scopes::waveform_bitmap(&src, wpx, hpx),
            ScopeMode::Parade => nv_editor::scopes::parade_bitmap(&src, wpx, hpx),
            ScopeMode::Vector => {
                let s = wpx.min(hpx).max(16);
                nv_editor::scopes::vectorscope_bitmap(&src, s)
            }
            ScopeMode::Hist => return,
        };
        if let Some(r) = self.renderer.as_mut() {
            let mut im = nv_codecs::Image::new(bmp.w, bmp.h, bmp.rgba);
            im.srgb_to_output();
            if r.upload_thumb(ID_SCOPE, &im).is_ok() {
                self.scope_cache = Some((self.scope_src_gen, self.scope_mode));
            }
        }
    }

    /// A live picture is on the preview: UVC stream, or gphoto2 preview frames while not pinned
    /// on a still.
    fn live_active(&self) -> bool {
        self.is_uvc_live() || (self.gp_live_req && self.gp_ready && self.preview_pin.is_none())
    }

    /// Map a right-click in live view to (displayed fraction, camera-frame fraction): first
    /// against the fitted image rectangle exactly as `draw` places it, then back through the
    /// view flips/turns and the digital-zoom crop (`displayed_to_camera`). `None` outside the
    /// fitted picture (letterbox) or before the first live frame is up.
    fn af_click(&self, x: i32, y: i32, l: &Layout) -> Option<((f32, f32), (f32, f32))> {
        // Live frames (UVC and gphoto2 alike) upload to the live texture; the still preview
        // texture is never consulted here.
        let tex = ID_LIVE;
        let (iw, ih) = self.renderer.as_ref()?.image_size_of(tex)?;
        if iw == 0 || ih == 0 {
            return None;
        }
        let d = self.dpi;
        let inset = 12.0 * d;
        let area = [l.preview[0] + inset, l.preview[1] + inset, l.preview[2] - inset, l.preview[3] - inset];
        let fit = ((area[2] - area[0]) / iw as f32).min((area[3] - area[1]) / ih as f32);
        let s = self.zoom_pct.map(|p| p / 100.0).unwrap_or(fit);
        let pcx = (l.preview[0] + l.preview[2]) / 2.0 + self.pan.0;
        let pcy = (l.preview[1] + l.preview[3]) / 2.0 + self.pan.1;
        let (w, h) = (iw as f32 * s, ih as f32 * s);
        if w <= 0.0 || h <= 0.0 {
            return None;
        }
        let u = (x as f32 - (pcx - w / 2.0)) / w;
        let v = (y as f32 - (pcy - h / 2.0)) / h;
        if !(0.0..=1.0).contains(&u) || !(0.0..=1.0).contains(&v) {
            return None;
        }
        let cam = displayed_to_camera(u, v, self.view_fliph, self.view_flipv, self.view_rot, self.live_zoom, self.live_pan);
        Some(((u, v), cam))
    }

    /// Point the gphoto2 worker at the selected camera's port (if it has one).
    fn apply_cam_port(&self) {
        let p = self.cam_ports.get(self.cam_index).cloned().flatten();
        if let Ok(mut g) = self.gp_port.lock() {
            *g = p;
        }
    }

    /// Start the gphoto2 worker thread on first use. Nothing happens without a gphoto2 tool.
    fn ensure_gp_worker(&mut self) -> bool {
        if self.gp_tx.is_some() {
            return true;
        }
        let Some((exe, root)) = Self::gphoto2_exe() else { return false };
        self.apply_cam_port();
        let port = self.gp_port.clone();
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let (tx, wake) = (self.tx.clone(), self.wake.clone());
        let rec_stop = self.gp_rec_stop.clone();
        std::thread::spawn(move || gphoto_worker(exe, root, port, rec_stop, cmd_rx, tx, wake));
        self.gp_tx = Some(cmd_tx);
        true
    }

    fn gp_send(&mut self, cmd: GpCmd) -> bool {
        if !self.ensure_gp_worker() {
            let s = nv_text::tf("importer.nothing_acquired", &[&"gphoto2".to_string()]);
            self.fail(9003, &s);
            return false;
        }
        match self.gp_tx.as_ref().unwrap().send(cmd) {
            Ok(()) => true,
            Err(_) => {
                self.gp_tx = None;
                false
            }
        }
    }

    /// Ask the worker for the camera-control and status widget values (shown in the Camera
    /// Control card and the double-click info bar). Serialised by the worker like everything.
    fn refresh_cam_cfg(&mut self) {
        for k in CFG_KEYS {
            self.gp_send(GpCmd::GetConfig((*k).to_string()));
        }
    }

    /// The view control bar's rotate/flip transforms on a pixel buffer.
    fn apply_view_transform(&self, px: Pixels) -> Pixels {
        let mut p = px;
        if self.view_rot != 0 {
            p = nv_editor::raster::rotate(&p, (self.view_rot * 90) as f32);
        }
        if self.view_fliph {
            p = nv_editor::raster::flip_horizontal(&p);
        }
        if self.view_flipv {
            p = nv_editor::raster::flip_vertical(&p);
        }
        p
    }

    /// A still chosen for overlaying, decoded (and cached) at a capped size.
    fn overlay_pixels(&mut self, idx: usize, tw: u32, th: u32) -> Option<Pixels> {
        if let Some(c) = self.overlay_cache.get(&idx).cloned() {
            return Some(if c.w == tw && c.h == th { c } else { resize(&c, tw, th, Algo::Area) });
        }
        let item = self.session.get(idx)?;
        let px = match &item.thumb {
            Thumb::Path(p) => {
                let img = nv_codecs::decode_file_first_frame(p).ok()?.finish_for_cpu();
                Pixels::new(img.width, img.height, img.rgba)
            }
            Thumb::Pixels(p) => (**p).clone(),
        };
        let long = px.w.max(px.h);
        let capped = if long > 1024 && long > 0 {
            let s = 1024.0 / long as f32;
            resize(&px, ((px.w as f32 * s).round() as u32).max(1), ((px.h as f32 * s).round() as u32).max(1), Algo::Area)
        } else {
            px
        };
        self.overlay_cache.insert(idx, capped.clone());
        Some(if capped.w == tw && capped.h == th { capped } else { resize(&capped, tw, th, Algo::Area) })
    }

    /// Blend the overlay still(s) over a live frame (stop-motion onion skinning).
    fn blend_overlay(&mut self, live: Pixels, mode: OverlayMode, count: u32) -> Pixels {
        let Some(sel) = self.overlay_still else { return live };
        let mut idxs = vec![sel];
        if count >= 3 {
            if sel > 0 {
                idxs.insert(0, sel - 1);
            }
            if sel + 1 < self.session.len() {
                idxs.push(sel + 1);
            }
        }
        let mut out = live;
        for idx in idxs {
            if let Some(still) = self.overlay_pixels(idx, out.w, out.h) {
                out = blend_pixels(&out, &still, mode);
            }
        }
        out
    }

    /// One live frame (UVC or gphoto2) onto the preview: digital zoom crop, view transforms,
    /// overlay blend, then upload. The histogram/scope source is the picture as shown.
    fn present_live_frame(&mut self, img: nv_codecs::Image) {
        let mut px = Pixels::new(img.width, img.height, img.rgba.clone());
        if self.live_zoom > 1.01 {
            px = crop_pixels(&px, self.live_zoom, self.live_pan);
        }
        px = self.apply_view_transform(px);
        if let Some((mode, count)) = self.overlay {
            px = self.blend_overlay(px, mode, count);
        }
        self.scope_src = Some(px.clone());
        self.scope_src_gen += 1;
        if let Some(r) = self.renderer.as_mut() {
            let hist = nv_editor::scopes::histogram(&px);
            if r.upload_live(ID_LIVE, px.w, px.h, &px.rgba).is_ok() {
                self.live_hist = Some(hist);
            }
        }
        invalidate(self.hwnd);
    }

    fn upload_preview(&mut self, idx: usize, mut img: nv_codecs::Image) {
        if self.renderer.is_none() {
            self.preview_ready = Some((idx, img));
            return;
        }
        // To sRGB first (the Exposure card measures the picture as shown), then to the output
        // profile; orientation stays on the Image for the shader, as in the viewer.
        img.apply_icc_assumed();
        if self.view_rot != 0 || self.view_fliph || self.view_flipv {
            let tpx = self.apply_view_transform(Pixels::new(img.width, img.height, img.rgba.clone()));
            img = nv_codecs::Image::new(tpx.w, tpx.h, tpx.rgba);
        }
        let Some(r) = self.renderer.as_mut() else {
            self.preview_ready = Some((idx, img));
            return;
        };
        let hist = nv_editor::scopes::histogram(&Pixels::new(img.width, img.height, img.rgba.clone()));
        {
            let small = nv_codecs::downscale(&img, 640);
            self.scope_src = Some(Pixels::new(small.width, small.height, small.rgba.clone()));
            self.scope_src_gen += 1;
            self.scope_cache = None;
        }
        img.srgb_to_output();
        match r.upload(ID_PREVIEW, &img) {
            Ok(()) => {
                self.preview_uploaded = Some(idx);
                self.preview_failed = None;
                self.hist = Some((idx, hist));
            }
            Err(_) => {
                self.preview_failed = Some(idx);
                invalidate(self.hwnd);
            }
        }
    }

    /// Leaving a text field: a quality that is not 30-100 goes back to the setting, then (when asked) everything is saved.
    fn commit_field(&mut self, save: bool) {
        if self.focus == Some(Field::SrcFolder) {
            self.sync_source_from_field();
        }
        // Leaving a destination field: save the transfer settings, and if its text changed
        // the frozen checklist no longer matches and must be built again.
        if let Some(field) = self.focus {
            let dest_now = match field {
                Field::DestPath(i) => self.dests.get(i).map(|d| d.path_ti.text()),
                Field::DestExt(i) => self.dests.get(i).map(|d| d.ext_ti.text()),
                _ => None,
            };
            if let (Some(now), Some(before)) = (dest_now, self.dest_text_before.take()) {
                self.save_transfer_cfg();
                if now != before {
                    self.invalidate_plan();
                }
            }
        }
        if self.focus == Some(Field::Quality) {
            let parsed = self.quality_ti.text().trim().parse::<u8>().ok().filter(|q| (30..=100).contains(q));
            let value = parsed.unwrap_or_else(|| Settings::load().more.import_quality);
            self.quality_ti = TextInput::new(&value.to_string());
        }
        self.focus = None;
        self.field_drag = false;
        if save {
            self.persist();
        }
    }

    fn close_now(&mut self) {
        self.commit_field(false);
        self.persist();
        self.cancel_transfer();
        self.stop_watch();
        self.stop_gp_recording();
        self.stop_uvc_stream();
        if let Some(tx) = &self.gp_tx {
            let _ = tx.send(GpCmd::Live(false));
            let _ = tx.send(GpCmd::Quit);
        }
        nv_win::quit();
    }

    // ---------------------------------------------------------------------------------------------- events

    pub fn handle(&mut self, ev: Event) {
        match ev {
            Event::Resize { width, height } => {
                self.size = (width, height);
                if let Some(r) = &mut self.renderer {
                    let _ = r.resize(width, height);
                }
                self.draw();
            }
            Event::Paint => {
                self.draw();
                if let Some(region) = self.pending_shot.take() {
                    // Asked for at start (`--shot`): the first frame is up, so the screen can be taken at once.
                    self.screenshot(region);
                }
                if let Some(action) = self.pending_action.take() {
                    // The tab the action belongs to comes up with it (watch in particular must land on
                    // the Camera tab and start watching, as the e2e tether scenario drives it).
                    match action {
                        TestAction::Clipboard => {
                            self.select_tab(SrcTab::Clipboard);
                            self.from_clipboard();
                        }
                        TestAction::ClipboardSave => {
                            self.select_tab(SrcTab::Clipboard);
                            self.pending_clip_bulk = true;
                            self.from_clipboard();
                        }
                        TestAction::File => {
                            self.select_tab(SrcTab::File);
                            self.from_file();
                        }
                        TestAction::Watch => {
                            self.select_tab(SrcTab::Camera);
                            self.toggle_watch();
                        }
                        TestAction::Drive => {
                            self.select_tab(SrcTab::Drive);
                        }
                    }
                }
            }
            Event::User => self.poll(),
            Event::Dpi(d) => {
                self.dpi = d;
                invalidate(self.hwnd);
            }
            Event::Timer(id) if id == TIMER_TIP => self.tip_tick(),
            Event::Timer(id) if id == TIMER_AF_SPOT => {
                // Repaint while the AF spot marker shows, so it clears itself when its time is up.
                if self.af_spot.is_none() {
                    nv_win::kill_timer(self.hwnd, TIMER_AF_SPOT);
                } else {
                    if self.af_spot.is_some_and(|(_, _, t)| t.elapsed().as_secs() >= AF_SPOT_SECS) {
                        self.af_spot = None;
                    }
                    invalidate(self.hwnd);
                }
            }
            Event::Key(vk) => {
                self.tip_hide();
                let m = nv_win::modifiers();
                let action = self.keys.lookup(vk, m.ctrl, m.shift, m.alt);
                if action == Some(nv_core::keys::ImporterAction::Help) {
                    // The keys page, from anywhere (also while a field is focused).
                    self.show_help = !self.show_help;
                    invalidate(self.hwnd);
                } else if self.show_help {
                    // Any other key puts the help page away (and is not also acted on).
                    self.show_help = false;
                    invalidate(self.hwnd);
                } else if self.focus.is_some() {
                    self.field_key(vk);
                } else if vk == 0x1B {
                    self.close_now();
                } else if let Some(a) = action {
                    self.run_importer(a);
                } else if vk == 0x2E {
                    // Delete: remove the selected history item from the strip (freeing its
                    // RAM). Only RAM-held items: a saved file is never deleted by this key.
                    if let Some(idx) = self.selected.filter(|&i| self.session.get(i).is_some_and(is_ram_item)) {
                        self.remove_session_item(idx);
                    }
                }
            }
            Event::Char(c) => {
                if self.focus.is_some() {
                    self.tip_hide();
                    self.field_ti_mut().insert(c);
                    invalidate(self.hwnd);
                }
            }
            Event::MouseDown { x, y, .. } => self.press(x, y),
            Event::MouseMove { x, y, left_down } => {
                if left_down {
                    if let Some((di, sy, _)) = self.dest_drag {
                        self.dest_drag = Some((di, sy, y as f32));
                        invalidate(self.hwnd);
                        return;
                    }
                }
                if left_down && self.field_drag {
                    if let Some(field) = self.focus {
                        let idx = self.index_at(field, x);
                        self.field_ti_mut().click_at(idx, true);
                        invalidate(self.hwnd);
                    }
                    return;
                }
                if left_down {
                    if let Some((lx, ly)) = self.pan_drag {
                        let l = self.layout();
                        if self.live_active() {
                            // Dragging in live view pans the digital-zoom window.
                            let pw = (l.preview[2] - l.preview[0]).max(1.0);
                            let ph = (l.preview[3] - l.preview[1]).max(1.0);
                            self.live_pan.0 = (self.live_pan.0 + (x as f32 - lx) / pw).clamp(-0.45, 0.45);
                            self.live_pan.1 = (self.live_pan.1 + (y as f32 - ly) / ph).clamp(-0.45, 0.45);
                            self.pan_drag = Some((x as f32, y as f32));
                            invalidate(self.hwnd);
                            return;
                        }
                        if let Some((disp, fit)) = self.preview_disp(&l) {
                            let s = self.zoom_pct.map(|p| p / 100.0).unwrap_or(fit);
                            self.pan.0 += x as f32 - lx;
                            self.pan.1 += y as f32 - ly;
                            self.clamp_pan(&l, disp, s);
                        }
                        self.pan_drag = Some((x as f32, y as f32));
                        invalidate(self.hwnd);
                        return;
                    }
                }
                self.last_mouse = (x, y);
                if !self.show_help {
                    self.tip_move(x, y);
                }
                let hot = self.hit_at(x, y);
                if hot != self.hot {
                    self.hot = hot;
                    invalidate(self.hwnd);
                }
            }
            Event::MouseUp => {
                self.field_drag = false;
                self.pan_drag = None;
                // Dropping a dragged destination card: its new place is where its centre
                // landed among the cards (one card height + gap per step).
                if let Some((di, sy, cy)) = self.dest_drag.take() {
                    if !self.transfer_running && di < self.dests.len() {
                        let l = self.layout();
                        if l.dest_cards.len() > 1 {
                            let step = l.dest_cards[1].card[1] - l.dest_cards[0].card[1];
                            if step > 1.0 {
                                let delta = ((cy - sy) / step).round() as i32;
                                let target = (di as i32 + delta).clamp(0, self.dests.len() as i32 - 1) as usize;
                                if target != di {
                                    let d = self.dests.remove(di);
                                    self.dests.insert(target, d);
                                    self.invalidate_plan();
                                    self.save_transfer_cfg();
                                }
                            }
                        }
                    }
                    invalidate(self.hwnd);
                }
            }
            Event::Wheel { delta, x, y, .. } => {
                self.tip_hide();
                let l = self.layout();
                if self.active_tab == SrcTab::Drive && gfx::contains(l.checklist_rect, x as f32, y as f32) {
                    // The checklist scrolls instead of the picture zooming (no preview here).
                    let step = 96.0 * self.dpi * (delta as f32 / 120.0);
                    self.checklist_scroll = (self.checklist_scroll - step).clamp(0.0, l.checklist_max_scroll);
                    invalidate(self.hwnd);
                } else if self.live_active() && gfx::contains(l.preview, x as f32, y as f32) {
                    // Live view: wheel is the digital zoom of the incoming frame.
                    let factor = 1.15f32.powf(delta as f32 / 120.0);
                    self.live_zoom = (self.live_zoom * factor).clamp(1.0, 5.0);
                    invalidate(self.hwnd);
                } else if gfx::contains(l.preview, x as f32, y as f32) && self.preview_uploaded.is_some() && self.preview_uploaded == self.selected {
                    // Zoom around the pointer.
                    let factor = 1.12f32.powf(delta as f32 / 120.0);
                    self.zoom_step(factor, Some((x as f32, y as f32)));
                } else if self.active_tab == SrcTab::Camera && gfx::contains(l.right, x as f32, y as f32) {
                    let step = 96.0 * self.dpi * (delta as f32 / 120.0);
                    self.right_scroll = (self.right_scroll - step).clamp(0.0, l.right_max_scroll);
                    invalidate(self.hwnd);
                } else if gfx::contains(l.film_strip, x as f32, y as f32) {
                    self.follow_strip = false;
                    let step = 96.0 * self.dpi * (delta as f32 / 120.0);
                    self.strip_scroll = (l.film_scroll - step).clamp(0.0, l.film_max_scroll);
                    invalidate(self.hwnd);
                }
            }
            Event::Drop { paths, x, y } => {
                // Diagnostic for the drop tests (NUIMPORTER_DROP_DEBUG=1): one line per drop.
                if std::env::var_os("NUIMPORTER_DROP_DEBUG").is_some() {
                    use std::io::Write;
                    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(std::env::temp_dir().join("nv-drop-debug.log")) {
                        let _ = writeln!(f, "drop tab={:?} x={x} y={y} paths={paths:?}", self.active_tab);
                    }
                }
                // Files/folders dragged from Explorer (or another program; the shared window
                // code registers the OLE drop target). In the SD / External tab the drop
                // *zone* decides: the source field / drive list sets the source, a
                // destination card sets that destination, anywhere else a dropped folder
                // becomes a new destination (a file sets the source to its folder).
                if !paths.is_empty() {
                    let dragged: Vec<PathBuf> = paths.iter().map(PathBuf::from).collect();
                    let folder_of = |p: &PathBuf| -> Option<PathBuf> {
                        if p.is_dir() {
                            Some(p.to_path_buf())
                        } else {
                            p.parent().map(|x| x.to_path_buf())
                        }
                    };
                    if self.active_tab == SrcTab::Drive {
                        if !self.transfer_running {
                            let l = self.layout();
                            let (fx, fy) = (x as f32, y as f32);
                            let in_source_zone = gfx::contains(l.src_field, fx, fy)
                                || gfx::contains(l.drive_list, fx, fy)
                                || (gfx::contains(l.left, fx, fy) && fy < l.btn_drive_add_dest[1]);
                            let dest_idx = l.dest_cards.iter().position(|c| gfx::contains(c.card, fx, fy));
                            if in_source_zone {
                                if let Some(f) = dragged.first().and_then(folder_of) {
                                    self.set_source_path(f);
                                }
                            } else if let Some(di) = dest_idx {
                                if let Some(f) = dragged.first().and_then(folder_of) {
                                    if let Some(d) = self.dests.get_mut(di) {
                                        d.path_ti = TextInput::new(&f.display().to_string());
                                    }
                                    self.invalidate_plan();
                                    self.save_transfer_cfg();
                                }
                            } else {
                                let mut added = false;
                                for p in &dragged {
                                    if p.is_dir() && self.dests.len() < 4 {
                                        self.dests.push(DestCfg::new(&p.display().to_string()));
                                        added = true;
                                    }
                                }
                                if added {
                                    self.invalidate_plan();
                                    self.save_transfer_cfg();
                                } else if let Some(f) = dragged.first().and_then(folder_of) {
                                    self.set_source_path(f);
                                }
                            }
                            invalidate(self.hwnd);
                        }
                    } else if self.active_tab == SrcTab::Clipboard {
                        // On the Clipboard tab a drop (from Explorer, a browser — the drop
                        // target already landed virtual files and bare pictures as real files
                        // in its incoming batch — or anywhere else) stages into the temp
                        // session like a paste, instead of delivering straight away.
                        let mut files: Vec<PathBuf> = Vec::new();
                        for p in &dragged {
                            if p.is_dir() {
                                let mut inside: Vec<PathBuf> = std::fs::read_dir(p).map(|rd| rd.flatten().map(|e| e.path()).filter(|f| f.is_file() && f.extension().is_some_and(|e| nv_codecs::is_supported_ext(&e.to_string_lossy()) && !nv_codecs::is_code_ext(&e.to_string_lossy()))).collect()).unwrap_or_default();
                                inside.sort();
                                files.extend(inside);
                            } else if importer::is_container(p) {
                                match importer::pictures_in(p, 500, &Settings::load().more.seven_zip) {
                                    Ok(v) => {
                                        for piece in v {
                                            self.add_ram_bytes(&piece.name, piece.bytes, 0);
                                        }
                                    }
                                    Err(e) => {
                                        let code = nv_codecs::errors::classify(&e, "");
                                        let s = nv_text::tf("importer.read_failed", &[&e]);
                                        self.fail(code, &s)
                                    }
                                }
                            } else if p.is_file() {
                                files.push(p.clone());
                            }
                        }
                        if !files.is_empty() {
                            self.add_ram_paths(&files);
                        }
                    } else {
                        // Picture tabs: dropped folders import like From a folder, dropped
                        // containers like From a file, dropped pictures like folder files.
                        let mut files: Vec<PathBuf> = Vec::new();
                        for p in &dragged {
                            if p.is_dir() {
                                self.import_folder_path(p, Source::Folder);
                            } else if importer::is_container(p) {
                                match importer::pictures_in(p, 500, &Settings::load().more.seven_zip) {
                                    Ok(v) if !v.is_empty() => {
                                        let items: Vec<Incoming> = v.into_iter().map(|piece| Incoming::File(piece.name, piece.bytes)).collect();
                                        self.deliver(Source::Archive, items);
                                    }
                                    Ok(_) => self.set_status(nv_text::t("importer.no_pictures")),
                                    Err(e) => {
                                        let code = nv_codecs::errors::classify(&e, "");
                                        let s = nv_text::tf("importer.read_failed", &[&e]);
                                        self.fail(code, &s)
                                    }
                                }
                            } else if p.is_file() {
                                files.push(p.clone());
                            }
                        }
                        if !files.is_empty() {
                            let items = incoming_from_paths(&files);
                            self.deliver(Source::Folder, items);
                        }
                    }
                }
            }
            Event::RightClick { x, y } => {
                let l = self.layout();
                if self.live_active() && gfx::contains(l.preview, x as f32, y as f32) {
                    // Right click in live view picks the autofocus spot: the click is mapped
                    // through the fitted image, the view transforms and the digital zoom back
                    // to camera-frame fractions (see `af_click`), marked on the picture, and
                    // sent to the worker — which sets the body's AF point when it has one.
                    if self.is_uvc_live() && !self.gp_ready {
                        // A webcam has no AF-point path here (its manual focus, when it has one,
                        // is the Focus card): say so instead of asking a gphoto2 worker that has
                        // no such camera.
                        let s = nv_text::t("importer.focus_none").to_string();
                        self.fail(9006, &s);
                    } else if let Some((disp, cam)) = self.af_click(x, y, &l) {
                        self.af_spot = Some((disp.0, disp.1, std::time::Instant::now()));
                        nv_win::set_timer(self.hwnd, TIMER_AF_SPOT, 300);
                        self.gp_send(GpCmd::SpotAf(cam.0, cam.1));
                        invalidate(self.hwnd);
                    } else {
                        // Outside the fitted picture (letterbox): the picture menu, as before.
                        self.context_menu(x, y);
                    }
                } else {
                    self.context_menu(x, y);
                }
            }
            Event::DoubleClick { x, y, .. } => {
                // A double click in the film strip opens that picture in NuViewer (straight spawn, when
                // it was saved as a file; without one it says so); in a text field it selects the word.
                match self.hit_at(x, y) {
                    Some(Hit::Film(idx)) => {
                        self.strip_scroll = self.layout().film_scroll;
                        if self.selected != Some(idx) {
                            self.pin_to(idx);
                        }
                        if let Some(p) = self.session.get(idx).and_then(|it| it.saved_path.clone()).filter(|p| p.is_file()) {
                            open_in_viewer(&p);
                        } else {
                            self.set_status(nv_text::t("importer.no_file"));
                        }
                    }
                    _ => {
                        // Double-click in the middle of the picture toggles fit <-> 100% (not on the
                        // LIVE badge or the floating shutter), around the clicked point.
                        let l = self.layout();
                        let on_badge = gfx::contains(l.live_badge, x as f32, y as f32) || gfx::contains(l.float_shutter, x as f32, y as f32);
                        if self.live_active() && gfx::contains(l.preview, x as f32, y as f32) && !on_badge {
                            // Double click in live view toggles the camera info bar.
                            self.show_cam_info = !self.show_cam_info;
                            if self.show_cam_info {
                                self.refresh_cam_cfg();
                            }
                            invalidate(self.hwnd);
                        } else if gfx::contains(l.preview, x as f32, y as f32) && !on_badge && self.preview_uploaded == self.selected && self.selected.is_some() {
                            if self.zoom_pct.is_some_and(|p| (p - 100.0).abs() < 0.6) {
                                self.reset_zoom();
                                invalidate(self.hwnd);
                            } else {
                                self.set_zoom_pct(100.0, Some((x as f32, y as f32)));
                            }
                        } else {
                            self.double_click_field(x, y);
                        }
                    }
                }
            }
            Event::Open { path, .. } => {
                nv_win::instance::bring_to_front(self.hwnd);
                if let Some(p) = path {
                    if let Some(rest) = p.strip_prefix(SHOT_FORWARD_PREFIX) {
                        let (mode, into) = rest.split_once('\n').unwrap_or((rest, ""));
                        if !into.is_empty() && Path::new(into).is_dir() {
                            self.start_dir = PathBuf::from(into);
                        }
                        self.screenshot(mode == "region");
                    } else if Path::new(&p).is_dir() {
                        self.start_dir = PathBuf::from(&p);
                    }
                }
            }
            Event::Close => {
                self.commit_field(false);
                self.persist();
                self.stop_watch();
                self.stop_gp_recording();
                self.stop_uvc_stream();
            }
            _ => {}
        }
    }

    fn poll(&mut self) {
        if self.renderer.is_none() {
            match self.gpu_rx.try_recv() {
                Ok(Ok(gpu)) => match Renderer::from_device(gpu, self.hwnd, self.size.0, self.size.1) {
                    Ok(r) => self.renderer = Some(r),
                    Err(e) => eprintln!("NuImporter renderer failed: {e}"),
                },
                Ok(Err(e)) => eprintln!("NuImporter GPU init failed: {e}"),
                Err(_) => {}
            }
        }
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                Msg::Tick => self.tick(),
                Msg::ClipHistory(result) => {
                    self.clip_fetching = false;
                    let added = match result {
                        Ok(items) => self.merge_history(items),
                        // History refused (denied/disabled): the current clipboard item is
                        // still takeable, in RAM like the history items.
                        Err(_) => self.merge_current_clipboard(),
                    };
                    self.clip_history_done(added);
                }
                Msg::Cameras(list) => {
                    self.cam_ports = list.iter().map(|(_, p)| p.clone()).collect();
                    self.cam_names = list.into_iter().map(|(n, _)| n).collect();
                    self.cam_loading = false;
                    self.cam_loaded = true;
                    if self.cam_index >= self.cam_names.len() {
                        self.cam_index = 0;
                    }
                    self.apply_cam_port();
                }
                Msg::CamProps(values) => {
                    self.cam_values = values;
                    self.cam_props_loading = false;
                }
                Msg::Drives(list) => {
                    self.drives = list;
                    self.drives_loading = false;
                    self.drives_loaded = true;
                    // The saved source if it is back, else the drive worth copying first:
                    // the first readable one with pictures, else the first readable one.
                    self.drive_sel = self
                        .transfer_src_pref
                        .as_ref()
                        .and_then(|pref| self.drives.iter().position(|d| &d.root == pref))
                        .or_else(|| self.drives.iter().position(|d| d.readable && d.pics > 0))
                        .or_else(|| self.drives.iter().position(|d| d.readable));
                    // The source field follows the drive selection only while it shows a
                    // drive (or nothing) — a hand-picked folder inside a drive stays put.
                    let cur = self.src_ti.text();
                    let cur_is_drive_root = self.drives.iter().any(|d| d.root.display().to_string() == cur.trim());
                    if cur.trim().is_empty() || cur_is_drive_root {
                        self.sync_src_field_from_selection();
                    }
                }
                Msg::TransferPlanBuilt { gen, source, dests, files, initial, folders } => {
                    if gen == self.plan_gen {
                        self.plan_building = false;
                        let mut states = if initial.len() == dests.len() && initial.iter().all(|r| r.len() == files.len()) {
                            initial
                        } else {
                            vec![vec![CheckState::Pending; files.len()]; dests.len()]
                        };
                        let run_states = dests.iter().map(|d| if d.enabled { DestRunState::Idle } else { DestRunState::Idle }).collect();
                        let nd = dests.len();
                        let origin: Vec<Vec<u8>> = states
                            .iter()
                            .map(|row| {
                                row.iter()
                                    .map(|s| match s {
                                        CheckState::Done => 1,
                                        CheckState::Conflict => 2,
                                        _ => 0,
                                    })
                                    .collect()
                            })
                            .collect();
                        let skipped_at_start = origin.iter().flat_map(|r| r.iter()).filter(|o| **o == 1).count();
                        let file_times_init = vec![vec![None; files.len()]; nd];
                        let plan = TransferPlan {
                            source: source.clone(),
                            dests,
                            entries: files,
                            folders,
                            states: std::mem::take(&mut states),
                            origin,
                            skipped_at_start,
                            file_start: file_times_init.clone(),
                            file_finish: file_times_init,
                            current: vec![None; nd],
                            started_wall: None,
                            finished_wall: None,
                            dest_started_wall: vec![None; nd],
                            dest_finished_wall: vec![None; nd],
                            run_states,
                            created: now_stamp(),
                            dest_started: vec![None; nd],
                            dest_paused_total: vec![std::time::Duration::ZERO; nd],
                            dest_pause_since: vec![None; nd],
                            dest_finished: vec![None; nd],
                            started: None,
                            paused_total: std::time::Duration::ZERO,
                            pause_since: None,
                            finished: None,
                        };
                        let ready = {
                            let total: usize = (0..plan.dests.len()).map(|d| plan.dest_total(d)).sum();
                            let bytes: u64 = (0..plan.dests.len()).map(|d| plan.dest_bytes(d)).sum();
                            let conflicts: usize = plan.states.iter().flat_map(|r| r.iter()).filter(|s| **s == CheckState::Conflict).count();
                            (plan.entries.len(), total, format!("{:.1}", bytes as f64 / 1_000_000_000.0), conflicts)
                        };
                        self.plan = Some(plan);
                        self.checklist_scroll = 0.0;
                        // A fresh plan starts a fresh log; the old one was archived when its
                        // run completed (or the user exported it).
                        let _ = write_text_atomic(&transfer_log_path(), &format!("NuViewer card transfer log\n=== checklist built {} from {}\n", now_stamp(), source.display()));
                        self.write_checklist(true);
                        if ready.3 > 0 {
                            self.set_status(&nv_text::tf("transfer.plan_conflicts", &[&ready.0, &ready.1, &ready.2, &ready.3]));
                        } else {
                            self.set_status(&nv_text::tf("transfer.plan_ready", &[&ready.0, &ready.1, &ready.2]));
                        }
                    }
                }
                Msg::TransferCurrent { gen, dest, rel } => {
                    if gen == self.transfer_gen {
                        if let Some(p) = self.plan.as_mut() {
                            if let Some(c) = p.current.get_mut(dest) {
                                *c = if rel.is_empty() { None } else { Some(rel.clone()) };
                            }
                            if !rel.is_empty() {
                                if let Some(ei) = p.entries.iter().position(|e| e.rel == rel) {
                                    if dest < p.file_start.len() && ei < p.file_start[dest].len() && p.file_start[dest][ei].is_none() {
                                        p.file_start[dest][ei] = Some(time_only(&now_stamp()));
                                    }
                                }
                            }
                        }
                        invalidate(self.hwnd);
                    }
                }
                Msg::TransferProgress { gen, dest, done, failed, conflicts } => {
                    if gen == self.transfer_gen {
                        if let Some(p) = self.plan.as_mut() {
                            for rel in &done {
                                p.mark(dest, rel, CheckState::Done);
                                if let Some(ei) = p.entries.iter().position(|e| &e.rel == rel) {
                                    if dest < p.file_finish.len() && ei < p.file_finish[dest].len() && p.file_finish[dest][ei].is_none() {
                                        p.file_finish[dest][ei] = Some(time_only(&now_stamp()));
                                    }
                                }
                                if p.current.get(dest).and_then(|c| c.as_deref()) == Some(rel.as_str()) {
                                    if let Some(c) = p.current.get_mut(dest) {
                                        *c = None;
                                    }
                                }
                            }
                            for rel in &failed {
                                p.mark(dest, rel, CheckState::Failed);
                                if let Some(ei) = p.entries.iter().position(|e| &e.rel == rel) {
                                    if dest < p.file_finish.len() && ei < p.file_finish[dest].len() && p.file_finish[dest][ei].is_none() {
                                        p.file_finish[dest][ei] = Some(time_only(&now_stamp()));
                                    }
                                }
                            }
                            for rel in &conflicts {
                                p.mark(dest, rel, CheckState::Conflict);
                            }
                        }
                        self.write_checklist(false);
                    }
                }
                Msg::TransferDestState { gen, dest, state } => {
                    if gen == self.transfer_gen {
                        let now = std::time::Instant::now();
                        if let Some(p) = self.plan.as_mut() {
                            if let Some(s) = p.run_states.get_mut(dest) {
                                *s = state;
                            }
                            if dest < p.dest_started.len() {
                                match state {
                                    DestRunState::Running => {
                                        if p.dest_started[dest].is_none() {
                                            p.dest_started[dest] = Some(now);
                                            if dest < p.dest_started_wall.len() && p.dest_started_wall[dest].is_none() {
                                                p.dest_started_wall[dest] = Some(now_stamp());
                                            }
                                        }
                                        if let Some(since) = p.dest_pause_since[dest].take() {
                                            p.dest_paused_total[dest] += now.saturating_duration_since(since);
                                        }
                                        p.dest_finished[dest] = None;
                                    }
                                    DestRunState::Paused => {
                                        if p.dest_pause_since[dest].is_none() {
                                            p.dest_pause_since[dest] = Some(now);
                                        }
                                    }
                                    DestRunState::Done | DestRunState::Failed | DestRunState::Cancelled => {
                                        p.dest_finished[dest] = Some(now);
                                        if dest < p.dest_finished_wall.len() {
                                            p.dest_finished_wall[dest] = Some(now_stamp());
                                        }
                                        if let Some(since) = p.dest_pause_since[dest].take() {
                                            p.dest_paused_total[dest] += now.saturating_duration_since(since);
                                        }
                                    }
                                    DestRunState::Idle => {}
                                }
                            }
                        }
                        self.write_checklist(true);
                    }
                }
                Msg::TransferTick { gen } => {
                    if gen == self.transfer_gen && self.transfer_running {
                        invalidate(self.hwnd);
                    }
                }
                Msg::TransferDone { gen, cancelled } => {
                    if gen == self.transfer_gen {
                        self.transfer_running = false;
                        self.transfer_shared = None;
                        if let Some(p) = self.plan.as_mut() {
                            if let Some(since) = p.pause_since.take() {
                                p.paused_total += std::time::Instant::now().saturating_duration_since(since);
                            }
                            p.finished = Some(std::time::Instant::now());
                            p.finished_wall = Some(now_stamp());
                        }
                        self.write_checklist(true);
                        let (complete, done_n, dest_n, failed_c, conflict_c) = match &self.plan {
                            Some(p) => (
                                p.is_complete(),
                                p.total_done(),
                                p.dests.iter().filter(|d| d.enabled).count(),
                                p.states.iter().flat_map(|r| r.iter()).filter(|s| **s == CheckState::Failed).count(),
                                p.states.iter().flat_map(|r| r.iter()).filter(|s| **s == CheckState::Conflict).count(),
                            ),
                            None => (false, 0, 0, 0, 0),
                        };
                        if complete {
                            self.archive_history();
                            self.status_top = nv_text::t("importer.ready_short").to_string();
                            self.set_status(&nv_text::tf("transfer.done_all", &[&done_n, &dest_n]));
                        } else if cancelled {
                            self.status_top = nv_text::t("importer.ready_short").to_string();
                            if let Some(p) = self.plan.as_mut() {
                                for s in p.run_states.iter_mut().filter(|s| **s == DestRunState::Running) {
                                    *s = DestRunState::Cancelled;
                                }
                            }
                            self.set_status(nv_text::t("transfer.cancelled_run"));
                        } else if failed_c > 0 || conflict_c > 0 {
                            // Not archived: the checklist stays current so Resume (or turning
                            // on Overwrite for the conflicts) picks up exactly here.
                            self.status_top = nv_text::t("transfer.state_failed").to_string();
                            self.set_status(&nv_text::tf("transfer.failed_summary", &[&failed_c, &conflict_c]));
                        }
                    }
                }
                Msg::UvcDevices(names) => {
                    self.uvc_devices = names;
                    self.uvc_loading = false;
                    self.uvc_enumerated = true;
                    if self.active_tab == SrcTab::Camera {
                        self.start_uvc_stream();
                    }
                }
                Msg::UvcFrame(img) => {
                    if self.uvc_active {
                        self.present_live_frame(img);
                        self.uvc_ready = true;
                    }
                }
                Msg::GphotoFrame(img) => {
                    if self.gp_live_req {
                        self.gp_ready = true;
                        self.present_live_frame(img);
                    }
                }
                Msg::GphotoFiles(files) => {
                    let mut parents: Vec<PathBuf> = Vec::new();
                    let items: Vec<Incoming> = files
                        .iter()
                        .filter_map(|p| {
                            if let Some(par) = p.parent() {
                                if !parents.contains(&par.to_path_buf()) {
                                    parents.push(par.to_path_buf());
                                }
                            }
                            std::fs::read(p).ok().map(|b| Incoming::File(p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "camera.jpg".into()), b))
                        })
                        .collect();
                    for par in parents {
                        let _ = std::fs::remove_dir_all(par);
                    }
                    if !items.is_empty() {
                        self.deliver(Source::Camera, items);
                    }
                }
                Msg::GphotoConfig { key, current, choices } => {
                    self.cam_cfg.insert(key, (current, choices));
                    invalidate(self.hwnd);
                }
                Msg::GpNote(s) => {
                    if !s.trim().is_empty() {
                        self.set_status(&s);
                    }
                }
                Msg::UvcStopped => {
                    self.uvc_active = false;
                    self.uvc_ready = false;
                    self.uvc_stop = None;
                    self.live_hist = None;
                    if !self.rec_is_gp {
                        self.recording = false;
                    }
                }
                Msg::RecordingDone(path, w, h) => {
                    self.recording = false;
                    self.rec_is_gp = false;
                    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    self.push_session(Source::Camera, nv_text::tf("importer.log_saved", &[&name]), w, h, Some(path.clone()), Thumb::Path(path));
                    self.set_status(&nv_text::tf("importer.video_saved", &[&name]));
                }
                Msg::RecordingFailed(e) => {
                    self.recording = false;
                    self.rec_is_gp = false;
                    let s = nv_text::tf("importer.video_failed", &[&e]);
                    self.fail(9008, &s);
                }
                Msg::Preview { gen, idx, dims, image } => {
                    if gen == self.preview_gen && self.selected == Some(idx) {
                        if matches!(self.preview_loading, Some((g, i)) if g == gen && i == idx) {
                            self.preview_loading = None;
                        }
                        match (dims, image) {
                            (Some((w, h)), Some(image)) => {
                                if let Some(it) = self.session.get_mut(idx) {
                                    if it.width == 0 {
                                        it.width = w;
                                        it.height = h;
                                    }
                                }
                                self.preview_ready = Some((idx, image));
                            }
                            _ => self.preview_failed = Some(idx),
                        }
                    }
                }
            }
        }
        invalidate(self.hwnd);
    }

    // ---------------------------------------------------------------------------------------------- text fields

    fn field_ti(&self, field: Field) -> &TextInput {
        match field {
            Field::Folder => &self.folder_ti,
            Field::Name => &self.name_ti,
            Field::Quality => &self.quality_ti,
            Field::Tether => &self.tether_ti,
            Field::MetaTitle => &self.meta_title_ti,
            Field::MetaDesc => &self.meta_desc_ti,
            Field::MetaCreator => &self.meta_creator_ti,
            Field::MetaCopyright => &self.meta_copyright_ti,
            Field::Keywords => &self.keywords_ti,
            Field::DestPath(i) => match self.dests.get(i) {
                Some(d) => &d.path_ti,
                None => &self.folder_ti,
            },
            Field::DestExt(i) => match self.dests.get(i) {
                Some(d) => &d.ext_ti,
                None => &self.folder_ti,
            },
            Field::SrcFolder => &self.src_ti,
        }
    }

    fn field_ti_mut(&mut self) -> &mut TextInput {
        match self.focus {
            Some(Field::Folder) => &mut self.folder_ti,
            Some(Field::Name) => &mut self.name_ti,
            Some(Field::Quality) => &mut self.quality_ti,
            Some(Field::Tether) => &mut self.tether_ti,
            Some(Field::MetaTitle) => &mut self.meta_title_ti,
            Some(Field::MetaDesc) => &mut self.meta_desc_ti,
            Some(Field::MetaCreator) => &mut self.meta_creator_ti,
            Some(Field::MetaCopyright) => &mut self.meta_copyright_ti,
            Some(Field::Keywords) => &mut self.keywords_ti,
            Some(Field::DestPath(i)) => match self.dests.get_mut(i) {
                Some(d) => &mut d.path_ti,
                None => &mut self.folder_ti,
            },
            Some(Field::DestExt(i)) => match self.dests.get_mut(i) {
                Some(d) => &mut d.ext_ti,
                None => &mut self.folder_ti,
            },
            Some(Field::SrcFolder) => &mut self.src_ti,
            None => &mut self.folder_ti,
        }
    }

    fn field_rect(&self, l: &Layout, field: Field) -> [f32; 4] {
        match field {
            Field::Folder => l.folder_field,
            Field::Name => l.name_field,
            // Two quality boxes share one field (Naming and Adjustments cards): while focused, the
            // box that was clicked is the one the caret math uses.
            Field::Quality => {
                if self.focus == Some(Field::Quality) && self.quality_focus_rect[2] > self.quality_focus_rect[0] {
                    self.quality_focus_rect
                } else {
                    l.quality_field
                }
            }
            Field::Tether => l.tether_field,
            Field::MetaTitle => l.meta_fields.first().copied().unwrap_or([0.0; 4]),
            Field::MetaDesc => l.meta_fields.get(1).copied().unwrap_or([0.0; 4]),
            Field::MetaCreator => l.meta_fields.get(2).copied().unwrap_or([0.0; 4]),
            Field::MetaCopyright => l.meta_fields.get(3).copied().unwrap_or([0.0; 4]),
            Field::Keywords => l.kw_field,
            Field::DestPath(i) => l.dest_cards.get(i).map(|c| c.path).unwrap_or([0.0; 4]),
            Field::DestExt(i) => l.dest_cards.get(i).map(|c| c.ext_field).unwrap_or([0.0; 4]),
            Field::SrcFolder => l.src_field,
        }
    }

    fn hit_field(&self, x: i32, y: i32) -> Option<Field> {
        let l = self.layout();
        let (fx, fy) = (x as f32, y as f32);
        // The Adjustments card's quality box is the same field as the Naming card's.
        if gfx::contains(l.quality_field_adj, fx, fy) {
            return Some(Field::Quality);
        }
        // Destination cards (SD / External centre): path always, extensions only when shown.
        for (i, card) in l.dest_cards.iter().enumerate() {
            if gfx::contains(card.path, fx, fy) {
                return Some(Field::DestPath(i));
            }
            if card.ext_field[2] > card.ext_field[0] && gfx::contains(card.ext_field, fx, fy) {
                return Some(Field::DestExt(i));
            }
        }
        for field in [Field::Folder, Field::Name, Field::Quality, Field::Tether, Field::MetaTitle, Field::MetaDesc, Field::MetaCreator, Field::MetaCopyright, Field::Keywords, Field::SrcFolder] {
            if gfx::contains(self.field_rect(&l, field), fx, fy) {
                return Some(field);
            }
        }
        None
    }

    /// The character boundary of `field` closest to window x (the way the box is drawn: scrolled so the caret stays in view).
    fn index_at(&mut self, field: Field, x: i32) -> usize {
        let l = self.layout();
        let rect = self.field_rect(&l, field);
        let d = self.dpi;
        let px = (12.0 * d).round() as i32;
        let pad = 10.0 * d;
        let ti = self.field_ti(field);
        let chars = ti.chars.clone();
        let cursor = ti.cursor.min(chars.len());
        let view_w = (rect[2] - rect[0]) - 2.0 * pad;
        let caret_x = self.text.width(&chars[..cursor].iter().collect::<String>(), px) as f32;
        let shift = (caret_x - view_w + 2.0).max(0.0);
        let rel = x as f32 - rect[0] - pad + shift;
        let (mut best, mut best_d) = (0usize, f32::MAX);
        for i in 0..=chars.len() {
            let w = self.text.width(&chars[..i].iter().collect::<String>(), px) as f32;
            let dist = (w - rel).abs();
            if dist < best_d {
                best_d = dist;
                best = i;
            }
        }
        best
    }

    fn focus_field_at(&mut self, field: Field, x: i32, y: i32) {
        if self.focus != Some(field) {
            self.commit_field(false);
            self.focus = Some(field);
            self.dest_text_before = match field {
                Field::DestPath(i) => self.dests.get(i).map(|d| d.path_ti.text()),
                Field::DestExt(i) => self.dests.get(i).map(|d| d.ext_ti.text()),
                _ => None,
            };
        }
        if field == Field::Quality {
            let l = self.layout();
            self.quality_focus_rect = if gfx::contains(l.quality_field_adj, x as f32, y as f32) {
                l.quality_field_adj
            } else {
                l.quality_field
            };
        }
        let idx = self.index_at(field, x);
        let shift = nv_win::modifiers().shift;
        match field {
            Field::Folder => self.folder_ti.click_at(idx, shift),
            Field::Name => self.name_ti.click_at(idx, shift),
            Field::Quality => self.quality_ti.click_at(idx, shift),
            Field::Tether => self.tether_ti.click_at(idx, shift),
            Field::MetaTitle => self.meta_title_ti.click_at(idx, shift),
            Field::MetaDesc => self.meta_desc_ti.click_at(idx, shift),
            Field::MetaCreator => self.meta_creator_ti.click_at(idx, shift),
            Field::MetaCopyright => self.meta_copyright_ti.click_at(idx, shift),
            Field::Keywords => self.keywords_ti.click_at(idx, shift),
            Field::DestPath(i) => {
                if let Some(d) = self.dests.get_mut(i) {
                    d.path_ti.click_at(idx, shift);
                }
            }
            Field::DestExt(i) => {
                if let Some(d) = self.dests.get_mut(i) {
                    d.ext_ti.click_at(idx, shift);
                }
            }
            Field::SrcFolder => self.src_ti.click_at(idx, shift),
        }
        self.field_drag = true;
        invalidate(self.hwnd);
    }

    fn double_click_field(&mut self, x: i32, y: i32) {
        let Some(field) = self.hit_field(x, y) else { return };
        if self.focus != Some(field) {
            self.commit_field(false);
            self.focus = Some(field);
            self.dest_text_before = match field {
                Field::DestPath(i) => self.dests.get(i).map(|d| d.path_ti.text()),
                Field::DestExt(i) => self.dests.get(i).map(|d| d.ext_ti.text()),
                _ => None,
            };
        }
        if field == Field::Quality {
            let l = self.layout();
            self.quality_focus_rect = if gfx::contains(l.quality_field_adj, x as f32, y as f32) {
                l.quality_field_adj
            } else {
                l.quality_field
            };
        }
        let idx = self.index_at(field, x);
        let ti = match field {
            Field::Folder => &mut self.folder_ti,
            Field::Name => &mut self.name_ti,
            Field::Quality => &mut self.quality_ti,
            Field::Tether => &mut self.tether_ti,
            Field::MetaTitle => &mut self.meta_title_ti,
            Field::MetaDesc => &mut self.meta_desc_ti,
            Field::MetaCreator => &mut self.meta_creator_ti,
            Field::MetaCopyright => &mut self.meta_copyright_ti,
            Field::Keywords => &mut self.keywords_ti,
            Field::DestPath(i) => match self.dests.get_mut(i) {
                Some(d) => &mut d.path_ti,
                None => &mut self.folder_ti,
            },
            Field::DestExt(i) => match self.dests.get_mut(i) {
                Some(d) => &mut d.ext_ti,
                None => &mut self.folder_ti,
            },
            Field::SrcFolder => &mut self.src_ti,
        };
        if !ti.chars.is_empty() {
            ti.select_word_at(idx.min(ti.chars.len() - 1));
        }
        self.field_drag = false;
        invalidate(self.hwnd);
    }

    fn field_key(&mut self, vk: u32) {
        let Some(field) = self.focus else { return };
        let m = nv_win::modifiers();
        let out = {
            let ti = match field {
                Field::Folder => &mut self.folder_ti,
                Field::Name => &mut self.name_ti,
                Field::Quality => &mut self.quality_ti,
                Field::Tether => &mut self.tether_ti,
                Field::MetaTitle => &mut self.meta_title_ti,
                Field::MetaDesc => &mut self.meta_desc_ti,
                Field::MetaCreator => &mut self.meta_creator_ti,
                Field::MetaCopyright => &mut self.meta_copyright_ti,
                Field::Keywords => &mut self.keywords_ti,
                Field::DestPath(i) => match self.dests.get_mut(i) {
                    Some(d) => &mut d.path_ti,
                    None => &mut self.folder_ti,
                },
                Field::DestExt(i) => match self.dests.get_mut(i) {
                    Some(d) => &mut d.ext_ti,
                    None => &mut self.folder_ti,
                },
                Field::SrcFolder => &mut self.src_ti,
            };
            ti.key(vk, m.ctrl, m.shift)
        };
        match out {
            Outcome::Handled => invalidate(self.hwnd),
            Outcome::Clipboard(op) => self.box_clip(op),
            Outcome::Enter | Outcome::Escape => {
                // Enter commits; Escape leaves the field (a second Escape closes, with the values saved).
                self.commit_field(true);
                invalidate(self.hwnd);
            }
            Outcome::Tab => {
                self.commit_field(false);
                // The tether field only exists on the Camera tab; Tab skips it elsewhere.
                let next = match field {
                    Field::Folder => Field::Name,
                    Field::Name => if self.active_tab == SrcTab::Camera { Field::Tether } else { Field::Quality },
                    Field::Tether => Field::Quality,
                    Field::Quality => Field::MetaTitle,
                    Field::MetaTitle => Field::MetaDesc,
                    Field::MetaDesc => Field::MetaCreator,
                    Field::MetaCreator => Field::MetaCopyright,
                    Field::MetaCopyright => Field::Keywords,
                    // Then the source folder and the destination fields (SD / External tab).
                    Field::Keywords => {
                        if self.active_tab == SrcTab::Drive {
                            Field::SrcFolder
                        } else {
                            Field::Folder
                        }
                    }
                    Field::SrcFolder => {
                        if self.dests.is_empty() {
                            Field::Folder
                        } else {
                            Field::DestPath(0)
                        }
                    }
                    Field::DestPath(i) => {
                        if self.dests.get(i).is_some_and(|d| d.filter.uses_exts()) {
                            Field::DestExt(i)
                        } else if i + 1 < self.dests.len() {
                            Field::DestPath(i + 1)
                        } else {
                            Field::Folder
                        }
                    }
                    Field::DestExt(i) => {
                        if i + 1 < self.dests.len() {
                            Field::DestPath(i + 1)
                        } else {
                            Field::Folder
                        }
                    }
                };
                self.focus = Some(next);
                self.dest_text_before = match next {
                    Field::DestPath(i) => self.dests.get(i).map(|d| d.path_ti.text()),
                    Field::DestExt(i) => self.dests.get(i).map(|d| d.ext_ti.text()),
                    _ => None,
                };
                match next {
                    Field::Folder => self.folder_ti.click_at(self.folder_ti.chars.len(), false),
                    Field::Name => self.name_ti.click_at(self.name_ti.chars.len(), false),
                    Field::Quality => {
                        self.quality_focus_rect = self.layout().quality_field;
                        self.quality_ti.click_at(self.quality_ti.chars.len(), false);
                    }
                    Field::Tether => self.tether_ti.click_at(self.tether_ti.chars.len(), false),
                    Field::MetaTitle => self.meta_title_ti.click_at(self.meta_title_ti.chars.len(), false),
                    Field::MetaDesc => self.meta_desc_ti.click_at(self.meta_desc_ti.chars.len(), false),
                    Field::MetaCreator => self.meta_creator_ti.click_at(self.meta_creator_ti.chars.len(), false),
                    Field::MetaCopyright => self.meta_copyright_ti.click_at(self.meta_copyright_ti.chars.len(), false),
                    Field::Keywords => self.keywords_ti.click_at(self.keywords_ti.chars.len(), false),
                    Field::DestPath(i) => {
                        if let Some(d) = self.dests.get_mut(i) {
                            let n = d.path_ti.chars.len();
                            d.path_ti.click_at(n, false);
                        }
                    }
                    Field::DestExt(i) => {
                        if let Some(d) = self.dests.get_mut(i) {
                            let n = d.ext_ti.chars.len();
                            d.ext_ti.click_at(n, false);
                        }
                    }
                    Field::SrcFolder => {
                        let n = self.src_ti.chars.len();
                        self.src_ti.click_at(n, false);
                    }
                }
                invalidate(self.hwnd);
            }
            Outcome::Ignored => {}
        }
    }

    /// Cut / copy / paste in the focused field.
    fn box_clip(&mut self, op: Clip) {
        let Some(field) = self.focus else { return };
        let hwnd = self.hwnd;
        match op {
            Clip::Copy => {
                let t = self.field_ti(field).selected_text();
                if !t.is_empty() {
                    let _ = nv_win::shell::clipboard_copy_text(hwnd, &t);
                }
            }
            Clip::Cut => {
                let t = match field {
                    Field::Folder => self.folder_ti.cut(),
                    Field::Name => self.name_ti.cut(),
                    Field::Quality => self.quality_ti.cut(),
                    Field::Tether => self.tether_ti.cut(),
                    Field::MetaTitle => self.meta_title_ti.cut(),
                    Field::MetaDesc => self.meta_desc_ti.cut(),
                    Field::MetaCreator => self.meta_creator_ti.cut(),
                    Field::MetaCopyright => self.meta_copyright_ti.cut(),
                    Field::Keywords => self.keywords_ti.cut(),
                    Field::DestPath(i) => self.dests.get_mut(i).map(|d| d.path_ti.cut()).unwrap_or_default(),
                    Field::DestExt(i) => self.dests.get_mut(i).map(|d| d.ext_ti.cut()).unwrap_or_default(),
                    Field::SrcFolder => self.src_ti.cut(),
                };
                if !t.is_empty() {
                    let _ = nv_win::shell::clipboard_copy_text(hwnd, &t);
                }
            }
            Clip::Paste => {
                if let Some(t) = nv_win::files::clipboard_text(hwnd) {
                    match field {
                        Field::Folder => self.folder_ti.insert_str(&t),
                        Field::Name => self.name_ti.insert_str(&t),
                        Field::Quality => self.quality_ti.insert_str(&t),
                        Field::Tether => self.tether_ti.insert_str(&t),
                        Field::MetaTitle => self.meta_title_ti.insert_str(&t),
                        Field::MetaDesc => self.meta_desc_ti.insert_str(&t),
                        Field::MetaCreator => self.meta_creator_ti.insert_str(&t),
                        Field::MetaCopyright => self.meta_copyright_ti.insert_str(&t),
                        Field::Keywords => self.keywords_ti.insert_str(&t),
                        Field::DestPath(i) => {
                            if let Some(d) = self.dests.get_mut(i) {
                                d.path_ti.insert_str(&t);
                            }
                        }
                        Field::DestExt(i) => {
                            if let Some(d) = self.dests.get_mut(i) {
                                d.ext_ti.insert_str(&t);
                            }
                        }
                        Field::SrcFolder => self.src_ti.insert_str(&t),
                    }
                }
            }
        }
        invalidate(self.hwnd);
    }

    // ---------------------------------------------------------------------------------------------- presses

    fn press(&mut self, x: i32, y: i32) {
        self.tip_hide();
        if self.show_help {
            // A click puts the help page away (and does nothing else).
            self.show_help = false;
            invalidate(self.hwnd);
            return;
        }
        if let Some(field) = self.hit_field(x, y) {
            self.focus_field_at(field, x, y);
            return;
        }
        self.commit_field(false);
        match self.hit_at(x, y) {
            Some(Hit::Back) => {
                self.persist();
                self.cancel_transfer();
                self.stop_watch();
                self.stop_uvc_stream();
                self.go_back();
                nv_win::quit();
            }
            Some(Hit::Close) => self.close_now(),
            Some(Hit::Tab(i)) => {
                let tab = match i {
                    0 => SrcTab::Screen,
                    1 => SrcTab::Clipboard,
                    2 => SrcTab::File,
                    3 => SrcTab::Drive,
                    _ => SrcTab::Camera,
                };
                self.select_tab(tab);
            }
            Some(Hit::ShotRegion) => self.screenshot(true),
            Some(Hit::ShotFull) => self.screenshot(false),
            Some(Hit::ClipBtn) => self.from_clipboard(),
            Some(Hit::StageSave) => self.bulk_save_staged(false),
            Some(Hit::StageSaveClear) => self.bulk_save_staged(true),
            Some(Hit::StageNameMode) => {
                self.stage_name_original = !self.stage_name_original;
                invalidate(self.hwnd);
            }
            Some(Hit::StageClear) => self.clear_staged(),
            Some(Hit::FileBtn) => self.from_file(),
            Some(Hit::FolderBtn) => self.from_folder(),
            Some(Hit::ScannerBtn) => self.scan(false),
            Some(Hit::DriveRow(i)) => {
                if !self.transfer_running && self.drive_sel != Some(i) {
                    self.drive_sel = Some(i);
                    if let Some(d) = self.drives.get(i) {
                        let root = d.root.clone();
                        self.set_source_path(root);
                    }
                }
                invalidate(self.hwnd);
            }
            Some(Hit::DriveRefresh) => self.ensure_drives(true),
            Some(Hit::SrcBrowse) => {
                if !self.transfer_running {
                    let current = self.src_ti.text();
                    let start = if Path::new(current.trim()).is_dir() {
                        Some(PathBuf::from(current.trim()))
                    } else {
                        self.selected_drive().map(|d| d.root)
                    };
                    if let Some(p) = nv_win::shell::pick_folder(self.hwnd, nv_text::t("transfer.src_folder_pick"), start.as_deref()) {
                        self.set_source_path(p);
                    }
                }
                invalidate(self.hwnd);
            }
            Some(Hit::DriveAddDest) => {
                if !self.transfer_running && self.dests.len() < 4 {
                    self.dests.push(DestCfg::new(""));
                    self.invalidate_plan();
                    self.save_transfer_cfg();
                }
                invalidate(self.hwnd);
            }
            Some(Hit::DriveOrderCycle) => {
                if !self.transfer_running {
                    self.transfer_order = match self.transfer_order {
                        importer::TransferOrder::Card => importer::TransferOrder::Name,
                        importer::TransferOrder::Name => importer::TransferOrder::Size,
                        importer::TransferOrder::Size => importer::TransferOrder::Type,
                        importer::TransferOrder::Type => importer::TransferOrder::Card,
                    };
                    self.invalidate_plan();
                    self.save_transfer_cfg();
                }
                invalidate(self.hwnd);
            }
            Some(Hit::DriveModeCycle) => {
                if !self.transfer_running {
                    self.transfer_mode = self.transfer_mode.next();
                    self.save_transfer_cfg();
                }
                invalidate(self.hwnd);
            }
            Some(Hit::DriveBuild) => self.build_transfer_plan(),
            Some(Hit::DriveStart) => self.start_transfer(),
            Some(Hit::DrivePause) => {
                if self.transfer_running {
                    self.toggle_pause_transfer();
                }
            }
            Some(Hit::DriveCancel) => {
                if self.transfer_running {
                    self.cancel_transfer();
                }
            }
            Some(Hit::DriveExport) => self.export_transfer(),
            Some(Hit::ChecklistFilter) => {
                self.checklist_filter = (self.checklist_filter + 1) % 5;
                self.checklist_scroll = 0.0;
                invalidate(self.hwnd);
            }
            Some(Hit::DriveOverwrite) => {
                // Applies from the next Start (a running worker keeps the snapshot it took);
                // conflicts already flagged stay flagged until then.
                self.overwrite = !self.overwrite;
                self.save_transfer_cfg();
                invalidate(self.hwnd);
            }
            Some(Hit::DriveOpenLogs) => {
                let _ = std::fs::create_dir_all(transfers_dir());
                nv_win::shell::reveal_in_explorer(&transfers_dir());
            }
            Some(Hit::DestDrag(i)) => {
                if !self.transfer_running {
                    self.dest_drag = Some((i, y as f32, y as f32));
                }
                invalidate(self.hwnd);
            }
            Some(Hit::DestExplorer(i)) => {
                if let Some(d) = self.dests.get(i) {
                    let root = d.root();
                    if root.is_dir() {
                        nv_win::shell::reveal_in_explorer(&root);
                    }
                }
            }
            Some(Hit::DestBrowse(i)) => {
                if !self.transfer_running {
                    if let Some(dest) = self.dests.get(i) {
                        let current = dest.path_ti.text();
                        let start = if current.trim().is_empty() {
                            self.transfer_source()
                        } else {
                            Some(PathBuf::from(current.trim()))
                        };
                        if let Some(p) = nv_win::shell::pick_folder(self.hwnd, nv_text::t("transfer.destinations"), start.as_deref()) {
                            if let Some(d) = self.dests.get_mut(i) {
                                d.path_ti = TextInput::new(&p.display().to_string());
                            }
                            self.invalidate_plan();
                            self.save_transfer_cfg();
                        }
                    }
                }
                invalidate(self.hwnd);
            }
            Some(Hit::DestRemove(i)) => {
                if !self.transfer_running && i < self.dests.len() {
                    self.dests.remove(i);
                    self.focus = None;
                    self.dest_text_before = None;
                    self.invalidate_plan();
                    self.save_transfer_cfg();
                }
                invalidate(self.hwnd);
            }
            Some(Hit::DestFilter(i)) => {
                if !self.transfer_running {
                    if let Some(d) = self.dests.get_mut(i) {
                        d.filter = d.filter.next();
                    }
                    self.invalidate_plan();
                    self.save_transfer_cfg();
                }
                invalidate(self.hwnd);
            }
            Some(Hit::DestToggle(i)) => {
                if !self.transfer_running {
                    if let Some(d) = self.dests.get_mut(i) {
                        d.enabled = !d.enabled;
                    }
                    self.invalidate_plan();
                    self.save_transfer_cfg();
                }
                invalidate(self.hwnd);
            }
            Some(Hit::CamShoot) => self.press_shutter(),
            Some(Hit::CamWatch) => self.toggle_watch(),
            Some(Hit::BrowseTether) => {
                let current = self.tether_ti.text();
                let start = if current.trim().is_empty() {
                    Settings::load().more.tether_dir.trim().to_string()
                } else {
                    current.trim().to_string()
                };
                if let Some(p) = nv_win::shell::pick_folder(self.hwnd, nv_text::t("importer.pick_tether"), Some(Path::new(&start))) {
                    self.tether_ti = TextInput::new(&p.display().to_string());
                    self.persist();
                }
            }
            Some(Hit::BrowseFolder) => {
                let current = self.folder_ti.text();
                if let Some(p) = nv_win::shell::pick_folder(self.hwnd, nv_text::t("importer.pick_folder"), Some(Path::new(current.trim()))) {
                    self.folder_ti = TextInput::new(&p.display().to_string());
                    self.persist();
                }
            }
            Some(Hit::After(i)) => {
                self.after_idx = i;
                self.persist();
                invalidate(self.hwnd);
            }
            Some(Hit::FormatCycle) => {
                self.format_idx = (self.format_idx + 1) % importer::FORMATS.len();
                self.persist();
                invalidate(self.hwnd);
            }
            Some(Hit::ToggleEdit) => {
                self.edit_after = !self.edit_after;
                self.persist();
                invalidate(self.hwnd);
            }
            Some(Hit::ToggleRaw) => {
                self.raw_look = !self.raw_look;
                // Camera look (the camera's own processing) or sensor data: shared with the other programs.
                let mode = if self.raw_look { nv_codecs::RawMode::Preview } else { nv_codecs::RawMode::Full };
                let _ = Settings::change(|s| s.raw_mode = mode);
                nv_codecs::set_raw_mode(mode);
                self.set_status(nv_text::t(if self.raw_look { "importer.raw_camera_look" } else { "importer.raw_sensor_data" }));
                invalidate(self.hwnd);
            }
            Some(Hit::ShowFolder) => {
                let dir = self.folder_ti.text();
                nv_win::shell::reveal_in_explorer(Path::new(dir.trim()));
            }
            Some(Hit::ToggleLeft) => {
                self.left_collapsed = !self.left_collapsed;
                invalidate(self.hwnd);
            }
            Some(Hit::ToggleRight) => {
                self.right_collapsed = !self.right_collapsed;
                invalidate(self.hwnd);
            }
            Some(Hit::LiveBadge) => self.back_to_live(),
            Some(Hit::FloatShutter) => self.press_shutter(),
            Some(Hit::CardHead(i)) => {
                if i < self.card_open.len() {
                    self.card_open[i] = !self.card_open[i];
                    if self.card_open[i] && i >= 8 {
                        self.refresh_cam_cfg();
                    }
                }
                invalidate(self.hwnd);
            }
            Some(Hit::CfgBtn(row, dir)) => {
                if row == 6 {
                    // Kelvin: step the colour temperature in 100 K steps.
                    let cur: i32 = self.cam_cfg.get("/main/imgsettings/colortemperature").and_then(|(c, _)| c.trim().parse().ok()).unwrap_or(5200);
                    let next = (cur + dir * 100).clamp(2500, 10000);
                    self.gp_send(GpCmd::SetConfig("/main/imgsettings/colortemperature".to_string(), next.to_string()));
                } else if let Some((key, _)) = CFG_ROWS.get(row) {
                    match self.cam_cfg.get(*key).cloned() {
                        Some((cur, choices)) if !choices.is_empty() => {
                            let idx = choices.iter().position(|c| c == &cur).unwrap_or(0) as i32;
                            let next_idx = (idx + dir).rem_euclid(choices.len() as i32) as usize;
                            self.gp_send(GpCmd::SetConfig((*key).to_string(), choices[next_idx].clone()));
                        }
                        _ => {
                            self.gp_send(GpCmd::GetConfig((*key).to_string()));
                        }
                    }
                }
                invalidate(self.hwnd);
            }
            Some(Hit::ShootBtn(idx)) => {
                let dir: i32 = if idx % 2 == 0 { -1 } else { 1 };
                match idx / 2 {
                    0 => self.timer_secs = (self.timer_secs as i32 + dir).clamp(0, 120) as u32,
                    1 => self.burst_count = (self.burst_count as i32 + dir).clamp(1, 20) as u32,
                    2 => self.bracket_count = (self.bracket_count as i32 + dir).clamp(1, 9) as u32,
                    3 => self.bracket_step = (self.bracket_step + dir).clamp(-30, 30),
                    _ => self.cap_dest = self.cap_dest.cycle(dir),
                }
                invalidate(self.hwnd);
            }
            Some(Hit::CamCycle(dir)) => {
                if self.cam_names.len() > 1 {
                    if self.gp_live_req {
                        self.gp_send(GpCmd::Live(false));
                    }
                    let n = self.cam_names.len() as i32;
                    self.cam_index = (self.cam_index as i32 + dir).rem_euclid(n) as usize;
                    self.apply_cam_port();
                    self.cam_cfg.clear();
                    self.refresh_cam_cfg();
                    if self.gp_live_req {
                        self.gp_send(GpCmd::Live(true));
                        self.gp_ready = false;
                    }
                    if let Some(name) = self.cam_names.get(self.cam_index).cloned() {
                        self.set_status(&name);
                    }
                }
                invalidate(self.hwnd);
            }
            Some(Hit::ShutterCard) => self.press_shutter(),
            Some(Hit::VideoCard) => self.toggle_video(),
            Some(Hit::WinUsbBtn) => self.install_winusb(),
            Some(Hit::ScopeBtn(i)) => {
                self.scope_mode = ScopeMode::from_index(i);
                invalidate(self.hwnd);
            }
            Some(Hit::LeftHead(i)) => {
                match i {
                    0 => self.meta_open = !self.meta_open,
                    1 => self.tags_open = !self.tags_open,
                    _ => self.info_open = !self.info_open,
                }
                invalidate(self.hwnd);
            }
            Some(Hit::MetaFromCam) => {
                // Fill the editor from the camera's own owner/artist/copyright settings.
                let from_cam = |k: &str| self.cam_cfg.get(k).map(|(c, _)| c.clone()).filter(|s| !s.is_empty());
                if let Some(v) = from_cam("/main/settings/ownername") {
                    self.meta_creator_ti = TextInput::new(&v);
                } else if let Some(v) = from_cam("/main/settings/artist") {
                    self.meta_creator_ti = TextInput::new(&v);
                }
                if let Some(v) = from_cam("/main/settings/copyright") {
                    self.meta_copyright_ti = TextInput::new(&v);
                }
                invalidate(self.hwnd);
            }
            Some(Hit::VcBtn(i)) => self.vc_press(i),
            Some(Hit::FocusBtn(i)) => {
                let supported = self.uvc_active && self.uvc_focus.lock().map(|g| g.supported).unwrap_or(false);
                if supported {
                    let delta = [-4, -1, 1, 4][i.min(3)];
                    if let Ok(mut g) = self.uvc_focus.lock() {
                        g.delta += delta;
                    }
                } else {
                    let s = nv_text::t("importer.focus_none").to_string();
                    self.fail(9006, &s);
                }
            }
            Some(Hit::GuideCycle) => {
                self.guide = self.guide.next();
                invalidate(self.hwnd);
            }
            Some(Hit::GuideFlipH) => {
                self.guide_flip_h = !self.guide_flip_h;
                invalidate(self.hwnd);
            }
            Some(Hit::GuideFlipV) => {
                self.guide_flip_v = !self.guide_flip_v;
                invalidate(self.hwnd);
            }
            Some(Hit::ToggleUvc) => {
                self.uvc_enabled = !self.uvc_enabled;
                if self.uvc_enabled {
                    self.start_uvc_stream();
                } else {
                    self.stop_uvc_stream();
                }
                invalidate(self.hwnd);
            }
            Some(Hit::UvcNext) => {
                if self.uvc_devices.len() > 1 {
                    self.stop_uvc_stream();
                    self.uvc_index = (self.uvc_index + 1) % self.uvc_devices.len();
                    self.start_uvc_stream();
                }
                invalidate(self.hwnd);
            }
            Some(Hit::Film(idx)) => {
                self.strip_scroll = self.layout().film_scroll;
                self.click_thumb(idx);
            }
            Some(Hit::ZoomOut) => self.zoom_step(1.0 / 1.25, None),
            Some(Hit::ZoomIn) => self.zoom_step(1.25, None),
            Some(Hit::ZoomPct) => {
                self.reset_zoom();
                invalidate(self.hwnd);
            }
            _ => {
                // No hit: dragging the picture pans it while zoomed past fit (in live view it
                // pans the digital-zoom window instead).
                let l = self.layout();
                if gfx::contains(l.preview, x as f32, y as f32) {
                    if self.live_active() {
                        self.pan_drag = Some((x as f32, y as f32));
                    } else if let Some((_, fit)) = self.preview_disp(&l) {
                        let s = self.zoom_pct.map(|p| p / 100.0).unwrap_or(fit);
                        if s > fit * 1.001 {
                            self.pan_drag = Some((x as f32, y as f32));
                        }
                    }
                }
            }
        }
        invalidate(self.hwnd);
    }

    fn go_back(&self) {
        use nv_win::instance::{send_to, OpenRequest, Program};
        let dir = if self.start_dir.as_os_str().is_empty() { None } else { Some(self.start_dir.display().to_string()) };
        let req = OpenRequest { path: dir, gallery: true, from_gallery: false, enter: false };
        if !send_to(Program::Gallery, &req) {
            if let Some(exe) = std::env::current_exe().ok().map(|e| e.with_file_name("nugallery.exe")).filter(|p| p.is_file()) {
                let mut cmd = std::process::Command::new(exe);
                if let Some(d) = &req.path {
                    cmd.arg(d);
                }
                if let Ok(c) = cmd.spawn() {
                    nv_win::instance::allow_foreground(c.id());
                }
            }
        }
        let _ = self.from_gallery;
    }

    // ---------------------------------------------------------------------------------------------- the sources

    fn screenshot(&mut self, region: bool) {
        // The window steps aside (and the desktop repaints) before the screen is taken.
        nv_win::set_visible(self.hwnd, false);
        std::thread::sleep(std::time::Duration::from_millis(350));
        let (left, top, _, _) = capture::virtual_screen();
        let result = match capture::capture_desktop() {
            Ok(full) => {
                if region {
                    match nv_win::regionpick::pick(&full, left, top) {
                        Some(r) => Some(nv_win::regionpick::crop(&full, r)),
                        None => None,
                    }
                } else {
                    Some(full)
                }
            }
            Err(e) => {
                nv_win::set_visible(self.hwnd, true);
                let s = nv_text::tf("importer.shot_failed", &[&e]);
                self.fail(9009, &s);
                invalidate(self.hwnd);
                return;
            }
        };
        nv_win::set_visible(self.hwnd, true);
        match result {
            Some(s) => self.deliver(Source::Screenshot, vec![Incoming::Pixels(s)]),
            None => self.set_status(nv_text::t("importer.cancelled")),
        }
        invalidate(self.hwnd);
    }

    // ---------------------------------------------------------------------------------------------- clipboard history, in RAM
    //
    // The Windows clipboard history (up to 25 items, kept by Windows itself) is the
    // accumulation: whatever the user copies, from any program, lands there whether or not
    // this window was open. Reading it (`transfer::clipboard_history`, on a thread) copies
    // each picture's encoded bytes into RAM here — no hook, no polling, no disk writes — and
    // the strip is ours to manage from then on: copy an item back out, bulk-save it to the
    // destination folder, keep it, or remove it. A read is triggered by entering the tab, by
    // the Paste button, or by the clipboard sequence number moving (one cheap call, in
    // `refresh_clip_status`); items already taken are skipped by their history timestamp, so
    // repeats cost nothing. If Windows refuses the read (history off / access denied), the
    // current clipboard item alone is taken the same way (`merge_current_clipboard`).

    /// Put one clipboard-history item on the strip (RAM bytes, or a real file by reference).
    fn push_ram_item(&mut self, name: String, thumb: Thumb, w: u32, h: u32, ram_bytes: Option<Vec<u8>>, src_path: Option<PathBuf>, unix: i64) {
        self.push_session(Source::Clipboard, name.clone(), w, h, None, thumb);
        if let Some(last) = self.session.last_mut() {
            last.ram_bytes = ram_bytes;
            last.src_path = src_path;
            last.orig_name = name;
            if unix > 0 {
                last.time = time_of(unix);
            }
        }
    }

    /// Take a picture's encoded bytes into RAM (a history bitmap, a container piece from a
    /// drop). Identical bytes already on the strip are not taken twice.
    fn add_ram_bytes(&mut self, name: &str, bytes: Vec<u8>, unix: i64) -> bool {
        let key = bytes_key(&bytes);
        if self.session.iter().any(|it| it.ram_bytes.as_ref().is_some_and(|b| bytes_key(b) == key)) {
            return false;
        }
        let ext = Path::new(name).extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_else(|| "png".into());
        let (thumb, w, h) = match nv_codecs::decode_bytes_hint(&bytes, &ext).ok().map(|im| im.finish_for_cpu()) {
            Some(im) => {
                let shot = Shot { width: im.width, height: im.height, rgba: im.rgba };
                let (w, h) = (shot.width, shot.height);
                (Thumb::Pixels(small_pixels(&shot)), w, h)
            }
            None => (Thumb::Pixels(Arc::new(Pixels::new(1, 1, vec![0, 0, 0, 255]))), 0, 0),
        };
        self.push_ram_item(name.to_string(), thumb, w, h, Some(bytes), None, unix);
        true
    }

    /// Take a real file into the strip by reference (its bytes are read only when saved).
    fn add_ram_path(&mut self, path: &Path, name: &str, unix: i64) -> bool {
        if self.session.iter().any(|it| it.src_path.as_deref() == Some(path)) {
            return false;
        }
        self.push_ram_item(name.to_string(), Thumb::Path(path.to_path_buf()), 0, 0, None, Some(path.to_path_buf()), unix);
        true
    }

    /// Take every file in `paths` into the strip by reference. Returns how many landed.
    fn add_ram_paths(&mut self, paths: &[PathBuf]) -> usize {
        let mut n = 0;
        for p in paths.iter().filter(|p| p.is_file()) {
            let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "picture.png".into());
            if self.add_ram_path(p, &name, 0) {
                n += 1;
            }
        }
        if n > 0 {
            self.set_status(&nv_text::tf("importer.stage_added", &[&n]));
        }
        n
    }

    /// Merge one history read into the strip (oldest first, as `clipboard_history` returns
    /// them). Timestamps already taken are skipped before their contents are touched again.
    fn merge_history(&mut self, items: Vec<nv_win::transfer::HistoryItemData>) -> usize {
        let mut n = 0;
        for it in items {
            if it.unix != 0 && !self.clip_seen.insert(it.unix) {
                continue;
            }
            let added = match (it.bytes, &it.path) {
                (Some(b), _) => self.add_ram_bytes(&it.name, b, it.unix),
                (None, Some(p)) => self.add_ram_path(p, &it.name, it.unix),
                (None, None) => false,
            };
            if added {
                n += 1;
            }
        }
        n
    }

    /// The fallback when the history cannot be read: take the clipboard's current picture
    /// and/or files into RAM. Duplicates of what's already on the strip are skipped.
    fn merge_current_clipboard(&mut self) -> usize {
        let mut n = 0;
        if let Some(shot) = capture::clipboard_image(self.hwnd) {
            let pixels = Pixels::new(shot.width, shot.height, shot.rgba.clone());
            if let Ok(bytes) = nv_editor::convert::encode(&pixels, nv_editor::convert::Out::Png, [255; 3], None) {
                let key = bytes_key(&bytes);
                if !self.session.iter().any(|it| it.ram_bytes.as_ref().is_some_and(|b| bytes_key(b) == key)) {
                    let name = format!("Pasted {}.png", now_stamp().replace(':', "").replace('-', ""));
                    let (w, h) = (shot.width, shot.height);
                    self.push_ram_item(name, Thumb::Pixels(small_pixels(&shot)), w, h, Some(bytes), None, 0);
                    n += 1;
                }
            }
        }
        for p in capture::clipboard_files(self.hwnd).into_iter().filter(|p| p.is_file()) {
            let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "picture.png".into());
            if self.add_ram_path(&p, &name, 0) {
                n += 1;
            }
        }
        n
    }

    /// Start a history read on a thread (or take the current item at once when the test
    /// kill-switch `NUIMPORTER_NO_HISTORY=1` is set). Auto-reads are rate-limited; the Paste
    /// button and entering the tab pass `force`.
    fn ensure_clip_history(&mut self, force: bool) {
        if self.clip_fetching {
            return;
        }
        if !force && self.last_clip_fetch.elapsed() < std::time::Duration::from_secs(2) {
            return;
        }
        self.last_clip_fetch = std::time::Instant::now();
        if std::env::var("NUIMPORTER_NO_HISTORY").ok().as_deref() == Some("1") {
            let added = self.merge_current_clipboard();
            self.clip_history_done(added);
            return;
        }
        self.clip_fetching = true;
        let seen = self.clip_seen.clone();
        let (tx, wake) = (self.tx.clone(), self.wake.clone());
        std::thread::spawn(move || {
            let r = nv_win::transfer::clipboard_history(&seen);
            let _ = tx.send(Msg::ClipHistory(r));
            wake();
        });
    }

    /// A history read landed (on a thread's answer, or the kill-switch's inline take):
    /// announce what it added, and run a pending test-hook bulk save.
    fn clip_history_done(&mut self, added: usize) {
        let announce = self.clip_fetch_announce;
        self.clip_fetch_announce = false;
        if added > 0 {
            self.set_status(&nv_text::tf("importer.stage_added", &[&added]));
        } else if announce && !self.session.iter().any(is_ram_item) {
            // Nothing new, and nothing held either: the clipboard (and history) had no
            // picture or file to take. (Re-pressing Paste with the item already on the
            // strip is a no-op, not an empty clipboard.)
            self.set_status(nv_text::t("importer.clipboard_empty"));
        }
        if self.pending_clip_bulk {
            self.pending_clip_bulk = false;
            self.bulk_save_staged(false);
        }
        invalidate(self.hwnd);
    }

    /// "From the clipboard (paste)": read the Windows clipboard history into the strip.
    fn from_clipboard(&mut self) {
        self.clip_fetch_announce = true;
        self.ensure_clip_history(true);
    }

    /// "RAM: X used · N items" for the Clipboard tab. The held bytes are just vector lengths
    /// — no disk is asked, and this stays cheap enough to run every frame.
    fn ram_info_line(&self) -> String {
        let mut total = 0u64;
        let mut count = 0usize;
        for it in &self.session {
            if is_ram_item(it) {
                count += 1;
                total += it.ram_bytes.as_ref().map(|b| b.len() as u64).unwrap_or(0);
            }
        }
        nv_text::tf("importer.ram_info", &[&fmt_bytes(total), &count])
    }

    /// After session items are removed: remap the selection and preview pin to the survivors
    /// (the pin is dropped with its picture), and forget per-index caches.
    fn remap_after_removal(&mut self, removed: &std::collections::HashSet<usize>) {
        let old_selected = self.selected;
        let old_pin = self.preview_pin;
        let mut map: Vec<Option<usize>> = Vec::with_capacity(self.session.len());
        let mut n = 0usize;
        for i in 0..self.session.len() {
            if removed.contains(&i) {
                map.push(None);
            } else {
                map.push(Some(n));
                n += 1;
            }
        }
        let pick = |old: Option<usize>| -> Option<usize> {
            let o = old?;
            if let Some(m) = map.get(o).copied().flatten() {
                return Some(m);
            }
            (o..map.len()).find_map(|i| map[i]).or_else(|| (0..o.min(map.len())).rev().find_map(|i| map[i]))
        };
        let new_selected = pick(old_selected);
        self.preview_pin = old_pin.and_then(|o| map.get(o).copied().flatten());
        let mut idx = 0usize;
        self.session.retain(|_| {
            let keep = !removed.contains(&idx);
            idx += 1;
            keep
        });
        self.thumb_failed.clear();
        self.overlay_cache.clear();
        self.overlay_still = None;
        self.selected = None;
        self.apply_selection(new_selected);
    }

    /// Remove session items (RAM-held bytes are freed with them; files already bulk-saved to
    /// the destination, and the real files history items point at, stay where they are).
    fn remove_session_items(&mut self, removed: &[usize]) {
        if removed.is_empty() {
            return;
        }
        let set: std::collections::HashSet<usize> = removed.iter().copied().collect();
        self.remap_after_removal(&set);
        invalidate(self.hwnd);
    }

    fn remove_session_item(&mut self, idx: usize) {
        if idx < self.session.len() {
            self.remove_session_items(&[idx]);
        }
    }

    fn toggle_keep(&mut self, idx: usize) {
        if let Some(it) = self.session.get_mut(idx) {
            if is_ram_item(it) {
                it.kept = !it.kept;
                invalidate(self.hwnd);
            }
        }
    }

    /// Bulk-save every RAM-held history item to the destination folder (the name pattern or
    /// the original names, per the cycle button). With `clear_after`, the items just saved
    /// (except kept ones) also leave the strip, freeing their RAM.
    fn bulk_save_staged(&mut self, clear_after: bool) {
        let targets: Vec<usize> = self.session.iter().enumerate().filter(|(_, it)| is_ram_item(it)).map(|(i, _)| i).collect();
        if targets.is_empty() {
            return self.set_status(nv_text::t("importer.stage_none"));
        }
        let prefs = self.prefs_of();
        let (saved, failed, done) = bulk_save_items(&mut self.session, &targets, &prefs, self.pictures.clone(), self.stage_name_original, utc());
        let metas: Vec<PathBuf> = done.iter().filter_map(|&i| self.session.get(i).and_then(|it| it.saved_path.clone())).collect();
        for p in &metas {
            self.apply_meta(p);
        }
        let mut status = nv_text::tf("importer.stage_saved", &[&saved, &failed]);
        if clear_after {
            let to_clear: Vec<usize> = done.into_iter().filter(|&i| !self.session[i].kept).collect();
            let cleared = to_clear.len();
            self.remove_session_items(&to_clear);
            if cleared > 0 {
                status = format!("{} · {}", status, nv_text::tf("importer.stage_cleared", &[&cleared]));
            }
        }
        self.set_status(&status);
        invalidate(self.hwnd);
    }

    /// Clear the strip without saving: every RAM-held history item except the kept ones.
    fn clear_staged(&mut self) {
        let targets: Vec<usize> = self.session.iter().enumerate().filter(|(_, it)| is_ram_item(it) && !it.kept).map(|(i, _)| i).collect();
        if targets.is_empty() {
            return self.set_status(nv_text::t("importer.stage_none"));
        }
        let msg = nv_text::tf("importer.stage_confirm_clear", &[&targets.len()]);
        if !nv_win::shell::confirm(self.hwnd, &msg) {
            return;
        }
        let n = targets.len();
        self.remove_session_items(&targets);
        self.set_status(&nv_text::tf("importer.stage_cleared", &[&n]));
    }

    /// (PowerShell exe, EDSDK.dll candidates in preference order) capture attempts for Canon
    /// bodies: one attempt per EDSDK runtime family present (the EU2-era runtime first — it
    /// covers the widest range of bodies — then the EU3 one), under the PowerShell whose
    /// bitness matches the DLLs found (Canon ships 32-bit EDSDK with EOS Utility).
    fn eds_attempts() -> Vec<(String, Vec<PathBuf>)> {
        // Test/escape hatch (like NUIMPORTER_TETHER_DIR): skip the EDSDK attempts entirely.
        if std::env::var("NUIMPORTER_NO_EDSDK").ok().as_deref() == Some("1") {
            return Vec::new();
        }
        let fam = |root: &Option<PathBuf>, subs: &[&str]| -> Vec<PathBuf> {
            let Some(r) = root else { return Vec::new() };
            subs.iter().map(|s| r.join(s)).filter(|p| p.is_file()).collect()
        };
        let pf86 = std::env::var_os("ProgramFiles(x86)").map(PathBuf::from);
        let pf = std::env::var_os("ProgramFiles").map(PathBuf::from);
        let eu3_32 = fam(&pf86, &["Canon\\EOS Utility\\EDSDK.dll", "Canon\\EOS Utility\\EU3\\EDSDK.dll"]);
        let eu2_32 = fam(&pf86, &["Canon\\EOS Utility\\EU2\\EDSDK.dll", "Canon\\EOS Utility\\EU2\\EOS Utility\\EDSDK.dll"]);
        let mut out = Vec::new();
        if !eu2_32.is_empty() || !eu3_32.is_empty() {
            let ps32 = std::env::var_os("WINDIR")
                .map(|w| PathBuf::from(w).join("SysWOW64\\WindowsPowerShell\\v1.0\\powershell.exe"))
                .filter(|p| p.is_file())
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| "powershell.exe".into());
            let mut first = eu2_32.clone();
            first.extend(eu3_32.clone());
            let both = !eu2_32.is_empty() && !eu3_32.is_empty();
            out.push((ps32.clone(), first));
            if both {
                let mut second = eu3_32;
                second.extend(eu2_32);
                out.push((ps32, second));
            }
        } else {
            let x64 = fam(&pf, &["Canon\\EOS Utility\\EDSDK.dll", "Canon\\EOS Utility\\EU3\\EDSDK.dll", "Canon\\EOS Utility\\EU2\\EDSDK.dll"]);
            if !x64.is_empty() {
                out.push(("powershell.exe".into(), x64));
            }
        }
        out
    }

    /// The libgphoto2 command-line tool (`gphoto2.exe`), the brand-independent PTP capture
    /// path, as (exe, bundled root): `NUIMPORTER_GPHOTO2` first, then the bundled runtime in
    /// a `gphoto2` folder next to this program (with its `lib/` camera/IO libraries — the
    /// caller then points CAMLIBS/IOLIBS/PATH at it, because an installed darktable sets those
    /// variables globally and would shadow this build), then beside this program, then PATH.
    /// None of these present = no gphoto2 attempt (like the optional ffmpeg / 7-Zip tools).
    fn gphoto2_exe() -> Option<(PathBuf, Option<PathBuf>)> {
        let want = |p: PathBuf| if p.is_file() { Some(p) } else { None };
        if let Some(p) = std::env::var_os("NUIMPORTER_GPHOTO2").map(PathBuf::from).and_then(want) {
            return Some((p, None));
        }
        if let Ok(me) = std::env::current_exe() {
            if let Some(dir) = me.parent() {
                let bundled = dir.join("gphoto2");
                if let Some(p) = want(bundled.join("gphoto2.exe")) {
                    return Some((p, Some(bundled)));
                }
                if let Some(p) = want(dir.join("gphoto2.exe")) {
                    return Some((p, None));
                }
            }
        }
        let path = std::env::var_os("PATH")?;
        std::env::split_paths(&path).filter_map(|d| want(d.join("gphoto2.exe"))).next().map(|p| (p, None))
    }

    /// A gphoto2 command: plain for an external tool, but for the bundled runtime it points
    /// CAMLIBS/IOLIBS at the bundled libraries and prepends the bundled folder to PATH (an
    /// installed darktable sets those variables globally and would shadow this build).
    fn gphoto2_cmd(exe: &Path, bundled_root: &Option<PathBuf>, args: &[&str], dir: Option<&Path>) -> std::process::Command {
        use std::os::windows::process::CommandExt;
        let mut cmd = std::process::Command::new(exe);
        cmd.args(args).creation_flags(0x0800_0000);
        if let Some(d) = dir {
            cmd.current_dir(d);
        }
        if let Some(root) = bundled_root {
            let first_subdir = |p: &Path| -> Option<PathBuf> {
                let mut v: Vec<PathBuf> = std::fs::read_dir(p).ok()?.flatten().map(|e| e.path()).filter(|x| x.is_dir()).collect();
                v.sort();
                v.into_iter().next()
            };
            if let Some(cl) = first_subdir(&root.join("lib/libgphoto2")) {
                cmd.env("CAMLIBS", cl);
            }
            if let Some(il) = first_subdir(&root.join("lib/libgphoto2_port")) {
                cmd.env("IOLIBS", il);
            }
            let old_path = std::env::var_os("PATH").unwrap_or_default();
            cmd.env("PATH", std::env::join_paths([root.clone(), PathBuf::from(&old_path)]).unwrap_or(old_path));
        }
        cmd
    }

    /// "Install WinUSB driver": launch Zadig elevated (bundled beside the programs, or
    /// downloaded and signature-checked on first use — see `nv_win::shell::open_zadig`) so
    /// the user can put the selected camera on the WinUSB driver libgphoto2 capture needs.
    /// Windows shows the UAC prompt; the swap is per camera and rolled back from Device
    /// Manager when no longer wanted.
    fn install_winusb(&mut self) {
        match nv_win::shell::open_zadig(self.hwnd) {
            Ok(()) => self.set_status(nv_text::t("importer.winusb_hint")),
            Err(e) => self.set_status(&nv_codecs::errors::tag(2004, &e)),
        }
    }

    /// The scanner's / camera's own Windows dialog (or a direct "take a picture" for a camera).
    fn scan(&mut self, camera: bool) {
        let out = std::env::temp_dir().join(format!("nuviewer-wia-{}-{}.png", std::process::id(), self.temp_seq));
        self.temp_seq += 1;
        let _ = std::fs::remove_file(&out);
        self.set_status(nv_text::t(if camera { "importer.cam_working" } else { "importer.scan_working" }));
        let run_ps = |exe: &str, script: &str| -> Option<String> {
            use std::os::windows::process::CommandExt;
            let o = std::process::Command::new(exe).args(["-NoProfile", "-STA", "-ExecutionPolicy", "Bypass", "-Command", script]).creation_flags(0x0800_0000).output().ok()?;
            Some(String::from_utf8_lossy(&o.stdout).into_owned() + &String::from_utf8_lossy(&o.stderr))
        };
        let try_script = |script: String| -> Option<String> { run_ps("powershell.exe", &script) };
        let mut said = None;
        if camera {
            // Canon bodies are shot through the Canon EDSDK (EOS Utility's own library), not WIA:
            // their WIA driver refuses capture commands and transfers. Any EDSDK failure falls
            // through to the WIA paths below.
            for (exe, cands) in Self::eds_attempts() {
                let dir = std::env::temp_dir().join(format!("nuviewer-eds-{}-{}", std::process::id(), self.temp_seq));
                self.temp_seq += 1;
                let _ = std::fs::create_dir_all(&dir);
                let Some(out_text) = run_ps(&exe, &importer::eds_take_picture_script(&dir, &cands, self.cam_index, self.cap_dest.to_core())) else { continue };
                if self.cap_dest == CapDest::Card && out_text.contains("CARDONLY|") {
                    // Saved on the card only: nothing was downloaded, and falling through would
                    // shoot again through the next path — so stop here.
                    let _ = std::fs::remove_dir_all(&dir);
                    self.set_status(nv_text::t("importer.saved_on_card"));
                    return;
                }
                let files: Vec<PathBuf> = out_text
                    .lines()
                    .filter_map(|l| l.trim().strip_prefix("FILE|").and_then(|r| r.rsplit_once('|')).map(|(p, _)| PathBuf::from(p)))
                    .filter(|p| p.is_file())
                    .collect();
                let items: Vec<Incoming> = files
                    .iter()
                    .filter_map(|p| std::fs::read(p).ok().map(|b| Incoming::File(p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "camera.jpg".into()), b)))
                    .collect();
                let _ = std::fs::remove_dir_all(&dir);
                said = Some(out_text);
                if !items.is_empty() {
                    self.deliver(Source::Camera, items);
                    return;
                }
            }
            // Universal PTP capture through libgphoto2 (other brands' cameras, and a Canon
            // fallback): only when a gphoto2 tool is installed somewhere we look.
            if let Some((exe, bundled_root)) = Self::gphoto2_exe() {
                let dir = std::env::temp_dir().join(format!("nuviewer-gphoto-{}-{}", std::process::id(), self.temp_seq));
                self.temp_seq += 1;
                let _ = std::fs::create_dir_all(&dir);
                let run_gp = |args: &[&str]| -> Option<String> {
                    let o = Self::gphoto2_cmd(&exe, &bundled_root, args, Some(&dir)).output().ok()?;
                    Some(String::from_utf8_lossy(&o.stdout).into_owned() + &String::from_utf8_lossy(&o.stderr))
                };
                let detected = run_gp(&["--auto-detect"]).unwrap_or_default();
                if !importer::parse_gphoto2_detect(&detected).is_empty() {
                    if self.cap_dest != CapDest::Host {
                        let _ = run_gp(&["--set-config", "/main/capturesettings/capturetarget=Card"]);
                    }
                    let cap_text = run_gp(&importer::gphoto2_capture_args(self.cap_dest.to_core())).unwrap_or_default();
                    said = Some(cap_text.clone());
                    if self.cap_dest == CapDest::Card {
                        let _ = std::fs::remove_dir_all(&dir);
                        if cap_text.contains("ERROR") || cap_text.contains("*** Error") {
                            let first = cap_text.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim().to_string();
                            self.set_status(&nv_codecs::errors::tag(9004, &first));
                        } else {
                            self.set_status(nv_text::t("importer.saved_on_card"));
                        }
                        return;
                    }
                    let mut names: Vec<PathBuf> = std::fs::read_dir(&dir)
                        .map(|rd| rd.flatten().map(|e| e.path()).filter(|p| p.is_file()).collect())
                        .unwrap_or_default();
                    names.sort();
                    let items: Vec<Incoming> = names
                        .iter()
                        .filter(|p| p.extension().is_some_and(|e| nv_codecs::is_supported_ext(&e.to_string_lossy()) && !nv_codecs::is_code_ext(&e.to_string_lossy())))
                        .filter_map(|p| std::fs::read(p).ok().map(|b| Incoming::File(p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "camera.jpg".into()), b)))
                        .collect();
                    let _ = std::fs::remove_dir_all(&dir);
                    if !items.is_empty() {
                        self.deliver(Source::Camera, items);
                        return;
                    }
                } else {
                    said = Some(detected).or(said);
                    let _ = std::fs::remove_dir_all(&dir);
                }
            }
            said = try_script(importer::wia_take_picture_script(&out)).or(said);
        }
        if !out.is_file() {
            said = try_script(importer::wia_script(&out, camera)).or(said);
        }
        match std::fs::read(&out) {
            Ok(bytes) => {
                let _ = std::fs::remove_file(&out);
                self.deliver(if camera { Source::Camera } else { Source::Scanner }, vec![Incoming::File("scan.png".into(), bytes)]);
            }
            Err(_) => {
                let why = said.map(|s| s.lines().find(|l| !l.trim().is_empty()).unwrap_or("").to_string()).unwrap_or_default();
                let s = nv_text::tf("importer.nothing_acquired", &[&why]);
                self.fail(if camera { 9002 } else { 9001 }, &s);
            }
        }
    }

    fn toggle_watch(&mut self) {
        if self.watch.is_some() {
            self.stop_watch();
            self.status_top = nv_text::t("importer.ready_short").to_string();
            self.set_status(nv_text::t("importer.watch_stopped"));
            invalidate(self.hwnd);
            return;
        }
        let configured = Settings::load().more.tether_dir;
        let start = if configured.trim().is_empty() { None } else { Some(PathBuf::from(configured.trim())) };
        // The folder to watch, in order: NUIMPORTER_TETHER_DIR (stands in for the dialog in tests),
        // the folder typed/picked in the Camera tab's field, then the saved one as the dialog's start.
        let typed = self.tether_ti.text();
        let chosen = std::env::var_os("NUIMPORTER_TETHER_DIR").map(PathBuf::from).or_else(|| {
            if typed.trim().is_empty() {
                nv_win::shell::pick_folder(self.hwnd, nv_text::t("importer.pick_tether"), start.as_deref())
            } else {
                Some(PathBuf::from(typed.trim()))
            }
        });
        let Some(dir) = chosen else { return };
        self.tether_ti = TextInput::new(&dir.display().to_string());
        let _ = Settings::change(|s| s.more.tether_dir = dir.display().to_string());
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let tx = self.tx.clone();
        let wake = self.wake.clone();
        std::thread::spawn(move || {
            while !flag.load(Ordering::Relaxed) {
                std::thread::sleep(std::time::Duration::from_millis(600));
                if tx.send(Msg::Tick).is_err() {
                    break;
                }
                wake();
            }
        });
        self.watch = Some((dir.clone(), importer::Watch::new(&dir), stop));
        self.status_top = nv_text::tf("importer.watching_folder", &[&dir.display()]);
        self.set_status(&nv_text::tf("importer.watching", &[&dir.display()]));
        invalidate(self.hwnd);
    }

    fn stop_watch(&mut self) {
        if let Some((_, _, stop)) = self.watch.take() {
            stop.store(true, Ordering::Relaxed);
        }
    }

    fn tick(&mut self) {
        let ready = {
            let Some((dir, watch, _)) = self.watch.as_mut() else { return };
            watch.poll(dir)
        };
        if ready.is_empty() {
            return;
        }
        let items = incoming_from_paths(&ready);
        let before = self.session.len();
        self.deliver(Source::Camera, items);
        if self.session.len() == before {
            // Nothing arrived (a file still being written reads as a broken picture, say): let the
            // watch report it again if it changes size, instead of losing it for the whole session.
            if let Some((_, watch, _)) = self.watch.as_mut() {
                watch.note_failed(&ready);
            }
        }
    }

    fn from_file(&mut self) {
        let filter = "Pictures, Office files, zip and ISO\0*.pptx;*.docx;*.xlsx;*.odp;*.odt;*.zip;*.cbz;*.epub;*.iso;*.img;*.jpg;*.jpeg;*.png;*.webp;*.bmp;*.tif;*.tiff;*.gif;*.heic;*.avif;*.dng;*.cr2;*.nef;*.arw;*.raf\0All files\0*.*\0\0";
        // NUIMPORTER_FILE stands in for the file dialog (tests).
        let chosen = std::env::var_os("NUIMPORTER_FILE").map(PathBuf::from).or_else(|| nv_win::shell::open_dialog(self.hwnd, nv_text::t("importer.pick_file"), filter, None));
        let Some(p) = chosen else { return };
        if importer::is_container(&p) {
            self.set_status(&nv_text::tf("importer.reading", &[&p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()]));
            match importer::pictures_in(&p, 500, &Settings::load().more.seven_zip) {
                Ok(v) if !v.is_empty() => {
                    let items: Vec<Incoming> = v.into_iter().map(|piece| Incoming::File(piece.name, piece.bytes)).collect();
                    self.deliver(Source::Archive, items)
                }
                Ok(_) => self.set_status(nv_text::t("importer.no_pictures")),
                Err(e) => {
                                        let code = nv_codecs::errors::classify(&e, "");
                                        let s = nv_text::tf("importer.read_failed", &[&e]);
                                        self.fail(code, &s)
                                    }
            }
        } else {
            let items = incoming_from_paths(&[p]);
            self.deliver(Source::Folder, items);
        }
    }

    fn from_folder(&mut self) {
        let start = if self.start_dir.as_os_str().is_empty() { None } else { Some(self.start_dir.clone()) };
        let Some(dir) = nv_win::shell::pick_folder(self.hwnd, nv_text::t("importer.pick_folder_from"), start.as_deref()) else { return };
        self.import_folder_path(&dir, Source::Folder);
    }

    /// Import the pictures loose in `dir` (top level only, like the folder picker has always
    /// done) as `source`: the folder source, or the drive source when browsing a card/drive.
    fn import_folder_path(&mut self, dir: &Path, source: Source) {
        let mut files: Vec<PathBuf> = std::fs::read_dir(dir).map(|rd| rd.flatten().map(|e| e.path()).filter(|p| p.is_file() && p.extension().is_some_and(|e| nv_codecs::is_supported_ext(&e.to_string_lossy()) && !nv_codecs::is_code_ext(&e.to_string_lossy()))).collect()).unwrap_or_default();
        files.sort();
        if files.is_empty() {
            return self.set_status(nv_text::t("importer.no_pictures"));
        }
        let items = incoming_from_paths(&files);
        self.deliver(source, items);
    }

    // ---------------------------------------------------------------------------------------------- what happens next

    fn deliver(&mut self, source: Source, items: Vec<Incoming>) {
        if items.is_empty() {
            return self.set_status(nv_text::t("importer.no_pictures"));
        }
        let prefs = self.prefs_of();
        self.persist();
        let mut after = After::from_id(&prefs.import_after);
        let n = items.len();
        // Opening dozens of pictures in the editor one after another helps nobody: with several, "ask first" asks once.
        if after == After::Confirm && n > 1 {
            let msg = nv_text::tf("importer.ask_many", &[&n, &importer::folder_for(&prefs, self.pictures.clone()).display()]);
            match nv_win::shell::ask3(self.hwnd, &msg) {
                nv_win::shell::Answer::Yes => after = After::Save,
                _ => return self.set_status(nv_text::t("importer.cancelled")),
            }
        }
        match after {
            After::Clipboard => {
                let Some(shot) = items.last().and_then(shot_of) else { return self.set_status(nv_text::t("importer.cant_read")) };
                match capture::clipboard_set_image(self.hwnd, &shot) {
                    Ok(()) => {
                        self.push_session(source, nv_text::tf("importer.log_clipboard", &[&source.name(), &shot.width, &shot.height]), shot.width, shot.height, None, Thumb::Pixels(small_pixels(&shot)));
                        self.set_status(nv_text::t("importer.on_clipboard"));
                    }
                    Err(e) => self.set_status(&nv_codecs::errors::tag(7006, &e)),
                }
            }
            After::Confirm => {
                let Some(item) = items.first() else { return };
                let Some(shot) = shot_of(item) else { return self.set_status(nv_text::t("importer.cant_read")) };
                let dir = std::env::temp_dir().join("NuViewer").join("import");
                let _ = std::fs::create_dir_all(&dir);
                let temp = dir.join(format!("{}-{}-{}.png", source.name(), std::process::id(), self.temp_seq));
                self.temp_seq += 1;
                let png = nv_editor::convert::encode(&nv_editor::raster::Pixels::new(shot.width, shot.height, shot.rgba.clone()), nv_editor::convert::Out::Png, [255; 3], None);
                match png.and_then(|b| std::fs::write(&temp, b).map_err(|e| e.to_string())) {
                    Ok(()) => {
                        open_in_editor(&temp, Some(source.name()));
                        self.push_session(source, nv_text::tf("importer.log_editing", &[&source.name(), &shot.width, &shot.height]), shot.width, shot.height, None, Thumb::Pixels(small_pixels(&shot)));
                        self.set_status(nv_text::t("importer.editing"));
                    }
                    Err(e) => self.set_status(&nv_codecs::errors::tag(9001, &e)),
                }
            }
            After::Save => {
                let (mut saved, mut failed, mut last) = (0, 0, None);
                for item in items {
                    let (r, dims) = match item {
                        Incoming::Pixels(s) => {
                            let dims = (s.width, s.height);
                            (importer::save_picture(&prefs, self.pictures.clone(), source, s.width, s.height, s.rgba, utc()), dims)
                        }
                        Incoming::File(name, bytes) => (importer::save_file(&prefs, self.pictures.clone(), source, &name, &bytes, utc()), (0, 0)),
                    };
                    match r {
                        Ok(p) => {
                            saved += 1;
                            self.push_session(source, nv_text::tf("importer.log_saved", &[&p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()]), dims.0, dims.1, Some(p.clone()), Thumb::Path(p.clone()));
                            self.apply_meta(&p);
                            last = Some(p);
                        }
                        Err(_) => failed += 1,
                    }
                }
                if failed == 0 {
                    self.set_status(&nv_text::tf("importer.saved_n", &[&saved]));
                } else {
                    let s = nv_text::tf("importer.saved_n_failed", &[&saved, &failed]);
                    self.fail(7004, &s);
                }
                if prefs.import_edit && saved == 1 {
                    if let Some(p) = last {
                        open_in_editor(&p, None);
                    }
                }
            }
        }
        invalidate(self.hwnd);
    }

    // ---------------------------------------------------------------------------------------------- layout

    fn layout(&self) -> Layout {
        let d = self.dpi;
        let (w, h) = (self.size.0 as f32, self.size.1 as f32);
        let wd = w / d;
        let (top_h, bot_h) = (48.0 * d, 28.0 * d);
        let left_w = (if wd < 760.0 { 176.0 } else { 236.0 }) * d;
        let right_w = (if wd < 760.0 { 196.0 } else { 248.0 }) * d;
        let top = [0.0, 0.0, w, top_h];
        let bottom = [0.0, h - bot_h, w, h];
        // The source tab bar under the title bar, full width, ~54 dip tall (icon over label per tab).
        let tab_h = 54.0 * d;
        let tab_bar = [0.0, top_h, w, top_h + tab_h];
        let content_top = top_h + tab_h;
        let tab_w = w / 5.0;
        let mut tab_btns = Vec::new();
        for i in 0..5 {
            tab_btns.push([i as f32 * tab_w, top_h, (i as f32 + 1.0) * tab_w, top_h + tab_h]);
        }
        // A collapsed panel keeps only its 12-dip grab edge; the centre takes the rest.
        let left_eff = if self.left_collapsed { 12.0 * d } else { left_w };
        let right_eff = if self.right_collapsed { 12.0 * d } else { right_w };
        let left = [0.0, content_top, left_eff, h - bot_h];
        let right = [w - right_eff, content_top, w, h - bot_h];
        let mid_y = (content_top + (h - bot_h)) / 2.0;
        let toggle_left_btn = [(left_eff - 13.0 * d).max(0.0), mid_y - 17.0 * d, left_eff + 13.0 * d, mid_y + 17.0 * d];
        let toggle_right_btn = [w - right_eff - 13.0 * d, mid_y - 17.0 * d, (w - right_eff + 13.0 * d).min(w), mid_y + 17.0 * d];

        // The side panels have fixed content of their own, so a short window (a small size, or a large DPI
        // where 800 physical px are fewer dip) squeezes them: four tiers by the window's dip height --
        // micro (<470), mini (<540), compact (<680) and normal -- chosen here, used by every row below.
        let hd = h / d;
        let tier = if hd < 470.0 { 0 } else if hd < 540.0 { 1 } else if hd < 680.0 { 2 } else { 3 };
        let head_h = [11.0, 12.0, 14.0, 16.0][tier];
        let prim_h = [30.0, 34.0, 38.0, 44.0][tier];
        let src_h = [22.0, 26.0, 28.0, 32.0][tier];
        let src_step = [23.0, 28.0, 31.0, 35.0][tier];
        let count_h = [26.0, 30.0, 34.0, 38.0][tier];
        let field_h = [24.0, 26.0, 28.0, 30.0][tier];
        let hint_h = [11.0, 12.0, 13.0, 14.0][tier];

        // Left panel: the active tab's sources first (inactive tabs' rects stay empty, so neither
        // hit-testing nor drawing sees them), then OUTPUT and ACTIVITY below, on every tab.
        let pad = 14.0 * d;
        let ix = pad;
        let iw = left_w - 2.0 * pad;
        let empty = [0.0, 0.0, 0.0, 0.0];
        let (mut btn_shot_region, mut btn_shot_full, mut screen_hint, mut btn_clipboard, mut clip_status_rect) =
            (empty, empty, empty, empty, empty);
        let (mut stage_info_rect, mut btn_stage_save, mut btn_stage_save_clear, mut btn_stage_name, mut btn_stage_clear) =
            (empty, empty, empty, empty, empty);
        let (mut btn_file, mut btn_folder, mut btn_scanner, mut btn_cam_shoot, mut btn_watch) = (empty, empty, empty, empty, empty);
        let (mut tether_label, mut tether_field, mut browse_tether_btn, mut cam_head, mut cam_list) =
            (empty, empty, empty, empty, empty);
        let (mut drive_head, mut btn_drive_refresh, mut drive_list, mut btn_drive_add_dest, mut btn_drive_order, mut btn_drive_mode, mut btn_drive_build, mut btn_drive_start, mut btn_drive_pause, mut btn_drive_cancel, mut btn_drive_export, mut btn_drive_open_logs, mut drive_hint) =
            (empty, empty, empty, empty, empty, empty, empty, empty, empty, empty, empty, empty, empty);
        let (mut src_field, mut btn_src_browse) = (empty, empty);
        let mut drive_rows: Vec<(usize, [f32; 4])> = Vec::new();
        let browse_w = 72.0 * d;
        let mut y = content_top + [4.0, 6.0, 8.0, 10.0][tier] * d;
        match self.active_tab {
            SrcTab::Screen => {
                btn_shot_region = [ix, y, ix + iw, y + prim_h * d];
                y += (prim_h + 6.0) * d;
                btn_shot_full = [ix, y, ix + iw, y + src_h * d];
                y += (src_h + 8.0) * d;
                let hint_area_h = [40.0, 48.0, 58.0, 70.0][tier];
                screen_hint = [ix, y, ix + iw, y + hint_area_h * d];
                y += (hint_area_h + 6.0) * d;
            }
            SrcTab::Clipboard => {
                btn_clipboard = [ix, y, ix + iw, y + prim_h * d];
                y += (prim_h + 6.0) * d;
                let status_h = [28.0, 30.0, 32.0, 36.0][tier];
                clip_status_rect = [ix, y, ix + iw, y + status_h * d];
                y += (status_h + 4.0) * d;
                stage_info_rect = [ix, y, ix + iw, y + hint_h * d];
                y += (hint_h + 6.0) * d;
                btn_stage_save = [ix, y, ix + iw, y + src_h * d];
                y += src_step * d;
                btn_stage_save_clear = [ix, y, ix + iw, y + src_h * d];
                y += src_step * d;
                btn_stage_name = [ix, y, ix + iw, y + src_h * d];
                y += src_step * d;
                btn_stage_clear = [ix, y, ix + iw, y + src_h * d];
                y += (src_h + 6.0) * d;
            }
            SrcTab::File => {
                btn_file = [ix, y, ix + iw, y + src_h * d];
                y += src_step * d;
                btn_folder = [ix, y, ix + iw, y + src_h * d];
                y += src_step * d;
                btn_scanner = [ix, y, ix + iw, y + src_h * d];
                y += (src_step + 2.0) * d;
            }
            SrcTab::Drive => {
                // Heading + Refresh, the source drives (compact rows, at most four laid out),
                // then the transfer controls: add a location, file order, strategy, build the
                // checklist, start / pause / cancel, export + logs, and the ROBOCOPY hint.
                // The destinations themselves are edited on their cards in the centre.
                drive_head = [ix, y, ix + iw - 76.0 * d, y + head_h * d];
                btn_drive_refresh = [ix + iw - 72.0 * d, y - 3.0 * d, ix + iw, y + head_h * d + 3.0 * d];
                y += (head_h + 6.0) * d;
                // The source itself: any folder (typed or browsed) — the drive rows below are
                // shortcuts that fill this field with a drive root.
                src_field = [ix, y, ix + iw - browse_w - 6.0 * d, y + field_h * d];
                btn_src_browse = [ix + iw - browse_w, y, ix + iw, y + field_h * d];
                y += (field_h + 6.0) * d;
                let row_h = [30.0, 34.0, 38.0, 42.0][tier];
                let shown = self.drives.len().min(3).max(1);
                drive_list = [ix, y, ix + iw, y + shown as f32 * (row_h + 5.0) * d];
                for i in 0..self.drives.len().min(3) {
                    let ry = y + i as f32 * (row_h + 5.0) * d;
                    drive_rows.push((i, [ix, ry, ix + iw, ry + row_h * d]));
                }
                y += (shown as f32 * (row_h + 5.0) + 4.0) * d;
                btn_drive_add_dest = [ix, y, ix + iw, y + src_h * d];
                y += src_step * d;
                btn_drive_order = [ix, y, ix + iw, y + src_h * d];
                y += src_step * d;
                btn_drive_mode = [ix, y, ix + iw, y + src_h * d];
                y += (src_step + 2.0) * d;
                btn_drive_build = [ix, y, ix + iw, y + src_h * d];
                y += src_step * d;
                btn_drive_start = [ix, y, ix + iw, y + (src_h + 6.0) * d];
                y += (src_h + 12.0) * d;
                let half_w = (iw - 6.0 * d) / 2.0;
                btn_drive_pause = [ix, y, ix + half_w, y + src_h * d];
                btn_drive_cancel = [ix + half_w + 6.0 * d, y, ix + iw, y + src_h * d];
                y += src_step * d;
                btn_drive_export = [ix, y, ix + iw, y + src_h * d];
                y += src_step * d;
                btn_drive_open_logs = [ix, y, ix + iw, y + src_h * d];
                y += (src_h + 6.0) * d;
                let hint_h2 = [40.0, 48.0, 56.0, 64.0][tier];
                drive_hint = [ix, y, ix + iw, y + hint_h2 * d];
                y += (hint_h2 + 6.0) * d;
            }
            SrcTab::Camera => {
                btn_cam_shoot = [ix, y, ix + iw, y + src_h * d];
                y += src_step * d;
                btn_watch = [ix, y, ix + iw, y + src_h * d];
                y += (src_h + 8.0) * d;
                tether_label = [ix, y, ix + iw, y + head_h * d];
                y += (head_h + 4.0) * d;
                tether_field = [ix, y, ix + iw - browse_w - 6.0 * d, y + field_h * d];
                browse_tether_btn = [ix + iw - browse_w, y, ix + iw, y + field_h * d];
                y += (field_h + 8.0) * d;
                cam_head = [ix, y, ix + iw, y + head_h * d];
                y += (head_h + 4.0) * d;
                let list_h = [40.0, 48.0, 60.0, 76.0][tier];
                cam_list = [ix, y, ix + iw, y + list_h * d];
                y += (list_h + 6.0) * d;
            }
        }
        y += [1.0, 2.0, 4.0, 7.0][tier] * d;
        let (mut count_rect, mut head_output, mut folder_field, mut browse_btn, mut name_field, mut name_hint, mut head_activity) =
            (empty, empty, empty, empty, empty, empty, empty);
        let (mut meta_head, mut meta_cam_btn, mut kw_head, mut kw_field, mut info_head, mut info_rect) =
            (empty, empty, empty, empty, empty, empty);
        let mut meta_fields: Vec<[f32; 4]> = Vec::new();
        // The SD / External tab has no picture-import output/naming, metadata or activity
        // sections (they belong to the picture sources) — its panel ends at the ROBOCOPY hint.
        if !self.left_collapsed {
          if self.active_tab != SrcTab::Drive {
            // On the Camera tab the output naming sits directly under the tether folder (one
            // group: where pictures come from and where they go); elsewhere the count leads.
            let output_block = |y: &mut f32, head_output: &mut [f32; 4], folder_field: &mut [f32; 4], browse_btn: &mut [f32; 4], name_field: &mut [f32; 4], name_hint: &mut [f32; 4]| {
                *head_output = [ix, *y, ix + iw, *y + head_h * d];
                *y += (head_h + 4.0) * d;
                *folder_field = [ix, *y, ix + iw - browse_w - 6.0 * d, *y + field_h * d];
                *browse_btn = [ix + iw - browse_w, *y, ix + iw, *y + field_h * d];
                *y += (field_h + 4.0) * d;
                *name_field = [ix, *y, ix + iw, *y + field_h * d];
                *y += (field_h + 3.0) * d;
                *name_hint = [ix, *y, ix + iw, *y + hint_h * d];
                *y += (hint_h + [4.0, 5.0, 5.0, 6.0][tier]) * d;
            };
            if self.active_tab == SrcTab::Camera {
                output_block(&mut y, &mut head_output, &mut folder_field, &mut browse_btn, &mut name_field, &mut name_hint);
                count_rect = [ix, y, ix + iw, y + count_h * d];
                y += (count_h + [3.0, 4.0, 6.0, 6.0][tier]) * d;
            } else {
                count_rect = [ix, y, ix + iw, y + count_h * d];
                y += (count_h + [3.0, 4.0, 6.0, 6.0][tier]) * d;
                output_block(&mut y, &mut head_output, &mut folder_field, &mut browse_btn, &mut name_field, &mut name_hint);
            }
            // Metadata editor (written into saved files), tag keywords, image information.
            // Not on the Clipboard tab: a staged item has no destination file to write them
            // into yet, and the tab stays about paste / temp / bulk-save only.
            if self.active_tab != SrcTab::Clipboard {
                meta_head = [ix, y, ix + iw, y + head_h * d];
                y += (head_h + 4.0) * d;
                if self.meta_open {
                    meta_cam_btn = [ix + iw - 72.0 * d, meta_head[1], ix + iw, meta_head[3]];
                    for _ in 0..4 {
                        meta_fields.push([ix, y, ix + iw, y + field_h * d]);
                        y += (field_h + 3.0) * d;
                    }
                    y += 2.0 * d;
                }
                kw_head = [ix, y, ix + iw, y + head_h * d];
                y += (head_h + 4.0) * d;
                if self.tags_open {
                    kw_field = [ix, y, ix + iw, y + field_h * d];
                    y += (field_h + 5.0) * d;
                }
                info_head = [ix, y, ix + iw, y + head_h * d];
                y += (head_h + 4.0) * d;
                if self.info_open {
                    info_rect = [ix, y, ix + iw, y + 120.0 * d];
                    y += 124.0 * d;
                }
            }
            head_activity = [ix, y, ix + iw, y + head_h * d];
          }
        } else {
            // Collapsed to its grab edge: none of the panel's rows exist for hitting or drawing.
            btn_shot_region = empty;
            btn_shot_full = empty;
            screen_hint = empty;
            btn_clipboard = empty;
            clip_status_rect = empty;
            stage_info_rect = empty;
            btn_stage_save = empty;
            btn_stage_save_clear = empty;
            btn_stage_name = empty;
            btn_stage_clear = empty;
            btn_file = empty;
            btn_folder = empty;
            btn_scanner = empty;
            btn_cam_shoot = empty;
            btn_watch = empty;
            drive_head = empty;
            btn_drive_refresh = empty;
            src_field = empty;
            btn_src_browse = empty;
            drive_list = empty;
            drive_rows = Vec::new();
            btn_drive_add_dest = empty;
            btn_drive_order = empty;
            btn_drive_mode = empty;
            btn_drive_build = empty;
            btn_drive_start = empty;
            btn_drive_pause = empty;
            btn_drive_cancel = empty;
            btn_drive_export = empty;
            btn_drive_open_logs = empty;
            drive_hint = empty;
            tether_label = empty;
            tether_field = empty;
            browse_tether_btn = empty;
            cam_head = empty;
            cam_list = empty;
        }

        // Right panel. In the Camera tab it is the camera cards (scrollable, each collapsible);
        // in the other tabs it stays the "when a picture arrives" choices. Format and quality are
        // the same state in both.
        let after_h = [34.0, 38.0, 44.0, 52.0][tier];
        let after_step = [38.0, 42.0, 48.0, 58.0][tier];
        let format_h = [28.0, 30.0, 32.0, 36.0][tier];
        let quality_h = [26.0, 28.0, 30.0, 32.0][tier];
        let toggle_h = [30.0, 32.0, 36.0, 42.0][tier];
        let toggle_step = [34.0, 36.0, 40.0, 48.0][tier];
        let show_h = [32.0, 34.0, 36.0, 40.0][tier];
        let rix = w - right_eff + pad;
        let riw = right_eff - 2.0 * pad;
        let (mut head_after, mut head_format, mut format_btn, mut quality_label, mut quality_field, mut toggle_edit, mut toggle_raw, mut show_folder_btn) =
            (empty, empty, empty, empty, empty, empty, empty, empty);
        let mut after_btns = Vec::new();
        let (mut right_max_scroll, mut card_rects, mut card_heads, mut card_bodies) = (0.0f32, Vec::new(), Vec::new(), Vec::new());
        let (mut hist_rect, mut btn_shutter_card, mut btn_video_card, mut quality_field_adj, mut guide_btn, mut guide_fliph_btn, mut guide_flipv_btn, mut toggle_uvc, mut uvc_cycle_btn) =
            (empty, empty, empty, empty, empty, empty, empty, empty, empty);
        let mut scope_btns: Vec<[f32; 4]> = Vec::new();
        let mut cfg_btns: Vec<[f32; 4]> = Vec::new();
        let mut shoot_btns: Vec<[f32; 4]> = Vec::new();
        let mut cam_cycle_btns: Vec<[f32; 4]> = Vec::new();
        let mut winusb_btn = empty;
        let mut focus_btns = Vec::new();
        let (mut drive_summary, mut btn_drive_overwrite, mut drive_log) = (empty, empty, empty);
        if !self.right_collapsed && self.active_tab == SrcTab::Drive {
            // Right panel of the transfer tab: the overall summary on top, the overwrite
            // switch under it, then the log tail (the picture-arrival choices of the other
            // tabs do not belong here).
            let sy = content_top + [6.0, 8.0, 10.0, 12.0][tier] * d;
            let sh = [188.0, 200.0, 212.0, 224.0][tier] * d;
            drive_summary = [rix, sy, rix + riw, sy + sh];
            btn_drive_overwrite = [rix, sy + sh + 10.0 * d, rix + riw, sy + sh + 10.0 * d + src_h * d];
            drive_log = [rix, sy + sh + 16.0 * d + src_h * d, rix + riw, h - bot_h - 12.0 * d];
        } else if !self.right_collapsed && self.active_tab == SrcTab::Camera {
            show_folder_btn = [rix, h - bot_h - 14.0 * d - show_h * d, rix + riw, h - bot_h - 14.0 * d];
            // Card body heights in dip (see the drawing for the rows inside each).
            let hist_h = [72.0, 80.0, 88.0, 96.0][tier];
            let settings_h = 63.0 + 30.0 + if self.uvc_devices.len() > 1 { 21.0 } else { 0.0 };
            let body_hs: [f32; 10] = [
                hist_h + 92.0,
                226.0,
                72.0,
                settings_h,
                format_h + quality_h + 32.0,
                40.0,
                quality_h + toggle_h + 8.0,
                64.0,
                128.0,
                176.0,
            ];
            let card_head_h = head_h + 14.0;
            let card_gap = 8.0;
            let total_h: f32 = body_hs.iter().zip(self.card_open.iter()).map(|(bh, open)| card_head_h + if *open { 4.0 + bh } else { 0.0 } + card_gap).sum();
            let view_bottom = h - bot_h - 14.0 * d - show_h * d - 8.0 * d;
            let view_h = (view_bottom - content_top).max(0.0);
            right_max_scroll = (total_h * d - view_h).max(0.0);
            let scroll = self.right_scroll.clamp(0.0, right_max_scroll);
            let bx = rix + 12.0 * d;
            let bw = riw - 24.0 * d;
            let mut cy = content_top + 8.0 * d - scroll;
            for i in 0..10 {
                let header = [rix, cy, rix + riw, cy + card_head_h * d];
                card_heads.push(header);
                let mut body = empty;
                if self.card_open[i] {
                    let by = cy + (card_head_h + 4.0) * d;
                    body = [bx, by, bx + bw, by + body_hs[i] * d];
                    match i {
                        0 => {
                            // Scope selector row (HIST/WAVE/RGB/VEC), then the scope itself.
                            let sbw = (bw - 3.0 * 4.0 * d) / 4.0;
                            for k in 0..4 {
                                let sx = bx + k as f32 * (sbw + 4.0 * d);
                                scope_btns.push([sx, by, sx + sbw, by + 20.0 * d]);
                            }
                            hist_rect = [bx, by + 24.0 * d, bx + bw, by + 24.0 * d + hist_h * d];
                        }
                        1 => {
                            if self.cam_names.len() > 1 {
                                cam_cycle_btns.push([bx + bw - 38.0 * d, by + 1.0 * d, bx + bw - 20.0 * d, by + 20.0 * d]);
                                cam_cycle_btns.push([bx + bw - 18.0 * d, by + 1.0 * d, bx + bw, by + 20.0 * d]);
                            }
                            let footer_y = by + 168.0 * d;
                            winusb_btn = [bx, footer_y + 10.0 * d, bx + 150.0 * d, footer_y + 38.0 * d];
                            btn_shutter_card = [bx + bw - 52.0 * d, footer_y + 3.0 * d, bx + bw, footer_y + 55.0 * d];
                            btn_video_card = [bx + bw - 96.0 * d, footer_y + 12.0 * d, bx + bw - 62.0 * d, footer_y + 46.0 * d];
                        }
                        8 => {
                            for row in 0..5 {
                                let ry = by + row as f32 * 24.0 * d;
                                shoot_btns.push([bx + bw - 46.0 * d, ry + 2.0 * d, bx + bw - 24.0 * d, ry + 22.0 * d]);
                                shoot_btns.push([bx + bw - 22.0 * d, ry + 2.0 * d, bx + bw, ry + 22.0 * d]);
                            }
                        }
                        9 => {
                            for row in 0..7 {
                                let ry = by + row as f32 * 24.0 * d;
                                cfg_btns.push([bx + bw - 46.0 * d, ry + 2.0 * d, bx + bw - 24.0 * d, ry + 22.0 * d]);
                                cfg_btns.push([bx + bw - 22.0 * d, ry + 2.0 * d, bx + bw, ry + 22.0 * d]);
                            }
                        }
                        2 => {
                            let fy = by + 40.0 * d;
                            let fw = (bw - 3.0 * 8.0 * d) / 4.0;
                            for k in 0..4 {
                                let fx = bx + k as f32 * (fw + 8.0 * d);
                                focus_btns.push([fx, fy, fx + fw, fy + 32.0 * d]);
                            }
                        }
                        4 => {
                            format_btn = [bx, by, bx + bw, by + format_h * d];
                            let qy = by + (format_h + 8.0) * d;
                            quality_label = [bx, qy, bx + bw - 78.0 * d, qy + quality_h * d];
                            quality_field = [bx + bw - 72.0 * d, qy, bx + bw, qy + quality_h * d];
                        }
                        6 => {
                            quality_field_adj = [bx + bw - 72.0 * d, by, bx + bw, by + quality_h * d];
                            toggle_raw = [bx, by + (quality_h + 8.0) * d, bx + bw, by + (quality_h + 8.0 + toggle_h) * d];
                        }
                        3 => {
                            toggle_uvc = [bx + bw - 44.0 * d, by + 67.0 * d, bx + bw, by + 89.0 * d];
                            if self.uvc_devices.len() > 1 {
                                uvc_cycle_btn = [bx, by + 93.0 * d, bx + bw, by + 114.0 * d];
                            }
                        }
                        7 => {
                            guide_btn = [bx, by + 2.0 * d, bx + bw, by + 28.0 * d];
                            let half = (bw - 6.0 * d) / 2.0;
                            guide_fliph_btn = [bx, by + 32.0 * d, bx + half, by + 58.0 * d];
                            guide_flipv_btn = [bx + half + 6.0 * d, by + 32.0 * d, bx + bw, by + 58.0 * d];
                        }
                        _ => {}
                    }
                    cy = body[3];
                }
                card_bodies.push(body);
                card_rects.push([rix, header[1], rix + riw, if self.card_open[i] { cy } else { header[3] }]);
                cy += card_gap * d;
            }
        } else if !self.right_collapsed {
            let mut y = content_top + [6.0, 8.0, 10.0, 12.0][tier] * d;
            // Not on the Clipboard tab: a paste stages into the temp session instead of
            // delivering anywhere, so "when a picture arrives" does not apply there. The
            // format/quality below still govern bulk-saving the staged items.
            if self.active_tab != SrcTab::Clipboard {
                head_after = [rix, y, rix + riw, y + head_h * d];
                y += (head_h + 8.0) * d;
                for _ in 0..3 {
                    after_btns.push([rix, y, rix + riw, y + after_h * d]);
                    y += after_step * d;
                }
                y += [3.0, 4.0, 6.0, 8.0][tier] * d;
            }
            head_format = [rix, y, rix + riw, y + head_h * d];
            y += (head_h + 6.0) * d;
            format_btn = [rix, y, rix + riw, y + format_h * d];
            y += (format_h + [6.0, 8.0, 10.0, 10.0][tier]) * d;
            quality_label = [rix, y, rix + riw - 78.0 * d, y + quality_h * d];
            quality_field = [rix + riw - 72.0 * d, y, rix + riw, y + quality_h * d];
            y += (quality_h + [6.0, 8.0, 16.0, 16.0][tier]) * d;
            toggle_edit = [rix, y, rix + riw, y + toggle_h * d];
            y += toggle_step * d;
            toggle_raw = [rix, y, rix + riw, y + toggle_h * d];
            show_folder_btn = [rix, h - bot_h - 14.0 * d - show_h * d, rix + riw, h - bot_h - 14.0 * d];
        }

        // Centre. Collapsing a panel widens it; the film strip and the status bar never collapse.
        let cx0 = left_eff;
        let cx1 = w - right_eff;
        // Two rows: the picture's details, and under them the faint right-click hint.
        // Between the info bar and the film strip sits the camera view control bar — Camera
        // tab only (its LIVE/shutter/focus/overlay buttons mean nothing on a still picture
        // from another source); elsewhere its height goes to the preview.
        let info_h = 46.0 * d;
        let vc_h = if self.active_tab == SrcTab::Camera { 36.0 * d } else { 0.0 };
        let film_h = 116.0 * d;
        let film_y = (h - bot_h - film_h).max(content_top);
        let vc_y = (film_y - vc_h).max(content_top);
        let info_y = (vc_y - info_h).max(content_top);
        // In the SD / External tab the workspace (destination cards + checklist) takes the
        // whole centre down to the status bar: no picture preview, info bar or film strip there.
        let preview = [cx0, content_top, cx1, if self.active_tab == SrcTab::Drive { h - bot_h } else { info_y }];
        let info_bar = [cx0, info_y, cx1, info_y + info_h];
        let vc_bar = if vc_h > 0.0 { [cx0, vc_y, cx1, vc_y + vc_h] } else { empty };
        let vc_btns: Vec<[f32; 4]> = if self.active_tab != SrcTab::Camera {
            Vec::new()
        } else {
            let n = 12.0f32;
            let g2 = 6.0 * d;
            let m2 = 12.0 * d;
            let bw = (((cx1 - cx0) - 2.0 * m2 - (n - 1.0) * g2) / n).max(10.0);
            (0..12).map(|i| { let x = cx0 + m2 + i as f32 * (bw + g2); [x, vc_y + 5.0 * d, x + bw, vc_y + vc_h - 5.0 * d] }).collect()
        };
        // Zoom controls on the info bar's second row (left; the right-click hint stays at the right).
        let zoom_y = info_y + 25.0 * d;
        let (zoom_out_btn, zoom_pct_btn, zoom_in_btn) = if self.active_tab == SrcTab::Drive {
            (empty, empty, empty)
        } else {
            (
                [cx0 + 12.0 * d, zoom_y, cx0 + 40.0 * d, zoom_y + 16.0 * d],
                [cx0 + 44.0 * d, zoom_y, cx0 + 92.0 * d, zoom_y + 16.0 * d],
                [cx0 + 96.0 * d, zoom_y, cx0 + 124.0 * d, zoom_y + 16.0 * d],
            )
        };
        let gap = 8.0 * d;
        // The LIVE badge (Camera tab only), top-left of the preview; the floating shutter replaces
        // the right panel's controls when that panel is collapsed in Camera mode.
        let live_badge = if self.active_tab == SrcTab::Camera {
            [preview[0] + 10.0 * d, preview[1] + 10.0 * d, (preview[0] + 310.0 * d).min(preview[2]), preview[1] + 32.0 * d]
        } else {
            empty
        };
        let float_shutter = if self.right_collapsed && self.active_tab == SrcTab::Camera {
            let s = 56.0 * d;
            [preview[2] - 18.0 * d - s, preview[3] - 18.0 * d - s, preview[2] - 18.0 * d, preview[3] - 18.0 * d]
        } else {
            empty
        };
        let film_strip = [cx0, film_y, cx1, h - bot_h];
        let slot = 88.0 * d;
        let fpad = 12.0 * d;
        let n = self.session.len();
        let content_w = if n == 0 { 0.0 } else { n as f32 * slot + (n - 1) as f32 * gap };
        let film_max_scroll = (content_w + 2.0 * fpad - (cx1 - cx0)).max(0.0);
        let film_scroll = if self.follow_strip { film_max_scroll } else { self.strip_scroll.clamp(0.0, film_max_scroll) };
        let mut film_slots = Vec::new();
        for i in 0..(if self.active_tab == SrcTab::Drive { 0 } else { n }) {
            let sx = cx0 + fpad + i as f32 * (slot + gap) - film_scroll;
            let rect = [sx, film_y + 14.0 * d, sx + slot, film_y + 14.0 * d + slot];
            if rect[2] > cx0 && rect[0] < cx1 {
                film_slots.push((i, rect));
            }
        }

        // SD / External centre (no picture preview there): the destination cards across the
        // top of the preview area, the checklist heading and rows below them. At most four
        // cards are laid out; the checklist takes what is left of the preview height.
        let (mut dest_cards, mut checklist_rect, mut checklist_head, mut checklist_max_scroll, mut btn_checklist_filter) = (Vec::new(), empty, empty, 0.0f32, empty);
        if self.active_tab == SrcTab::Drive {
            let dx = preview[0] + 12.0 * d;
            let dw = (preview[2] - preview[0]) - 24.0 * d;
            let card_h = (16.0 + 5.0 + field_h + 5.0 + field_h + 5.0 + head_h + 8.0) * d;
            let mut cy = preview[1] + 10.0 * d;
            for dest in self.dests.iter().take(4) {
                let card = [dx, cy, dx + dw, cy + card_h];
                let toggle = [dx + 8.0 * d, cy + 5.0 * d, dx + 24.0 * d, cy + 5.0 * d + 16.0 * d];
                let remove = [dx + dw - 30.0 * d, cy + 5.0 * d, dx + dw - 8.0 * d, cy + 21.0 * d];
                let explorer = [dx + dw - 62.0 * d, cy + 5.0 * d, dx + dw - 38.0 * d, cy + 21.0 * d];
                let grip = [toggle[2] + 4.0 * d, cy + 5.0 * d, explorer[0] - 6.0 * d, cy + 21.0 * d];
                let py = cy + (16.0 + 10.0) * d;
                let path = [dx + 8.0 * d, py, dx + dw - 8.0 * d - browse_w - 6.0 * d, py + field_h * d];
                let browse = [dx + dw - 8.0 * d - browse_w, py, dx + dw - 8.0 * d, py + field_h * d];
                let fy = py + (field_h + 5.0) * d;
                let (filter_btn, ext_field) = if dest.filter.uses_exts() {
                    let fw = dw * 0.42;
                    (
                        [dx + 8.0 * d, fy, dx + 8.0 * d + fw, fy + field_h * d],
                        [dx + 14.0 * d + fw, fy, dx + dw - 8.0 * d, fy + field_h * d],
                    )
                } else {
                    ([dx + 8.0 * d, fy, dx + dw - 8.0 * d, fy + field_h * d], empty)
                };
                dest_cards.push(DestCardLayout { card, toggle, grip, explorer, remove, path, browse, filter_btn, ext_field });
                cy += card_h + 8.0 * d;
            }
            checklist_head = [dx, cy, dx + dw, cy + head_h * d];
            btn_checklist_filter = [dx + dw - 150.0 * d, cy, dx + dw, cy + head_h * d];
            cy += (head_h + 4.0) * d;
            checklist_rect = [dx, cy, dx + dw, preview[3] - 10.0 * d];
            let lh = gfx::line_h((11.0 * d).round() as i32) as f32;
            let rows = self.plan.as_ref().map(|p| p.entries.len() + p.folders.len()).unwrap_or(0);
            checklist_max_scroll = ((rows as f32 * lh + 18.0 * d) - (checklist_rect[3] - checklist_rect[1])).max(0.0);
        }

        Layout {
            top,
            bottom,
            tab_bar,
            tab_btns,
            left,
            right,
            back_btn: [8.0 * d, (top_h - 32.0 * d) / 2.0, 8.0 * d + 112.0 * d, (top_h + 32.0 * d) / 2.0],
            close_btn: [w - 40.0 * d, (top_h - 32.0 * d) / 2.0, w - 8.0 * d, (top_h + 32.0 * d) / 2.0],
            btn_shot_region,
            btn_shot_full,
            screen_hint,
            btn_clipboard,
            clip_status: clip_status_rect,
            stage_info: stage_info_rect,
            btn_stage_save,
            btn_stage_save_clear,
            btn_stage_name,
            btn_stage_clear,
            btn_file,
            btn_folder,
            btn_scanner,
            drive_head,
            btn_drive_refresh,
            src_field,
            btn_src_browse,
            drive_list,
            drive_rows,
            btn_drive_add_dest,
            btn_drive_order,
            btn_drive_mode,
            btn_drive_build,
            btn_drive_start,
            btn_drive_pause,
            btn_drive_cancel,
            btn_drive_export,
            btn_drive_open_logs,
            drive_hint,
            dest_cards,
            btn_checklist_filter,
            drive_summary,
            btn_drive_overwrite,
            drive_log,
            checklist_rect,
            checklist_head,
            checklist_max_scroll,
            btn_cam_shoot,
            btn_watch,
            tether_label,
            tether_field,
            browse_tether_btn,
            cam_head,
            cam_list,
            folder_field,
            browse_btn,
            name_field,
            quality_field,
            after_btns,
            format_btn,
            toggle_edit,
            toggle_raw,
            show_folder_btn,
            preview,
            info_bar,
            vc_bar,
            vc_btns,
            zoom_out_btn,
            zoom_pct_btn,
            zoom_in_btn,
            right_max_scroll,
            card_rects,
            card_heads,
            card_bodies,
            hist_rect,
            scope_btns,
            cfg_btns,
            shoot_btns,
            cam_cycle_btns,
            winusb_btn,
            btn_shutter_card,
            btn_video_card,
            focus_btns,
            quality_field_adj,
            guide_btn,
            guide_fliph_btn,
            guide_flipv_btn,
            toggle_uvc,
            uvc_cycle_btn,
            toggle_left_btn,
            toggle_right_btn,
            live_badge,
            float_shutter,
            film_strip,
            film_slots,
            film_scroll,
            film_max_scroll,
            count_rect,
            head_output,
            meta_head,
            meta_fields,
            meta_cam_btn,
            kw_head,
            kw_field,
            info_head,
            info_rect,
            name_hint,
            head_activity,
            head_after,
            head_format,
            quality_label,
        }
    }

    fn hit_at(&self, x: i32, y: i32) -> Option<Hit> {
        let l = self.layout();
        let (fx, fy) = (x as f32, y as f32);
        let has = |r: [f32; 4]| gfx::contains(r, fx, fy);
        if has(l.close_btn) {
            return Some(Hit::Close);
        }
        if has(l.back_btn) {
            return Some(Hit::Back);
        }
        if let Some(i) = l.tab_btns.iter().position(|r| has(*r)) {
            return Some(Hit::Tab(i));
        }
        if has(l.toggle_left_btn) {
            return Some(Hit::ToggleLeft);
        }
        if has(l.toggle_right_btn) {
            return Some(Hit::ToggleRight);
        }
        if has(l.live_badge) {
            return Some(Hit::LiveBadge);
        }
        if has(l.float_shutter) {
            return Some(Hit::FloatShutter);
        }
        // The active tab's buttons and fields (the others are empty rects and never match).
        for (rect, hit) in [
            (l.btn_shot_region, Hit::ShotRegion),
            (l.btn_shot_full, Hit::ShotFull),
            (l.btn_clipboard, Hit::ClipBtn),
            (l.btn_stage_save, Hit::StageSave),
            (l.btn_stage_save_clear, Hit::StageSaveClear),
            (l.btn_stage_name, Hit::StageNameMode),
            (l.btn_stage_clear, Hit::StageClear),
            (l.btn_file, Hit::FileBtn),
            (l.btn_folder, Hit::FolderBtn),
            (l.btn_scanner, Hit::ScannerBtn),
            (l.btn_cam_shoot, Hit::CamShoot),
            (l.btn_watch, Hit::CamWatch),
            (l.browse_tether_btn, Hit::BrowseTether),
            (l.tether_field, Hit::TetherField),
        ] {
            if has(rect) {
                return Some(hit);
            }
        }
        if let Some((i, _)) = l.drive_rows.iter().find(|(_, r)| has(*r)) {
            return Some(Hit::DriveRow(*i));
        }
        for (rect, hit) in [
            (l.btn_drive_refresh, Hit::DriveRefresh),
            (l.btn_src_browse, Hit::SrcBrowse),
            (l.btn_drive_add_dest, Hit::DriveAddDest),
            (l.btn_drive_order, Hit::DriveOrderCycle),
            (l.btn_drive_mode, Hit::DriveModeCycle),
            (l.btn_drive_build, Hit::DriveBuild),
            (l.btn_drive_start, Hit::DriveStart),
            (l.btn_drive_pause, Hit::DrivePause),
            (l.btn_drive_cancel, Hit::DriveCancel),
            (l.btn_drive_export, Hit::DriveExport),
            (l.btn_drive_open_logs, Hit::DriveOpenLogs),
            (l.btn_drive_overwrite, Hit::DriveOverwrite),
            (l.btn_checklist_filter, Hit::ChecklistFilter),
        ] {
            if has(rect) {
                return Some(hit);
            }
        }
        for (i, card) in l.dest_cards.iter().enumerate() {
            if has(card.grip) {
                return Some(Hit::DestDrag(i));
            }
            if has(card.explorer) {
                return Some(Hit::DestExplorer(i));
            }
            if has(card.browse) {
                return Some(Hit::DestBrowse(i));
            }
            if has(card.remove) {
                return Some(Hit::DestRemove(i));
            }
            if has(card.filter_btn) {
                return Some(Hit::DestFilter(i));
            }
            if has(card.toggle) {
                return Some(Hit::DestToggle(i));
            }
        }
        if has(l.browse_btn) {
            return Some(Hit::BrowseFolder);
        }
        if has(l.folder_field) {
            return Some(Hit::FolderField);
        }
        if has(l.name_field) {
            return Some(Hit::NameField);
        }
        if has(l.quality_field) || has(l.quality_field_adj) {
            return Some(Hit::QualityField);
        }
        if has(l.meta_cam_btn) {
            return Some(Hit::MetaFromCam);
        }
        if has(l.meta_head) {
            return Some(Hit::LeftHead(0));
        }
        if has(l.kw_head) {
            return Some(Hit::LeftHead(1));
        }
        if has(l.info_head) {
            return Some(Hit::LeftHead(2));
        }
        if let Some(i) = l.meta_fields.iter().position(|r| has(*r)) {
            return Some(Hit::MetaField(i));
        }
        if has(l.kw_field) {
            return Some(Hit::MetaField(4));
        }
        if let Some(i) = l.card_heads.iter().position(|r| has(*r)) {
            return Some(Hit::CardHead(i));
        }
        if has(l.winusb_btn) {
            return Some(Hit::WinUsbBtn);
        }
        if has(l.btn_shutter_card) {
            return Some(Hit::ShutterCard);
        }
        if has(l.btn_video_card) {
            return Some(Hit::VideoCard);
        }
        if let Some(i) = l.focus_btns.iter().position(|r| has(*r)) {
            return Some(Hit::FocusBtn(i));
        }
        if let Some(i) = l.scope_btns.iter().position(|r| has(*r)) {
            return Some(Hit::ScopeBtn(i));
        }
        if let Some(i) = l.vc_btns.iter().position(|r| has(*r)) {
            return Some(Hit::VcBtn(i));
        }
        if let Some(i) = l.cfg_btns.iter().position(|r| has(*r)) {
            return Some(Hit::CfgBtn(i / 2, if i % 2 == 0 { -1 } else { 1 }));
        }
        if let Some(i) = l.shoot_btns.iter().position(|r| has(*r)) {
            return Some(Hit::ShootBtn(i));
        }
        if let Some(i) = l.cam_cycle_btns.iter().position(|r| has(*r)) {
            return Some(Hit::CamCycle(if i == 0 { -1 } else { 1 }));
        }
        if has(l.guide_btn) {
            return Some(Hit::GuideCycle);
        }
        if has(l.guide_fliph_btn) {
            return Some(Hit::GuideFlipH);
        }
        if has(l.guide_flipv_btn) {
            return Some(Hit::GuideFlipV);
        }
        if has(l.toggle_uvc) {
            return Some(Hit::ToggleUvc);
        }
        if has(l.uvc_cycle_btn) {
            return Some(Hit::UvcNext);
        }
        if let Some(i) = l.after_btns.iter().position(|r| has(*r)) {
            return Some(Hit::After(i));
        }
        if has(l.format_btn) {
            return Some(Hit::FormatCycle);
        }
        if has(l.toggle_edit) {
            return Some(Hit::ToggleEdit);
        }
        if has(l.toggle_raw) {
            return Some(Hit::ToggleRaw);
        }
        if has(l.show_folder_btn) {
            return Some(Hit::ShowFolder);
        }
        if has(l.zoom_out_btn) {
            return Some(Hit::ZoomOut);
        }
        if has(l.zoom_pct_btn) {
            return Some(Hit::ZoomPct);
        }
        if has(l.zoom_in_btn) {
            return Some(Hit::ZoomIn);
        }
        if let Some((i, _)) = l.film_slots.iter().find(|(_, r)| has(*r)) {
            return Some(Hit::Film(*i));
        }
        None
    }

    // ---------------------------------------------------------------------------------------------- drawing

    /// The SD / External centre: destination cards (folder, filter, progress) over the
    /// checklist. There is deliberately no picture preview in this tab — it is a copy job.
    fn draw_transfer_centre(r: &mut Renderer, l: &Layout, text: &mut Text, dests: &[DestCfg], plan: &Option<TransferPlan>, plan_building: bool, focus: Option<Field>, hot: Option<Hit>, checklist_scroll: &mut f32, dest_drag: Option<(usize, f32, f32)>, checklist_filter: usize, d: f32) {
        let px = |n: f32| (n * d).round() as i32;
        let hair_t = (1.0 * d).max(1.0);
        let inset = 12.0 * d;
        let area = [l.preview[0] + inset, l.preview[1] + inset, l.preview[2] - inset, l.preview[3] - inset];
        widgets::outline_rect(r, area, hair_t, widgets::col(widgets::RAISED));
        // Destination cards.
        for (i, card) in l.dest_cards.iter().enumerate() {
            let Some(dest) = dests.get(i) else { continue };
            // While this card is being drag-reordered it follows the pointer vertically.
            let dy = match dest_drag {
                Some((di, sy, cy)) if di == i => cy - sy,
                _ => 0.0,
            };
            let off = |r: [f32; 4]| [r[0], r[1] + dy, r[2], r[3] + dy];
            let rect = off(card.card);
            widgets::box_rounded(r, rect, 10.0 * d, widgets::CARD);
            // On/off toggle.
            let tog = off(card.toggle);
            if dest.enabled {
                widgets::fill_rounded(r, tog, 6.0 * d, widgets::col(widgets::ACCENT));
                text.draw_centered(r, "\u{2713}", px(13.0), (tog[0] + tog[2]) / 2.0, tog[1] + ((tog[3] - tog[1]) - gfx::line_h(px(13.0))) / 2.0, widgets::col(0xFFFFFF));
            } else {
                widgets::outline_rounded(r, tog, 6.0 * d, 1.5 * d, widgets::col(0x4A4A50), widgets::col(widgets::FIELD));
            }
            // Title: location number + run state (from the plan) / ready.
            let (state_word, done_n, total_n) = match &plan {
                Some(p) if i < p.dests.len() => (
                    nv_text::t(if dest.enabled { p.run_states[i].key() } else { "transfer.state_pending" }).to_string(),
                    p.dest_done(i),
                    p.dest_total(i),
                ),
                _ => (nv_text::t("transfer.state_idle").to_string(), 0, 0),
            };
            let title = format!("{} · {}", nv_text::tf("transfer.dest_n", &[&(i + 1)]), state_word);
            let title_c = if dest.enabled { widgets::TEXT_MAIN } else { widgets::TEXT_FAINT };
            // Drag grip (⠿ dots; the title row is the handle — drag to reorder locations).
            let grip = off(card.grip);
            let grip_c = if dest_drag.is_some_and(|(di, _, _)| di == i) { widgets::ACCENT } else { widgets::TEXT_FAINT };
            for row in 0..3 {
                for col in 0..2 {
                    let gx = grip[0] + 3.0 * d + col as f32 * 5.0 * d;
                    let gy = grip[1] + 3.0 * d + row as f32 * 5.0 * d;
                    widgets::fill_rounded(r, [gx, gy, gx + 2.5 * d, gy + 2.5 * d], 1.25 * d, widgets::col(grip_c));
                }
            }
            let title_x = grip[2] + 6.0 * d;
            let fitted = text.fit(&title, px(13.0), ((off(card.explorer)[0] - title_x) - 8.0 * d).max(8.0) as i32);
            text.draw(r, &fitted, px(13.0), title_x, rect[1] + 5.0 * d + ((16.0 * d - gfx::line_h(px(13.0))) / 2.0), widgets::col(title_c));
            // Show in Explorer (folder icon) + Remove (✕).
            let exp = off(card.explorer);
            if hot == Some(Hit::DestExplorer(i)) {
                widgets::fill_rounded(r, exp, 6.0 * d, widgets::col(widgets::RAISED_HOT));
            }
            widgets::draw_icon(r, Icon::Folder, (exp[0] + exp[2]) / 2.0, (exp[1] + exp[3]) / 2.0, 14.0 * d, widgets::col(if hot == Some(Hit::DestExplorer(i)) { widgets::TEXT_MAIN } else { widgets::TEXT_DIM }));
            let rem = off(card.remove);
            if hot == Some(Hit::DestRemove(i)) {
                widgets::fill_rounded(r, rem, 6.0 * d, widgets::col(widgets::RAISED_HOT));
            }
            text.draw_centered(r, "\u{2715}", px(12.0), (rem[0] + rem[2]) / 2.0, rem[1] + ((rem[3] - rem[1]) - gfx::line_h(px(12.0))) / 2.0, widgets::col(widgets::TEXT_DIM));
            // Folder path + Browse.
            widgets::draw_textbox(r, &mut *text, off(card.path), &dest.path_ti, focus == Some(Field::DestPath(i)), false, d);
            r.set_clip(Some(l.preview));
            widgets::draw_button(r, &mut *text, off(card.browse), nv_text::t("importer.browse"), BtnKind::Secondary, hot == Some(Hit::DestBrowse(i)), d);
            // Filter cycle (+ extension field for the custom filters).
            let fr = off(card.filter_btn);
            widgets::fill_rounded(r, fr, 8.0 * d, widgets::col(if hot == Some(Hit::DestFilter(i)) { widgets::RAISED_HOT } else { widgets::RAISED }));
            let fitted = text.fit(nv_text::t(dest.filter.key()), px(12.0), ((fr[2] - fr[0]) - 36.0 * d).max(8.0) as i32);
            let fcy = (fr[1] + fr[3]) / 2.0;
            text.draw(r, &fitted, px(12.0), fr[0] + 10.0 * d, fcy - gfx::line_h(px(12.0)) / 2.0, widgets::col(widgets::TEXT_MAIN));
            text.draw_right(r, "\u{203A}", px(15.0), fr[2] - 10.0 * d, fcy - gfx::line_h(px(15.0)) / 2.0, widgets::col(widgets::TEXT_DIM));
            let ext_r = off(card.ext_field);
            if ext_r[2] > ext_r[0] {
                widgets::draw_textbox(r, &mut *text, ext_r, &dest.ext_ti, focus == Some(Field::DestExt(i)), false, d);
                r.set_clip(Some(l.preview));
                if dest.ext_ti.text().is_empty() && focus != Some(Field::DestExt(i)) {
                    let fitted = text.fit(nv_text::t("transfer.ext_hint"), px(12.0), ((ext_r[2] - ext_r[0]) - 20.0 * d).max(8.0) as i32);
                    text.draw(r, &fitted, px(12.0), ext_r[0] + 10.0 * d, ext_r[1] + ((ext_r[3] - ext_r[1]) - gfx::line_h(px(12.0))) / 2.0, widgets::col(widgets::TEXT_FAINT));
                }
            }
            // Progress: bar + done/total + this location's elapsed / remaining / average rate.
            let bar_y = rect[3] - 22.0 * d;
            let info = if plan.is_some() && dest.enabled {
                let pct = if total_n > 0 { done_n * 100 / total_n } else { 100 };
                let mut s = format!("{done_n}/{total_n} · {pct}%");
                if let Some(p) = plan {
                    if let Some(el) = p.dest_elapsed(i, std::time::Instant::now()) {
                        let eta = eta_for(p.dest_done_bytes(i), p.dest_bytes(i), el);
                        s.push_str(&format!(
                            " · {} · -{}",
                            fmt_duration(el),
                            eta.map(fmt_duration).unwrap_or_else(|| "--:--".to_string())
                        ));
                        if el.as_secs() >= 1 && p.dest_done_bytes(i) > 0 {
                            s.push_str(&format!(" · {:.0} MB/s", p.dest_done_bytes(i) as f64 / el.as_secs_f64() / 1_000_000.0));
                        }
                    }
                    let n_conf = p.states.get(i).map(|r| r.iter().filter(|x| **x == CheckState::Conflict).count()).unwrap_or(0);
                    if n_conf > 0 {
                        s.push_str(&format!(" · \u{26A0}{n_conf}"));
                    }
                }
                s
            } else if dest.enabled {
                nv_text::t("transfer.state_idle").to_string()
            } else {
                nv_text::t("transfer.state_pending").to_string()
            };
            let info_w = text.width(&info, px(11.0)) as f32;
            let bar = [rect[0] + 8.0 * d, bar_y + 3.0 * d, rect[2] - 16.0 * d - info_w, bar_y + 11.0 * d];
            widgets::fill_rounded(r, bar, (bar[3] - bar[1]) / 2.0, widgets::col(widgets::RAISED));
            if total_n > 0 && done_n > 0 {
                let fw = (bar[2] - bar[0]) * (done_n as f32 / total_n as f32);
                let fill = [bar[0], bar[1], bar[0] + fw.max(bar[3] - bar[1]), bar[3]];
                widgets::fill_rounded(r, fill, (bar[3] - bar[1]) / 2.0, widgets::col(widgets::ACCENT));
            }
            text.draw_right(r, &info, px(11.0), rect[2] - 8.0 * d, bar_y, widgets::col(widgets::TEXT_DIM));
        }
        if dests.is_empty() {
            let msg = nv_text::t("transfer.no_dest");
            let fitted = text.fit(&msg, px(12.0), ((area[2] - area[0]) - 32.0 * d).max(8.0) as i32);
            text.draw_centered(r, &fitted, px(12.0), (area[0] + area[2]) / 2.0, area[1] + 16.0 * d, widgets::col(widgets::TEXT_FAINT));
        }
        // Checklist heading + rows.
        let head_label = nv_text::tf("transfer.checklist_head", &[&plan.as_ref().map(|p| p.entries.len()).unwrap_or(0)]).to_uppercase();
        let head_w = if l.btn_checklist_filter[2] > l.btn_checklist_filter[0] {
            ((l.btn_checklist_filter[0] - l.checklist_head[0]) - 10.0 * d).max(8.0) as i32
        } else {
            ((l.checklist_head[2] - l.checklist_head[0])) as i32
        };
        let fitted = text.fit(&head_label, px(11.0), head_w);
        text.draw(r, &fitted, px(11.0), l.checklist_head[0], l.checklist_head[1] + ((l.checklist_head[3] - l.checklist_head[1]) - gfx::line_h(px(11.0))) / 2.0, widgets::col(widgets::TEXT_FAINT));
        // Row filter: all / problems / pending / done / copying now (display only).
        if l.btn_checklist_filter[2] > l.btn_checklist_filter[0] {
            let fr = l.btn_checklist_filter;
            let fkeys = ["transfer.rows_all", "transfer.rows_problem", "transfer.state_pending", "transfer.state_done", "transfer.rows_current"];
            widgets::fill_rounded(r, fr, 6.0 * d, widgets::col(if hot == Some(Hit::ChecklistFilter) { widgets::RAISED_HOT } else { widgets::RAISED }));
            let flabel = nv_text::t(fkeys[checklist_filter.min(4)]);
            let fitted = text.fit(flabel, px(11.0), ((fr[2] - fr[0]) - 24.0 * d).max(8.0) as i32);
            let fcy = (fr[1] + fr[3]) / 2.0;
            text.draw(r, &fitted, px(11.0), fr[0] + 8.0 * d, fcy - gfx::line_h(px(11.0)) / 2.0, widgets::col(widgets::TEXT_MAIN));
            text.draw_right(r, "\u{203A}", px(14.0), fr[2] - 8.0 * d, fcy - gfx::line_h(px(14.0)) / 2.0, widgets::col(widgets::TEXT_DIM));
        }
        let cr = l.checklist_rect;
        if cr[2] > cr[0] && cr[3] > cr[1] {
            widgets::box_rounded(r, cr, 8.0 * d, widgets::FIELD);
            match &plan {
                None => {
                    let msg = if plan_building {
                        nv_text::t("transfer.building").to_string()
                    } else if dests.iter().any(|x| x.enabled && !x.path_ti.text().trim().is_empty()) {
                        nv_text::t("transfer.config_changed").to_string()
                    } else {
                        nv_text::t("transfer.no_dest").to_string()
                    };
                    let lines = wrap_all(&mut *text, &msg, px(12.0), ((cr[2] - cr[0]) - 32.0 * d).max(8.0) as i32);
                    for (j, line) in lines.iter().take(3).enumerate() {
                        text.draw_centered(r, line, px(12.0), (cr[0] + cr[2]) / 2.0, cr[1] + 14.0 * d + j as f32 * gfx::line_h(px(12.0)), widgets::col(widgets::TEXT_DIM));
                    }
                }
                Some(plan) => {
                    let lh = gfx::line_h(px(11.0));
                    // Display rows after the filter: folders first (all-rows view only),
                    // then the files the filter keeps.
                    let mut disp_rows: Vec<(bool, usize)> = Vec::new();
                    if checklist_filter == 0 {
                        for fi in 0..plan.folders.len() {
                            disp_rows.push((true, fi));
                        }
                    }
                    for ei in 0..plan.entries.len() {
                        let e = &plan.entries[ei];
                        let show = match checklist_filter {
                            1 => (0..plan.dests.len()).any(|di| {
                                plan.dests[di].enabled
                                    && dest_takes(&plan.dests[di], e)
                                    && matches!(plan.states[di][ei], CheckState::Failed | CheckState::Conflict)
                            }),
                            2 => (0..plan.dests.len()).any(|di| {
                                plan.dests[di].enabled && dest_takes(&plan.dests[di], e) && plan.states[di][ei] == CheckState::Pending
                            }),
                            3 => {
                                let mut any = false;
                                let mut all_done = true;
                                for di in 0..plan.dests.len() {
                                    if plan.dests[di].enabled && dest_takes(&plan.dests[di], e) {
                                        any = true;
                                        if plan.states[di][ei] != CheckState::Done {
                                            all_done = false;
                                        }
                                    }
                                }
                                any && all_done
                            }
                            4 => plan.current.iter().any(|c| c.as_deref() == Some(e.rel.as_str())),
                            _ => true,
                        };
                        if show {
                            disp_rows.push((false, ei));
                        }
                    }
                    let total_rows = disp_rows.len();
                    let max_scroll = ((total_rows as f32 * lh + 18.0 * d) - (cr[3] - cr[1])).max(0.0);
                    *checklist_scroll = (*checklist_scroll).clamp(0.0, max_scroll);
                    let start = (*checklist_scroll / lh).floor() as usize;
                    let skip_px = *checklist_scroll - start as f32 * lh;
                    let ndest = plan.dests.len().min(4).max(1);
                    let cell_w = 26.0 * d;
                    // Columns left→right: file | size | % | destination 1..n | start→finish.
                    let time_w = 118.0 * d;
                    let pct_w = 42.0 * d;
                    let cells_x = cr[2] - 10.0 * d - time_w - ndest as f32 * cell_w;
                    let pct_end = cells_x - 8.0 * d;
                    let size_end = pct_end - pct_w - 4.0 * d;
                    let size_w = 76.0 * d;
                    let rel_x = cr[0] + 24.0 * d;
                    let rel_w = (size_end - size_w - rel_x - 6.0 * d).max(8.0) as i32;
                    let rows_top = cr[1] + 18.0 * d;
                    r.set_clip(Some(cr));
                    // Column header: file / size / % / one column per destination (numbered
                    // as its card, left to right) / start→finish — every tick says whose.
                    {
                        let fitted = text.fit(nv_text::t("transfer.col_file"), px(10.0), rel_w);
                        text.draw(r, &fitted, px(10.0), rel_x, cr[1] + 3.0 * d, widgets::col(widgets::TEXT_FAINT));
                        text.draw_right(r, nv_text::t("transfer.col_size"), px(10.0), size_end, cr[1] + 3.0 * d, widgets::col(widgets::TEXT_FAINT));
                        text.draw_right(r, nv_text::t("transfer.col_pct"), px(10.0), pct_end, cr[1] + 3.0 * d, widgets::col(widgets::TEXT_FAINT));
                        for di in 0..ndest {
                            let cx = cells_x + di as f32 * cell_w + cell_w / 2.0;
                            text.draw_centered(r, &format!("{}", di + 1), px(10.0), cx, cr[1] + 3.0 * d, widgets::col(widgets::TEXT_DIM));
                        }
                        text.draw_right(r, nv_text::t("transfer.col_time"), px(10.0), cr[2] - 10.0 * d, cr[1] + 3.0 * d, widgets::col(widgets::TEXT_FAINT));
                    }
                    let visible = (((cr[3] - rows_top) / lh).ceil() as usize) + 1;
                    for (vi, row_ref) in disp_rows.iter().enumerate().skip(start).take(visible) {
                        let (is_folder, idx) = *row_ref;
                        let y = rows_top + vi as f32 * lh - skip_px;
                        if y + lh < rows_top || y > cr[3] {
                            continue;
                        }
                        // Folder rows first: ▸ path/ — accent dot when the folder is new at
                        // a destination, faint when it was already there at build time.
                        if is_folder {
                            let f = &plan.folders[idx];
                            let all_ex = f.existed.iter().all(|b| *b);
                            let any_ex = f.existed.iter().any(|b| *b);
                            let (dot, dot_c) = if all_ex {
                                ("\u{00B7}", widgets::TEXT_FAINT)
                            } else if any_ex {
                                ("\u{25CF}", 0xE8A23B)
                            } else {
                                ("\u{25CF}", widgets::ACCENT)
                            };
                            text.draw_centered(r, dot, px(10.0), cr[0] + 16.0 * d, y, widgets::col(dot_c));
                            let label = format!("\u{25B8} {}/", f.rel);
                            let fitted = text.fit(&label, px(11.0), rel_w);
                            text.draw(r, &fitted, px(11.0), rel_x, y, widgets::col(if all_ex { widgets::TEXT_FAINT } else { widgets::TEXT_MAIN }));
                            for di in 0..ndest {
                                let cx = cells_x + di as f32 * cell_w + cell_w / 2.0;
                                let (glyph, hex) = match plan.dests.get(di) {
                                    Some(dest) if !dest.enabled => ("\u{2014}", widgets::TEXT_FAINT),
                                    _ => {
                                        if f.existed.get(di).copied().unwrap_or(false) {
                                            ("\u{2713}", widgets::GREEN)
                                        } else {
                                            ("\u{25CF}", widgets::ACCENT)
                                        }
                                    }
                                };
                                text.draw_centered(r, glyph, px(11.0), cx, y, widgets::col(hex));
                            }
                            continue;
                        }
                        let ei = idx;
                        let e = &plan.entries[ei];
                        let all_done = (0..plan.dests.len()).all(|di| !plan.dests[di].enabled || plan.states[di][ei] == CheckState::Done);
                        let rel_c = if all_done { widgets::TEXT_FAINT } else { widgets::TEXT_MAIN };
                        // New/old dot: accent = new at a destination, amber = different file
                        // already there, faint = already identical there at build time.
                        let (dot, dot_c) = {
                            let (mut any_take, mut any_new, mut any_diff) = (false, false, false);
                            for di in 0..plan.dests.len() {
                                if plan.dests[di].enabled && dest_takes(&plan.dests[di], e) {
                                    any_take = true;
                                    match plan.origin.get(di).and_then(|r| r.get(ei)).copied().unwrap_or(0) {
                                        2 => any_diff = true,
                                        0 => any_new = true,
                                        _ => {}
                                    }
                                }
                            }
                            if !any_take {
                                ("\u{00B7}", widgets::TEXT_FAINT)
                            } else if any_diff {
                                ("\u{25CF}", 0xE8A23B)
                            } else if any_new {
                                ("\u{25CF}", widgets::ACCENT)
                            } else {
                                ("\u{00B7}", widgets::TEXT_FAINT)
                            }
                        };
                        text.draw_centered(r, dot, px(10.0), cr[0] + 16.0 * d, y, widgets::col(dot_c));
                        let fitted = text.fit(&e.rel, px(11.0), rel_w);
                        text.draw(r, &fitted, px(11.0), rel_x, y, widgets::col(rel_c));
                        let size_s = fmt_bytes(e.size);
                        text.draw_right(r, &size_s, px(11.0), size_end, y, widgets::col(widgets::TEXT_DIM));
                        // Percent column: live percent of the file being copied right now
                        // (bytes landed at its destination), else done-copies / its copies.
                        let cur_di = plan.current.iter().position(|c| c.as_deref() == Some(e.rel.as_str()));
                        let pct_s: String = if let Some(di) = cur_di {
                            let landed = std::fs::metadata(plan.dests[di].root.join(&e.rel)).map(|m| m.len()).unwrap_or(0);
                            if e.size == 0 {
                                "100%".to_string()
                            } else {
                                format!("{}%", ((landed * 100) / e.size).min(100))
                            }
                        } else {
                            let (mut takes, mut dones) = (0u32, 0u32);
                            for di in 0..plan.dests.len() {
                                if plan.dests[di].enabled && dest_takes(&plan.dests[di], e) {
                                    takes += 1;
                                    if plan.states[di][ei] == CheckState::Done {
                                        dones += 1;
                                    }
                                }
                            }
                            if takes == 0 {
                                "\u{2014}".to_string()
                            } else {
                                format!("{}%", dones * 100 / takes)
                            }
                        };
                        text.draw_right(r, &pct_s, px(11.0), pct_end, y, widgets::col(if cur_di.is_some() { widgets::ACCENT } else { widgets::TEXT_DIM }));
                        // Start → finish (earliest start, latest finish across destinations;
                        // start stamps come from ROBOCOPY's own log lines).
                        let (mut t_start, mut t_finish): (Option<String>, Option<String>) = (None, None);
                        for di in 0..plan.dests.len() {
                            if !plan.dests[di].enabled || !dest_takes(&plan.dests[di], e) {
                                continue;
                            }
                            if let Some(s) = &plan.file_start[di][ei] {
                                if t_start.as_deref().map_or(true, |cur| s.as_str() < cur) {
                                    t_start = Some(s.clone());
                                }
                            }
                            if let Some(s) = &plan.file_finish[di][ei] {
                                if t_finish.as_deref().map_or(true, |cur| s.as_str() > cur) {
                                    t_finish = Some(s.clone());
                                }
                            }
                        }
                        if let Some(st) = t_start {
                            let time_s = format!("{} \u{2192} {}", st, t_finish.as_deref().unwrap_or("\u{2026}"));
                            let fitted = text.fit(&time_s, px(10.0), (time_w - 4.0 * d).max(8.0) as i32);
                            text.draw_right(r, &fitted, px(10.0), cr[2] - 10.0 * d, y, widgets::col(widgets::TEXT_DIM));
                        }
                        for di in 0..ndest {
                            let cx = cells_x + di as f32 * cell_w + cell_w / 2.0;
                            let (glyph, hex) = match plan.dests.get(di) {
                                Some(dest) if !dest.enabled => ("\u{2014}", widgets::TEXT_FAINT),
                                Some(dest) if !dest_takes(dest, e) => ("\u{2014}", widgets::TEXT_FAINT),
                                _ => match plan.states[di][ei] {
                                    CheckState::Done => ("\u{2713}", widgets::GREEN),
                                    CheckState::Failed => ("\u{2717}", 0xE5484D),
                                    CheckState::Conflict => ("\u{26A0}", 0xE8A23B),
                                    CheckState::Pending => {
                                        if plan.run_states[di] == DestRunState::Running {
                                            ("\u{2026}", widgets::ACCENT)
                                        } else {
                                            ("\u{25CB}", widgets::TEXT_FAINT)
                                        }
                                    }
                                },
                            };
                            text.draw_centered(r, glyph, px(12.0), cx, y, widgets::col(hex));
                        }
                    }
                    r.set_clip(None);
                }
            }
        }
    }

    fn draw(&mut self) {
        if self.renderer.is_none() {
            return;
        }
        if self.active_tab == SrcTab::Clipboard {
            self.refresh_clip_status(false);
        }
        self.ensure_preview();
        let l = self.layout();
        self.ensure_thumbs(&l.film_slots);
        self.ensure_scope(l.hist_rect);
        let d = self.dpi;
        let px = |n: f32| (n * d).round() as i32;
        let hair = rgb(0xFFFFFF, 0.08);
        let hair_t = (1.0 * d).max(1.0);
        // The selected picture's details for the info bar, worked out before the renderer is borrowed.
        let (info_left, info_center, info_right, has_item, preview_ready, preview_failed) = {
            let item = self.selected.and_then(|i| self.session.get(i));
            let left = item.map(|it| format!("{} · {}", it.source.name(), it.time)).unwrap_or_else(|| "\u{2014}".to_string());
            let center = item
                .map(|it| it.saved_path.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| it.label.clone()))
                .unwrap_or_else(|| "\u{2014}".to_string());
            let right = match (item, self.selected) {
                (Some(it), Some(i)) => {
                    let seq = format!("{} / {}", i + 1, self.session.len());
                    if it.width > 0 && it.height > 0 { format!("{}x{} · {}", it.width, it.height, seq) } else { seq }
                }
                _ => "0 / 0".to_string(),
            };
            (
                left,
                center,
                right,
                item.is_some(),
                self.selected.is_some() && self.preview_uploaded == self.selected,
                self.selected.is_some() && self.preview_failed == self.selected,
            )
        };
        let activity_lines: Vec<String> = self.session.iter().rev().take(5).map(|it| format!("{}  {}", it.time, it.label)).collect();
        let info_rows = self.image_info_rows();
        let clip_line = self.clip_status_line();
        let stage_line = if self.active_tab == SrcTab::Clipboard { self.ram_info_line() } else { String::new() };
        let folder_only = self.folder_only();
        let focus_live = self.uvc_active && self.uvc_focus.lock().map(|g| g.supported).unwrap_or(false);
        // Camera-card readouts, worked out before the renderer is borrowed. Anything the device
        // did not report stays a dash: no camera values are ever invented here.
        let dash = "\u{2014}".to_string();
        let uvc_live_now = self.live_active();
        let device_name = match &self.uvc_device {
            Some(n) => n.clone(),
            None => self.cam_names.get(self.cam_index).or_else(|| self.cam_names.first()).cloned().unwrap_or_else(|| dash.clone()),
        };
        let device_type = if self.uvc_device.is_some() {
            "UVC".to_string()
        } else if self.watch.is_some() {
            nv_text::t("import.tether_folder").trim_end_matches(':').to_string()
        } else if !self.cam_names.is_empty() {
            "WIA".to_string()
        } else {
            dash.clone()
        };
        let watch_folder_str = match &self.watch {
            Some((dir, _, _)) => dir.display().to_string(),
            None => dash.clone(),
        };
        let cam_rows: Vec<(String, String)> = [
            (nv_text::tr("Name").into_owned(), device_name.clone()),
            (nv_text::t("importer.cam_mode").to_string(), self.cam_values.mode.clone().unwrap_or_else(|| dash.clone())),
            (nv_text::t("importer.cam_shutter").to_string(), self.cam_values.shutter.clone().unwrap_or_else(|| dash.clone())),
            (nv_text::t("importer.cam_aperture").to_string(), self.cam_values.aperture.clone().unwrap_or_else(|| dash.clone())),
            (nv_text::t("importer.cam_iso").to_string(), self.cam_values.iso.clone().unwrap_or_else(|| dash.clone())),
            (nv_text::t("importer.cam_ev").to_string(), self.cam_values.ev.clone().unwrap_or_else(|| dash.clone())),
            (nv_text::t("importer.cam_wb").to_string(), self.cam_values.wb.clone().unwrap_or_else(|| dash.clone())),
            (nv_text::t("importer.cam_format").to_string(), self.cam_values.format.clone().unwrap_or_else(|| dash.clone())),
        ]
        .into_iter()
        .collect();
        let hist_now: Option<nv_editor::scopes::Hist> = if uvc_live_now {
            self.live_hist.clone()
        } else {
            match &self.hist {
                Some((i, h)) if Some(*i) == self.selected => Some(h.clone()),
                _ => None,
            }
        };
        let clip_line_card = match &hist_now {
            Some(h) => {
                let (lo, hi) = h.clipped();
                nv_text::tf("importer.clip_stats", &[&format!("{:.1}", lo * 100.0), &format!("{:.1}", hi * 100.0)])
            }
            None => dash.clone(),
        };
        let next_name_str = self.next_name_example();
        let free_line = self.free_space_line();
        let folder_str = self.folder_ti.text();
        // Transfer summary for the SD / External right panel, worked out before the borrow:
        // overall counts/bytes/elapsed/left + average rate, and the source drive's live
        // disk read/write throughput while a transfer runs.
        self.refresh_log_tail();
        if self.active_tab == SrcTab::Drive {
            if let Some(src) = self.transfer_source() {
                nv_win::diskstat::watch(&src);
            }
        }
        let summary_now = std::time::Instant::now();
        let (summary_pct, summary_lines): (u32, Vec<String>) = match &self.plan {
            Some(p) => {
                let total_c = p.total_to_copy().max(1);
                let done_c = p.total_done();
                let pct = (done_c * 100 / total_c) as u32;
                let elapsed = p.overall_elapsed(summary_now);
                let eta = elapsed.and_then(|e| eta_for(p.total_done_bytes(), p.total_bytes(), e));
                let src_bytes: u64 = p.entries.iter().map(|e| e.size).sum();
                let failed_c = p.states.iter().flat_map(|r| r.iter()).filter(|s| **s == CheckState::Failed).count();
                let conflict_c = p.states.iter().flat_map(|r| r.iter()).filter(|s| **s == CheckState::Conflict).count();
                let mut lines = vec![
                    format!("{}: {}", nv_text::t("transfer.source_label"), p.source.display()),
                    nv_text::tf("transfer.copied", &[&format!("{} / {}", fmt_bytes(p.total_done_bytes()), fmt_bytes(p.total_bytes()))]),
                    format!(
                        "{} · {} · {}",
                        nv_text::tf("transfer.n_files", &[&p.entries.len()]),
                        nv_text::tf("transfer.n_folders", &[&p.folders.len()]),
                        nv_text::tf("transfer.total_size", &[&fmt_bytes(src_bytes)])
                    ),
                    format!(
                        "{} {} · {} {}",
                        nv_text::t("transfer.elapsed"),
                        elapsed.map(fmt_duration).unwrap_or_else(|| "0:00".to_string()),
                        nv_text::t("transfer.remaining"),
                        eta.map(fmt_duration).unwrap_or_else(|| "--:--".to_string())
                    ),
                ];
                if failed_c > 0 || conflict_c > 0 || p.skipped_at_start > 0 {
                    lines.push(format!(
                        "{} {} · {} {} · {} {}",
                        failed_c,
                        nv_text::t("transfer.state_failed"),
                        p.skipped_at_start,
                        nv_text::t("transfer.state_skipped"),
                        conflict_c,
                        nv_text::t("transfer.state_conflict")
                    ));
                }
                if p.dests.iter().filter(|d| d.enabled).count() > 1 {
                    if let Some(w) = &p.started_wall {
                        lines.push(format!(
                            "{} → {}",
                            time_only(w),
                            p.finished_wall.as_deref().map(time_only).unwrap_or_else(|| "…".to_string())
                        ));
                    }
                }
                for (i, d) in p.dests.iter().enumerate() {
                    if d.enabled {
                        if let Some(sw) = &p.dest_started_wall[i] {
                            lines.push(format!(
                                "{}: {} → {}",
                                i + 1,
                                time_only(sw),
                                p.dest_finished_wall[i].as_deref().map(time_only).unwrap_or_else(|| "…".to_string())
                            ));
                        }
                    }
                }
                if let Some(e) = elapsed {
                    if e.as_secs() >= 1 && p.total_done_bytes() > 0 {
                        lines.push(format!("{:.0} MB/s", p.total_done_bytes() as f64 / e.as_secs_f64() / 1_000_000.0));
                    }
                }
                if self.transfer_running {
                    if let Some(ds) = nv_win::diskstat::stats() {
                        lines.push(format!(
                            "{}: {} {:.0} MB/s · {} {:.0} MB/s · {} {:.0}%",
                            ds.drive,
                            nv_text::t("transfer.read"),
                            ds.read_bps / 1_000_000.0,
                            nv_text::t("transfer.write"),
                            ds.write_bps / 1_000_000.0,
                            nv_text::t("transfer.busy"),
                            ds.busy_pct
                        ));
                    }
                }
                (pct, lines)
            }
            None => (0, vec![nv_text::t("transfer.state_idle").to_string()]),
        };
        // Centre text when no picture is shown, and the Camera badge's label (the live source: the
        // watched folder, else the first WIA camera, else the live picture's own source name).
        let centre_msg: Option<String> = if preview_failed && !uvc_live_now {
            Some(nv_text::t("importer.cant_read").to_string())
        } else if ((self.uvc_active && !self.uvc_ready) || (self.gp_live_req && !self.gp_ready)) && self.is_live() {
            Some(nv_text::t("importer.cam_working").to_string())
        } else if self.is_live() && self.live_index().is_none() && !uvc_live_now {
            match &self.watch {
                Some((dir, _, _)) => Some(nv_text::tf("importer.watching", &[&dir.display()])),
                None => Some(nv_text::t("importer.live_none").to_string()),
            }
        } else if !has_item {
            Some(nv_text::t("importer.ready").to_string())
        } else {
            None // a saved picture is still being decoded for the preview
        };
        let badge_live = self.is_live();
        let badge_label: String = if self.active_tab != SrcTab::Camera {
            String::new()
        } else if self.is_still() {
            nv_text::t("importer.back_live").to_string()
        } else {
            let src = match &self.uvc_device {
                Some(n) if self.uvc_active => n.clone(),
                _ => match &self.watch {
                    Some((dir, _, _)) => dir.display().to_string(),
                    None => match self.cam_names.first() {
                        Some(n) => n.clone(),
                        None => self.live_index().and_then(|i| self.session.get(i)).map(|it| it.source.name().to_string()).unwrap_or_default(),
                    },
                },
            };
            let live = nv_text::t("importer.live");
            if src.is_empty() { live.to_string() } else { format!("{live} · {src}") }
        };
        let vc_labels = self.vc_labels();
        // Transfer state for the SD / External buttons (worked out before the renderer is borrowed).
        let transfer_paused = self.transfer_shared.as_ref().is_some_and(|s| s.pause.load(Ordering::Relaxed));
        let transfer_has_plan = self.plan.is_some();
        let transfer_started = self.plan.as_ref().is_some_and(|p| p.started.is_some());
        let transfer_complete = self.plan.as_ref().is_some_and(|p| p.is_complete());
        if self.transfer_running {
            if let Some(p) = &self.plan {
                let total = p.total_to_copy().max(1);
                let pct = p.total_done() * 100 / total;
                self.status_top = nv_text::tf("transfer.running", &[&pct, &p.total_done(), &p.total_to_copy()]);
            }
        }
        let Some(r) = self.renderer.as_mut() else { return };
        if !r.begin(widgets::col(widgets::BG)) {
            return;
        }
        self.text.begin_frame();

        // Top bar.
        widgets::fill(r, l.top, widgets::PANEL);
        widgets::h_line(r, 0.0, l.top[2], l.top[3] - hair_t, hair_t, hair);
        widgets::draw_button(r, &mut self.text, l.back_btn, nv_text::t("importer.back"), BtnKind::Quiet, self.hot == Some(Hit::Back), d);
        let title = nv_text::t("importer.title");
        let title_y = l.top[1] + ((l.top[3] - l.top[1]) - gfx::line_h(px(14.0))) / 2.0;
        self.text.draw(r, title, px(14.0), l.back_btn[2] + 12.0 * d, title_y, widgets::col(widgets::TEXT_MAIN));
        {
            let fitted = self.text.fit(&self.status_top.clone(), px(12.0), ((l.close_btn[0] - 150.0 * d) - (l.back_btn[2] + 120.0 * d)).max(40.0) as i32);
            let dot = 8.0 * d;
            let text_w = self.text.width(&fitted, px(12.0)) as f32;
            let sx = l.close_btn[0] - 12.0 * d - text_w - dot - 10.0 * d;
            let cy = (l.top[1] + l.top[3]) / 2.0;
            widgets::fill_rounded(r, [sx, cy - dot / 2.0, sx + dot, cy + dot / 2.0], dot / 2.0, widgets::col(widgets::GREEN));
            self.text.draw(r, &fitted, px(12.0), sx + dot + 10.0 * d, cy - gfx::line_h(px(12.0)) / 2.0, widgets::col(widgets::TEXT_DIM));
        }
        if self.hot == Some(Hit::Close) {
            widgets::box_rounded(r, l.close_btn, 8.0 * d, 0x8C2F26);
        }
        self.text.draw_centered(r, "\u{2715}", px(13.0), (l.close_btn[0] + l.close_btn[2]) / 2.0, l.top[1] + ((l.top[3] - l.top[1]) - gfx::line_h(px(13.0))) / 2.0, widgets::col(widgets::TEXT_MAIN));

        // Source tab bar: one tab per source group, icon over label; the chosen tab carries an accent
        // underline and accent icon/label, the others stay dim (brightening a little under the pointer).
        widgets::fill(r, l.tab_bar, widgets::PANEL);
        widgets::h_line(r, 0.0, l.top[2], l.tab_bar[3] - hair_t, hair_t, hair);
        for (i, rect) in l.tab_btns.iter().enumerate() {
            let selected = (i == 0 && self.active_tab == SrcTab::Screen)
                || (i == 1 && self.active_tab == SrcTab::Clipboard)
                || (i == 2 && self.active_tab == SrcTab::File)
                || (i == 3 && self.active_tab == SrcTab::Drive)
                || (i == 4 && self.active_tab == SrcTab::Camera);
            let hot = self.hot == Some(Hit::Tab(i));
            let cx = (rect[0] + rect[2]) / 2.0;
            let icon_cy = rect[1] + 18.0 * d;
            let colour = if selected {
                widgets::col(widgets::ACCENT)
            } else if hot {
                widgets::col(widgets::TEXT_MAIN)
            } else {
                widgets::col(widgets::TEXT_DIM)
            };
            widgets::draw_icon(r, TAB_ICONS[i], cx, icon_cy, 20.0 * d, colour);
            let fitted = self.text.fit(nv_text::t(TAB_KEYS[i]), px(11.0), ((rect[2] - rect[0]) - 16.0 * d).max(8.0) as i32);
            self.text.draw_centered(r, &fitted, px(11.0), cx, rect[1] + 32.0 * d, colour);
            if selected {
                let t = (2.5 * d).max(1.0);
                let _ = r.fill_rect([rect[0] + 12.0 * d, rect[3] - t, rect[2] - 12.0 * d, rect[3]], widgets::col(widgets::ACCENT));
            }
        }

        // Left panel: sources. Clipped to the panel, so a short window truncates the panel instead of
        // painting over the centre or the status bar.
        widgets::fill(r, l.left, widgets::PANEL);
        widgets::v_line(r, l.left[1], l.left[3], l.left[2] - hair_t, hair_t, hair);
        r.set_clip(Some(l.left));
        let head_y = |rect: [f32; 4]| rect[1] + ((rect[3] - rect[1]) - gfx::line_h(px(11.0))) / 2.0;
        // (The secondary source rows are drawn by the free `src_row` below.)
        if !self.left_collapsed {
        match self.active_tab {
            SrcTab::Screen => {
                widgets::draw_button(r, &mut self.text, l.btn_shot_region, nv_text::t("importer.shot_region"), BtnKind::Primary, self.hot == Some(Hit::ShotRegion), d);
                src_row(r, &mut self.text, d, l.btn_shot_full, Icon::Full, nv_text::t("importer.shot_full"), self.hot == Some(Hit::ShotFull), false);
                let lines = wrap_all(&mut self.text, nv_text::t("import.keys"), px(11.0), ((l.screen_hint[2] - l.screen_hint[0])) as i32);
                let lh = gfx::line_h(px(11.0));
                let max_lines = (((l.screen_hint[3] - l.screen_hint[1]) / lh).floor() as usize).max(1);
                for (j, line) in lines.iter().take(max_lines).enumerate() {
                    self.text.draw(r, line, px(11.0), l.screen_hint[0], l.screen_hint[1] + j as f32 * lh, widgets::col(widgets::TEXT_FAINT));
                }
            }
            SrcTab::Clipboard => {
                widgets::draw_button(r, &mut self.text, l.btn_clipboard, nv_text::t("importer.clipboard"), BtnKind::Primary, self.hot == Some(Hit::ClipBtn), d);
                let lines = wrap_all(&mut self.text, &clip_line, px(11.0), ((l.clip_status[2] - l.clip_status[0])) as i32);
                let lh = gfx::line_h(px(11.0));
                let max_lines = (((l.clip_status[3] - l.clip_status[1]) / lh).floor() as usize).max(1);
                for (j, line) in lines.iter().take(max_lines).enumerate() {
                    self.text.draw(r, line, px(11.0), l.clip_status[0], l.clip_status[1] + j as f32 * lh, widgets::col(widgets::TEXT_DIM));
                }
                if l.stage_info[2] > l.stage_info[0] {
                    let fitted = self.text.fit(&stage_line, px(11.0), ((l.stage_info[2] - l.stage_info[0])) as i32);
                    self.text.draw(r, &fitted, px(11.0), l.stage_info[0], l.stage_info[1], widgets::col(widgets::TEXT_FAINT));
                }
                widgets::draw_button(r, &mut self.text, l.btn_stage_save, nv_text::t("importer.stage_save"), BtnKind::Secondary, self.hot == Some(Hit::StageSave), d);
                widgets::draw_button(r, &mut self.text, l.btn_stage_save_clear, nv_text::t("importer.stage_save_clear"), BtnKind::Secondary, self.hot == Some(Hit::StageSaveClear), d);
                let name_label = nv_text::t(if self.stage_name_original { "importer.stage_name_original" } else { "importer.stage_name_pattern" });
                widgets::draw_button(r, &mut self.text, l.btn_stage_name, name_label, BtnKind::Secondary, self.hot == Some(Hit::StageNameMode), d);
                widgets::draw_button(r, &mut self.text, l.btn_stage_clear, nv_text::t("importer.stage_clear"), BtnKind::Secondary, self.hot == Some(Hit::StageClear), d);
            }
            SrcTab::File => {
                src_row(r, &mut self.text, d, l.btn_file, Icon::File, nv_text::t("importer.from_file"), self.hot == Some(Hit::FileBtn), false);
                src_row(r, &mut self.text, d, l.btn_folder, Icon::Folder, nv_text::t("importer.from_folder"), self.hot == Some(Hit::FolderBtn), false);
                src_row(r, &mut self.text, d, l.btn_scanner, Icon::Scanner, nv_text::t("importer.scanner"), self.hot == Some(Hit::ScannerBtn), false);
            }
            SrcTab::Drive => {
                // The heading is fitted to the space left of Refresh (in some languages it is
                // longer than that space; `heading` would paint over the button).
                let drive_head_label = nv_text::t("importer.drive_head").to_uppercase();
                let fitted = self.text.fit(&drive_head_label, px(11.0), ((l.drive_head[2] - l.drive_head[0])) as i32);
                self.text.draw(r, &fitted, px(11.0), l.drive_head[0], head_y(l.drive_head), widgets::col(widgets::TEXT_FAINT));
                widgets::draw_button(r, &mut self.text, l.btn_drive_refresh, nv_text::t("importer.drive_refresh"), BtnKind::Secondary, self.hot == Some(Hit::DriveRefresh), d);
                widgets::draw_textbox(r, &mut self.text, l.src_field, &self.src_ti, self.focus == Some(Field::SrcFolder), false, d);
                r.set_clip(Some(l.left));
                widgets::draw_button(r, &mut self.text, l.btn_src_browse, nv_text::t("importer.browse"), BtnKind::Secondary, self.hot == Some(Hit::SrcBrowse), d);
                if self.src_ti.text().trim().is_empty() && self.focus != Some(Field::SrcFolder) {
                    let fitted = self.text.fit(nv_text::t("transfer.src_folder"), px(12.0), ((l.src_field[2] - l.src_field[0]) - 20.0 * d).max(8.0) as i32);
                    self.text.draw(r, &fitted, px(12.0), l.src_field[0] + 10.0 * d, l.src_field[1] + ((l.src_field[3] - l.src_field[1]) - gfx::line_h(px(12.0))) / 2.0, widgets::col(widgets::TEXT_FAINT));
                }
                if self.drives_loading && self.drives.is_empty() {
                    let fitted = self.text.fit(nv_text::t("importer.drive_scanning"), px(11.0), ((l.drive_list[2] - l.drive_list[0])) as i32);
                    self.text.draw(r, &fitted, px(11.0), l.drive_list[0], l.drive_list[1] + 4.0 * d, widgets::col(widgets::TEXT_FAINT));
                } else if self.drives.is_empty() {
                    let lines = wrap_all(&mut self.text, nv_text::t("importer.drive_none_hint"), px(11.0), ((l.drive_list[2] - l.drive_list[0])) as i32);
                    let lh = gfx::line_h(px(11.0));
                    for (j, line) in lines.iter().take(4).enumerate() {
                        self.text.draw(r, line, px(11.0), l.drive_list[0], l.drive_list[1] + 4.0 * d + j as f32 * lh, widgets::col(widgets::TEXT_FAINT));
                    }
                } else {
                    // One card per drive: letter and label, then kind / free space / how many
                    // pictures an import would take. The selected card is outlined in accent.
                    let rows: Vec<(usize, [f32; 4])> = l.drive_rows.clone();
                    for (i, rect) in rows {
                        let Some(drv) = self.drives.get(i) else { continue };
                        let selected = self.drive_sel == Some(i);
                        let hot = self.hot == Some(Hit::DriveRow(i));
                        let fill_c = if selected { widgets::RAISED_HOT } else if hot { widgets::CARD } else { widgets::FIELD };
                        if selected {
                            widgets::outline_rounded(r, rect, 8.0 * d, 1.5 * d, widgets::col(widgets::ACCENT), widgets::col(fill_c));
                        } else {
                            widgets::box_rounded(r, rect, 8.0 * d, fill_c);
                        }
                        let removable = drv.kind == nv_win::files::DriveKind::Removable;
                        // The renderer colour is a plain u32 hex packed by `col`/`rgb` callers:
                        // reuse the accent for removable (card/USB) drives, dim for the rest.
                        let icon_c = if !drv.readable {
                            widgets::col(widgets::TEXT_FAINT)
                        } else if removable || selected {
                            widgets::col(widgets::ACCENT)
                        } else {
                            widgets::col(widgets::TEXT_DIM)
                        };
                        let cy = (rect[1] + rect[3]) / 2.0;
                        widgets::draw_icon(r, Icon::Drive, rect[0] + 21.0 * d, cy, 22.0 * d, icon_c);
                        let tx = rect[0] + 38.0 * d;
                        let tw = ((rect[2] - tx) - 8.0 * d).max(8.0) as i32;
                        let title = match &drv.label {
                            Some(label) if !label.trim().is_empty() => format!("{} · {}", drv.root.display(), label),
                            _ => drv.root.display().to_string(),
                        };
                        let fitted = self.text.fit(&title, px(13.0), tw);
                        self.text.draw(r, &fitted, px(13.0), tx, rect[1] + 4.0 * d, widgets::col(widgets::TEXT_MAIN));
                        let sub = if !drv.readable {
                            nv_text::t("importer.drive_unreadable").to_string()
                        } else {
                            let mut parts = vec![nv_text::t(drv.kind_key()).to_string()];
                            if let Some(free) = drv.free_gb {
                                parts.push(nv_text::tf("importer.drive_free", &[&format!("{free:.0}")]));
                            }
                            parts.push(nv_text::tf("importer.drive_pictures", &[&drv.pics]));
                            parts.join(" · ")
                        };
                        let fitted = self.text.fit(&sub, px(11.0), tw);
                        let sub_y = rect[3] - gfx::line_h(px(11.0)) - 4.0 * d;
                        self.text.draw(r, &fitted, px(11.0), tx, sub_y, widgets::col(widgets::TEXT_DIM));
                    }
                }
                // Transfer controls: locations are added/edited on their centre cards; here sit
                // the order + strategy cycles, build, start/pause/cancel and the log actions.
                let btn_kind = |on: bool| -> BtnKind { if on { BtnKind::Secondary } else { BtnKind::Disabled } };
                widgets::draw_button(r, &mut self.text, l.btn_drive_add_dest, nv_text::t("transfer.add_location"), btn_kind(!self.transfer_running && self.dests.len() < 4), self.hot == Some(Hit::DriveAddDest), d);
                let order_key = match self.transfer_order {
                    importer::TransferOrder::Card => "transfer.order_card",
                    importer::TransferOrder::Name => "transfer.order_name",
                    importer::TransferOrder::Size => "transfer.order_size",
                    importer::TransferOrder::Type => "transfer.order_type",
                };
                widgets::draw_button(r, &mut self.text, l.btn_drive_order, &nv_text::tf("transfer.order_label", &[&nv_text::t(order_key)]), btn_kind(!self.transfer_running), self.hot == Some(Hit::DriveOrderCycle), d);
                widgets::draw_button(r, &mut self.text, l.btn_drive_mode, &nv_text::tf("transfer.mode_label", &[&nv_text::t(self.transfer_mode.key())]), btn_kind(!self.transfer_running), self.hot == Some(Hit::DriveModeCycle), d);
                widgets::draw_button(
                    r,
                    &mut self.text,
                    l.btn_drive_build,
                    nv_text::t(if self.plan_building { "transfer.building" } else { "transfer.build" }),
                    btn_kind(!self.transfer_running && !self.plan_building),
                    self.hot == Some(Hit::DriveBuild),
                    d,
                );
                let (start_label, start_kind) = if self.transfer_running && transfer_paused {
                    (nv_text::t("transfer.resume").to_string(), BtnKind::Primary)
                } else if self.transfer_running {
                    (nv_text::t("transfer.state_running").to_string(), BtnKind::Disabled)
                } else if transfer_complete {
                    (nv_text::t("transfer.state_done").to_string(), BtnKind::Disabled)
                } else if transfer_started {
                    (nv_text::t("transfer.resume").to_string(), BtnKind::Primary)
                } else if transfer_has_plan {
                    (nv_text::t("transfer.start").to_string(), BtnKind::Primary)
                } else {
                    (nv_text::t("transfer.start").to_string(), BtnKind::Secondary)
                };
                widgets::draw_button(r, &mut self.text, l.btn_drive_start, &start_label, start_kind, self.hot == Some(Hit::DriveStart), d);
                widgets::draw_button(r, &mut self.text, l.btn_drive_pause, nv_text::t(if transfer_paused { "transfer.resume" } else { "transfer.pause" }), btn_kind(self.transfer_running), self.hot == Some(Hit::DrivePause), d);
                widgets::draw_button(r, &mut self.text, l.btn_drive_cancel, nv_text::t("transfer.cancel"), btn_kind(self.transfer_running), self.hot == Some(Hit::DriveCancel), d);
                widgets::draw_button(r, &mut self.text, l.btn_drive_export, nv_text::t("transfer.export"), BtnKind::Secondary, self.hot == Some(Hit::DriveExport), d);
                widgets::draw_button(r, &mut self.text, l.btn_drive_open_logs, nv_text::t("transfer.open_logs"), BtnKind::Secondary, self.hot == Some(Hit::DriveOpenLogs), d);
                let lines = wrap_all(&mut self.text, nv_text::t("transfer.robocopy_hint"), px(11.0), ((l.drive_hint[2] - l.drive_hint[0])) as i32);
                let lh = gfx::line_h(px(11.0));
                let max_lines = (((l.drive_hint[3] - l.drive_hint[1]) / lh).floor() as usize).max(1);
                for (j, line) in lines.iter().take(max_lines).enumerate() {
                    self.text.draw(r, line, px(11.0), l.drive_hint[0], l.drive_hint[1] + j as f32 * lh, widgets::col(widgets::TEXT_FAINT));
                }
            }
            SrcTab::Camera => {
                src_row(r, &mut self.text, d, l.btn_cam_shoot, Icon::Camera, nv_text::t("importer.cam_shoot"), self.hot == Some(Hit::CamShoot), folder_only);
                let watch_key = if self.watch.is_some() { "importer.cam_stop" } else { "importer.cam_watch" };
                src_row(r, &mut self.text, d, l.btn_watch, Icon::Watch, nv_text::t(watch_key), self.hot == Some(Hit::CamWatch), false);
                widgets::heading(nv_text::t("import.tether_folder"), px(11.0), l.tether_label[0], head_y(l.tether_label), r, &mut self.text);
                widgets::draw_textbox(r, &mut self.text, l.tether_field, &self.tether_ti, self.focus == Some(Field::Tether), self.hot == Some(Hit::TetherField), d);
                r.set_clip(Some(l.left));
                widgets::draw_button(r, &mut self.text, l.browse_tether_btn, nv_text::t("importer.browse"), BtnKind::Secondary, self.hot == Some(Hit::BrowseTether), d);
                widgets::heading(nv_text::t("importer.cam_found"), px(11.0), l.cam_head[0], head_y(l.cam_head), r, &mut self.text);
                let lh = gfx::line_h(px(11.0));
                let max_lines = (((l.cam_list[3] - l.cam_list[1]) / lh).floor() as usize).max(1);
                if self.cam_loading && self.cam_names.is_empty() {
                    let fitted = self.text.fit(nv_text::t("importer.cam_working"), px(11.0), ((l.cam_list[2] - l.cam_list[0])) as i32);
                    self.text.draw(r, &fitted, px(11.0), l.cam_list[0], l.cam_list[1], widgets::col(widgets::TEXT_FAINT));
                } else if self.cam_names.is_empty() {
                    let fitted = self.text.fit(nv_text::t("importer.cam_none"), px(11.0), ((l.cam_list[2] - l.cam_list[0])) as i32);
                    self.text.draw(r, &fitted, px(11.0), l.cam_list[0], l.cam_list[1], widgets::col(widgets::TEXT_FAINT));
                } else {
                    for (j, name) in self.cam_names.iter().take(max_lines).enumerate() {
                        let fitted = self.text.fit(name, px(11.0), ((l.cam_list[2] - l.cam_list[0])) as i32);
                        self.text.draw(r, &fitted, px(11.0), l.cam_list[0], l.cam_list[1] + j as f32 * lh, widgets::col(widgets::TEXT_DIM));
                    }
                }
            }
        }

        // Left panel: session count, output & naming, activity.
        let count_text = self.session.len().to_string();
        let count_w = self.text.width(&count_text, px(28.0)) as f32;
        self.text.draw(r, &count_text, px(28.0), l.count_rect[0], l.count_rect[1] + 1.0 * d, widgets::col(widgets::TEXT_MAIN));
        self.text.draw(r, nv_text::t("importer.session_count"), px(11.0), l.count_rect[0] + count_w + 12.0 * d, l.count_rect[1] + ((l.count_rect[3] - l.count_rect[1]) - gfx::line_h(px(11.0))) / 2.0, widgets::col(widgets::TEXT_DIM));
        widgets::heading(nv_text::t("importer.output_naming"), px(11.0), l.head_output[0], head_y(l.head_output), r, &mut self.text);
        widgets::draw_textbox(r, &mut self.text, l.folder_field, &self.folder_ti, self.focus == Some(Field::Folder), self.hot == Some(Hit::FolderField), d);
        r.set_clip(Some(l.left));
        widgets::draw_button(r, &mut self.text, l.browse_btn, nv_text::t("importer.browse"), BtnKind::Secondary, self.hot == Some(Hit::BrowseFolder), d);
        widgets::draw_textbox(r, &mut self.text, l.name_field, &self.name_ti, self.focus == Some(Field::Name), self.hot == Some(Hit::NameField), d);
        r.set_clip(Some(l.left));
        {
            let fitted = self.text.fit(nv_text::t("importer.names_hint"), px(11.0), ((l.name_hint[2] - l.name_hint[0])) as i32);
            self.text.draw(r, &fitted, px(11.0), l.name_hint[0], l.name_hint[1], widgets::col(widgets::TEXT_FAINT));
        }
        // Metadata editor, tag keywords and image information (collapsible left-panel sections).
        if l.meta_head[2] > l.meta_head[0] {
            r.set_clip(Some(l.left));
            let glyph = if self.meta_open { "\u{25BE}" } else { "\u{25B8}" };
            widgets::heading(&format!("{glyph} {}", nv_text::t("importer.meta_editor")), px(11.0), l.meta_head[0], head_y(l.meta_head), r, &mut self.text);
            if self.meta_open {
                if l.meta_cam_btn[2] > l.meta_cam_btn[0] {
                    widgets::draw_button(r, &mut self.text, l.meta_cam_btn, nv_text::t("importer.from_camera"), BtnKind::Secondary, self.hot == Some(Hit::MetaFromCam), d);
                }
                let tis: [&TextInput; 4] = [&self.meta_title_ti, &self.meta_desc_ti, &self.meta_creator_ti, &self.meta_copyright_ti];
                let fields = [Field::MetaTitle, Field::MetaDesc, Field::MetaCreator, Field::MetaCopyright];
                let ph_keys = ["importer.meta_title", "importer.meta_desc", "importer.meta_creator", "importer.meta_copyright"];
                for (i, rect) in l.meta_fields.iter().enumerate() {
                    widgets::draw_textbox(r, &mut self.text, *rect, tis[i], self.focus == Some(fields[i]), self.hot == Some(Hit::MetaField(i)), d);
                    if tis[i].text().is_empty() && self.focus != Some(fields[i]) {
                        let fitted = self.text.fit(nv_text::t(ph_keys[i]), px(12.0), ((rect[2] - rect[0]) - 20.0 * d).max(8.0) as i32);
                        self.text.draw(r, &fitted, px(12.0), rect[0] + 10.0 * d, rect[1] + ((rect[3] - rect[1]) - gfx::line_h(px(12.0))) / 2.0, widgets::col(widgets::TEXT_FAINT));
                    }
                }
            }
            let glyph = if self.tags_open { "\u{25BE}" } else { "\u{25B8}" };
            widgets::heading(&format!("{glyph} {}", nv_text::t("importer.keywords")), px(11.0), l.kw_head[0], head_y(l.kw_head), r, &mut self.text);
            if self.tags_open && l.kw_field[2] > l.kw_field[0] {
                widgets::draw_textbox(r, &mut self.text, l.kw_field, &self.keywords_ti, self.focus == Some(Field::Keywords), self.hot == Some(Hit::MetaField(4)), d);
                if self.keywords_ti.text().is_empty() && self.focus != Some(Field::Keywords) {
                    let fitted = self.text.fit(nv_text::t("importer.keywords_ph"), px(12.0), ((l.kw_field[2] - l.kw_field[0]) - 20.0 * d).max(8.0) as i32);
                    self.text.draw(r, &fitted, px(12.0), l.kw_field[0] + 10.0 * d, l.kw_field[1] + ((l.kw_field[3] - l.kw_field[1]) - gfx::line_h(px(12.0))) / 2.0, widgets::col(widgets::TEXT_FAINT));
                }
            }
            let glyph = if self.info_open { "\u{25BE}" } else { "\u{25B8}" };
            widgets::heading(&format!("{glyph} {}", nv_text::t("importer.image_info")), px(11.0), l.info_head[0], head_y(l.info_head), r, &mut self.text);
            if self.info_open && l.info_rect[2] > l.info_rect[0] {
                r.set_clip(Some(l.info_rect));
                let lh = gfx::line_h(px(11.0));
                let lw = 78.0 * d;
                for (j, (label, value)) in info_rows.iter().enumerate() {
                    let y = l.info_rect[1] + j as f32 * lh;
                    if y > l.info_rect[3] {
                        break;
                    }
                    let fl = self.text.fit(label, px(11.0), (lw - 8.0 * d).max(8.0) as i32);
                    self.text.draw(r, &fl, px(11.0), l.info_rect[0], y, widgets::col(widgets::TEXT_DIM));
                    let fv = self.text.fit(value, px(11.0), ((l.info_rect[2] - l.info_rect[0]) - lw).max(8.0) as i32);
                    self.text.draw(r, &fv, px(11.0), l.info_rect[0] + lw, y, widgets::col(widgets::TEXT_MAIN));
                }
                r.set_clip(None);
            }
            r.set_clip(None);
        }
        if l.head_activity[2] > l.head_activity[0] {
            widgets::heading(nv_text::t("importer.activity"), px(11.0), l.head_activity[0], head_y(l.head_activity), r, &mut self.text);
            // The latest arrivals first, five lines at most, clipped to what the panel has room for.
            let area = [l.head_activity[0], l.head_activity[3] + 4.0 * d, l.head_activity[2], l.left[3] - 8.0 * d];
            if area[3] > area[1] {
                r.set_clip(Some(area));
                let lh = gfx::line_h(px(11.0));
                for (j, line) in activity_lines.iter().enumerate() {
                    let fitted = self.text.fit(line, px(11.0), (area[2] - area[0]) as i32);
                    self.text.draw(r, &fitted, px(11.0), area[0], area[1] + j as f32 * lh, widgets::col(widgets::TEXT_DIM));
                }
                r.set_clip(None);
            }
        }
        }

        r.set_clip(None);

        // Right panel: what happens when a picture arrives (likewise clipped to the panel).
        widgets::fill(r, l.right, widgets::PANEL);
        widgets::v_line(r, l.right[1], l.right[3], l.right[0], hair_t, hair);
        r.set_clip(Some(l.right));
        if !self.right_collapsed && self.active_tab == SrcTab::Drive {
            // Transfer summary (overall percent, copied bytes, elapsed/left, average rate,
            // the source drive's live read/write) over the latest log lines.
            let sr = l.drive_summary;
            if sr[2] > sr[0] {
                widgets::heading(nv_text::t("transfer.summary_head"), px(11.0), sr[0], sr[1], r, &mut self.text);
                let pct_s = format!("{summary_pct}%");
                let mut y = sr[1] + (16.0 + 6.0) * d;
                self.text.draw(r, &pct_s, px(28.0), sr[0], y, widgets::col(widgets::TEXT_MAIN));
                let pw = self.text.width(&pct_s, px(28.0)) as f32;
                let overall_w = self.text.width(nv_text::t("transfer.overall"), px(12.0)) as f32;
                self.text.draw(r, nv_text::t("transfer.overall"), px(12.0), sr[0] + pw + 10.0 * d, y + ((gfx::line_h(px(28.0)) - gfx::line_h(px(12.0))) / 2.0).max(0.0), widgets::col(widgets::TEXT_DIM));
                let _ = overall_w;
                y += (gfx::line_h(px(28.0)) + 8.0) * d;
                let bar = [sr[0], y, sr[2], y + 10.0 * d];
                widgets::fill_rounded(r, bar, 5.0 * d, widgets::col(widgets::RAISED));
                if summary_pct > 0 {
                    let fw = (bar[2] - bar[0]) * summary_pct as f32 / 100.0;
                    widgets::fill_rounded(r, [bar[0], bar[1], bar[0] + fw.max(10.0 * d), bar[3]], 5.0 * d, widgets::col(widgets::ACCENT));
                }
                y += 18.0 * d;
                for line in &summary_lines {
                    if y + gfx::line_h(px(12.0)) > sr[3] {
                        break;
                    }
                    let fitted = self.text.fit(line, px(12.0), ((sr[2] - sr[0])) as i32);
                    self.text.draw(r, &fitted, px(12.0), sr[0], y, widgets::col(widgets::TEXT_DIM));
                    y += gfx::line_h(px(12.0)) + 2.0 * d;
                }
            }
            if l.btn_drive_overwrite[2] > l.btn_drive_overwrite[0] {
                widgets::draw_button(
                    r,
                    &mut self.text,
                    l.btn_drive_overwrite,
                    nv_text::t(if self.overwrite { "transfer.overwrite_on" } else { "transfer.overwrite_off" }),
                    if self.overwrite { BtnKind::Primary } else { BtnKind::Secondary },
                    self.hot == Some(Hit::DriveOverwrite),
                    d,
                );
            }
            let lr = l.drive_log;
            if lr[2] > lr[0] {
                widgets::heading(nv_text::t("transfer.log_tail_head"), px(11.0), lr[0], lr[1], r, &mut self.text);
                let area = [lr[0], lr[1] + (18.0) * d, lr[2], lr[3]];
                if area[3] > area[1] {
                    r.set_clip(Some(area));
                    let lh = gfx::line_h(px(10.0));
                    let from_bottom = (((area[3] - area[1]) / lh).floor() as usize).max(1);
                    let skip = self.log_tail.len().saturating_sub(from_bottom);
                    for (j, line) in self.log_tail.iter().skip(skip).enumerate() {
                        let fitted = self.text.fit(line, px(10.0), ((area[2] - area[0])) as i32);
                        self.text.draw(r, &fitted, px(10.0), area[0], area[1] + j as f32 * lh, widgets::col(widgets::TEXT_FAINT));
                    }
                    r.set_clip(None);
                }
            }
        } else if !self.right_collapsed && self.active_tab == SrcTab::Camera {
            // The camera cards: Exposure, Camera, Focus, Settings, Naming, Location, Adjustments,
            // Overlay. Scrollable as one stack clipped to the viewport above the Show-folder button;
            // each card collapses from its header. Values the device did not report stay dashes.
            let view_bottom = if l.show_folder_btn[2] > l.show_folder_btn[0] { l.show_folder_btn[1] - 8.0 * d } else { l.right[3] };
            r.set_clip(Some([l.right[0], l.right[1], l.right[2], view_bottom]));
            let card_titles = CARD_TITLES;
            let dash_str = "\u{2014}";
            for i in 0..10 {
                let card = l.card_rects[i];
                let header = l.card_heads[i];
                widgets::fill_rounded(r, card, 10.0 * d, widgets::col(widgets::CARD));
                let open = self.card_open[i];
                let title_c = if open { widgets::TEXT_MAIN } else { widgets::TEXT_DIM };
                let fitted = self.text.fit(nv_text::t(card_titles[i]), px(12.0), ((header[2] - header[0]) - 44.0 * d).max(8.0) as i32);
                let thy = header[1] + ((header[3] - header[1]) - gfx::line_h(px(12.0))) / 2.0;
                self.text.draw(r, &fitted, px(12.0), header[0] + 12.0 * d, thy, widgets::col(title_c));
                draw_disclosure(r, header[2] - 16.0 * d, (header[1] + header[3]) / 2.0, 10.0 * d, open, widgets::col(widgets::TEXT_DIM));
                if !open {
                    continue;
                }
                let body = l.card_bodies[i];
                match i {
                    0 => {
                        // Exposure Evaluation: switchable measuring display (histogram / waveform /
                        // RGB parade / vector scope) of the previewed picture (live or still), the
                        // -2..+2 zone scale, and how much is clipped at both ends.
                        for (i, rect) in l.scope_btns.iter().enumerate() {
                            let mode = ScopeMode::from_index(i);
                            let sel = mode == self.scope_mode;
                            let hot = self.hot == Some(Hit::ScopeBtn(i));
                            let bg = if sel { widgets::ACCENT } else if hot { widgets::RAISED_HOT } else { widgets::RAISED };
                            widgets::fill_rounded(r, *rect, 4.0 * d, widgets::col(bg));
                            let ty = rect[1] + ((rect[3] - rect[1]) - gfx::line_h(px(10.0))) / 2.0;
                            self.text.draw_centered(r, mode.label(), px(10.0), (rect[0] + rect[2]) / 2.0, ty, widgets::col(if sel { 0xFFFFFF } else { widgets::TEXT_DIM }));
                        }
                        let hr = l.hist_rect;
                        widgets::fill(r, hr, 0x0D0D0F);
                        if self.scope_mode != ScopeMode::Hist {
                            if self.scope_cache == Some((self.scope_src_gen, self.scope_mode)) {
                                let _ = r.draw_image(ID_SCOPE, hr, false);
                            }
                        } else if let Some(h) = &hist_now {
                            let maxv = (1..255).map(|k| h.r[k].max(h.g[k]).max(h.b[k]).max(h.luma[k])).max().unwrap_or(1).max(1) as f32;
                            let wp = (hr[2] - hr[0]).max(1.0);
                            let cols = (wp.ceil() as usize).max(1);
                            let bw = wp / cols as f32;
                            for cx in 0..cols {
                                let bin = (cx * 256 / cols).min(255);
                                let x = hr[0] + cx as f32 * bw;
                                for (arr, hex) in [(&h.r, 0xE5484Du32), (&h.g, 0x35C759u32), (&h.b, 0x3B82F6u32)] {
                                    let v = ((arr[bin] as f32 / maxv).min(1.0).sqrt()) * (hr[3] - hr[1] - 2.0);
                                    if v >= 1.0 {
                                        let _ = r.fill_rect([x, hr[3] - v, x + bw.max(1.0), hr[3]], rgb(hex, 0.55));
                                    }
                                }
                            }
                            for q in 1..4 {
                                let x = hr[0] + (hr[2] - hr[0]) * q as f32 / 4.0;
                                let _ = r.fill_rect([x, hr[1], x + hair_t, hr[3]], widgets::col(0x2A2A30));
                            }
                            let (lo, hi) = h.clipped();
                            if lo > 0.001 {
                                let _ = r.fill_rect([hr[0], hr[1], hr[0] + 3.0 * d, hr[1] + 6.0 * d], widgets::col(0xE5484D));
                            }
                            if hi > 0.001 {
                                let _ = r.fill_rect([hr[2] - 3.0 * d, hr[1], hr[2], hr[1] + 6.0 * d], widgets::col(0xE5484D));
                            }
                        }
                        let zy = hr[3] + 8.0 * d;
                        let segs = 24;
                        let sw = (body[2] - body[0]) / segs as f32;
                        for s in 0..segs {
                            let t = (s as f32 + 0.5) / segs as f32;
                            let hex = if t < 0.5 {
                                mix_hex(0x2FA84F, 0xE8C93B, t * 2.0)
                            } else {
                                mix_hex(0xE8C93B, 0xD64541, (t - 0.5) * 2.0)
                            };
                            let _ = r.fill_rect([body[0] + s as f32 * sw, zy, body[0] + (s as f32 + 1.0) * sw + 1.0, zy + 10.0 * d], rgb(hex, 0.9));
                        }
                        let ly = zy + 12.0 * d;
                        self.text.draw(r, "-2", px(10.0), body[0], ly, widgets::col(widgets::TEXT_FAINT));
                        self.text.draw_centered(r, "0", px(10.0), (body[0] + body[2]) / 2.0, ly, widgets::col(widgets::TEXT_FAINT));
                        self.text.draw_right(r, "+2", px(10.0), body[2], ly, widgets::col(widgets::TEXT_FAINT));
                        let cy2 = ly + gfx::line_h(px(10.0)) + 2.0 * d;
                        let cc = if hist_now.is_some() { widgets::TEXT_DIM } else { widgets::TEXT_FAINT };
                        let lines = wrap_all(&mut self.text, &clip_line_card, px(11.0), ((body[2] - body[0])) as i32);
                        for (j, line) in lines.iter().take(2).enumerate() {
                            self.text.draw(r, line, px(11.0), body[0], cy2 + j as f32 * gfx::line_h(px(11.0)), widgets::col(cc));
                        }
                    }
                    1 => {
                        // Camera: name and read-only values (dashes where nothing was reported),
                        // the big shutter circle and the small video circle at the card's foot.
                        for (j, (label, value)) in cam_rows.iter().enumerate() {
                            let ry = body[1] + j as f32 * 21.0 * d;
                            let lh = gfx::line_h(px(11.0));
                            let ty = ry + (21.0 * d - lh) / 2.0;
                            let fitted = self.text.fit(label, px(11.0), ((body[2] - body[0]) - 84.0 * d).max(8.0) as i32);
                            self.text.draw(r, &fitted, px(11.0), body[0], ty, widgets::col(widgets::TEXT_DIM));
                            let is_dash = value == dash_str;
                            let vc = if is_dash { widgets::TEXT_FAINT } else { widgets::TEXT_MAIN };
                            let vw = if j == 0 && !l.cam_cycle_btns.is_empty() { 44.0 * d } else { 80.0 * d };
                            let fitted = self.text.fit(value, px(12.0), vw as i32);
                            self.text.draw_right(r, &fitted, px(12.0), body[2], ry + (21.0 * d - gfx::line_h(px(12.0))) / 2.0, widgets::col(vc));
                        }
                        for (i, rect) in l.cam_cycle_btns.iter().enumerate() {
                            let hot = self.hot == Some(Hit::CamCycle(if i == 0 { -1 } else { 1 }));
                            widgets::fill_rounded(r, *rect, 4.0 * d, widgets::col(if hot { widgets::RAISED_HOT } else { widgets::RAISED }));
                            let glyph = if i == 0 { "\u{2039}" } else { "\u{203A}" };
                            self.text.draw_centered(r, glyph, px(13.0), (rect[0] + rect[2]) / 2.0, rect[1] + ((rect[3] - rect[1]) - gfx::line_h(px(13.0))) / 2.0, widgets::col(widgets::TEXT_MAIN));
                        }
                        if l.winusb_btn[2] > l.winusb_btn[0] {
                            widgets::draw_button(r, &mut self.text, l.winusb_btn, nv_text::t("importer.winusb_driver"), BtnKind::Secondary, self.hot == Some(Hit::WinUsbBtn), d);
                        }
                        let vrect = l.btn_video_card;
                        if vrect[2] > vrect[0] {
                            let vhot = self.hot == Some(Hit::VideoCard);
                            let rad = (vrect[2] - vrect[0]) / 2.0;
                            let (vcx, vcy) = ((vrect[0] + vrect[2]) / 2.0, (vrect[1] + vrect[3]) / 2.0);
                            if self.recording {
                                widgets::fill_rounded(r, vrect, rad, widgets::col(0xD64541));
                                let sq = 10.0 * d;
                                let _ = r.fill_rect([vcx - sq / 2.0, vcy - sq / 2.0, vcx + sq / 2.0, vcy + sq / 2.0], widgets::col(0xFFFFFF));
                            } else {
                                widgets::fill_rounded(r, vrect, rad, widgets::col(if vhot { widgets::RAISED_HOT } else { widgets::RAISED }));
                                let ic = if self.uvc_active || self.gp_tool { widgets::TEXT_DIM } else { widgets::TEXT_FAINT };
                                widgets::draw_icon(r, Icon::Video, vcx, vcy, 18.0 * d, widgets::col(ic));
                            }
                        }
                        let srect = l.btn_shutter_card;
                        if srect[2] > srect[0] {
                            let (cx, cy) = ((srect[0] + srect[2]) / 2.0, (srect[1] + srect[3]) / 2.0);
                            let rad = (srect[2] - srect[0]) / 2.0;
                            let outer = if folder_only {
                                widgets::CARD
                            } else if self.hot == Some(Hit::ShutterCard) {
                                widgets::WHITE_BTN_HOT
                            } else {
                                widgets::WHITE_BTN
                            };
                            widgets::fill_rounded(r, srect, rad, widgets::col(outer));
                            if folder_only {
                                widgets::outline_rounded(r, srect, rad, hair_t, widgets::col(0x3A3A40), widgets::col(widgets::CARD));
                            }
                            let inner = rad * 0.62;
                            let inner_c = if folder_only { widgets::TEXT_FAINT } else { 0x3A3A40 };
                            widgets::fill_rounded(r, [cx - inner / 2.0, cy - inner / 2.0, cx + inner / 2.0, cy + inner / 2.0], inner / 2.0, widgets::col(inner_c));
                        }
                    }
                    2 => {
                        // Camera Focus: a Near-Far scale (no position is reported, so none is drawn)
                        // and four dimmed nudge buttons; pressing one explains itself in the status bar.
                        let bar = [body[0], body[1], body[2], body[1] + 16.0 * d];
                        widgets::fill_rounded(r, bar, 8.0 * d, widgets::col(widgets::RAISED));
                        let bcx = (bar[0] + bar[2]) / 2.0;
                        let _ = r.fill_rect([bcx - hair_t, bar[1], bcx + hair_t, bar[3]], widgets::col(widgets::TEXT_DIM));
                        let ly = bar[3] + 4.0 * d;
                        self.text.draw(r, nv_text::t("importer.near"), px(11.0), body[0], ly, widgets::col(widgets::TEXT_FAINT));
                        self.text.draw_right(r, nv_text::t("importer.far"), px(11.0), body[2], ly, widgets::col(widgets::TEXT_FAINT));
                        for (k, rect) in l.focus_btns.iter().enumerate() {
                            let glyph = ["\u{00AB}", "\u{2039}", "\u{203A}", "\u{00BB}"][k];
                            let kind = if focus_live { BtnKind::Secondary } else { BtnKind::Disabled };
                            widgets::draw_button(r, &mut self.text, *rect, glyph, kind, focus_live && self.hot == Some(Hit::FocusBtn(k)), d);
                        }
                    }
                    3 => {
                        // Camera Settings: what this connection is, read-only.
                        let rows = [
                            (nv_text::tr("Name").into_owned(), device_name.clone()),
                            (nv_text::tr("Type").into_owned(), device_type.clone()),
                            (nv_text::t("import.tether_folder").to_string(), watch_folder_str.clone()),
                        ];
                        for (j, (label, value)) in rows.iter().enumerate() {
                            let ry = body[1] + j as f32 * 21.0 * d;
                            let fitted = self.text.fit(label, px(11.0), ((body[2] - body[0]) - 84.0 * d).max(8.0) as i32);
                            self.text.draw(r, &fitted, px(11.0), body[0], ry + (21.0 * d - gfx::line_h(px(11.0))) / 2.0, widgets::col(widgets::TEXT_DIM));
                            let is_dash = value == dash_str;
                            let vc = if is_dash { widgets::TEXT_FAINT } else { widgets::TEXT_MAIN };
                            let fitted = self.text.fit(value, px(11.0), (80.0 * d) as i32);
                            self.text.draw_right(r, &fitted, px(11.0), body[2], ry + (21.0 * d - gfx::line_h(px(11.0))) / 2.0, widgets::col(vc));
                        }
                        // Live view on/off, and (with several cameras) the next one.
                        let srect = l.toggle_uvc;
                        if srect[2] > srect[0] {
                            let ly = (srect[1] + srect[3]) / 2.0 - gfx::line_h(px(12.0)) / 2.0;
                            self.text.draw(r, nv_text::t("importer.live_view"), px(12.0), body[0], ly, widgets::col(widgets::TEXT_MAIN));
                            widgets::draw_switch(r, srect, self.uvc_enabled);
                        }
                        let crect = l.uvc_cycle_btn;
                        if crect[2] > crect[0] {
                            let cy = (crect[1] + crect[3]) / 2.0;
                            let hot = self.hot == Some(Hit::UvcNext);
                            if hot {
                                widgets::fill_rounded(r, crect, 6.0 * d, widgets::col(widgets::RAISED));
                            }
                            self.text.draw(r, nv_text::t("importer.tab_camera"), px(11.0), crect[0], cy - gfx::line_h(px(11.0)) / 2.0, widgets::col(widgets::TEXT_DIM));
                            let fitted = self.text.fit(&device_name, px(11.0), ((crect[2] - crect[0]) - 110.0 * d).max(8.0) as i32);
                            self.text.draw_right(r, &fitted, px(11.0), crect[2] - 16.0 * d, cy - gfx::line_h(px(11.0)) / 2.0, widgets::col(widgets::TEXT_MAIN));
                            self.text.draw_right(r, "\u{203A}", px(14.0), crect[2], cy - gfx::line_h(px(14.0)) / 2.0, widgets::col(widgets::TEXT_DIM));
                        }
                    }
                    4 => {
                        // Next Capture Naming: the same format cycle and quality field as the other tabs.
                        let rect = l.format_btn;
                        widgets::fill_rounded(r, rect, 8.0 * d, widgets::col(if self.hot == Some(Hit::FormatCycle) { widgets::RAISED_HOT } else { widgets::RAISED }));
                        let fitted = self.text.fit(importer::FORMATS[self.format_idx.min(importer::FORMATS.len() - 1)].1, px(13.0), ((rect[2] - rect[0]) - 40.0 * d).max(8.0) as i32);
                        let cy = (rect[1] + rect[3]) / 2.0;
                        self.text.draw(r, &fitted, px(13.0), rect[0] + 12.0 * d, cy - gfx::line_h(px(13.0)) / 2.0, widgets::col(widgets::TEXT_MAIN));
                        self.text.draw_right(r, "\u{203A}", px(16.0), rect[2] - 12.0 * d, cy - gfx::line_h(px(16.0)) / 2.0, widgets::col(widgets::TEXT_DIM));
                        {
                            let fitted = self.text.fit(nv_text::t("importer.quality"), px(12.0), ((l.quality_label[2] - l.quality_label[0])).max(8.0) as i32);
                            self.text.draw(r, &fitted, px(12.0), l.quality_label[0], l.quality_label[1] + ((l.quality_label[3] - l.quality_label[1]) - gfx::line_h(px(12.0))) / 2.0, widgets::col(widgets::TEXT_DIM));
                        }
                        let qfocused = self.focus == Some(Field::Quality) && self.quality_focus_rect == l.quality_field;
                        // A textbox sets its own clip, so one straddling the viewport bottom would
                        // paint over the Show-folder button; draw it only when fully inside.
                        if l.quality_field[3] <= view_bottom {
                            widgets::draw_textbox(r, &mut self.text, l.quality_field, &self.quality_ti, qfocused, self.hot == Some(Hit::QualityField) && !qfocused, d);
                        }
                        r.set_clip(Some([l.right[0], l.right[1], l.right[2], view_bottom]));
                        let ey = l.quality_field[3] + 6.0 * d;
                        self.text.draw(r, nv_text::t("importer.next_name"), px(11.0), body[0], ey, widgets::col(widgets::TEXT_FAINT));
                        let fitted = self.text.fit(&next_name_str, px(11.0), ((body[2] - body[0]) - 92.0 * d).max(8.0) as i32);
                        self.text.draw_right(r, &fitted, px(11.0), body[2], ey, widgets::col(widgets::TEXT_DIM));
                    }
                    5 => {
                        // Next Capture Location: the output folder (edited in the left panel) and the
                        // free space on its drive.
                        self.text.draw(r, nv_text::t("importer.folder"), px(11.0), body[0], body[1] + 2.0 * d, widgets::col(widgets::TEXT_DIM));
                        let fitted = self.text.fit(&folder_str, px(11.0), ((body[2] - body[0]) - 76.0 * d).max(8.0) as i32);
                        self.text.draw_right(r, &fitted, px(11.0), body[2], body[1] + 2.0 * d, widgets::col(widgets::TEXT_MAIN));
                        let fitted = self.text.fit(&free_line, px(11.0), ((body[2] - body[0])) as i32);
                        self.text.draw(r, &fitted, px(11.0), body[0], body[1] + 22.0 * d, widgets::col(widgets::TEXT_DIM));
                    }
                    6 => {
                        // Next Capture Adjustments: the same quality field and RAW look switch as elsewhere.
                        let adj = l.quality_field_adj;
                        let qh = adj[3] - adj[1];
                        let fitted = self.text.fit(nv_text::t("importer.quality"), px(12.0), ((body[2] - body[0]) - 78.0 * d).max(8.0) as i32);
                        self.text.draw(r, &fitted, px(12.0), body[0], body[1] + (qh - gfx::line_h(px(12.0))) / 2.0, widgets::col(widgets::TEXT_DIM));
                        let qfocused = self.focus == Some(Field::Quality) && self.quality_focus_rect == adj;
                        if adj[3] <= view_bottom {
                            widgets::draw_textbox(r, &mut self.text, adj, &self.quality_ti, qfocused, self.hot == Some(Hit::QualityField) && !qfocused, d);
                        }
                        r.set_clip(Some([l.right[0], l.right[1], l.right[2], view_bottom]));
                        let rect = l.toggle_raw;
                        if self.hot == Some(Hit::ToggleRaw) {
                            widgets::fill_rounded(r, [rect[0] - 6.0 * d, rect[1] + 2.0 * d, rect[2] + 6.0 * d, rect[3] - 2.0 * d], 8.0 * d, widgets::col(0x1B1B1E));
                        }
                        let sw = [rect[2] - 44.0 * d, (rect[1] + rect[3]) / 2.0 - 11.0 * d, rect[2] - 4.0 * d, (rect[1] + rect[3]) / 2.0 + 11.0 * d];
                        let label = String::from(nv_text::t("importer.raw_look"));
                        let lines = wrap_label(&mut self.text, &label, px(12.0), ((sw[0] - rect[0]) - 12.0 * d).max(8.0) as i32);
                        let shown: Vec<String> = lines.into_iter().take(2).collect();
                        let total = gfx::line_h(px(12.0)) * shown.len() as f32;
                        for (j, line) in shown.iter().enumerate() {
                            self.text.draw(r, line, px(12.0), rect[0], (rect[1] + rect[3]) / 2.0 - total / 2.0 + j as f32 * gfx::line_h(px(12.0)), widgets::col(widgets::TEXT_MAIN));
                        }
                        widgets::draw_switch(r, sw, self.raw_look);
                    }
                    7 => {
                        // Composition guide: the cycle button names the current guide; the two
                        // flip buttons mirror it left-right / top-bottom.
                        widgets::draw_button(r, &mut self.text, l.guide_btn, nv_text::t(self.guide.key()), BtnKind::Secondary, self.hot == Some(Hit::GuideCycle), d);
                        widgets::draw_button(r, &mut self.text, l.guide_fliph_btn, nv_text::t("importer.guide_fliph"), BtnKind::Secondary, self.hot == Some(Hit::GuideFlipH), d);
                        widgets::draw_button(r, &mut self.text, l.guide_flipv_btn, nv_text::t("importer.guide_flipv"), BtnKind::Secondary, self.hot == Some(Hit::GuideFlipV), d);
                    }
                    8 => {
                        // Shoot Mode: timer countdown, burst count, bracket count and step, save destination.
                        let rows: [(&str, String); 5] = [
                            (nv_text::t("importer.shoot_timer"), if self.timer_secs == 0 { "Off".to_string() } else { format!("{}s", self.timer_secs) }),
                            (nv_text::t("importer.shoot_burst"), self.burst_count.to_string()),
                            (nv_text::t("importer.shoot_brackets"), self.bracket_count.to_string()),
                            (nv_text::t("importer.shoot_brstep"), format!("{:+.1} EV", self.bracket_step as f32 / 10.0)),
                            (nv_text::t("importer.shoot_dest"), nv_text::t(self.cap_dest.key()).to_string()),
                        ];
                        for (j, (label, value)) in rows.iter().enumerate() {
                            let ry = body[1] + j as f32 * 24.0 * d;
                            let lh = gfx::line_h(px(11.0));
                            let ty = ry + (24.0 * d - lh) / 2.0;
                            let fitted = self.text.fit(label, px(11.0), ((body[2] - body[0]) - 110.0 * d).max(8.0) as i32);
                            self.text.draw(r, &fitted, px(11.0), body[0], ty, widgets::col(widgets::TEXT_DIM));
                            let fitted = self.text.fit(value, px(12.0), (58.0 * d) as i32);
                            self.text.draw_right(r, &fitted, px(12.0), body[2] - 48.0 * d, ry + (24.0 * d - gfx::line_h(px(12.0))) / 2.0, widgets::col(widgets::TEXT_MAIN));
                            for k in 0..2 {
                                let rect = l.shoot_btns[j * 2 + k];
                                let hot = self.hot == Some(Hit::ShootBtn(j * 2 + k));
                                widgets::fill_rounded(r, rect, 4.0 * d, widgets::col(if hot { widgets::RAISED_HOT } else { widgets::RAISED }));
                                let glyph = if k == 0 { "\u{2039}" } else { "\u{203A}" };
                                self.text.draw_centered(r, glyph, px(13.0), (rect[0] + rect[2]) / 2.0, rect[1] + ((rect[3] - rect[1]) - gfx::line_h(px(13.0))) / 2.0, widgets::col(widgets::TEXT_MAIN));
                            }
                        }
                    }
                    9 => {
                        // Camera Control: cycle the camera's own choices (aperture, shutter, ISO,
                        // white balance, focus mode, AE mode) plus the Kelvin temperature.
                        let mut rows: Vec<(String, String)> = CFG_ROWS
                            .iter()
                            .map(|(k, lk)| (nv_text::t(lk).to_string(), self.cam_cfg.get(*k).map(|(c, _)| c.clone()).unwrap_or_else(|| dash_str.to_string())))
                            .collect();
                        rows.push((nv_text::t("importer.kelvin").to_string(), self.cam_cfg.get("/main/imgsettings/colortemperature").map(|(c, _)| c.clone()).unwrap_or_else(|| dash_str.to_string())));
                        for (j, (label, value)) in rows.iter().enumerate() {
                            let ry = body[1] + j as f32 * 24.0 * d;
                            let lh = gfx::line_h(px(11.0));
                            let ty = ry + (24.0 * d - lh) / 2.0;
                            let fitted = self.text.fit(label, px(11.0), ((body[2] - body[0]) - 110.0 * d).max(8.0) as i32);
                            self.text.draw(r, &fitted, px(11.0), body[0], ty, widgets::col(widgets::TEXT_DIM));
                            let fitted = self.text.fit(value, px(12.0), (58.0 * d) as i32);
                            self.text.draw_right(r, &fitted, px(12.0), body[2] - 48.0 * d, ry + (24.0 * d - gfx::line_h(px(12.0))) / 2.0, widgets::col(widgets::TEXT_MAIN));
                            for k in 0..2 {
                                let rect = l.cfg_btns[j * 2 + k];
                                let hot = self.hot == Some(Hit::CfgBtn(j, if k == 0 { -1 } else { 1 }));
                                widgets::fill_rounded(r, rect, 4.0 * d, widgets::col(if hot { widgets::RAISED_HOT } else { widgets::RAISED }));
                                let glyph = if k == 0 { "\u{2039}" } else { "\u{203A}" };
                                self.text.draw_centered(r, glyph, px(13.0), (rect[0] + rect[2]) / 2.0, rect[1] + ((rect[3] - rect[1]) - gfx::line_h(px(13.0))) / 2.0, widgets::col(widgets::TEXT_MAIN));
                            }
                        }
                    }
                    _ => {}
                }
            }
            r.set_clip(Some(l.right));
            if l.show_folder_btn[2] > l.show_folder_btn[0] {
                widgets::draw_button(r, &mut self.text, l.show_folder_btn, nv_text::t("importer.show_folder"), BtnKind::Primary, self.hot == Some(Hit::ShowFolder), d);
            }
        } else if !self.right_collapsed {
        if l.head_after[2] > l.head_after[0] {
            widgets::heading(nv_text::t("importer.group_after"), px(11.0), l.head_after[0], head_y(l.head_after), r, &mut self.text);
        }
        for (i, rect) in l.after_btns.iter().enumerate() {
            let selected = i == self.after_idx;
            if selected {
                widgets::outline_rounded(r, *rect, 8.0 * d, 1.5 * d, widgets::col(widgets::ACCENT), widgets::col(widgets::CARD));
            } else {
                let hot = self.hot == Some(Hit::After(i));
                widgets::fill_rounded(r, *rect, 8.0 * d, widgets::col(if hot { widgets::RAISED_HOT } else { widgets::CARD }));
            }
            let cy = (rect[1] + rect[3]) / 2.0;
            widgets::draw_radio(r, rect[0] + 18.0 * d, cy, 16.0 * d, selected);
            let label = String::from(nv_text::t(AFTER_KEYS[i]));
            let lines = wrap_label(&mut self.text, &label, px(12.0), ((rect[2] - rect[0]) - 52.0 * d) as i32);
            let shown: Vec<String> = lines.into_iter().take(2).collect();
            let total = gfx::line_h(px(12.0)) * shown.len() as f32;
            for (j, line) in shown.iter().enumerate() {
                self.text.draw(r, line, px(12.0), rect[0] + 36.0 * d, cy - total / 2.0 + j as f32 * gfx::line_h(px(12.0)), widgets::col(widgets::TEXT_MAIN));
            }
        }
        widgets::heading(nv_text::t("importer.format"), px(11.0), l.head_format[0], head_y(l.head_format), r, &mut self.text);
        {
            let rect = l.format_btn;
            widgets::fill_rounded(r, rect, 8.0 * d, widgets::col(if self.hot == Some(Hit::FormatCycle) { widgets::RAISED_HOT } else { widgets::RAISED }));
            let fitted = self.text.fit(importer::FORMATS[self.format_idx.min(importer::FORMATS.len() - 1)].1, px(13.0), ((rect[2] - rect[0]) - 40.0 * d).max(8.0) as i32);
            let cy = (rect[1] + rect[3]) / 2.0;
            self.text.draw(r, &fitted, px(13.0), rect[0] + 12.0 * d, cy - gfx::line_h(px(13.0)) / 2.0, widgets::col(widgets::TEXT_MAIN));
            self.text.draw_right(r, "\u{203A}", px(16.0), rect[2] - 12.0 * d, cy - gfx::line_h(px(16.0)) / 2.0, widgets::col(widgets::TEXT_DIM));
        }
        {
            let fitted = self.text.fit(nv_text::t("importer.quality"), px(12.0), ((l.quality_label[2] - l.quality_label[0]) - 8.0 * d).max(8.0) as i32);
            self.text.draw(r, &fitted, px(12.0), l.quality_label[0], l.quality_label[1] + ((l.quality_label[3] - l.quality_label[1]) - gfx::line_h(px(12.0))) / 2.0, widgets::col(widgets::TEXT_DIM));
        }
        widgets::draw_textbox(r, &mut self.text, l.quality_field, &self.quality_ti, self.focus == Some(Field::Quality), self.hot == Some(Hit::QualityField), d);
        r.set_clip(Some(l.right));
        for (rect, label, on, hit) in [(l.toggle_edit, nv_text::t("importer.open_editor"), self.edit_after, Hit::ToggleEdit), (l.toggle_raw, nv_text::t("importer.raw_look"), self.raw_look, Hit::ToggleRaw)] {
            if self.hot == Some(hit) {
                widgets::fill_rounded(r, [rect[0] - 6.0 * d, rect[1] + 2.0 * d, rect[2] + 6.0 * d, rect[3] - 2.0 * d], 8.0 * d, widgets::col(0x1B1B1E));
            }
            let sw = [rect[2] - 44.0 * d, (rect[1] + rect[3]) / 2.0 - 11.0 * d, rect[2] - 4.0 * d, (rect[1] + rect[3]) / 2.0 + 11.0 * d];
            let lines = wrap_label(&mut self.text, label, px(12.0), ((sw[0] - rect[0]) - 12.0 * d).max(8.0) as i32);
            let shown: Vec<String> = lines.into_iter().take(2).collect();
            let total = gfx::line_h(px(12.0)) * shown.len() as f32;
            for (j, line) in shown.iter().enumerate() {
                self.text.draw(r, line, px(12.0), rect[0], (rect[1] + rect[3]) / 2.0 - total / 2.0 + j as f32 * gfx::line_h(px(12.0)), widgets::col(widgets::TEXT_MAIN));
            }
            widgets::draw_switch(r, sw, on);
        }
        widgets::draw_button(r, &mut self.text, l.show_folder_btn, nv_text::t("importer.show_folder"), BtnKind::Primary, self.hot == Some(Hit::ShowFolder), d);
        }
        r.set_clip(None);

        // Centre: in the SD / External tab there is no picture preview — the destination
        // cards and the checklist are the content. Everywhere else, the selected picture.
        if self.active_tab == SrcTab::Drive {
            Self::draw_transfer_centre(r, &l, &mut self.text, &self.dests, &self.plan, self.plan_building, self.focus, self.hot, &mut self.checklist_scroll, self.dest_drag, self.checklist_filter, d);
        } else {
        let pcx = (l.preview[0] + l.preview[2]) / 2.0;
        let pcy = (l.preview[1] + l.preview[3]) / 2.0;
        let inset = 12.0 * d;
        let area = [l.preview[0] + inset, l.preview[1] + inset, l.preview[2] - inset, l.preview[3] - inset];
        widgets::outline_rect(r, area, hair_t, widgets::col(widgets::RAISED));
        let mut drew_preview = false;
        let mut guide_rect = area;
        let tex_id = if uvc_live_now { ID_LIVE } else { ID_PREVIEW };
        if preview_ready || uvc_live_now {
            // `image_size_of` is the displayed (orientation-applied) size; the picture is fitted at
            // `zoom_pct` (100% = actual pixels) around the preview centre plus the pan offset.
            // In UVC live the texture is the capture thread's latest frame instead of the still's.
            if let Some((iw, ih)) = r.image_size_of(tex_id) {
                if iw > 0 && ih > 0 {
                    let fit = ((area[2] - area[0]) / iw as f32).min((area[3] - area[1]) / ih as f32);
                    let s = self.zoom_pct.map(|p| p / 100.0).unwrap_or(fit);
                    let (w, h) = (iw as f32 * s, ih as f32 * s);
                    let (cx2, cy2) = (pcx + self.pan.0, pcy + self.pan.1);
                    let dst = [cx2 - w / 2.0, cy2 - h / 2.0, cx2 + w / 2.0, cy2 + h / 2.0];
                    r.set_clip(Some(area));
                    let _ = r.draw_image(tex_id, dst, false);
                    r.set_clip(None);
                    drew_preview = true;
                    guide_rect = dst;
                    // The clicked autofocus spot, as corner brackets, while it is fresh.
                    if let Some((u, v, t)) = self.af_spot {
                        if t.elapsed().as_secs() < AF_SPOT_SECS {
                            let mx = dst[0] + u * (dst[2] - dst[0]);
                            let my = dst[1] + v * (dst[3] - dst[1]);
                            let hs = 24.0 * d;
                            let arm = 10.0 * d;
                            let th = (2.0 * d).max(1.0);
                            let ac = widgets::col(widgets::ACCENT);
                            for (sx, sy) in [(-1.0f32, -1.0f32), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                                let cx = mx + sx * hs;
                                let cy = my + sy * hs;
                                widgets::h_line(r, cx.min(cx - sx * arm), cx.max(cx - sx * arm), cy, th, ac);
                                widgets::v_line(r, cy.min(cy - sy * arm), cy.max(cy - sy * arm), cx, th, ac);
                            }
                        }
                    }
                }
            }
        }
        if !drew_preview {
            widgets::draw_icon(r, Icon::Picture, pcx, pcy - 26.0 * d, 34.0 * d, rgb(widgets::TEXT_FAINT, 0.55));
            if let Some(msg) = &centre_msg {
                let lines = wrap_all(&mut self.text, msg, px(13.0), ((l.preview[2] - l.preview[0]) - 48.0 * d).max(8.0) as i32);
                let shown: Vec<String> = lines.into_iter().take(2).collect();
                let total = gfx::line_h(px(13.0)) * shown.len() as f32;
                for (j, line) in shown.iter().enumerate() {
                    self.text.draw_centered(r, line, px(13.0), pcx, pcy + 12.0 * d - total / 2.0 + j as f32 * gfx::line_h(px(13.0)), widgets::col(widgets::TEXT_DIM));
                }
            }
        }
        // The Overlay card's composition guide over the fitted picture (the whole area while
        // no picture is up, so the guide is still there to compose against).
        if self.guide != Guide::Off {
            let gc = rgb(0xFFFFFF, 0.32);
            let (gw, gh) = ((guide_rect[2] - guide_rect[0]).max(1.0), (guide_rect[3] - guide_rect[1]).max(1.0));
            for (x1, y1, x2, y2) in guide_segments(self.guide, self.guide_flip_h, self.guide_flip_v) {
                draw_guide_line(r, guide_rect[0] + x1 * gw, guide_rect[1] + y1 * gh, guide_rect[0] + x2 * gw, guide_rect[1] + y2 * gh, hair_t, gc);
            }
        }
        // Double-click info bar over the live preview: camera model, battery, lens, flash, counters.
        if self.show_cam_info && self.active_tab == SrcTab::Camera {
            let get = |k: &str| self.cam_cfg.get(k).map(|(c, _)| c.clone()).filter(|s| !s.is_empty());
            let model = get("/main/status/cameramodel").unwrap_or_else(|| self.cam_names.get(self.cam_index).cloned().unwrap_or_default());
            let mut rows: Vec<String> = Vec::new();
            if !model.is_empty() {
                rows.push(format!("Model  {model}"));
            }
            for (label, key) in [
                ("Battery", "/main/status/batterylevel"),
                ("Lens", "/main/status/lensname"),
                ("Flash", "/main/settings/popupflash"),
                ("Shots left", "/main/status/availableshots"),
                ("Shutter count", "/main/status/shuttercounter"),
            ] {
                if let Some(v) = get(key) {
                    rows.push(format!("{label}  {v}"));
                }
            }
            if !rows.is_empty() {
                let lh = gfx::line_h(px(11.0));
                let bh = rows.len() as f32 * lh + 10.0 * d;
                let rect = [area[0], area[1], area[2], (area[1] + bh).min(area[3])];
                let _ = r.fill_rect(rect, rgb(0x000000, 0.62));
                for (j, row) in rows.iter().enumerate() {
                    self.text.draw(r, row, px(11.0), rect[0] + 10.0 * d, rect[1] + 5.0 * d + j as f32 * lh, widgets::col(widgets::TEXT_MAIN));
                }
            }
        }
        }
        // Camera mode: the LIVE badge top-left (in a still it reads "back to live view" and returns
        // there on click), and the floating shutter when the right panel is collapsed.
        if self.active_tab == SrcTab::Camera && l.live_badge[2] > l.live_badge[0] {
            let rect = l.live_badge;
            let fitted = self.text.fit(&badge_label, px(11.0), ((rect[2] - rect[0]) - 24.0 * d).max(8.0) as i32);
            let tw = self.text.width(&fitted, px(11.0)) as f32;
            let dot_w = if badge_live { 16.0 * d } else { 0.0 };
            let pill = [rect[0], rect[1], (rect[0] + tw + dot_w + 20.0 * d).min(rect[2]), rect[3]];
            let h = pill[3] - pill[1];
            widgets::fill_rounded(r, pill, h / 2.0, widgets::col(if badge_live { 0xB3372C } else if self.hot == Some(Hit::LiveBadge) { widgets::RAISED_HOT } else { widgets::RAISED }));
            let cy = (pill[1] + pill[3]) / 2.0;
            let mut tx = pill[0] + 10.0 * d;
            if badge_live {
                let ds = 6.0 * d;
                widgets::fill_rounded(r, [tx, cy - ds / 2.0, tx + ds, cy + ds / 2.0], ds / 2.0, widgets::col(0xFFFFFF));
                tx += 16.0 * d;
            }
            let tc = if badge_live { widgets::TEXT_MAIN } else { widgets::ACCENT };
            self.text.draw(r, &fitted, px(11.0), tx, cy - gfx::line_h(px(11.0)) / 2.0, widgets::col(tc));
        }
        if l.float_shutter[2] > l.float_shutter[0] {
            let rect = l.float_shutter;
            let (cx, cy) = ((rect[0] + rect[2]) / 2.0, (rect[1] + rect[3]) / 2.0);
            let rad = (rect[2] - rect[0]) / 2.0;
            let outer = if folder_only {
                widgets::CARD
            } else if self.hot == Some(Hit::FloatShutter) {
                widgets::WHITE_BTN_HOT
            } else {
                widgets::WHITE_BTN
            };
            widgets::fill_rounded(r, rect, rad, widgets::col(outer));
            let inner = rad * 0.62;
            let inner_c = if folder_only { widgets::TEXT_FAINT } else { 0x3A3A40 };
            widgets::fill_rounded(r, [cx - inner / 2.0, cy - inner / 2.0, cx + inner / 2.0, cy + inner / 2.0], inner / 2.0, widgets::col(inner_c));
        }
        // The picture info bar, camera view bar and film strip belong to the preview tabs;
        // the SD / External workspace takes their place.
        if self.active_tab != SrcTab::Drive {
        widgets::fill(r, l.info_bar, widgets::PANEL);
        widgets::h_line(r, l.info_bar[0], l.info_bar[2], l.info_bar[1], hair_t, hair);
        let iy = l.info_bar[1] + 5.0 * d;
        let bar_w = l.info_bar[2] - l.info_bar[0];
        let info_c = if has_item { widgets::col(widgets::TEXT_DIM) } else { widgets::col(widgets::TEXT_FAINT) };
        {
            // Three non-overlapping segments, so a narrow centre truncates instead of overlapping.
            let seg = bar_w / 3.0;
            let fitted = self.text.fit(&info_left, px(12.0), (seg - 20.0 * d).max(8.0) as i32);
            self.text.draw(r, &fitted, px(12.0), l.info_bar[0] + 14.0 * d, iy, info_c);
            let fitted = self.text.fit(&info_center, px(12.0), (seg - 16.0 * d).max(8.0) as i32);
            self.text.draw_centered(r, &fitted, px(12.0), l.info_bar[0] + seg * 1.5, iy, info_c);
            let fitted = self.text.fit(&info_right, px(12.0), (seg - 20.0 * d).max(8.0) as i32);
            self.text.draw_right(r, &fitted, px(12.0), l.info_bar[2] - 14.0 * d, iy, info_c);
        }
        {
            // The picture commands live in the right-click menu now; this faint hint says so.
            let fitted = self.text.fit(nv_text::t("importer.right_hint"), px(10.0), ((l.info_bar[2] - l.info_bar[0]) - 28.0 * d).max(8.0) as i32);
            self.text.draw_right(r, &fitted, px(10.0), l.info_bar[2] - 14.0 * d, l.info_bar[1] + 26.0 * d, widgets::col(widgets::TEXT_FAINT));
        }
        {
            // Zoom controls: [-] [FIT / %] [+]; the percent readout returns to fit when clicked.
            for (rect, hit) in [(l.zoom_out_btn, Hit::ZoomOut), (l.zoom_in_btn, Hit::ZoomIn)] {
                let hot = self.hot == Some(hit);
                widgets::fill_rounded(r, rect, 6.0 * d, widgets::col(if hot { widgets::RAISED_HOT } else { widgets::RAISED }));
                let glyph = if hit == Hit::ZoomOut { "\u{2212}" } else { "+" };
                let gy = rect[1] + ((rect[3] - rect[1]) - gfx::line_h(px(13.0))) / 2.0;
                self.text.draw_centered(r, glyph, px(13.0), (rect[0] + rect[2]) / 2.0, gy, widgets::col(widgets::TEXT_MAIN));
            }
            let rect = l.zoom_pct_btn;
            let hot = self.hot == Some(Hit::ZoomPct);
            widgets::fill_rounded(r, rect, 6.0 * d, widgets::col(if hot { widgets::RAISED_HOT } else { widgets::RAISED }));
            let pct_label = match self.zoom_pct {
                None => "FIT".to_string(),
                Some(p) => format!("{}%", p.round() as i32),
            };
            let fitted = self.text.fit(&pct_label, px(11.0), ((rect[2] - rect[0]) - 8.0 * d).max(8.0) as i32);
            let gy = rect[1] + ((rect[3] - rect[1]) - gfx::line_h(px(11.0))) / 2.0;
            self.text.draw_centered(r, &fitted, px(11.0), (rect[0] + rect[2]) / 2.0, gy, widgets::col(widgets::TEXT_DIM));
        }
        // Camera view control bar (between the preview/info bar and the film strip).
        if l.vc_bar[2] > l.vc_bar[0] {
            widgets::fill(r, l.vc_bar, widgets::PANEL);
            widgets::h_line(r, l.vc_bar[0], l.vc_bar[2], l.vc_bar[1], hair_t, hair);
            for (i, rect) in l.vc_btns.iter().enumerate() {
                let labels = &vc_labels;
                let on = (i == 0 && self.gp_live_req) || (i == 10 && self.overlay.is_some());
                let hot = self.hot == Some(Hit::VcBtn(i));
                let bg = if i == 11 {
                    if hot { 0xC0392B } else { 0x8E2F2F }
                } else if on {
                    widgets::ACCENT
                } else if hot {
                    widgets::RAISED_HOT
                } else {
                    widgets::RAISED
                };
                widgets::fill_rounded(r, *rect, 5.0 * d, widgets::col(bg));
                let fpx = px(if i == 11 { 9.0 } else { 10.0 });
                let fitted = self.text.fit(&labels[i], fpx, ((rect[2] - rect[0]) - 6.0 * d).max(8.0) as i32);
                let ty = rect[1] + ((rect[3] - rect[1]) - gfx::line_h(fpx)) / 2.0;
                self.text.draw_centered(r, &fitted, fpx, (rect[0] + rect[2]) / 2.0, ty, widgets::col(0xFFFFFF));
            }
        }
        widgets::fill(r, l.film_strip, widgets::PANEL);
        widgets::h_line(r, l.film_strip[0], l.film_strip[2], l.film_strip[1], hair_t, hair);
        if self.session.is_empty() {
            // Nothing has arrived yet: the empty slots the pictures will fill.
            let slot = 88.0 * d;
            let mut x = l.film_strip[0] + 12.0 * d;
            while x + slot <= l.film_strip[2] - 12.0 * d {
                widgets::outline_rounded(r, [x, l.film_strip[1] + 14.0 * d, x + slot, l.film_strip[1] + 14.0 * d + slot], 8.0 * d, hair_t, widgets::col(widgets::RAISED), widgets::col(widgets::CARD));
                x += slot + 8.0 * d;
            }
        }
        if !l.film_slots.is_empty() {
            r.set_clip(Some(l.film_strip));
            for (idx, rect) in &l.film_slots {
                let selected = self.selected == Some(*idx);
                let hot = self.hot == Some(Hit::Film(*idx));
                let img_rect = if selected {
                    let t = 1.5 * d;
                    widgets::outline_rounded(r, *rect, 8.0 * d, t, widgets::col(widgets::ACCENT), widgets::col(widgets::CARD));
                    [rect[0] + t, rect[1] + t, rect[2] - t, rect[3] - t]
                } else if hot {
                    let t = 1.0 * d;
                    widgets::outline_rounded(r, *rect, 8.0 * d, t, widgets::col(0x3A3A40), widgets::col(widgets::CARD));
                    [rect[0] + t, rect[1] + t, rect[2] - t, rect[3] - t]
                } else {
                    widgets::fill_rounded(r, *rect, 8.0 * d, widgets::col(widgets::CARD));
                    *rect
                };
                match r.thumb_size(Self::thumb_id(*idx)) {
                    Some((tw, th)) if tw > 0 && th > 0 => {
                        // Cover the square slot (centre-cropped), clipped to the slot.
                        let s = ((img_rect[2] - img_rect[0]) / tw as f32).max((img_rect[3] - img_rect[1]) / th as f32);
                        let (dw, dh) = (tw as f32 * s, th as f32 * s);
                        let cx = (img_rect[0] + img_rect[2]) / 2.0;
                        let cy = (img_rect[1] + img_rect[3]) / 2.0;
                        // Clip to the slot and to the strip, so a slot scrolling in/out never paints over a panel.
                        let clip = [img_rect[0].max(l.film_strip[0]), img_rect[1].max(l.film_strip[1]), img_rect[2].min(l.film_strip[2]), img_rect[3].min(l.film_strip[3])];
                        r.set_clip(Some(clip));
                        let _ = r.draw_thumb(Self::thumb_id(*idx), [cx - dw / 2.0, cy - dh / 2.0, cx + dw / 2.0, cy + dh / 2.0]);
                        r.set_clip(Some(l.film_strip));
                    }
                    _ => {
                        let cx = (img_rect[0] + img_rect[2]) / 2.0;
                        let cy = (img_rect[1] + img_rect[3]) / 2.0;
                        widgets::draw_icon(r, Icon::Picture, cx, cy, 26.0 * d, rgb(widgets::TEXT_FAINT, 0.55));
                    }
                }
                if selected {
                    let ds = 5.0 * d;
                    let (cx, cy) = (rect[2] - 11.0 * d, rect[1] + 11.0 * d);
                    widgets::fill_rounded(r, [cx - ds / 2.0, cy - ds / 2.0, cx + ds / 2.0, cy + ds / 2.0], ds / 2.0, widgets::col(0xFFFFFF));
                }
                // Kept (pinned against bulk-save + clear and Clear session): green dot, bottom
                // right, where the selected item's white dot is not.
                if self.session.get(*idx).is_some_and(|it| it.kept) {
                    let ds = 7.0 * d;
                    let (cx, cy) = (rect[2] - 11.0 * d, rect[3] - 11.0 * d);
                    widgets::fill_rounded(r, [cx - ds / 2.0, cy - ds / 2.0, cx + ds / 2.0, cy + ds / 2.0], ds / 2.0, widgets::col(widgets::GREEN));
                }
            }
            r.set_clip(None);
        }

        }
        // The panel collapse arrows straddle each divider (session state only; a collapsed panel is
        // its 12-dip edge with the arrow pointing back out).
        for (rect, glyph, hit) in [
            (l.toggle_left_btn, if self.left_collapsed { "\u{203A}" } else { "\u{2039}" }, Hit::ToggleLeft),
            (l.toggle_right_btn, if self.right_collapsed { "\u{2039}" } else { "\u{203A}" }, Hit::ToggleRight),
        ] {
            let hot = self.hot == Some(hit);
            widgets::fill_rounded(r, rect, (rect[2] - rect[0]) / 2.0, widgets::col(if hot { widgets::RAISED_HOT } else { widgets::RAISED }));
            self.text.draw_centered(r, glyph, px(15.0), (rect[0] + rect[2]) / 2.0, (rect[1] + rect[3]) / 2.0 - gfx::line_h(px(15.0)) / 2.0, widgets::col(if hot { widgets::TEXT_MAIN } else { widgets::TEXT_DIM }));
        }

        // Bottom status bar.
        widgets::fill(r, l.bottom, widgets::PANEL);
        widgets::h_line(r, l.bottom[0], l.bottom[2], l.bottom[1], hair_t, hair);
        {
            let fitted = self.text.fit(&self.status_bottom.clone(), px(12.0), ((l.bottom[2] - l.bottom[0]) - 24.0 * d).max(8.0) as i32);
            self.text.draw(r, &fitted, px(12.0), l.bottom[0] + 12.0 * d, l.bottom[1] + ((l.bottom[3] - l.bottom[1]) - gfx::line_h(px(12.0))) / 2.0, widgets::col(widgets::TEXT_DIM));
        }

        if let Some(tip) = self.tip.clone() {
            Self::draw_tip_box(r, &mut self.text, &tip, self.size.0 as f32, self.size.1 as f32, d);
        }
        if self.show_help {
            let lines = Self::help_lines(&mut self.text, self.size.0 as f32, d);
            Self::draw_help_box(r, &mut self.text, &lines, self.size.0 as f32, self.size.1 as f32, d);
        }
        self.text.end_frame(r);
        let _ = r.end();
    }
}

/// A floating picture kept for the preview: at most 640 px on the long edge (area-averaged), the size the
/// preview and the film strip show it at. The full pixels themselves are never kept.
fn small_pixels(shot: &Shot) -> Arc<Pixels> {
    let p = Pixels::new(shot.width, shot.height, shot.rgba.clone());
    let edge = p.w.max(p.h);
    if edge <= 640 || edge == 0 {
        return Arc::new(p);
    }
    let s = 640.0 / edge as f32;
    let (nw, nh) = (((p.w as f32 * s).round() as u32).max(1), ((p.h as f32 * s).round() as u32).max(1));
    Arc::new(resize(&p, nw, nh, Algo::Area))
}

/// A disclosure triangle built from horizontal strips (down when the card is open, right when closed).
fn draw_disclosure(r: &mut Renderer, cx: f32, cy: f32, size: f32, open: bool, color: [f32; 4]) {
    let n = 6usize;
    let step = size / n as f32;
    for i in 0..n {
        let f = i as f32 / n as f32;
        let w = size * (1.0 - f);
        if open {
            let _ = r.fill_rect([cx - w / 2.0, cy - size / 2.0 + i as f32 * step, cx + w / 2.0, cy - size / 2.0 + (i as f32 + 1.0) * step], color);
        } else {
            let _ = r.fill_rect([cx - size / 2.0 + i as f32 * step, cy - w / 2.0, cx - size / 2.0 + (i as f32 + 1.0) * step, cy + w / 2.0], color);
        }
    }
}

/// Linear interpolation between two sRGB hex colours (for the EV zone scale).
fn mix_hex(a: u32, b: u32, t: f32) -> u32 {
    let ch = |x: u32, y: u32| -> u32 { ((x as f32) + ((y as f32) - (x as f32)) * t).round() as u32 };
    let (r, g, bl) = (ch((a >> 16) & 0xFF, (b >> 16) & 0xFF), ch((a >> 8) & 0xFF, (b >> 8) & 0xFF), ch(a & 0xFF, b & 0xFF));
    (r << 16) | (g << 8) | bl
}

/// A secondary source row in the left panel: card fill, its icon at the left, the label beside it.
/// `dim` greys the whole row (a control this source cannot use, e.g. the shutter when only a
/// watched folder feeds the preview).
fn src_row(r: &mut Renderer, t: &mut Text, d: f32, rect: [f32; 4], icon: Icon, label: &str, hot: bool, dim: bool) {
    let px = (13.0 * d).round() as i32;
    widgets::fill_rounded(r, rect, 8.0 * d, widgets::col(if dim { widgets::CARD } else if hot { widgets::RAISED_HOT } else { widgets::CARD }));
    let cy = (rect[1] + rect[3]) / 2.0;
    let icon_c = if dim { widgets::TEXT_FAINT } else if hot { widgets::TEXT_MAIN } else { widgets::TEXT_DIM };
    widgets::draw_icon(r, icon, rect[0] + 20.0 * d, cy, 18.0 * d, widgets::col(icon_c));
    let fitted = t.fit(label, px, ((rect[2] - rect[0]) - 52.0 * d).max(8.0) as i32);
    let text_c = if dim { widgets::TEXT_FAINT } else { widgets::TEXT_MAIN };
    t.draw(r, &fitted, px, rect[0] + 44.0 * d, cy - gfx::line_h(px) / 2.0, widgets::col(text_c));
}

/// Wrap a whole text at word boundaries (as many lines as it takes; a single word wider than the row is
/// broken between characters). For the multi-line hints, where `wrap_label`'s two-line shape is too small.
fn wrap_all(t: &mut Text, s: &str, px: i32, max_w: i32) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    let mut cur = String::new();
    for word in s.split_whitespace() {
        if t.width(word, px) > max_w {
            if !cur.is_empty() {
                lines.push(std::mem::take(&mut cur));
            }
            lines.extend(gfx::wrap(word, px, max_w));
            continue;
        }
        let cand = if cur.is_empty() { word.to_string() } else { format!("{cur} {word}") };
        if cur.is_empty() || t.width(&cand, px) <= max_w {
            cur = cand;
        } else {
            lines.push(cur);
            cur = word.to_string();
        }
    }
    if !cur.is_empty() || lines.is_empty() {
        lines.push(cur);
    }
    lines
}

/// Wrap a label at word boundaries when it fits the rows it is drawn in (two lines); a label that needs more
/// lines, or has a word wider than the row (a long unspaced run), falls back to breaking between characters,
/// which shows more of the text in the space there is.
fn wrap_label(t: &mut Text, s: &str, px: i32, max_w: i32) -> Vec<String> {
    let words: Vec<&str> = s.split_whitespace().collect();
    if words.iter().any(|w| t.width(w, px) > max_w) {
        return gfx::wrap(s, px, max_w);
    }
    let mut lines: Vec<String> = Vec::new();
    let mut cur = String::new();
    for word in words {
        if cur.is_empty() {
            cur = word.to_string();
        } else {
            let cand = format!("{cur} {word}");
            if t.width(&cand, px) <= max_w {
                cur = cand;
            } else {
                lines.push(cur);
                cur = word.to_string();
            }
        }
    }
    if !cur.is_empty() {
        lines.push(cur);
    }
    if lines.len() > 2 {
        gfx::wrap(s, px, max_w)
    } else {
        lines
    }
}

// ---- card-to-disk transfer: files, checklist, ROBOCOPY worker ---------------------------------------------------

/// A byte count for humans: `1.23 GB`, `456 MB`, else `78 B`.
fn fmt_bytes(b: u64) -> String {
    if b >= 1_000_000_000 {
        format!("{:.2} GB", b as f64 / 1_000_000_000.0)
    } else if b >= 1_000_000 {
        format!("{:.1} MB", b as f64 / 1_000_000.0)
    } else {
        format!("{b} B")
    }
}

/// The time part of a `now_stamp` stamp (`2026-12-14 22:33:43` -> `22:33:43`).
fn time_only(s: &str) -> String {
    s.rsplit(' ').next().unwrap_or(s).to_string()
}

/// A duration as a clock: `1:23:45` over an hour, else `12:34`, else `0:07`.
fn fmt_duration(d: std::time::Duration) -> String {
    let s = d.as_secs();
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, (s % 3600) / 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

/// Remaining-time estimate from the copying rate so far: nothing honest to show until some
/// bytes have actually moved for at least a second.
fn eta_for(done_bytes: u64, total_bytes: u64, elapsed: std::time::Duration) -> Option<std::time::Duration> {
    if total_bytes > 0 && done_bytes >= total_bytes {
        return Some(std::time::Duration::ZERO);
    }
    if done_bytes == 0 || total_bytes == 0 || elapsed.as_secs() < 1 {
        return None;
    }
    let rate = done_bytes as f64 / elapsed.as_secs_f64();
    if rate <= 0.0 {
        return None;
    }
    Some(std::time::Duration::from_secs_f64((total_bytes - done_bytes) as f64 / rate))
}

/// `%LOCALAPPDATA%\NuViewer\transfers` (else the temp folder): the transfer ini, the current
/// checklist + log, and `history\` for finished runs.
fn transfers_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    base.join("NuViewer").join("transfers")
}

fn transfer_cfg_path() -> PathBuf {
    transfers_dir().join("card-transfer.ini")
}

fn transfer_checklist_path() -> PathBuf {
    transfers_dir().join("current-transfer.tsv")
}

fn transfer_log_path() -> PathBuf {
    transfers_dir().join("current-transfer.log")
}

fn now_stamp() -> String {
    let (y, mo, d, h, m, s) = nv_core::batch::civil_from_unix(nv_core::batch::unix_of(std::time::SystemTime::now()), utc());
    format!("{y:04}-{mo:02}-{d:02} {h:02}:{m:02}:{s:02}")
}

fn stamp_file() -> String {
    let (y, mo, d, h, m, s) = nv_core::batch::civil_from_unix(nv_core::batch::unix_of(std::time::SystemTime::now()), utc());
    format!("{y:04}{mo:02}{d:02}-{h:02}{m:02}{s:02}")
}

/// Write `text` to `path` via a sibling temp file + rename, so a crash mid-write cannot leave
/// a half checklist behind.
fn write_text_atomic(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path)
}

/// Read a checklist file back into a plan (for Resume after a pause or a crash). Rows are
/// `<dest>\t<state>\t<size>\t<rel with />`; the `# dest` header lines carry the destinations,
/// `# source` / `# created` / `# order` the rest.
fn read_checklist(path: &Path) -> Option<(TransferPlan, importer::TransferOrder)> {
    let text = std::fs::read_to_string(path).ok()?;
    let mut source: Option<PathBuf> = None;
    let mut created = String::new();
    let mut order = importer::TransferOrder::Card;
    let mut dest_map: std::collections::BTreeMap<usize, TransferDestCfg> = std::collections::BTreeMap::new();
    let mut entries: Vec<importer::CardFile> = Vec::new();
    let mut entry_index: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let mut marks: Vec<(usize, usize, CheckState)> = Vec::new();
    let mut file_times: Vec<(usize, usize, String, String)> = Vec::new();
    let mut folder_rows: Vec<(String, Vec<bool>)> = Vec::new();
    let mut started_wall: Option<String> = None;
    let mut finished_wall: Option<String> = None;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("# dest\t") {
            let f: Vec<&str> = rest.splitn(5, '\t').collect();
            if f.len() == 5 {
                if let Ok(i) = f[0].parse::<usize>() {
                    dest_map.insert(
                        i,
                        TransferDestCfg {
                            enabled: f[1] == "1",
                            filter: DestFilter::from_id(f[2]),
                            exts: importer::parse_ext_list(f[3]),
                            root: PathBuf::from(f[4]),
                        },
                    );
                }
            }
        } else if let Some(rest) = line.strip_prefix("# source\t") {
            source = Some(PathBuf::from(rest));
        } else if let Some(rest) = line.strip_prefix("# created\t") {
            created = rest.to_string();
        } else if let Some(rest) = line.strip_prefix("# order\t") {
            order = importer::TransferOrder::from_id(rest.trim());
        } else if let Some(rest) = line.strip_prefix("# started\t") {
            started_wall = Some(rest.to_string());
        } else if let Some(rest) = line.strip_prefix("# finished\t") {
            finished_wall = Some(rest.to_string());
        } else if let Some(rest) = line.strip_prefix("# folder\t") {
            // `# folder\t<existed mask per destination>\t<rel>`
            if let Some((mask, rel)) = rest.split_once('\t') {
                folder_rows.push((rel.to_string(), mask.chars().map(|c| c == '1').collect()));
            }
        } else if !line.starts_with('#') && !line.is_empty() {
            // Current rows: dest, state, size, modified secs, rel, start time, finish time.
            // Older rows stop at rel (or at modified secs): the missing times stay empty.
            let f: Vec<&str> = line.splitn(7, '\t').collect();
            if f.len() >= 4 {
                let (mtime_s, rel) = if f.len() >= 5 { (f[3], f[4]) } else { ("0", f[3]) };
                if let (Ok(di), Ok(size)) = (f[0].parse::<usize>(), f[2].parse::<u64>()) {
                    let state = match f[1] {
                        "DONE" => CheckState::Done,
                        "FAILED" => CheckState::Failed,
                        "CONFLICT" => CheckState::Conflict,
                        _ => CheckState::Pending,
                    };
                    let modified_secs = mtime_s.parse::<i64>().unwrap_or(0);
                    let idx = *entry_index.entry(rel.to_string()).or_insert_with(|| {
                        entries.push(importer::CardFile { rel: rel.to_string(), size, modified_secs });
                        entries.len() - 1
                    });
                    marks.push((di, idx, state));
                    let st = f.get(5).copied().unwrap_or("");
                    let ft = f.get(6).copied().unwrap_or("");
                    if !st.is_empty() || !ft.is_empty() {
                        file_times.push((di, idx, st.to_string(), ft.to_string()));
                    }
                }
            }
        }
    }
    let source = source?;
    let dests: Vec<TransferDestCfg> = dest_map.into_values().collect();
    let mut states = vec![vec![CheckState::Pending; entries.len()]; dests.len()];
    let mut run_states = vec![DestRunState::Idle; dests.len()];
    for (di, ei, st) in marks {
        if di < states.len() && ei < entries.len() {
            states[di][ei] = st;
        }
    }
    for (di, d) in dests.iter().enumerate() {
        if d.enabled && entries.iter().enumerate().all(|(ei, e)| !dest_takes(d, e) || states[di][ei] == CheckState::Done) {
            run_states[di] = DestRunState::Done;
        }
    }
    let nd = dests.len();
    let folders: Vec<PlanFolder> = folder_rows
        .into_iter()
        .map(|(rel, mut existed)| {
            existed.resize(nd, false);
            PlanFolder { rel, existed }
        })
        .collect();
    let origin: Vec<Vec<u8>> = states
        .iter()
        .map(|row| {
            row.iter()
                .map(|s| match s {
                    CheckState::Done => 1,
                    CheckState::Conflict => 2,
                    _ => 0,
                })
                .collect()
        })
        .collect();
    let skipped_at_start = origin.iter().flat_map(|r| r.iter()).filter(|o| **o == 1).count();
    let mut file_start: Vec<Vec<Option<String>>> = vec![vec![None; entries.len()]; nd];
    let mut file_finish: Vec<Vec<Option<String>>> = vec![vec![None; entries.len()]; nd];
    for (di, ei, st, ft) in file_times {
        if di < nd && ei < entries.len() {
            if !st.is_empty() {
                file_start[di][ei] = Some(st);
            }
            if !ft.is_empty() {
                file_finish[di][ei] = Some(ft);
            }
        }
    }
    Some((
        TransferPlan {
            source,
            dests,
            entries,
            folders,
            states,
            origin,
            skipped_at_start,
            file_start,
            file_finish,
            current: vec![None; nd],
            started_wall,
            finished_wall,
            dest_started_wall: vec![None; nd],
            dest_finished_wall: vec![None; nd],
            run_states,
            created,
            dest_started: vec![None; nd],
            dest_paused_total: vec![std::time::Duration::ZERO; nd],
            dest_pause_since: vec![None; nd],
            dest_finished: vec![None; nd],
            started: None,
            paused_total: std::time::Duration::ZERO,
            pause_since: None,
            finished: None,
        },
        order,
    ))
}

/// What the worker thread runs: the frozen plan plus the pause/stop signals. Cheap to build,
/// everything in it is owned by the thread.
struct TransferJob {
    gen: u64,
    source: PathBuf,
    dests: Vec<TransferDestCfg>,
    entries: Arc<Vec<importer::CardFile>>,
    states: Arc<Vec<Vec<CheckState>>>,
    overwrite: bool,
    mode: TransferMode,
    order: importer::TransferOrder,
    shared: Arc<TransferShared>,
    tx: mpsc::Sender<Msg>,
    wake: Arc<dyn Fn() + Send + Sync>,
    log_path: PathBuf,
}

fn tlog(log: &Arc<std::sync::Mutex<std::fs::File>>, line: &str) {
    use std::io::Write;
    if let Ok(mut f) = log.lock() {
        let _ = writeln!(f, "{line}");
    }
}

fn tsend(job: &TransferJob, msg: Msg) {
    let _ = job.tx.send(msg);
    (job.wake)();
}

/// Wait out a pause (the window cleared it to resume). Returns false when stopped.
fn wait_paused(shared: &TransferShared) -> bool {
    while shared.pause.load(Ordering::Relaxed) && !shared.stop.load(Ordering::Relaxed) {
        std::thread::sleep(std::time::Duration::from_millis(80));
    }
    !shared.stop.load(Ordering::Relaxed)
}

/// The ROBOCOPY file arguments for a destination's filter: pictures/video/audio become their
/// extension patterns, an include list its patterns, an exclude list goes to /XF.
fn robocopy_filter_args(dest: &TransferDestCfg) -> (Vec<String>, Vec<String>) {
    let pats = |exts: &[&str]| exts.iter().map(|e| format!("*.{e}")).collect::<Vec<String>>();
    match dest.filter {
        DestFilter::All => (vec![], vec![]),
        DestFilter::Pictures => {
            let exts: Vec<&str> = nv_codecs::supported_extensions().into_iter().filter(|e| importer::file_category(e) == importer::FileCat::Pictures).collect();
            (pats(&exts), vec![])
        }
        DestFilter::Video => {
            let mut exts: Vec<&str> = nv_codecs::media::VIDEO_EXTS.to_vec();
            exts.extend(nv_codecs::media::PRO_EXTS);
            (pats(&exts), vec![])
        }
        DestFilter::Audio => (pats(nv_codecs::media::AUDIO_EXTS), vec![]),
        DestFilter::Include => (dest.exts.iter().map(|e| format!("*.{e}")).collect(), vec![]),
        DestFilter::Exclude => (vec![], dest.exts.iter().map(|e| format!("*.{e}")).collect()),
    }
}

/// Run ROBOCOPY once, streaming its output to the log and calling `on_file` with the card-
/// relative path of each file it copies (parsed out of the /FP lines by finding the source
/// root in them, which works whatever language the output is in). Returns the exit code
/// (0-7 is success for ROBOCOPY, 8+ failure); a pause/stop kills the child.
fn run_robocopy(args: &[String], shared: &TransferShared, log: &Arc<std::sync::Mutex<std::fs::File>>, source_root: &Path, on_file: &mut dyn FnMut(&str)) -> i32 {
    use std::io::{BufRead, BufReader};
    use std::os::windows::process::CommandExt;
    let mut cmd = std::process::Command::new("robocopy");
    cmd.args(args).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).creation_flags(0x0800_0000);
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            tlog(log, &format!("ROBOCOPY could not start: {e}"));
            return 99;
        }
    };
    let pid = child.id();
    shared.register(pid);
    let root_s = source_root.display().to_string();
    let root_lower = root_s.to_ascii_lowercase();
    let err_log = log.clone();
    let err_thread = child.stderr.take().map(|err| {
        std::thread::spawn(move || {
            for line in BufReader::new(err).lines().flatten() {
                tlog(&err_log, &line);
            }
        })
    });
    let mut killed = false;
    if let Some(out) = child.stdout.take() {
        for line in BufReader::new(out).lines().flatten() {
            tlog(log, &line);
            if (shared.pause.load(Ordering::Relaxed) || shared.stop.load(Ordering::Relaxed)) && !killed {
                killed = true;
                shared.kill_children();
            }
            let lower = line.to_ascii_lowercase();
            if let Some(at) = lower.find(&root_lower) {
                let rel = line[at + root_s.len()..].trim_start_matches(['\\', '/', ' ', '\t']);
                if !rel.is_empty() {
                    on_file(&rel.replace('\\', "/"));
                }
            }
        }
    }
    let code = child.wait().map(|s| s.code().unwrap_or(99)).unwrap_or(99);
    shared.unregister(pid);
    if let Some(t) = err_thread {
        let _ = t.join();
    }
    code
}

fn mtime_secs_of(md: &std::fs::Metadata) -> i64 {
    md.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// Whether the destination already holds this file exactly as the card has it (same size
/// and same modification time — what a finished ROBOCOPY `/COPY:DAT` leaves behind). A
/// same-size file with a different time is a different file, not a copy.
fn dest_matches(entry: &importer::CardFile, dest_root: &Path) -> bool {
    match std::fs::metadata(dest_root.join(&entry.rel)) {
        Ok(m) => m.len() == entry.size && (entry.modified_secs == 0 || mtime_secs_of(&m) == entry.modified_secs),
        Err(_) => false,
    }
}

/// Whether something (different) already sits at this file's destination path.
fn dest_exists_differs(entry: &importer::CardFile, dest_root: &Path) -> bool {
    dest_root.join(&entry.rel).is_file() && !dest_matches(entry, dest_root)
}

/// After a whole-tree copy: which of this destination's files are actually there as the
/// card has them (done), which are missing (failed — e.g. the card file could not be read),
/// and which exist but differ (conflicts — left untouched unless overwriting is on).
fn verify_dest(job: &TransferJob, di: usize, dest: &TransferDestCfg) -> (Vec<String>, Vec<String>, Vec<String>) {
    let mut done = Vec::new();
    let mut failed = Vec::new();
    let mut conflicts = Vec::new();
    for (ei, e) in job.entries.iter().enumerate() {
        if !dest_takes(dest, e) {
            continue;
        }
        if job.states[di][ei] == CheckState::Done {
            continue;
        }
        if dest_matches(e, &dest.root) {
            done.push(e.rel.clone());
        } else if dest_exists_differs(e, &dest.root) {
            conflicts.push(e.rel.clone());
        } else {
            failed.push(e.rel.clone());
        }
    }
    (done, failed, conflicts)
}

/// Copy one destination with a single whole-tree ROBOCOPY (pausing kills and restarts it;
/// ROBOCOPY then skips what already landed identical, which is the resume).
fn copy_one_dest(job: &TransferJob, log: &Arc<std::sync::Mutex<std::fs::File>>, di: usize) {
    let dest = &job.dests[di];
    tsend(job, Msg::TransferDestState { gen: job.gen, dest: di, state: DestRunState::Running });
    loop {
        if job.shared.stop.load(Ordering::Relaxed) {
            tsend(job, Msg::TransferDestState { gen: job.gen, dest: di, state: DestRunState::Cancelled });
            return;
        }
        if job.shared.pause.load(Ordering::Relaxed) {
            tsend(job, Msg::TransferDestState { gen: job.gen, dest: di, state: DestRunState::Paused });
            if !wait_paused(&job.shared) {
                tsend(job, Msg::TransferDestState { gen: job.gen, dest: di, state: DestRunState::Cancelled });
                return;
            }
            tsend(job, Msg::TransferDestState { gen: job.gen, dest: di, state: DestRunState::Running });
        }
        let (patterns, xf) = robocopy_filter_args(dest);
        let mut args: Vec<String> = vec![job.source.display().to_string(), dest.root.display().to_string()];
        args.extend(patterns.iter().cloned());
        args.extend(["/S", "/COPY:DAT", "/DCOPY:DAT", "/R:2", "/W:2", "/XJ", "/V", "/TS", "/FP", "/NP"].iter().map(|s| s.to_string()));
        if !job.overwrite {
            // Never overwrite a destination file that differs (newer or older than the
            // card's): those stay conflicts for the user to decide on, not silent losses.
            args.extend(["/XN", "/XO"].iter().map(|s| s.to_string()));
        }
        if !xf.is_empty() {
            args.push("/XF".to_string());
            args.extend(xf.iter().cloned());
        }
        for junk in ["$RECYCLE.BIN", "System Volume Information"] {
            let p = job.source.join(junk);
            if p.is_dir() {
                args.push("/XD".to_string());
                args.push(p.display().to_string());
            }
        }
        tlog(log, &format!("--- ROBOCOPY {} -> {} (location {})", job.source.display(), dest.root.display(), di + 1));
        let tx = job.tx.clone();
        let wake_done = job.wake.clone();
        let gen = job.gen;
        // ROBOCOPY names a file as it starts it: the previous file is done by then, this
        // one is current (its live % is the size landing at the destination).
        let last_started: std::cell::RefCell<Option<String>> = std::cell::RefCell::new(None);
        let mut on_file = |rel: &str| {
            let prev = last_started.borrow_mut().take();
            if let Some(prev) = prev {
                let _ = tx.send(Msg::TransferProgress { gen, dest: di, done: vec![prev], failed: vec![], conflicts: vec![] });
            }
            let _ = tx.send(Msg::TransferCurrent { gen, dest: di, rel: rel.to_string() });
            *last_started.borrow_mut() = Some(rel.to_string());
            wake_done();
        };
        let code = run_robocopy(&args, &job.shared, log, &job.source, &mut on_file);
        if let Some(prev) = last_started.borrow_mut().take() {
            let _ = tx.send(Msg::TransferProgress { gen, dest: di, done: vec![prev], failed: vec![], conflicts: vec![] });
        }
        let _ = tx.send(Msg::TransferCurrent { gen, dest: di, rel: String::new() });
        wake_done();
        if job.shared.stop.load(Ordering::Relaxed) {
            tsend(job, Msg::TransferDestState { gen: job.gen, dest: di, state: DestRunState::Cancelled });
            return;
        }
        if job.shared.pause.load(Ordering::Relaxed) {
            // Killed mid-copy by Pause: loop round (state + wait happen at the top, then
            // ROBOCOPY runs again and skips what landed).
            continue;
        }
        let (done, failed, conflicts) = verify_dest(job, di, dest);
        if !done.is_empty() || !failed.is_empty() || !conflicts.is_empty() {
            tsend(job, Msg::TransferProgress { gen: job.gen, dest: di, done, failed: failed.clone(), conflicts: conflicts.clone() });
        }
        let state = if code < 8 && failed.is_empty() && conflicts.is_empty() { DestRunState::Done } else { DestRunState::Failed };
        tlog(log, &format!("--- location {} finished: ROBOCOPY exit {code}, {state:?}", di + 1));
        tsend(job, Msg::TransferDestState { gen: job.gen, dest: di, state });
        return;
    }
}

/// File by file: each file ROBOCOPYd to every location that takes it, in checklist order —
/// slow (a ROBOCOPY start per file) but every tick is exact, and a pause lands between files.
fn copy_by_file(job: &TransferJob, log: &Arc<std::sync::Mutex<std::fs::File>>) {
    let enabled: Vec<usize> = job.dests.iter().enumerate().filter(|(_, d)| d.enabled).map(|(i, _)| i).collect();
    for &di in &enabled {
        tsend(job, Msg::TransferDestState { gen: job.gen, dest: di, state: DestRunState::Running });
    }
    let mut any_failed = vec![false; job.dests.len()];
    let mut any_conflict = vec![false; job.dests.len()];
    'outer: for (ei, e) in job.entries.iter().enumerate() {
        if job.shared.stop.load(Ordering::Relaxed) {
            break;
        }
        if job.shared.pause.load(Ordering::Relaxed) {
            for &di in &enabled {
                tsend(job, Msg::TransferDestState { gen: job.gen, dest: di, state: DestRunState::Paused });
            }
            if !wait_paused(&job.shared) {
                break 'outer;
            }
            for &di in &enabled {
                tsend(job, Msg::TransferDestState { gen: job.gen, dest: di, state: DestRunState::Running });
            }
        }
        let src_path = job.source.join(&e.rel);
        let (Some(src_dir), Some(src_name)) = (src_path.parent().map(|p| p.to_path_buf()), src_path.file_name().map(|n| n.to_string_lossy().into_owned())) else { continue };
        for &di in &enabled {
            if job.shared.stop.load(Ordering::Relaxed) {
                break 'outer;
            }
            let dest = &job.dests[di];
            if !dest_takes(dest, e) || job.states[di][ei] == CheckState::Done {
                continue;
            }
            let dst_dir = dest.root.join(src_path.parent().and_then(|p| p.strip_prefix(&job.source).ok()).unwrap_or(Path::new("")));
            // Already there exactly: tick it off without copying. There but different:
            // a conflict — left untouched unless overwriting is on.
            if dest_matches(e, &dest.root) {
                tsend(job, Msg::TransferProgress { gen: job.gen, dest: di, done: vec![e.rel.clone()], failed: vec![], conflicts: vec![] });
                continue;
            }
            if dest_exists_differs(e, &dest.root) && !job.overwrite {
                any_conflict[di] = true;
                tlog(log, &format!("--- CONFLICT {} at {} (left untouched)", e.rel, dest.root.display()));
                tsend(job, Msg::TransferProgress { gen: job.gen, dest: di, done: vec![], failed: vec![], conflicts: vec![e.rel.clone()] });
                continue;
            }
            let _ = std::fs::create_dir_all(&dst_dir);
            let args: Vec<String> = vec![
                src_dir.display().to_string(),
                dst_dir.display().to_string(),
                src_name.clone(),
                "/COPY:DAT".into(),
                "/DCOPY:DAT".into(),
                "/R:2".into(),
                "/W:2".into(),
                "/XJ".into(),
                "/NP".into(),
                "/NJH".into(),
                "/NJS".into(),
            ];
            tlog(log, &format!("--- {} -> {} ({})", e.rel, dest.root.display(), di + 1));
            tsend(job, Msg::TransferCurrent { gen: job.gen, dest: di, rel: e.rel.clone() });
            let mut no_op = |_: &str| {};
            let code = run_robocopy(&args, &job.shared, log, &job.source, &mut no_op);
            tsend(job, Msg::TransferCurrent { gen: job.gen, dest: di, rel: String::new() });
            let dst_file = dst_dir.join(&src_name);
            let ok = code < 8 && dest_matches(e, &dest.root) || (code < 8 && std::fs::metadata(&dst_file).map(|m| m.len() == e.size).unwrap_or(false) && e.modified_secs == 0);
            if ok {
                tsend(job, Msg::TransferProgress { gen: job.gen, dest: di, done: vec![e.rel.clone()], failed: vec![], conflicts: vec![] });
            } else {
                any_failed[di] = true;
                tsend(job, Msg::TransferProgress { gen: job.gen, dest: di, done: vec![], failed: vec![e.rel.clone()], conflicts: vec![] });
            }
        }
    }
    for &di in &enabled {
        let state = if job.shared.stop.load(Ordering::Relaxed) {
            DestRunState::Cancelled
        } else if any_failed[di] || any_conflict[di] {
            DestRunState::Failed
        } else {
            DestRunState::Done
        };
        tsend(job, Msg::TransferDestState { gen: job.gen, dest: di, state });
    }
}

/// The transfer worker: opens the log, runs the chosen strategy, reports the end.
fn run_transfer_job(job: &TransferJob) {
    let _ = std::fs::create_dir_all(transfers_dir());
    let log_file = std::fs::OpenOptions::new().create(true).append(true).open(&job.log_path);
    let log = Arc::new(std::sync::Mutex::new(match log_file {
        Ok(f) => f,
        Err(_) => {
            let _ = job.tx.send(Msg::TransferDone { gen: job.gen, cancelled: false });
            (job.wake)();
            return;
        }
    }));
    tlog(&log, &format!("=== transfer {} : {} (order {}, strategy {})", now_stamp(), job.source.display(), job.order.id(), job.mode.id()));
    for (i, d) in job.dests.iter().enumerate() {
        tlog(&log, &format!("--- location {}: {} filter={} exts={} enabled={}", i + 1, d.root.display(), d.filter.id(), d.exts.join(","), d.enabled));
    }
    match job.mode {
        TransferMode::ByLocation => {
            for di in 0..job.dests.len() {
                if job.shared.stop.load(Ordering::Relaxed) {
                    break;
                }
                if job.dests[di].enabled {
                    copy_one_dest(job, &log, di);
                }
            }
        }
        TransferMode::Parallel => {
            std::thread::scope(|scope| {
                for di in 0..job.dests.len() {
                    if job.dests[di].enabled {
                        let job_ref = job;
                        let log_ref = &log;
                        scope.spawn(move || copy_one_dest(job_ref, log_ref, di));
                    }
                }
            });
        }
        TransferMode::ByFile => copy_by_file(job, &log),
    }
    let cancelled = job.shared.stop.load(Ordering::Relaxed);
    tlog(&log, &format!("=== transfer ended {} ({})", now_stamp(), if cancelled { "cancelled" } else { "finished" }));
    job.shared.done.store(true, Ordering::Relaxed);
    tsend(job, Msg::TransferDone { gen: job.gen, cancelled });
}

fn incoming_from_paths(paths: &[PathBuf]) -> Vec<Incoming> {
    paths.iter().filter_map(|p| std::fs::read(p).ok().map(|b| Incoming::File(p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "picture".into()), b))).collect()
}

fn shot_of(item: &Incoming) -> Option<Shot> {
    match item {
        Incoming::Pixels(s) => Some(Shot { width: s.width, height: s.height, rgba: s.rgba.clone() }),
        Incoming::File(name, bytes) => {
            let ext = Path::new(name).extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
            let img = nv_codecs::decode_bytes_hint(bytes, &ext).ok()?.finish_for_cpu();
            Some(Shot { width: img.width, height: img.height, rgba: img.rgba })
        }
    }
}

// ---------------------------------------------------------------------------------------------------- UVC live capture
//
// Written without a capture device on the development machine to test against (the enumeration
// returns MF_E_NOT_FOUND here): every Media Foundation call is checked and any failure simply ends
// the thread, which the window hears as `Msg::UvcStopped` and falls back to the folder/session
// live picture. No frame is ever synthesised: what is shown is what the device sends.

/// Names of the Media Foundation video capture devices on this machine (empty when there are none).
/// The centre (plus pan fraction) of `src` at `zoom`, resampled back to the frame size.
fn crop_pixels(src: &Pixels, zoom: f32, pan: (f32, f32)) -> Pixels {
    let cw = ((src.w as f32 / zoom).round() as i64).clamp(1, src.w as i64);
    let ch = ((src.h as f32 / zoom).round() as i64).clamp(1, src.h as i64);
    let max_x = (src.w as i64 - cw).max(0) as f32;
    let max_y = (src.h as i64 - ch).max(0) as f32;
    let x0 = (((src.w as f32 - cw as f32) / 2.0 + pan.0 * src.w as f32).round()).clamp(0.0, max_x) as i64;
    let y0 = (((src.h as f32 - ch as f32) / 2.0 + pan.1 * src.h as f32).round()).clamp(0.0, max_y) as i64;
    let mut rgba = vec![0u8; (src.w * src.h * 4) as usize];
    for y in 0..src.h as i64 {
        let sy = y0 + (y * ch / src.h.max(1) as i64).min(ch - 1);
        for x in 0..src.w as i64 {
            let sx = x0 + (x * cw / src.w.max(1) as i64).min(cw - 1);
            let si = ((sy * src.w as i64 + sx) * 4) as usize;
            let di = ((y * src.w as i64 + x) * 4) as usize;
            rgba[di..di + 4].copy_from_slice(&src.rgba[si..si + 4]);
        }
    }
    Pixels::new(src.w, src.h, rgba)
}

/// Blend a still over a live frame for stop-motion onion skinning, per channel.
fn blend_pixels(live: &Pixels, still: &Pixels, mode: OverlayMode) -> Pixels {
    let mut rgba = live.rgba.clone();
    if still.w != live.w || still.h != live.h {
        return Pixels::new(live.w, live.h, rgba);
    }
    for (l, s) in rgba.chunks_exact_mut(4).zip(still.rgba.chunks_exact(4)) {
        for c in 0..3 {
            let (a, b) = (l[c] as u32, s[c] as u32);
            let v = match mode {
                OverlayMode::Xor => (a + (a ^ b)) / 2,
                OverlayMode::Add => (a + b / 2).min(255),
                OverlayMode::Screen => 255 - (255 - a) * (255 - b / 2) / 255,
                OverlayMode::Multiply => (a + a * b / 255) / 2,
                OverlayMode::Normal => (a + b) / 2,
            };
            l[c] = v.min(255) as u8;
        }
        l[3] = 255;
    }
    Pixels::new(live.w, live.h, rgba)
}

/// Parse `gphoto2 --get-config <key>` output into (current value, choice labels).
fn parse_gp_config(out: &str) -> (String, Vec<String>) {
    let (mut cur, mut choices) = (String::new(), Vec::new());
    for line in out.lines() {
        let line = line.trim();
        if let Some(v) = line.strip_prefix("Current:") {
            cur = v.trim().to_string();
        } else if let Some(v) = line.strip_prefix("Choice:") {
            let rest = v.trim();
            let label = rest.split_once(' ').map(|(_, l)| l.trim().to_string()).unwrap_or_else(|| rest.to_string());
            if !label.is_empty() {
                choices.push(label);
            }
        }
    }
    (cur, choices)
}

/// Which AF-point setting a body was found to have (probed from its libgphoto2 config tree):
/// Nikon's `changeafarea` takes live-view pixel coordinates, Canon's FlexiZone takes abstract
/// units over `eoszoomposition` (see `canon_af_xy`).
#[derive(Clone, Copy, PartialEq)]
enum AfKind {
    NikonArea,
    CanonFlexiZone,
}

/// Nikon `changeafarea` coordinates: fractions of the live-view frame the worker last decoded,
/// in that frame's pixels ("WxH" text for the widget).
fn nikon_af_xy(fx: f32, fy: f32, frame_w: u32, frame_h: u32) -> (u32, u32) {
    let x = (fx.clamp(0.0, 1.0) * frame_w.max(1) as f32).round() as u32;
    let y = (fy.clamp(0.0, 1.0) * frame_h.max(1) as f32).round() as u32;
    (x, y)
}

/// Canon FlexiZone (`eoszoomposition`) coordinates: abstract units, 1..=3900 by 1..=2500 on the
/// bodies that report the range (others accept a similar span and clamp or ignore past their
/// own — the setting is best-effort there, which the status line says when it was applied).
fn canon_af_xy(fx: f32, fy: f32) -> (u32, u32) {
    const MAX_X: f32 = 3900.0;
    const MAX_Y: f32 = 2500.0;
    let x = (1.0 + fx.clamp(0.0, 1.0) * (MAX_X - 1.0)).round() as u32;
    let y = (1.0 + fy.clamp(0.0, 1.0) * (MAX_Y - 1.0)).round() as u32;
    (x.min(3900), y.min(2500))
}

/// Undo `present_live_frame`'s view transforms on a displayed fraction: flips first (they are
/// applied last), then the quarter turns (`raster::rotate_quarter`: q=1 maps (u,v) to
/// (1-v, u)), then the digital-zoom crop window (centred, `live_pan` fractions, clamped as
/// `crop_pixels` clamps it). The result is a fraction of the camera's own frame.
fn displayed_to_camera(u: f32, v: f32, flip_h: bool, flip_v: bool, rot: i32, zoom: f32, pan: (f32, f32)) -> (f32, f32) {
    let (mut cu, mut cv) = (u, v);
    if flip_v {
        cv = 1.0 - cv;
    }
    if flip_h {
        cu = 1.0 - cu;
    }
    match rot.rem_euclid(4) {
        1 => {
            let (a, b) = (cv, 1.0 - cu);
            cu = a;
            cv = b;
        }
        2 => {
            cu = 1.0 - cu;
            cv = 1.0 - cv;
        }
        3 => {
            let (a, b) = (1.0 - cv, cu);
            cu = a;
            cv = b;
        }
        _ => {}
    }
    if zoom > 1.01 {
        let span = 1.0 / zoom;
        let lim = (1.0 - span).max(0.0);
        let x0 = ((1.0 - span) / 2.0 + pan.0).clamp(0.0, lim);
        let y0 = ((1.0 - span) / 2.0 + pan.1).clamp(0.0, lim);
        cu = x0 + cu * span;
        cv = y0 + cv * span;
    }
    (cu.clamp(0.0, 1.0), cv.clamp(0.0, 1.0))
}

/// Pull every complete JPEG (SOI..EOI) out of a `--capture-movie --stdout` stream buffer:
/// bytes before the first SOI are dropped (progress text), a trailing half-marker is kept for
/// the next read. Entropy data cannot hold a raw FF D8 / FF D9 (0xFF bytes are stuffed), so
/// marker splitting is safe here.
fn drain_jpegs(buf: &mut Vec<u8>, out: &mut Vec<Vec<u8>>) {
    fn find2(hay: &[u8]) -> Option<usize> {
        hay.windows(2).position(|w| w == [0xFF, 0xD8])
    }
    fn find2e(hay: &[u8]) -> Option<usize> {
        hay.windows(2).position(|w| w == [0xFF, 0xD9])
    }
    loop {
        let Some(soi) = find2(buf) else {
            // No frame start: keep only a trailing 0xFF (a marker split across reads).
            let keep = buf.last() == Some(&0xFF);
            let last = if keep { buf[buf.len() - 1] } else { 0 };
            buf.clear();
            if keep {
                buf.push(last);
            }
            return;
        };
        let Some(eoi) = find2e(&buf[soi + 2..]) else {
            if soi > 0 {
                buf.drain(..soi);
            }
            return;
        };
        let end = soi + 2 + eoi + 2;
        out.push(buf[soi..end].to_vec());
        buf.drain(..end);
    }
}

/// Pick the manual-focus-drive choice for a step (-2 big in, -1 small in, +1 small out, +2 big out)
/// by what the choice names say (near/far, big/small); falls back to the middle of the list.
fn pick_focus_choice(choices: &[String], step: i32) -> Option<String> {
    if choices.is_empty() {
        return None;
    }
    let want_dir = step.signum();
    let want_size = if step.abs() >= 2 { 2 } else { 0 };
    let score = |c: &str| -> (i32, i32) {
        let l = c.to_lowercase();
        let dir = if l.contains("far") || l.contains("out") {
            1
        } else if l.contains("near") || l.contains("close") || l.contains("in") {
            -1
        } else {
            0
        };
        let size = if l.contains("big") || l.contains("large") || l.contains('3') {
            2
        } else if l.contains("small") || l.contains('1') {
            0
        } else {
            1
        };
        (dir, size)
    };
    choices
        .iter()
        .min_by_key(|c| {
            let (d, s) = score(c);
            (d - want_dir).abs() * 10 + (s - want_size).abs()
        })
        .cloned()
}

/// The gphoto2 worker thread: the only place that talks to the camera through libgphoto2, one
/// command at a time (live preview frames between commands while live view is on). Full-size
/// captures land in fresh temp sub-folders and are reported back as files for the importer to
/// deliver (and then delete).
fn gphoto_worker(exe: PathBuf, root: Option<PathBuf>, port: Arc<std::sync::Mutex<Option<String>>>, rec_stop: Arc<AtomicBool>, rx: mpsc::Receiver<GpCmd>, tx: mpsc::Sender<Msg>, wake: Arc<dyn Fn() + Send + Sync>) {
    let tmp = std::env::temp_dir().join(format!("nuviewer-live-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&tmp);
    let run = |args: &[&str], dir: Option<&Path>| -> Option<String> {
        let p = port.lock().ok().and_then(|g| g.clone());
        let mut all: Vec<String> = Vec::new();
        if let Some(p) = p {
            all.push("--port".to_string());
            all.push(p);
        }
        all.extend(args.iter().map(|s| s.to_string()));
        let refs: Vec<&str> = all.iter().map(|s| s.as_str()).collect();
        let o = App::gphoto2_cmd(&exe, &root, &refs, dir).output().ok()?;
        Some(String::from_utf8_lossy(&o.stdout).into_owned() + &String::from_utf8_lossy(&o.stderr))
    };
    let note = |s: &str| {
        let s = s.trim();
        if !s.is_empty() {
            let _ = tx.send(Msg::GpNote(s.to_string()));
            wake();
        }
    };
    // A note carrying its NV error code (see `nv_codecs::errors`): the status bar shows it as-is.
    let note_at = |code: u16, s: &str| {
        let s = s.trim();
        if !s.is_empty() {
            let _ = tx.send(Msg::GpNote(nv_codecs::errors::tag(code, s)));
            wake();
        }
    };
    let first_line = |s: &str| s.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim().to_string();
    let failed = |out: &str| out.contains("ERROR") || out.contains("*** Error");
    let mut live = false;
    let mut focus_choices: Vec<String> = Vec::new();
    // The AF-point kind this body (port) was probed to have, and the size of the last live
    // frame decoded (Nikon's AF coordinates are in that frame's pixels).
    let mut af_probe: Option<(Option<String>, Option<AfKind>)> = None;
    let mut last_frame: (u32, u32) = (0, 0);
    loop {
        let cmd = if live {
            rx.recv_timeout(std::time::Duration::from_millis(120)).ok()
        } else {
            match rx.recv() {
                Ok(c) => Some(c),
                Err(_) => break,
            }
        };
        match cmd {
            Some(GpCmd::Quit) => break,
            Some(GpCmd::Live(on)) => {
                let arg = format!("/main/actions/viewfinder={}", if on { 1 } else { 0 });
                let out = run(&["--set-config", &arg], None).unwrap_or_default();
                if on && failed(&out) {
                    note_at(9004, &first_line(&out));
                } else {
                    live = on;
                }
            }
            Some(GpCmd::FocusStep(step)) => {
                if focus_choices.is_empty() {
                    if let Some(out) = run(&["--get-config", "/main/actions/manualfocusdrive"], None) {
                        focus_choices = parse_gp_config(&out).1;
                    }
                }
                match pick_focus_choice(&focus_choices, step) {
                    Some(choice) => {
                        let arg = format!("/main/actions/manualfocusdrive={choice}");
                        let out = run(&["--set-config", &arg], None).unwrap_or_default();
                        if failed(&out) {
                            note_at(9004, &first_line(&out));
                        }
                    }
                    None => note_at(9006, nv_text::t("importer.focus_none")),
                }
            }
            Some(GpCmd::AutoFocus) => {
                let out = run(&["--set-config", "/main/actions/autofocusdrive=1"], None).unwrap_or_default();
                if failed(&out) {
                    note_at(9004, &first_line(&out));
                }
            }
            Some(GpCmd::SpotAf(fx, fy)) => {
                // Probe (once per body/port) whether this body exposes an AF-point setting in
                // libgphoto2: Nikon `changeafarea`, Canon FlexiZone `eoszoomposition`. Only a
                // body that actually offers one gets its point set; anything else honestly
                // focuses the centre instead of pretending the click landed.
                let cur_port = port.lock().ok().and_then(|g| g.clone());
                let kind = match &af_probe {
                    Some((p, k)) if *p == cur_port => *k,
                    _ => {
                        let present = |key: &str| run(&["--get-config", key], None).is_some_and(|o| !failed(&o) && o.contains("Current:"));
                        let k = if present("/main/actions/changeafarea") {
                            Some(AfKind::NikonArea)
                        } else if present("/main/actions/eoszoomposition") {
                            Some(AfKind::CanonFlexiZone)
                        } else {
                            None
                        };
                        af_probe = Some((cur_port, k));
                        k
                    }
                };
                let mut spot_set = false;
                match kind {
                    Some(AfKind::NikonArea) => {
                        let (x, y) = nikon_af_xy(fx, fy, last_frame.0, last_frame.1);
                        let arg = format!("/main/actions/changeafarea={x}x{y}");
                        let out = run(&["--set-config", &arg], None).unwrap_or_default();
                        if failed(&out) {
                            note_at(9004, &first_line(&out));
                        } else {
                            spot_set = true;
                        }
                    }
                    Some(AfKind::CanonFlexiZone) => {
                        let _ = run(&["--set-config", "/main/actions/cancelautofocus=1"], None);
                        let (x, y) = canon_af_xy(fx, fy);
                        let arg = format!("/main/actions/eoszoomposition={x},{y}");
                        let out = run(&["--set-config", &arg], None).unwrap_or_default();
                        if failed(&out) {
                            note_at(9004, &first_line(&out));
                        } else {
                            spot_set = true;
                        }
                    }
                    None => {}
                }
                let out = run(&["--set-config", "/main/actions/autofocusdrive=1"], None).unwrap_or_default();
                if failed(&out) {
                    note_at(9004, &first_line(&out));
                } else if spot_set {
                    note(nv_text::t("importer.spotaf_set"));
                } else if kind.is_none() {
                    note_at(9005, nv_text::t("importer.spotaf_centre"));
                }
            }
            Some(GpCmd::Shoot { burst, delay_ms, bracket, dest }) => {
                // Card/Both: ask the body to capture onto its card when it offers the choice
                // (best-effort — the widget and its labels vary by brand).
                if dest != importer::CaptureSaveTo::Host {
                    let _ = run(&["--set-config", "/main/capturesettings/capturetarget=Card"], None);
                }
                let cap_args = importer::gphoto2_capture_args(dest);
                let mut files: Vec<PathBuf> = Vec::new();
                let mut last_ok = true;
                let shoot_one = |idx: u32, files: &mut Vec<PathBuf>| -> bool {
                    let sub = tmp.join(format!("shoot{idx}"));
                    let _ = std::fs::create_dir_all(&sub);
                    if let Ok(rd) = std::fs::read_dir(&sub) {
                        for e in rd.flatten() {
                            let _ = std::fs::remove_file(e.path());
                        }
                    }
                    let out = run(&cap_args, Some(&sub)).unwrap_or_default();
                    let before = files.len();
                    if let Ok(rd) = std::fs::read_dir(&sub) {
                        for e in rd.flatten().map(|e| e.path()).filter(|p| p.is_file()) {
                            files.push(e);
                        }
                    }
                    !failed(&out) && (dest == importer::CaptureSaveTo::Card || files.len() > before)
                };
                let get_cfg = |key: &str| -> (String, Vec<String>) {
                    match run(&["--get-config", key], None) {
                        Some(out) => parse_gp_config(&out),
                        None => (String::new(), Vec::new()),
                    }
                };
                let mut bracket_done = false;
                if let Some((count, step10)) = bracket {
                    // Software bracketing by shutter speed (the body's own AEB does not engage
                    // through libgphoto2 on this body, and exposure compensation exposes only
                    // "0"): step the shutter around its current choice in Manual mode.
                    let (ae, _) = get_cfg("/main/capturesettings/autoexposuremode");
                    if ae != "Manual" {
                        note_at(9004, "bracketing needs Manual mode");
                    } else {
                        let (ss_cur, ss_choices) = get_cfg("/main/capturesettings/shutterspeed");
                        if ss_choices.is_empty() {
                            note_at(9004, "shutter speed unavailable");
                        } else {
                            let base = ss_choices.iter().position(|c| c == &ss_cur).unwrap_or(0) as i32;
                            let step_ev = step10 as f32 / 10.0;
                            for i in 0..count {
                                if i == 0 && delay_ms > 0 {
                                    std::thread::sleep(std::time::Duration::from_millis(delay_ms as u64));
                                }
                                let off_steps = ((i as f32 - (count - 1) as f32 / 2.0) * step_ev * 3.0).round() as i32;
                                let tidx = (base + off_steps).clamp(0, ss_choices.len() as i32 - 1) as usize;
                                let arg = format!("/main/capturesettings/shutterspeed={}", ss_choices[tidx]);
                                let _ = run(&["--set-config", &arg], None);
                                last_ok = shoot_one(i, &mut files) && last_ok;
                            }
                            let arg = format!("/main/capturesettings/shutterspeed={ss_cur}");
                            let _ = run(&["--set-config", &arg], None);
                            bracket_done = true;
                        }
                    }
                }
                if !bracket_done {
                    for i in 0..burst.max(1) {
                        if delay_ms > 0 {
                            std::thread::sleep(std::time::Duration::from_millis((if i == 0 { delay_ms } else { delay_ms.min(3000) }) as u64));
                        }
                        last_ok = shoot_one(i, &mut files) && last_ok;
                    }
                }
                files.sort();
                if files.is_empty() {
                    if dest == importer::CaptureSaveTo::Card && last_ok {
                        note(nv_text::t("importer.saved_on_card"));
                    } else {
                        note_at(9004, "capture failed");
                    }
                }
                let _ = tx.send(Msg::GphotoFiles(files));
                wake();
            }
            Some(GpCmd::MovieStart(path)) => {
                // Record the camera's live-view stream: one long-running
                // `gphoto2 --capture-movie --stdout` process (its preview loop in-process, no
                // per-frame respawn), frames decoded here and written to an MP4 with the same
                // Media Foundation sink writer the UVC path uses. This records the preview the
                // body sends over USB — not the body's own movie mode (which needs the camera
                // switched to movie recording and cannot be stopped gracefully through
                // libgphoto2 today). While recording this worker does nothing else; the stop
                // flag is checked between frames.
                use std::io::Read;
                let was_live = live;
                let vf = run(&["--set-config", "/main/actions/viewfinder=1"], None).unwrap_or_default();
                if failed(&vf) {
                    let _ = tx.send(Msg::RecordingFailed(first_line(&vf)));
                    wake();
                } else {
                    // The child's stderr goes to a file (a full pipe could stall it); its first
                    // line explains a failure when no frames arrived.
                    let err_path = tmp.join("movie-stderr.txt");
                    let err_file = std::fs::File::create(&err_path).ok();
                    let mut cmd = {
                        let p = port.lock().ok().and_then(|g| g.clone());
                        let mut all: Vec<String> = Vec::new();
                        if let Some(p) = p {
                            all.push("--port".to_string());
                            all.push(p);
                        }
                        all.push("--capture-movie".to_string());
                        all.push("--stdout".to_string());
                        let refs: Vec<&str> = all.iter().map(|s| s.as_str()).collect();
                        App::gphoto2_cmd(&exe, &root, &refs, Some(&tmp))
                    };
                    cmd.stdout(std::process::Stdio::piped()).stderr(err_file.map(std::process::Stdio::from).unwrap_or(std::process::Stdio::null()));
                    match cmd.spawn() {
                        Err(e) => {
                            let _ = tx.send(Msg::RecordingFailed(e.to_string()));
                            wake();
                        }
                        Ok(mut child) => {
                            let mut stdout = child.stdout.take().expect("stdout piped");
                            use windows::Win32::Media::MediaFoundation::{MFShutdown, MFStartup};
                            unsafe {
                                let _ = MFStartup(0x0002_0070, 0);
                            }
                            let mut writer: Option<(windows::Win32::Media::MediaFoundation::IMFSinkWriter, u32)> = None;
                            let mut dims: (u32, u32) = (0, 0);
                            let mut frames: u64 = 0;
                            let mut started: Option<std::time::Instant> = None;
                            let mut last_pts: i64 = 0;
                            let mut write_err: Option<String> = None;
                            let mut read_err: Option<String> = None;
                            let mut buf: Vec<u8> = Vec::new();
                            let mut chunk = [0u8; 32 * 1024];
                            'rec: loop {
                                if rec_stop.load(Ordering::Relaxed) {
                                    break;
                                }
                                match stdout.read(&mut chunk) {
                                    Ok(0) => break,
                                    Ok(n) => buf.extend_from_slice(&chunk[..n]),
                                    Err(e) => {
                                        read_err = Some(e.to_string());
                                        break;
                                    }
                                }
                                if buf.len() > 16 * 1024 * 1024 {
                                    buf.clear();
                                }
                                let mut jpegs: Vec<Vec<u8>> = Vec::new();
                                drain_jpegs(&mut buf, &mut jpegs);
                                for jpg in &jpegs {
                                    let Some(img) = nv_codecs::decode_bytes_hint(jpg, "jpg").ok().map(|i| i.finish_for_cpu()) else { continue };
                                    last_frame = (img.width, img.height);
                                    let preview = nv_codecs::Image::new(img.width, img.height, img.rgba.clone());
                                    if tx.send(Msg::GphotoFrame(preview)).is_err() {
                                        break 'rec;
                                    }
                                    wake();
                                    if write_err.is_some() {
                                        continue;
                                    }
                                    if writer.is_none() {
                                        let rec_img = rec_even_frame(&img, 1280);
                                        match rec_start_writer(&path.display().to_string(), &rec_img) {
                                            Ok(w) => {
                                                dims = (rec_img.width, rec_img.height);
                                                writer = Some(w);
                                            }
                                            Err(e) => write_err = Some(e),
                                        }
                                    }
                                    if let Some((wtr, stream)) = &writer {
                                        let rec_img = rec_even_frame(&img, 1280);
                                        let now = std::time::Instant::now();
                                        let first = *started.get_or_insert(now);
                                        let pts = (now.duration_since(first).as_nanos() / 100) as i64;
                                        let dur = (pts - last_pts).max(1);
                                        last_pts = pts;
                                        if let Err(e) = rec_write_frame(wtr, *stream, &rec_img, pts, dur) {
                                            write_err = Some(e);
                                        }
                                        frames += 1;
                                    }
                                }
                                if rec_stop.load(Ordering::Relaxed) {
                                    break;
                                }
                            }
                            let _ = child.kill();
                            let _ = child.wait();
                            if let Some((wtr, _)) = writer.take() {
                                unsafe {
                                    let _ = wtr.Finalize();
                                }
                            }
                            unsafe {
                                let _ = MFShutdown();
                            }
                            if !was_live {
                                let _ = run(&["--set-config", "/main/actions/viewfinder=0"], None);
                            }
                            if let Some(e) = write_err {
                                let _ = tx.send(Msg::RecordingFailed(e));
                            } else if frames > 0 {
                                let _ = tx.send(Msg::RecordingDone(path.clone(), dims.0, dims.1));
                            } else {
                                let from_file = std::fs::read_to_string(&err_path).ok().and_then(|s| s.lines().find(|l| !l.trim().is_empty()).map(|l| l.trim().to_string())).filter(|s| !s.is_empty());
                                let msg = read_err.or(from_file).unwrap_or_else(|| nv_text::t("importer.movie_no_frames").to_string());
                                let _ = tx.send(Msg::RecordingFailed(msg));
                            }
                            wake();
                        }
                    }
                }
            }
            Some(GpCmd::SetConfig(k, v)) => {
                let arg = format!("{k}={v}");
                let out = run(&["--set-config", &arg], None).unwrap_or_default();
                if failed(&out) {
                    note_at(9004, &first_line(&out));
                }
                if let Some(out2) = run(&["--get-config", &k], None) {
                    let (cur, choices) = parse_gp_config(&out2);
                    let _ = tx.send(Msg::GphotoConfig { key: k, current: cur, choices });
                    wake();
                }
            }
            Some(GpCmd::GetConfig(k)) => {
                if let Some(out) = run(&["--get-config", &k], None) {
                    let (cur, choices) = parse_gp_config(&out);
                    let _ = tx.send(Msg::GphotoConfig { key: k, current: cur, choices });
                    wake();
                }
            }
            None => {}
        }
        if live {
            // gphoto2 saves a preview capture as thumb_<name>.
            let frame_tmp = tmp.join("thumb_frame.tmp.jpg");
            let _ = std::fs::remove_file(&frame_tmp);
            let _ = std::fs::remove_file(tmp.join("frame.tmp.jpg"));
            if run(&["--capture-preview", "--filename=frame.tmp.jpg"], Some(&tmp)).is_some() {
                if let Ok(img) = nv_codecs::decode_file_first_frame(&frame_tmp) {
                    last_frame = (img.width, img.height);
                    if tx.send(Msg::GphotoFrame(img)).is_ok() {
                        wake();
                    }
                }
            }
        }
    }
    let _ = std::fs::remove_dir_all(&tmp);
}

fn uvc_enumerate_names() -> Vec<String> {
    use windows::Win32::Media::MediaFoundation::*;
    let mut names = Vec::new();
    unsafe {
        if MFStartup(0x0002_0070, 0).is_err() {
            return names;
        }
        if let Ok(attr) = uvc_vidcap_attributes() {
            let mut devices: *mut Option<IMFActivate> = std::ptr::null_mut();
            let mut count: u32 = 0;
            if MFEnumDeviceSources(Some(&attr), &mut devices, &mut count).is_ok() && !devices.is_null() {
                for i in 0..count as usize {
                    let opt = std::ptr::read(devices.add(i));
                    if let Some(act) = opt {
                        let mut pw = windows::core::PWSTR::null();
                        let mut len: u32 = 0;
                        if act.GetAllocatedString(&MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME, &mut pw, &mut len).is_ok() {
                            let name = pw.to_string().unwrap_or_default();
                            if !name.is_empty() {
                                names.push(name);
                            }
                        }
                    }
                }
                windows::Win32::System::Com::CoTaskMemFree(Some(devices as *const _));
            }
        }
        let _ = MFShutdown();
    }
    names
}

fn uvc_vidcap_attributes() -> Result<windows::Win32::Media::MediaFoundation::IMFAttributes, String> {
    use windows::Win32::Media::MediaFoundation::*;
    unsafe {
        let mut attr: Option<IMFAttributes> = None;
        MFCreateAttributes(&mut attr, 1).map_err(|e| e.to_string())?;
        let attr = attr.ok_or_else(|| "no attributes".to_string())?;
        attr.SetGUID(&MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_CATEGORY, &CLSID_VideoInputDeviceCategory)
            .map_err(|e| e.to_string())?;
        Ok(attr)
    }
}

fn uvc_activate_at(index: usize) -> Option<windows::Win32::Media::MediaFoundation::IMFActivate> {
    use windows::Win32::Media::MediaFoundation::*;
    unsafe {
        let attr = uvc_vidcap_attributes().ok()?;
        let mut devices: *mut Option<IMFActivate> = std::ptr::null_mut();
        let mut count: u32 = 0;
        if MFEnumDeviceSources(Some(&attr), &mut devices, &mut count).is_err() || devices.is_null() || count == 0 {
            return None;
        }
        let mut picked = None;
        for i in 0..count as usize {
            let opt = std::ptr::read(devices.add(i));
            if i == index {
                picked = opt;
            }
        }
        windows::Win32::System::Com::CoTaskMemFree(Some(devices as *const _));
        picked
    }
}

/// One RGB32 frame (top-down rows by `stride`, negative = bottom-up) to an upright RGBA `Image`.
fn uvc_convert_rgb32(ptr: *const u8, len: usize, w: u32, h: u32, stride: i32) -> Option<nv_codecs::Image> {
    if w == 0 || h == 0 || w > 8192 || h > 8192 {
        return None;
    }
    let (w, h) = (w as usize, h as usize);
    let ast = stride.unsigned_abs() as usize;
    if ast < w * 4 {
        return None;
    }
    let buf = unsafe { std::slice::from_raw_parts(ptr, len) };
    let mut rgba = vec![255u8; w * h * 4];
    for row in 0..h {
        let srow = if stride < 0 { h - 1 - row } else { row };
        let start = srow * ast;
        let src = buf.get(start..start + w * 4)?;
        let dst = &mut rgba[row * w * 4..(row + 1) * w * 4];
        for (d, s) in dst.chunks_exact_mut(4).zip(src.chunks_exact(4)) {
            d[0] = s[2];
            d[1] = s[1];
            d[2] = s[0];
            d[3] = 255;
        }
    }
    Some(nv_codecs::Image::new(w as u32, h as u32, rgba))
}

/// A frame shrunk to at most `max_edge` with both sides even (what H.264 encoders accept).
fn rec_even_frame(img: &nv_codecs::Image, max_edge: u32) -> nv_codecs::Image {
    let mut out = nv_codecs::downscale(img, max_edge);
    while (out.width % 2 == 1 || out.height % 2 == 1) && out.width.max(out.height) > 2 {
        let e = out.width.max(out.height) - 1;
        out = nv_codecs::downscale(img, e);
    }
    out
}

/// Open an MP4 sink writer for `path` at this frame's (even) size: H.264 out, RGB32 in.
fn rec_start_writer(path: &str, rec_img: &nv_codecs::Image) -> Result<(windows::Win32::Media::MediaFoundation::IMFSinkWriter, u32), String> {
    use windows::Win32::Media::MediaFoundation::*;
    unsafe {
        let (w, h) = (rec_img.width, rec_img.height);
        let packed = ((w as u64) << 32) | h as u64;
        let rate: u64 = (30u64 << 32) | 1;
        let out = MFCreateMediaType().map_err(|e| e.to_string())?;
        out.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video).map_err(|e| e.to_string())?;
        out.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264).map_err(|e| e.to_string())?;
        out.SetUINT64(&MF_MT_FRAME_SIZE, packed).map_err(|e| e.to_string())?;
        out.SetUINT64(&MF_MT_FRAME_RATE, rate).map_err(|e| e.to_string())?;
        out.SetUINT32(&MF_MT_AVG_BITRATE, 6_000_000).map_err(|e| e.to_string())?;
        out.SetUINT32(&MF_MT_INTERLACE_MODE, 2).map_err(|e| e.to_string())?;
        let url = windows::core::HSTRING::from(path);
        let writer = MFCreateSinkWriterFromURL(&url, None::<&IMFByteStream>, None::<&IMFAttributes>).map_err(|e| e.to_string())?;
        let stream = writer.AddStream(&out).map_err(|e| e.to_string())?;
        let in_type = MFCreateMediaType().map_err(|e| e.to_string())?;
        in_type.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video).map_err(|e| e.to_string())?;
        in_type.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32).map_err(|e| e.to_string())?;
        in_type.SetUINT64(&MF_MT_FRAME_SIZE, packed).map_err(|e| e.to_string())?;
        in_type.SetUINT64(&MF_MT_FRAME_RATE, rate).map_err(|e| e.to_string())?;
        in_type.SetUINT32(&MF_MT_DEFAULT_STRIDE, w.saturating_mul(4)).map_err(|e| e.to_string())?;
        in_type.SetUINT32(&MF_MT_INTERLACE_MODE, 2).map_err(|e| e.to_string())?;
        writer.SetInputMediaType(stream, &in_type, None::<&IMFAttributes>).map_err(|e| e.to_string())?;
        // Without BeginWriting every WriteSample fails with MF_E_INVALIDREQUEST (0xC00D36B2) —
        // the missing step that kept every recording empty.
        writer.BeginWriting().map_err(|e| e.to_string())?;
        Ok((writer, stream))
    }
}

/// One recording sample: the frame as BGRA (the RGB32 the encoder was told to expect).
fn rec_write_frame(writer: &windows::Win32::Media::MediaFoundation::IMFSinkWriter, stream: u32, img: &nv_codecs::Image, pts: i64, dur: i64) -> Result<(), String> {
    use windows::Win32::Media::MediaFoundation::*;
    unsafe {
        let len = (img.width as usize * img.height as usize * 4) as u32;
        let sample = MFCreateSample().map_err(|e| e.to_string())?;
        let buf = MFCreateMemoryBuffer(len).map_err(|e| e.to_string())?;
        let mut ptr: *mut u8 = std::ptr::null_mut();
        let mut maxlen: u32 = 0;
        let mut curlen: u32 = 0;
        buf.Lock(&mut ptr, Some(&mut maxlen), Some(&mut curlen)).map_err(|e| e.to_string())?;
        if !ptr.is_null() && (maxlen as usize) >= img.rgba.len() {
            let dst = std::slice::from_raw_parts_mut(ptr, img.rgba.len());
            for (d, s) in dst.chunks_exact_mut(4).zip(img.rgba.chunks_exact(4)) {
                d[0] = s[2];
                d[1] = s[1];
                d[2] = s[0];
                d[3] = 255;
            }
        }
        let _ = buf.Unlock();
        buf.SetCurrentLength(len).map_err(|e| e.to_string())?;
        sample.AddBuffer(&buf).map_err(|e| e.to_string())?;
        sample.SetSampleTime(pts).map_err(|e| e.to_string())?;
        sample.SetSampleDuration(dur).map_err(|e| e.to_string())?;
        writer.WriteSample(stream, &sample).map_err(|e| e.to_string())
    }
}

/// The capture thread: open the first video capture device, ask its source reader for RGB32,
/// keep the latest frame for the shutter in `latest`, and post shrunk frames at about 15 fps.
fn uvc_capture_loop(tx: mpsc::Sender<Msg>, wake: Arc<dyn Fn() + Send + Sync>, latest: Arc<std::sync::Mutex<Option<Shot>>>, stop: Arc<AtomicBool>, index: usize, focus: Arc<std::sync::Mutex<FocusShared>>, rec: Arc<std::sync::Mutex<RecShared>>) {
    use windows::Win32::Media::MediaFoundation::*;
    unsafe {
        if MFStartup(0x0002_0070, 0).is_err() {
            return;
        }
        let _ = uvc_capture_inner(&tx, &wake, &latest, &stop, index, &focus, &rec);
        let _ = MFShutdown();
    }
}

fn uvc_capture_inner(tx: &mpsc::Sender<Msg>, wake: &Arc<dyn Fn() + Send + Sync>, latest: &Arc<std::sync::Mutex<Option<Shot>>>, stop: &Arc<AtomicBool>, index: usize, focus: &Arc<std::sync::Mutex<FocusShared>>, rec: &Arc<std::sync::Mutex<RecShared>>) -> Result<(), String> {
    use windows::Win32::Media::MediaFoundation::*;
    unsafe {
        let activate = uvc_activate_at(index).ok_or_else(|| "no capture device".to_string())?;
        let source: IMFMediaSource = activate.ActivateObject().map_err(|e| e.to_string())?;
        // Manual focus, when the device exposes it (IAMCameraControl on the source object);
        // anything less than a reported manual range leaves the Focus card's buttons dimmed.
        const FOCUS_PROP: i32 = 6; // CameraControl_Focus
        const FLAG_MANUAL: i32 = 2;
        let focus_cc: Option<windows::Win32::Media::DirectShow::IAMCameraControl> = {
            use windows::core::Interface;
            source.cast::<windows::Win32::Media::DirectShow::IAMCameraControl>().ok()
        };
        if let Some(cc) = &focus_cc {
            let (mut mn, mut mx, mut st, mut def, mut caps) = (0i32, 0i32, 0i32, 0i32, 0i32);
            if cc.GetRange(FOCUS_PROP, &mut mn, &mut mx, &mut st, &mut def, &mut caps).is_ok() && caps & FLAG_MANUAL != 0 && mx > mn {
                if let Ok(mut g) = focus.lock() {
                    g.supported = true;
                    g.min = mn;
                    g.max = mx;
                    g.step = if st == 0 { 1 } else { st };
                }
            }
        }
        let mut rattr: Option<IMFAttributes> = None;
        MFCreateAttributes(&mut rattr, 0).map_err(|e| e.to_string())?;
        let reader = MFCreateSourceReaderFromMediaSource(&source, rattr.as_ref()).map_err(|e| e.to_string())?;
        // Native format's frame size, then ask the reader to deliver RGB32 of that size.
        let native = reader.GetNativeMediaType(0, 0).map_err(|e| e.to_string())?;
        let packed = native.GetUINT64(&MF_MT_FRAME_SIZE).map_err(|e| e.to_string())?;
        let (w, h) = ((packed >> 32) as u32, (packed & 0xFFFF_FFFF) as u32);
        if w == 0 || h == 0 {
            return Err("device reported no frame size".to_string());
        }
        let out = MFCreateMediaType().map_err(|e| e.to_string())?;
        out.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video).map_err(|e| e.to_string())?;
        out.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32).map_err(|e| e.to_string())?;
        out.SetUINT64(&MF_MT_FRAME_SIZE, packed).map_err(|e| e.to_string())?;
        if let Ok(rate) = native.GetUINT64(&MF_MT_FRAME_RATE) {
            let _ = out.SetUINT64(&MF_MT_FRAME_RATE, rate);
        }
        let _ = out.SetUINT32(&MF_MT_INTERLACE_MODE, 2);
        reader.SetStreamSelection(0, true).map_err(|e| e.to_string())?;
        reader.SetCurrentMediaType(0, None, &out).map_err(|e| e.to_string())?;
        let cur = reader.GetCurrentMediaType(0).map_err(|e| e.to_string())?;
        let packed2 = cur.GetUINT64(&MF_MT_FRAME_SIZE).unwrap_or(packed);
        let (w, h) = ((packed2 >> 32) as u32, (packed2 & 0xFFFF_FFFF) as u32);
        if w == 0 || h == 0 {
            return Err("no usable frame size".to_string());
        }
        let stride = cur.GetUINT32(&MF_MT_DEFAULT_STRIDE).map(|v| v as i32).unwrap_or((w as i32).saturating_mul(4));
        let stride = if stride == 0 { (w as i32).saturating_mul(4) } else { stride };
        let mut last_sent = std::time::Instant::now() - std::time::Duration::from_millis(100);
        // Recording state owned by this thread (the sink writer is not shared).
        let mut rec_writer: Option<(IMFSinkWriter, u32)> = None;
        let mut rec_path: Option<String> = None;
        let mut rec_dims: (u32, u32) = (0, 0);
        let mut rec_first_ts: Option<i64> = None;
        let mut rec_frame_no: i64 = 0;
        let mut rec_failed = false;
        while !stop.load(Ordering::Relaxed) {
            let mut sample: Option<IMFSample> = None;
            let mut stream_idx: u32 = 0;
            let mut flags: u32 = 0;
            let mut ts: i64 = 0;
            match reader.ReadSample(0, 0, Some(&mut stream_idx), Some(&mut flags), Some(&mut ts), Some(&mut sample)) {
                Ok(()) => {}
                Err(_) => {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                    continue;
                }
            }
            let Some(sample) = sample else {
                std::thread::sleep(std::time::Duration::from_millis(2));
                continue;
            };
            // A focus nudge from the Focus card buttons, applied between frames.
            {
                let (delta, mn, mx, st) = focus.lock().map(|g| (g.delta, g.min, g.max, g.step)).unwrap_or((0, 0, 0, 1));
                if delta != 0 {
                    if let Some(cc) = &focus_cc {
                        let (mut val, mut fl) = (0i32, 0i32);
                        if cc.Get(FOCUS_PROP, &mut val, &mut fl).is_ok() {
                            let new = focus_relative(val, delta, st, mn, mx);
                            let _ = cc.Set(FOCUS_PROP, new, FLAG_MANUAL);
                        }
                    }
                    if let Ok(mut g) = focus.lock() {
                        g.delta = 0;
                    }
                }
            }
            let Ok(buf) = sample.ConvertToContiguousBuffer() else { continue };
            let mut ptr: *mut u8 = std::ptr::null_mut();
            let mut maxlen: u32 = 0;
            let mut curlen: u32 = 0;
            if buf.Lock(&mut ptr, Some(&mut maxlen), Some(&mut curlen)).is_err() || ptr.is_null() {
                continue;
            }
            let img = uvc_convert_rgb32(ptr, curlen as usize, w, h, stride);
            let _ = buf.Unlock();
            let Some(img) = img else { continue };
            {
                let store = nv_codecs::downscale(&img, 1920);
                if let Ok(mut g) = latest.lock() {
                    *g = Some(Shot { width: store.width, height: store.height, rgba: store.rgba });
                }
            }
            // Recording: start when asked, write every frame, finalise when asked to stop.
            {
                let (want, want_path) = rec.lock().map(|g| (g.wanted, g.path.clone())).unwrap_or((false, None));
                if want && rec_writer.is_none() && !rec_failed {
                    if let Some(path) = want_path {
                        let rec_img = rec_even_frame(&img, 1280);
                        match rec_start_writer(&path, &rec_img) {
                            Ok((wtr, stream)) => {
                                rec_dims = (rec_img.width, rec_img.height);
                                rec_writer = Some((wtr, stream));
                                rec_path = Some(path);
                                rec_first_ts = None;
                                rec_frame_no = 0;
                            }
                            Err(e) => {
                                rec_failed = true;
                                if let Ok(mut g) = rec.lock() {
                                    g.wanted = false;
                                }
                                let _ = tx.send(Msg::RecordingFailed(e));
                                wake();
                            }
                        }
                    }
                }
                if !want && rec_writer.is_some() {
                    if let Some((wtr, _)) = rec_writer.take() {
                        let _ = wtr.Finalize();
                    }
                    if let Some(p) = rec_path.take() {
                        let _ = tx.send(Msg::RecordingDone(PathBuf::from(p), rec_dims.0, rec_dims.1));
                        wake();
                    }
                    rec_failed = false;
                }
                if let Some((wtr, stream)) = &rec_writer {
                    let rec_img = rec_even_frame(&img, 1280);
                    let first = *rec_first_ts.get_or_insert(ts);
                    let pts = if ts > 0 { (ts - first).max(0) } else { rec_frame_no * 333_333 };
                    rec_frame_no += 1;
                    if let Err(e) = rec_write_frame(wtr, *stream, &rec_img, pts, 333_333) {
                        rec_failed = true;
                        if let Ok(mut g) = rec.lock() {
                            g.wanted = false;
                        }
                        let _ = tx.send(Msg::RecordingFailed(e));
                        wake();
                        if let Some((w, _)) = rec_writer.take() {
                            let _ = w.Finalize();
                        }
                        rec_path = None;
                    }
                }
            }
            if last_sent.elapsed() >= std::time::Duration::from_millis(66) {
                last_sent = std::time::Instant::now();
                let small = nv_codecs::downscale(&img, 1280);
                if tx.send(Msg::UvcFrame(small)).is_err() {
                    break;
                }
                wake();
            }
        }
        // Stream ending while recording: finalise the file so it is not left corrupt.
        if let Some((wtr, _)) = rec_writer.take() {
            let _ = wtr.Finalize();
            if let Some(p) = rec_path.take() {
                let _ = tx.send(Msg::RecordingDone(PathBuf::from(p), rec_dims.0, rec_dims.1));
                wake();
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod uvc_tests {
    use super::{canon_af_xy, displayed_to_camera, drain_jpegs, focus_relative, guide_segments, nikon_af_xy, parse_cam_props, rec_start_writer, rec_write_frame, Guide, uvc_convert_rgb32};

    #[test]
    fn rgb32_top_down_swaps_to_rgba_with_opaque_alpha() {
        // 2x2 BGRA rows, stride 8: [blue, green] / [red, white] in BGRA byte order.
        let buf: [u8; 16] = [255, 0, 0, 0, 0, 255, 0, 128, 0, 0, 255, 0, 255, 255, 255, 9];
        let img = uvc_convert_rgb32(buf.as_ptr(), buf.len(), 2, 2, 8).expect("frame");
        assert_eq!((img.width, img.height), (2, 2));
        assert_eq!(&img.rgba[0..4], &[0, 0, 255, 255]); // BGRA blue -> RGBA blue
        assert_eq!(&img.rgba[4..8], &[0, 255, 0, 255]); // green
        assert_eq!(&img.rgba[8..12], &[255, 0, 0, 255]); // red
        assert_eq!(&img.rgba[12..16], &[255, 255, 255, 255]); // white, alpha forced opaque
    }

    #[test]
    fn rgb32_bottom_up_with_stride_padding_flips_rows() {
        // Negative stride: buffer rows are bottom-up with 2 padding bytes per row.
        let buf: [u8; 20] = [
            0, 0, 255, 0, 255, 255, 255, 0, 77, 77, // bottom row in memory: red, white
            255, 0, 0, 0, 0, 255, 0, 0, 88, 88, // top row in memory: blue, green
        ];
        let img = uvc_convert_rgb32(buf.as_ptr(), buf.len(), 2, 2, -10).expect("frame");
        assert_eq!(&img.rgba[0..4], &[0, 0, 255, 255]); // top row first: blue
        assert_eq!(&img.rgba[8..12], &[255, 0, 0, 255]); // then red
    }

    #[test]
    fn cam_props_map_by_name_device_first() {
        let out = "ISO Speed|400\nExposure Time|1/125\nF-Number|3.2\nWhite Balance|Auto\nCapture Mode|M\nExposure Compensation|+0.3\nCurrent Intent|1\nitem:Format|{B96B3CA9-0728-11D3-9D7B-0000F81EF32E}\nitem:ISO Speed|800\nDocument Handling Select|1\n";
        let v = parse_cam_props(out);
        assert_eq!(v.iso.as_deref(), Some("400")); // device value wins over the item's
        assert_eq!(v.shutter.as_deref(), Some("1/125"));
        assert_eq!(v.aperture.as_deref(), Some("3.2"));
        assert_eq!(v.wb.as_deref(), Some("Auto"));
        assert_eq!(v.mode.as_deref(), Some("M"));
        assert_eq!(v.ev.as_deref(), Some("+0.3"));
        assert_eq!(v.format, None); // no readable format property present (a GUID does not count)
        assert_eq!(parse_cam_props("Format|JPEG\n").format.as_deref(), Some("JPEG"));
    }

    #[test]
    fn cam_props_empty_and_junk_give_nothing() {
        assert!(!parse_cam_props("").any());
        assert!(!parse_cam_props("no separator here\n|=\n").any());
    }

    #[test]
    fn focus_nudge_clamps_to_range() {
        assert_eq!(focus_relative(50, 1, 10, 0, 100), 60);
        assert_eq!(focus_relative(50, -4, 10, 0, 100), 10);
        assert_eq!(focus_relative(95, 4, 10, 0, 100), 100);
        assert_eq!(focus_relative(5, -4, 10, 0, 100), 0);
        assert_eq!(focus_relative(50, 1, 0, 0, 100), 51); // a zero step reported by the device counts as 1
    }

    #[test]
    fn rgb32_short_buffer_is_none() {
        let buf: [u8; 8] = [0; 8];
        assert!(uvc_convert_rgb32(buf.as_ptr(), buf.len(), 2, 2, 8).is_none());
        assert!(uvc_convert_rgb32(buf.as_ptr(), buf.len(), 0, 2, 8).is_none());
    }

    #[test]
    fn af_point_coordinates_scale_and_clamp() {
        assert_eq!(nikon_af_xy(0.0, 0.0, 640, 424), (0, 0));
        assert_eq!(nikon_af_xy(0.5, 0.5, 640, 424), (320, 212));
        assert_eq!(nikon_af_xy(1.0, 1.0, 640, 424), (640, 424));
        assert_eq!(nikon_af_xy(2.0, -1.0, 640, 424), (640, 0)); // clamped into the frame
        assert_eq!(canon_af_xy(0.0, 0.0), (1, 1));
        assert_eq!(canon_af_xy(1.0, 1.0), (3900, 2500));
        let (cx, cy) = canon_af_xy(0.5, 0.5);
        assert!((cx as i32 - 1950).abs() <= 1 && (cy as i32 - 1250).abs() <= 1, "centre maps to the middle of the FlexiZone range: {cx},{cy}");
        assert_eq!(canon_af_xy(3.0, -2.0), (3900, 1));
    }

    #[test]
    fn displayed_fraction_inverts_the_live_view_transforms() {
        let near = |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).abs() < 1e-6 && (a.1 - b.1).abs() < 1e-6;
        // No transform: identity.
        assert!(near(displayed_to_camera(0.25, 0.75, false, false, 0, 1.0, (0.0, 0.0)), (0.25, 0.75)));
        // Flips invert themselves.
        assert!(near(displayed_to_camera(0.25, 0.75, true, false, 0, 1.0, (0.0, 0.0)), (0.75, 0.75)));
        assert!(near(displayed_to_camera(0.25, 0.75, false, true, 0, 1.0, (0.0, 0.0)), (0.25, 0.25)));
        // One quarter turn (rotate_quarter q=1: out(u,v) = src(1-v, u), so back: src = (v, 1-u)).
        assert!(near(displayed_to_camera(0.25, 0.75, false, false, 1, 1.0, (0.0, 0.0)), (0.75, 0.75)));
        assert!(near(displayed_to_camera(0.25, 0.75, false, false, 2, 1.0, (0.0, 0.0)), (0.75, 0.25)));
        assert!(near(displayed_to_camera(0.25, 0.75, false, false, 3, 1.0, (0.0, 0.0)), (0.25, 0.25)));
        assert!(near(displayed_to_camera(0.25, 0.75, false, false, -1, 1.0, (0.0, 0.0)), (0.25, 0.25))); // -1 == 3 turns
        // Digital zoom 2x centred: the middle of the displayed picture is the frame centre,
        // its corners are the crop window's (0.25..0.75).
        assert!(near(displayed_to_camera(0.5, 0.5, false, false, 0, 2.0, (0.0, 0.0)), (0.5, 0.5)));
        assert!(near(displayed_to_camera(0.0, 1.0, false, false, 0, 2.0, (0.0, 0.0)), (0.25, 0.75)));
        // Zoomed and panned fully right: the window hugs the right edge.
        assert!(near(displayed_to_camera(1.0, 0.5, false, false, 0, 2.0, (0.45, 0.0)), (1.0, 0.5)));
    }

    #[test]
    fn mp4_sink_writer_produces_a_file() {
        // The recording path's encoder setup, exercised directly (the UVC and gphoto2 movie
        // recordings both write through it): three frames in, a finalised MP4 out.
        use windows::Win32::Media::MediaFoundation::{MFShutdown, MFStartup};
        let path = std::env::temp_dir().join(format!("nuimporter-writertest-{}.mp4", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let img = nv_codecs::Image::new(64, 48, vec![190u8; 64 * 48 * 4]);
        unsafe {
            assert!(MFStartup(0x0002_0070, 0).is_ok(), "MFStartup");
            let (writer, stream) = rec_start_writer(&path.display().to_string(), &img).expect("sink writer starts");
            for i in 0..3 {
                rec_write_frame(&writer, stream, &img, i * 333_333, 333_333).expect("frame writes");
            }
            let _ = writer.Finalize();
            let _ = MFShutdown();
        }
        let bytes = std::fs::read(&path).expect("mp4 exists");
        assert!(bytes.len() > 100, "mp4 has content ({} bytes)", bytes.len());
        assert_eq!(&bytes[4..8], b"ftyp");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn guides_have_the_lines_they_name_and_flip() {
        let has = |segs: &[(f32, f32, f32, f32)], want: (f32, f32, f32, f32)| {
            segs.iter().any(|s| (s.0 - want.0).abs() < 1e-4 && (s.1 - want.1).abs() < 1e-4 && (s.2 - want.2).abs() < 1e-4 && (s.3 - want.3).abs() < 1e-4)
        };
        // Thirds: four lines at 1/3 and 2/3.
        let t = guide_segments(Guide::Thirds, false, false);
        assert_eq!(t.len(), 4);
        assert!(has(&t, (1.0 / 3.0, 0.0, 1.0 / 3.0, 1.0)) && has(&t, (0.0, 2.0 / 3.0, 1.0, 2.0 / 3.0)));
        // Golden section: lines at the golden ratio positions.
        let g = guide_segments(Guide::Golden, false, false);
        assert!(has(&g, (0.618_034, 0.0, 0.618_034, 1.0)));
        // Center: crosshair through the middle.
        let c = guide_segments(Guide::Center, false, false);
        assert!(has(&c, (0.0, 0.5, 1.0, 0.5)) && has(&c, (0.5, 0.0, 0.5, 1.0)));
        // Diagonal flips its slope with a horizontal flip.
        let d = guide_segments(Guide::Diagonal, false, false);
        assert_eq!(d, vec![(0.0, 0.0, 1.0, 1.0)]);
        let df = guide_segments(Guide::Diagonal, true, false);
        assert_eq!(df, vec![(1.0, 0.0, 0.0, 1.0)]);
        let dfv = guide_segments(Guide::Diagonal, false, true);
        assert_eq!(dfv, vec![(0.0, 1.0, 1.0, 0.0)]);
        // Every guide stays inside the unit square, curves included.
        for guide in Guide::CYCLE {
            for s in guide_segments(guide, false, false) {
                assert!([s.0, s.1, s.2, s.3].iter().all(|v| (-0.001..=1.001).contains(v)), "{guide:?} segment {s:?} escapes");
            }
        }
        // Circle closes on itself; radial has eight spokes; bow has the X plus the midline.
        assert!(guide_segments(Guide::Circle, false, false).len() >= 48);
        assert_eq!(guide_segments(Guide::Radial, false, false).len(), 8);
        assert_eq!(guide_segments(Guide::Bow, false, false).len(), 3);
        assert!(guide_segments(Guide::SShape, false, false).len() >= 40);
        assert!(guide_segments(Guide::GoldenSpiral, false, false).len() > guide_segments(Guide::SpiralSection, false, false).len());
        assert!(guide_segments(Guide::GoldenTriangles, false, false).len() >= 4);
        assert!(guide_segments(Guide::Harmonious, false, false).len() >= 5);
        // The cycle walks every guide and returns to off.
        let mut cur = Guide::Off;
        for _ in 0..Guide::CYCLE.len() {
            cur = cur.next();
        }
        assert_eq!(cur, Guide::Off);
    }

    #[test]
    fn jpeg_stream_splitting_handles_garbage_and_splits() {
        let jpg = |body: &[u8]| {
            let mut v = vec![0xFF, 0xD8];
            v.extend_from_slice(body);
            v.extend_from_slice(&[0xFF, 0xD9]);
            v
        };
        // Garbage before the first frame is dropped; two frames come out whole.
        let mut buf: Vec<u8> = b"Capturing..\n".to_vec();
        buf.extend(jpg(b"frame-one"));
        buf.extend(jpg(b"frame-two"));
        let mut out: Vec<Vec<u8>> = Vec::new();
        drain_jpegs(&mut buf, &mut out);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0], jpg(b"frame-one"));
        assert_eq!(out[1], jpg(b"frame-two"));
        assert!(buf.is_empty());
        // A frame split across reads completes only when its EOI arrives.
        let whole = jpg(b"split-me");
        let mut buf: Vec<u8> = whole[..5].to_vec();
        let mut out: Vec<Vec<u8>> = Vec::new();
        drain_jpegs(&mut buf, &mut out);
        assert!(out.is_empty());
        buf.extend_from_slice(&whole[5..]);
        drain_jpegs(&mut buf, &mut out);
        assert_eq!(out, vec![whole]);
        // A marker split across reads (lone trailing 0xFF) survives the garbage sweep.
        let mut buf: Vec<u8> = vec![0x12, 0xFF];
        let mut out: Vec<Vec<u8>> = Vec::new();
        drain_jpegs(&mut buf, &mut out);
        assert_eq!(buf, vec![0xFF]);
        buf.extend_from_slice(&[0xD8, 0xAA, 0xFF, 0xD9]);
        drain_jpegs(&mut buf, &mut out);
        assert_eq!(out.len(), 1);
        // No frame at all: nothing comes out and the buffer is swept.
        let mut buf: Vec<u8> = b"no jpegs here".to_vec();
        drain_jpegs(&mut buf, &mut out);
        assert_eq!(out.len(), 1);
        assert!(buf.is_empty());
    }
}

/// Open a saved picture in NuViewer beside this program (a direct spawn, not through the gallery).
fn open_in_viewer(path: &Path) {
    let Some(exe) = std::env::current_exe().ok().map(|e| e.with_file_name("nuviewer.exe")).filter(|p| p.is_file()) else {
        return nv_win::shell::message(nv_text::t("importer.no_viewer"));
    };
    let mut cmd = std::process::Command::new(exe);
    cmd.arg(path);
    if let Ok(child) = cmd.spawn() {
        nv_win::instance::allow_foreground(child.id());
    }
}

fn open_in_editor(path: &Path, import_source: Option<&str>) {
    let Some(exe) = std::env::current_exe().ok().map(|e| e.with_file_name("nueditor.exe")).filter(|p| p.is_file()) else {
        return nv_win::shell::message(nv_text::t("importer.no_editor"));
    };
    let mut cmd = std::process::Command::new(exe);
    cmd.arg(path);
    if let Some(s) = import_source {
        cmd.arg("--import").arg(s);
    }
    if let Ok(child) = cmd.spawn() {
        nv_win::instance::allow_foreground(child.id());
    }
}
