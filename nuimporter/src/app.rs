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


mod camera;
mod camera_tools;
mod camera_worker;
mod clipboard;
mod device_lost;
mod draw;
mod fields;
mod input;
mod layout;
mod messages;
mod session;
mod sources;
mod tips;
mod transfer;
mod transfer_draw;
mod transfer_job;
mod types;
mod uvc;
mod view;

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
use camera::{CamValues, CapDest, FocusShared, GpCmd, RecShared};
use transfer::{CheckState, DestCfg, DestRunState, DriveInfo, PlanFolder, TransferDestCfg, TransferMode, TransferPlan, TransferShared};
use types::{ClipStatus, Field, Guide, Hit, OverlayMode, ScopeMode, SessionItem, SrcTab, TestAction, Tip};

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

const ID_PREVIEW: u64 = 1;
/// The live UVC texture, next to the session preview's.
const ID_LIVE: u64 = 2;
/// The scope bitmap texture (waveform / parade / vector), next to the previews'.
const ID_SCOPE: u64 = 3;

/// Timer id (per-window) for the hover tooltip: it fires once the pointer has rested.
const TIMER_TIP: u32 = 7;
/// Timer id that repaints while the autofocus spot marker is showing, so it can fade on time.
const TIMER_AF_SPOT: u32 = 8;
/// Retrying the graphics device after a loss (`device_lost::recover_device`).
const TIMER_LOST: u32 = 9;
/// How long the pointer rests before its tooltip shows (the gallery's hints use the same rest).
const TIP_DELAY_MS: u32 = 450;
/// How long the clicked autofocus spot stays marked on the live picture.
const AF_SPOT_SECS: u64 = 3;

pub struct App {
    hwnd: WindowHandle,
    size: (u32, u32),
    dpi: f32,
    gpu_rx: mpsc::Receiver<Result<GpuDevice, String>>,
    tx: mpsc::Sender<Msg>,
    rx: mpsc::Receiver<Msg>,
    wake: Arc<dyn Fn() + Send + Sync>,
    renderer: Option<Renderer>,
    /// Recovering from a lost graphics device (`device_lost.rs`).
    lost: device_lost::DeviceLost,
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
            lost: device_lost::DeviceLost::new(),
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
