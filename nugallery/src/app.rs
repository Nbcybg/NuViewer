//! The gallery program: its state, how it starts, and how it reacts to everything that happens (events, finished
//! background work). Drawing is in `draw.rs`, the menus in `menus.rs`, file operations in `ops.rs`, the batch dialogs in
//! `batch_ui.rs`; they are all `impl App` blocks.

use crate::chrome::{self, Btn, Chrome, Panels};
use crate::gfx::Text;
use crate::grid::Grid;
use crate::info::{self, Histogram, InfoData};
use crate::input::{Clip, Outcome, TextInput};
use crate::model::{self, Entry, Listing, Order, Selection, Show};
use crate::state::{Persist, ViewMode, CELL_DEFAULT, CELL_LEVELS, CELL_MAX, CELL_MIN};
use crate::tree::Tree;
use crate::treeui::DragState;
use nv_core::folder::SortKey;
use nv_core::settings::Settings;
use nv_core::Loader;
use nv_render::Renderer;
use nv_win::{invalidate, kill_timer, set_timer, set_title, Event, WindowHandle};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

pub const TIMER_EDGE: u32 = 1;
pub const TIMER_TOAST: u32 = 2;
pub const TIMER_INFO: u32 = 3;
pub const TIMER_TASKBAR: u32 = 4;
pub const TIMER_CURSOR: u32 = 5;
/// While NuTasks is upscaling: look for its new pictures (`ops::upscale_watch_tick`).
pub const TIMER_UPSCALE: u32 = 9;
/// Look whether another program changed the settings file (`ops::follow_settings`).
pub const TIMER_SETTINGS: u32 = 10;
/// The 400 ms rest after typing in a "subfolders" search before the walk starts (`search::search_typing_timer`).
pub const TIMER_SEARCH: u32 = 12;
/// Retrying the graphics device after a loss (`device_lost::recover_device`).
pub const TIMER_LOST: u32 = 13;
const SETTINGS_LOOK_MS: u32 = 1000;

/// Pointer must rest on an edge this long before the panel there slides out, and be away this long before it goes.
const EDGE_DWELL: Duration = Duration::from_millis(0);
const EDGE_LEAVE: Duration = Duration::from_millis(60);
/// The right panel loads its details this long after the focus last moved (so arrowing through a folder stays fast).
const INFO_DEBOUNCE_MS: u32 = 130;
const TOAST_MS: u32 = 3500;
/// Rows of thumbnails requested / kept beyond the visible ones.
const PREFETCH_ROWS: usize = 2;
/// Height of a group header strip in the group view (logical pixels).
const GROUP_HEAD_H: f32 = 30.0;
const KEEP_ROWS: usize = 5;
/// Time budget for uploading thumbnails per wake-up.
const UPLOAD_SLICE: Duration = Duration::from_millis(8);

/// What background threads tell the UI thread.
pub enum Msg {
    Scanned { gen: u64, dir: PathBuf, result: Result<Vec<Entry>, String>, select: Vec<PathBuf>, keep_view: bool },
    Info(InfoData),
    /// Star ratings / colour labels read from the sidecars of the folder with scan number `gen` (a chunk of it).
    Ratings { gen: u64, items: Vec<(u64, nv_core::xmp::Meta)> },
    /// Perceptual hashes (dHash) of the folder with scan number `gen` (a chunk of it).
    Hashes { gen: u64, items: Vec<(u64, u64)> },
    /// Facts read from the files of the folder with scan number `gen` (a chunk), with the size and date the reader
    /// saw, so a changed file is recognised by the cache (`facts_ui`).
    Facts { gen: u64, items: Vec<crate::facts_ui::FactItem> },
    FolderSize { gen: u64, bytes: u64, files: u64, folders: u64, done: bool },
    JobProgress(String),
    JobDone(JobResult),
    /// An archive was unpacked (or the password was wrong): see `tools.rs`.
    Archive(Box<crate::tools::ArchiveDone>),
    /// An archive's listing is known and its folder exists: show it now, it fills up while it is unpacked.
    ArchiveShow { archive: PathBuf, dir: PathBuf, damaged: bool, files: usize, viewable: usize },
    /// More of an archive has been unpacked: read the folder again.
    ArchiveTick,
    /// A CBZ was checked for direct page-by-page reading; failure falls back to the archive-folder path.
    ComicReady { path: PathBuf, pages: Result<usize, String> },
    /// The volume label of a drive, read on a worker thread (a sleeping disk can take a while to answer).
    DriveLabel { root: PathBuf, label: String },
    /// The folder tree's first rows (Quick access, the drives), built off the UI thread.
    TreeReady(Tree),
    /// A frame of the preview's animation or image sequence (decoded off the UI thread).
    AnimFrame { id: u64, img: nv_codecs::Image, delay: u32, total: usize, label: String },
    /// The geometry of the focused 3D model.
    Mesh { id: u64, mesh: Arc<nv_codecs::model::Mesh> },
    /// A picture of the model drawn by the preview's render thread.
    MeshFrame { id: u64, img: nv_codecs::Image },
    /// The sharper decode of the focused picture, made after the preview was zoomed.
    BigPreview { id: u64, img: nv_codecs::Image },
    /// The picture read for the colour picker / palette.
    PickLoaded { id: u64, data: Box<Option<nv_core::colours::PickData>> },
    /// The player of the focused video or sound is open (see `preview.rs`).
    PreviewPlayer { id: u64, result: Result<nv_media::Player, String> },
    /// The background check of a collection finished: these paths of it are no longer on disk.
    CollectionChecked { file: PathBuf, missing: Vec<PathBuf>, total: usize },
    /// A batch of a search's hits (and how the walk is doing), from `search.rs`.
    SearchHits { gen: u64, hits: Vec<Entry>, folders: u64, unreadable: u64, current: PathBuf, found: usize, hidden: usize, online: u64, capped: bool, done: bool },
    /// The stat results of a re-check of a search listing's entries (path, size and date or None when gone).
    SearchChecked { gen: u64, items: Vec<(PathBuf, Option<(u64, i64)>)> },
}

/// Where the view was in a folder: Back and Forward return to exactly this (scroll, the focused item, the selection).
#[derive(Clone, Debug)]
pub struct NavPoint {
    pub dir: PathBuf,
    pub scroll: f32,
    pub cursor: Option<PathBuf>,
    pub selected: Vec<PathBuf>,
}

pub struct JobResult {
    pub message: String,
    pub refresh: bool,
    /// Files to select after the refresh (new copies, renamed files).
    pub select: Vec<PathBuf>,
}

pub struct Job {
    pub cancel: Arc<AtomicBool>,
    pub label: String,
}

/// Which text box has the keyboard.
#[derive(Clone, Debug, PartialEq)]
pub enum Focus {
    Path,
    Search,
    Rename(PathBuf),
    NewFolder(PathBuf),
    Meta(nv_win::props::Field),
    /// Naming a collection: `Some(file)` renames that collection, `None` names the one the selection is added to (a new
    /// name makes a new collection).
    Collection(Option<PathBuf>),
}

pub struct Active {
    pub focus: Focus,
    pub ti: TextInput,
    pub error: Option<String>,
}

/// A rubber-band selection in progress.
pub struct Rubber {
    pub start: (f32, f32),
    pub now: (f32, f32),
    /// Scroll offset when it started (the band is anchored to the content, not the window).
    pub scroll0: f32,
    pub additive: bool,
    pub base: HashSet<u64>,
}

#[derive(Default)]
pub struct Timing {
    pub started: Option<Instant>,
    pub window_ms: Option<f64>,
    pub listing_ms: Option<f64>,
    pub gpu_ms: Option<f64>,
    pub first_thumb_ms: Option<f64>,
    /// Thumbnails that were the EXIF stand-in first, and how many of them the real one has replaced since.
    pub quick: usize,
    pub refined: usize,
    /// Every visible thumbnail on screen after the last folder was opened, and how many that was.
    pub visible_ready_ms: Option<f64>,
    pub visible_count: usize,
    pub first_frame_ms: Option<f64>,
    /// The first picture on screen of any kind (painted on the CPU while Direct3D starts).
    pub cpu_frame_ms: Option<f64>,
    /// When the folder being waited for was requested (for navigations after start-up).
    pub nav_start: Option<Instant>,
    pub reported: bool,
}

#[derive(Default, Clone)]
pub struct FolderSize {
    pub gen: u64,
    pub bytes: u64,
    pub files: u64,
    pub folders: u64,
    pub done: bool,
}

pub struct Options {
    pub windowed: bool,
    pub bench_out: Option<PathBuf>,
    pub bench_exit: bool,
}

pub struct App {
    pub hwnd: WindowHandle,
    pub renderer: Option<Renderer>,
    pub gpu_rx: mpsc::Receiver<Result<nv_render::GpuDevice, String>>,
    pub text: Text,
    pub wake: Arc<dyn Fn() + Send + Sync>,
    pub size: (u32, u32),
    pub dpi: f32,
    pub persist: Persist,
    pub settings: Settings,
    /// When the settings file had last been written, as of what `settings` holds.
    pub settings_stamp: Option<std::time::SystemTime>,
    pub opts: Options,

    pub listing: Listing,
    pub sel: Selection,
    pub mode: ViewMode,
    pub scroll: f32,
    /// A folder is being read (shown in the title).
    pub loading: Option<PathBuf>,
    pub scan_gen: u64,
    /// The scan generation whose perceptual hashes were requested (0 = none for this folder), and whether that scan
    /// has finished (some pictures may be unreadable and have no hash).
    pub hash_gen: u64,
    pub hash_done: bool,
    /// The background reading of file facts (dimensions, length, fps, frames, codec, tags) and the run's cache of
    /// what was read (id -> size, date, facts; kept across folders, bounded).
    pub facts: crate::facts_ui::FactsState,
    pub facts_cache: crate::facts_ui::FactsCache,
    pub facts_pool: Option<crate::facts_ui::FactsPool>,
    pub back: Vec<NavPoint>,
    pub forward: Vec<NavPoint>,
    /// The view to put back once the folder being opened (Back / Forward) has been read.
    pub restore: Option<NavPoint>,
    /// The "show only" filter that was in force before an archive of other things made it show everything.
    pub archive_show: Option<Show>,

    pub panels: Panels,
    pub chrome: Chrome,
    pub edge: Option<(u8, Instant)>,
    pub left_since: Option<Instant>,
    pub tree: Tree,
    pub tree_for: PathBuf,
    /// Drive labels that have arrived (kept for a tree that is not there yet).
    pub drive_labels: HashMap<PathBuf, String>,
    pub right_scroll: f32,
    /// The keyboard works on the folder tree (set by clicking it) rather than on the items.
    pub tree_focus: bool,
    /// The tree row last clicked (the folder the keyboard and the menu act on).
    pub tree_sel: Option<PathBuf>,
    /// Dragging the tree's sideways scroll bar: where inside the thumb it was grabbed.
    pub tree_hsb_drag: Option<f32>,
    /// Files being dragged onto a folder inside the window.
    pub drag: Option<DragState>,
    /// The hover hint that shows, and the thing the pointer has been resting on while it waits to show.
    pub tip: Option<crate::hints::Tip>,
    pub tip_wait: u64,
    /// The title of the right panel broken into lines (see `title_lines`), shared instead of copied every frame.
    pub title_cache: std::cell::RefCell<(u64, std::rc::Rc<[String]>)>,
    /// The button is down in the address or search box: moving selects text.
    pub box_drag: bool,
    /// `NUGALLERY_TEST=1` (see `test_suffix`).
    pub test_mode: bool,

    pub tx: mpsc::Sender<Msg>,
    pub rx: mpsc::Receiver<Msg>,
    pub thumbs: Loader,
    /// Makes the real thumbnail of a photo that got its quick stand-in first (see `model::thumb_work`), and the paths it owes.
    pub refine: Loader,
    pub refine_list: Vec<PathBuf>,
    /// Makes thumbnails nobody asked for yet (the rest of the folder) while nothing else is waiting, so that scrolling finds
    /// them in the cache. One worker, so a hard disk is read one file at a time.
    pub warm: Loader,
    pub warm_done: HashSet<u64>,
    /// Thumbnails decoded before the GPU was ready.
    pub staged: Vec<(u64, nv_codecs::Image)>,
    pub thumb_failed: HashMap<u64, String>,
    /// Files a running job rewrites in place (quick edit): their thumbnails and previews are stale once it is done.
    pub rewritten: Vec<PathBuf>,
    /// The pictures NuTasks made in this folder that are listed already.
    pub upscale_seen: HashSet<PathBuf>,
    /// When the "Upscale by model" window was last opened and its work has not been seen to start.
    pub upscale_window_since: Option<Instant>,
    pub thumb_keep: HashSet<u64>,
    pub previews: Loader,
    pub preview_id: Option<u64>,
    pub preview_wanted: Option<(u64, PathBuf)>,
    pub hist: HashMap<u64, Histogram>,
    pub info: Option<InfoData>,
    pub info_for: Option<u64>,
    pub folder_size: FolderSize,

    pub active: Option<Active>,
    pub toast: Option<(String, Instant)>,
    pub help: bool,
    /// The help page shows the credits (C) rather than the key table.
    pub help_credits: bool,
    /// The links among the credit lines on screen (rectangle, address).
    pub help_links: Vec<([f32; 4], String)>,
    pub rubber: Option<Rubber>,
    pub last_mouse: (i32, i32),
    pub job: Option<Job>,
    /// The archive shown as a folder, if one is (see `tools.rs`).
    pub archive: Option<crate::tools::ArchiveView>,
    /// The result of an unpacking, handled once its job has been cleared (a retry needs a free job slot).
    pub archive_pending: Option<Box<crate::tools::ArchiveDone>>,
    /// Archives being unpacked one after another ("Unpack here" on several files), with how they went.
    pub extract_queue: Option<crate::tools::ExtractQueue>,
    /// `--enter`: the archive to open as a folder once the folder it is in has been listed.
    pub enter_pending: Option<PathBuf>,
    /// A CBZ that could not be read directly; opened through the archive-folder fallback after the probe job ends.
    pub comic_fallback: Option<PathBuf>,
    pub job_text: String,
    pub timing: Timing,
    pub shuffle_seed: Option<u64>,
    pub rng: u64,
    pub taskbar_shown: bool,
    pub edge_ticks: u8,
    pub cut: Vec<PathBuf>,
    /// The last folder picked for Copy to / Move to.
    pub last_dest: Option<PathBuf>,
    /// The collection named last (the next "Add to collection" box starts with it).
    pub last_collection: Option<String>,
    /// A "refresh" request carries the files to select once it has run.
    pub pending_select: Vec<PathBuf>,
    /// After a delete: where the focus should land in the re-read folder.
    pub cursor_hint: Option<usize>,
    /// The CPU-painted first frames (see `cpu.rs`); gone once the GPU is drawing.
    pub cpu: Option<crate::cpu::Canvas>,
    /// NuViewer was started from here: closing the gallery closes it too.
    pub viewer_started: bool,
    /// NuEditor was started from here: closing the gallery closes it too (it asks about unsaved edits first).
    pub editor_started: bool,
    /// Type-ahead: the letters typed so far and when the last one came.
    pub typeahead: String,
    pub typeahead_at: Option<Instant>,
    /// Dragging the scroll bar: where inside the thumb it was grabbed.
    pub sb_drag: Option<f32>,
    /// The left button went down on a selected item here: moving on from it starts dragging the files out.
    pub drag_from: Option<(i32, i32)>,
    /// Dragging the folder tree's scroll bar: where inside the thumb it was grabbed.
    pub tree_sb_drag: Option<f32>,
    /// File / Edit / View / Tools / Help along the top edge (Alt or the pointer on the edge shows it).
    pub menubar: nv_win::menubar::MenuBar,
    /// What Ctrl+Z can take back, newest last.
    pub undo: Vec<crate::undo::Step>,
    /// Undo steps a worker thread made (a batch job such as "remove metadata"), taken over when the job ends.
    pub undo_pending: Arc<std::sync::Mutex<Vec<crate::undo::Step>>>,
    /// The keys in force (built-in keys from `keys.rs`, with the user's remaps from the settings file).
    pub keys: crate::keys::GalleryKeys,
    /// The preview's zoom / pan, animation and 3D view (see `preview.rs`).
    pub pv: crate::preview::Preview,
    /// The colour picker / palette on the preview (nothing is read until one is switched on).
    pub pick: crate::pick::Pick,
    /// Watching the folder on screen for changes made outside the gallery (see `watch.rs`).
    pub watch: Option<nv_win::watch::FolderWatch>,
    pub watch_dir: PathBuf,
    pub watch_state: crate::watch::WatchState,
    /// A change is waiting for the debounce timer.
    pub watch_pending: bool,
    /// Events taken, automatic refreshes, queue overflows and events of our own writes (the test line shows them).
    pub watch_events: u32,
    pub watch_own: u32,
    pub watch_refreshes: u32,
    pub watch_overflow: u32,
    /// Files written here a moment ago, so the watcher's report of them is not taken as an outside change.
    pub self_writes: crate::watch::SelfWrites,
    /// The search (scope, criteria, the walk showing) and where its ✕ is drawn.
    pub search: crate::search::SearchState,
    /// The rectangle of the criteria line's ✕ (set while drawing), so a click can clear the criteria.
    pub criteria_chip: Option<[f32; 4]>,
    /// Recovering from a lost graphics device (`device_lost.rs`).
    pub lost: crate::device_lost::DeviceLost,
}

pub fn worker_threads() -> usize {
    std::thread::available_parallelism().map(|n| n.get().saturating_sub(1)).unwrap_or(2).clamp(2, 6)
}

impl App {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        hwnd: WindowHandle,
        size: (u32, u32),
        dpi: f32,
        wake: Arc<dyn Fn() + Send + Sync>,
        gpu_rx: mpsc::Receiver<Result<nv_render::GpuDevice, String>>,
        tx: mpsc::Sender<Msg>,
        rx: mpsc::Receiver<Msg>,
        thumbs: Loader,
        persist: Persist,
        settings: Settings,
        opts: Options,
        started: Instant,
    ) -> App {
        let previews = Loader::new(1, false, wake.clone(), Arc::new(|p: &Path| info::preview_decode(p)));
        let panels = Panels { pin_top: persist.pin_top, pin_left: persist.pin_left, pin_right: persist.pin_right, ..Default::default() };
        let order = Order { key: persist.sort, descending: persist.sort_desc, shuffle: None };
        let keys = crate::keys::GalleryKeys::new(&settings.keys);
        let mut listing = Listing::new(persist.show, order);
        listing.fact_sort = persist.fact_sort;
        listing.folders = persist.folders;
        listing.group = crate::groups::Group { by: persist.group, descending: persist.group_desc };
        listing.fold = settings.sequences.then_some(settings.sequence_min as usize);
        listing.pairs = settings.pair_group;
        let chrome = chrome::layout(size.0 as f32, size.1 as f32, dpi, &panels);
        let (refine, warm) = (
            Loader::new(1, false, wake.clone(), Arc::new(|p: &Path| nv_core::thumbs::make_thumb(p))),
            Loader::new(1, false, wake.clone(), Arc::new(|p: &Path| nv_core::thumbs::make_thumb(p))),
        );
        let mut search = crate::search::SearchState::default();
        search.scope = persist.search_scope;
        let mut app = App {
            hwnd,
            renderer: None,
            gpu_rx,
            text: Text::default(),
            wake,
            size,
            dpi,
            mode: persist.view,
            persist,
            settings,
            settings_stamp: crate::ops::settings_written(),
            opts,
            listing,
            sel: Selection::default(),
            scroll: 0.0,
            loading: None,
            scan_gen: 1,
            hash_gen: 0,
            hash_done: false,
            facts: Default::default(),
            facts_cache: Default::default(),
            facts_pool: None,
            back: Vec::new(),
            forward: Vec::new(),
            restore: None,
            archive_show: None,
            panels,
            chrome,
            edge: None,
            left_since: None,
            tree: Tree::empty(),
            drive_labels: HashMap::new(),
            tree_for: PathBuf::new(),
            right_scroll: 0.0,
            tree_focus: false,
            tree_sel: None,
            tree_hsb_drag: None,
            drag: None,
            tip: None,
            tip_wait: 0,
            title_cache: std::cell::RefCell::new((0, std::rc::Rc::from(Vec::new()))),
            box_drag: false,
            test_mode: std::env::var_os("NUGALLERY_TEST").is_some(),
            tx,
            rx,
            refine,
            refine_list: Vec::new(),
            warm,
            warm_done: HashSet::new(),
            thumbs,
            staged: Vec::new(),
            thumb_failed: HashMap::new(),
            rewritten: Vec::new(),
            upscale_seen: HashSet::new(),
            upscale_window_since: None,
            thumb_keep: HashSet::new(),
            previews,
            preview_id: None,
            preview_wanted: None,
            hist: HashMap::new(),
            info: None,
            info_for: None,
            folder_size: FolderSize::default(),
            active: None,
            toast: None,
            help: false,
            help_credits: false,
            help_links: Vec::new(),
            rubber: None,
            last_mouse: (i32::MIN, i32::MIN),
            job: None,
            archive: None,
            archive_pending: None,
            extract_queue: None,
            enter_pending: None,
            comic_fallback: None,
            job_text: String::new(),
            timing: Timing { started: Some(started), ..Default::default() },
            shuffle_seed: None,
            rng: 0x9E37_79B9_7F4A_7C15 ^ std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(1) | 1,
            taskbar_shown: false,
            edge_ticks: 0,
            cut: Vec::new(),
            last_dest: None,
            last_collection: None,
            pending_select: Vec::new(),
            cursor_hint: None,
            cpu: None,
            viewer_started: false,
            editor_started: false,
            typeahead: String::new(),
            typeahead_at: None,
            sb_drag: None,
            drag_from: None,
            tree_sb_drag: None,
            menubar: nv_win::menubar::MenuBar::new(&crate::menus::BAR_LABELS),
            undo: Vec::new(),
            undo_pending: Arc::new(std::sync::Mutex::new(Vec::new())),
            keys,
            pv: crate::preview::Preview::new(None),
            pick: Default::default(),
            watch: None,
            watch_dir: PathBuf::new(),
            watch_state: crate::watch::WatchState::Off,
            watch_pending: false,
            watch_events: 0,
            watch_own: 0,
            watch_refreshes: 0,
            watch_overflow: 0,
            self_writes: Default::default(),
            search,
            criteria_chip: None,
            lost: crate::device_lost::DeviceLost::new(),
        };
        app.start_tree();
        app.start_drive_labels();
        app.timing.window_ms = Some(started.elapsed().as_secs_f64() * 1000.0);
        app.sync_cell();
        // The first run on this PC: keep the toolbar open and say where the menus and panels are (once; a test run is
        // left alone so its screenshots stay as they are).
        if !app.persist.seen_hint {
            app.persist.seen_hint = true;
            if !app.test_mode {
                if !app.panels.pin_top {
                    app.panels.pin_top = true;
                    app.persist.pin_top = true;
                    app.chrome = chrome::layout(size.0 as f32, size.1 as f32, dpi, &app.panels);
                }
                app.tip = Some(crate::hints::Tip {
                    key: 1,
                    shown: vec![
                        "Point at an edge of the screen for the menus and panels · F1 shows every key".into(),
                        "The toolbar stays open for now (Ctrl+T pins or unpins it)".into(),
                    ],
                    at: ((size.0 as f32 * 0.5 - 280.0 * dpi).max(8.0), 56.0 * dpi),
                });
            }
            app.persist.save();
        }
        if nv_win::is_fullscreen() {
            app.fullscreen_timers(true);
        }
        set_timer(app.hwnd, TIMER_SETTINGS, SETTINGS_LOOK_MS);
        app
    }

    /// Build the folder tree's first rows on a worker thread: the window and the first thumbnails never wait for it.
    fn start_tree(&self) {
        let (tx, wake) = (self.tx.clone(), self.wake.clone());
        std::thread::spawn(move || {
            let _ = tx.send(Msg::TreeReady(Tree::new()));
            wake();
        });
    }

    /// Ask every drive for its volume label, each on its own thread (a sleeping hard disk or a network drive can take
    /// seconds to answer; the tree shows "Local disk (D:)" until the label arrives, and the window never waits for it).
    fn start_drive_labels(&self) {
        for (root, kind) in nv_win::files::drives() {
            if matches!(kind, nv_win::files::DriveKind::Optical) {
                continue; // an empty drive spins up and clicks for nothing
            }
            let (tx, wake) = (self.tx.clone(), self.wake.clone());
            std::thread::spawn(move || {
                if let Some(label) = nv_win::files::volume_label(&root) {
                    let _ = tx.send(Msg::DriveLabel { root, label });
                    wake();
                }
            });
        }
    }

    pub fn ms_since_start(&self) -> f64 {
        self.timing.started.map(|s| s.elapsed().as_secs_f64() * 1000.0).unwrap_or(0.0)
    }

    // ---- geometry ----------------------------------------------------------------------------------

    /// The thumbnail cell width in physical pixels.
    pub fn cell_px(&self) -> f32 {
        self.persist.cell * self.dpi
    }

    fn sync_cell(&mut self) {
        self.persist.cell = self.persist.cell.clamp(CELL_MIN, CELL_MAX);
    }

    pub fn label_h(&self) -> f32 {
        if self.persist.names && self.persist.cell >= 100.0 {
            // A search's hits come from other folders: a second, dim line under the name says where.
            let second = if self.listing.is_search() { crate::gfx::line_h((11.0 * self.dpi) as i32) + 2.0 * self.dpi } else { 0.0 };
            crate::gfx::line_h((13.0 * self.dpi) as i32) + 8.0 * self.dpi + second
        } else {
            0.0
        }
    }

    pub fn header_h(&self) -> f32 {
        if self.mode == ViewMode::Details { 28.0 * self.dpi } else { 0.0 }
    }

    /// The menu bar pushes the toolbar and the side panels down while it shows (it used to cover the buttons).
    pub fn sync_menubar_inset(&mut self) {
        let inset = if self.menubar.visible() { self.menubar.height(self.dpi) } else { 0.0 };
        if (self.panels.top_inset - inset).abs() > 0.5 {
            self.panels.top_inset = inset;
            self.relayout();
            if self.test_mode {
                // The scripts click toolbar buttons at the rectangles the title gives: they must be the current ones
                // (the menu bar pushes the toolbar down while it shows).
                self.update_title();
            }
        }
    }

    pub fn relayout(&mut self) {
        self.chrome = chrome::layout(self.size.0 as f32, self.size.1 as f32, self.dpi, &self.panels);
    }

    /// The item grid for the current view.
    pub fn grid(&self) -> Grid {
        let d = self.dpi;
        let mut area = self.chrome.area;
        area[1] += self.header_h();
        let n = self.listing.len();
        let starts = self.listing.group_starts();
        let head = GROUP_HEAD_H * d;
        match self.mode {
            ViewMode::Thumbs => {
                let cell = self.cell_px();
                Grid::grouped(n, cell, cell + self.label_h(), 10.0 * d, 10.0 * d, 16.0 * d, area, false, &starts, head)
            }
            ViewMode::Details => Grid::grouped(n, 0.0, 30.0 * d, 0.0, 2.0 * d, 8.0 * d, area, true, &starts, head),
            ViewMode::List => Grid::grouped(n, 250.0 * d, 28.0 * d, 8.0 * d, 2.0 * d, 12.0 * d, area, false, &starts, head),
        }
    }

    pub fn clamp_scroll(&mut self) {
        let g = self.grid();
        self.scroll = g.clamp(self.scroll);
    }

    // ---- title / toast -----------------------------------------------------------------------------

    pub fn title(&self) -> String {
        let shown = self.display_dir();
        let dir = shown.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| shown.display().to_string());
        let n = self.listing.len();
        let selected = self.sel.count(&self.listing);
        let sel = match selected {
            0 => String::new(),
            1 => format!(" — 1 selected: {}", self.sel.entries(&self.listing).first().map(|e| e.name.clone()).unwrap_or_default()),
            n => format!(" — {n} selected"),
        };
        let ready = match (self.timing.visible_ready_ms, self.loading.is_some()) {
            (Some(ms), false) => format!(" — thumbnails ready in {ms:.0} ms"),
            _ => String::new(),
        };
        let loading = if self.loading.is_some() { " — opening…" } else { "" };
        // Only when it does not work: a folder that can't be watched says so, the normal case says nothing.
        let watch = if self.watch_state == crate::watch::WatchState::Unavailable { " · auto refresh off" } else { "" };
        let test = if self.test_mode { self.test_suffix() } else { String::new() };
        // One item is said as one ("1 item", not "1 items"); Thai has no plural, its text is the same for both.
        let count = nv_text::tf(if n == 1 { "gallery.one_item" } else { "gallery.items" }, &[&n]);
        format!("{dir} — {count}{sel}{ready}{loading}{watch} — NuGallery{test}")
    }

    /// `NUGALLERY_TEST=1`: what the scripts in tools/test need to know that is only on the screen (where the rows of the folder
    /// tree are, which hint shows, what the video preview does, which folder a drag would drop into).
    fn test_suffix(&self) -> String {
        let mut s = String::new();
        if let Some(tr) = self.tree_rect().filter(|_| self.panels.left_shown()) {
            let (d, row_h) = (self.dpi, crate::draw::TREE_ROW * self.dpi);
            let first = (self.tree.scroll / row_h).floor().max(0.0) as usize;
            let rows = ((tr[3] - tr[1]) / row_h).ceil() as usize + 1;
            for i in first..(first + rows).min(self.tree.nodes.len()) {
                let n = &self.tree.nodes[i];
                if !n.header {
                    let (x, y) = (tr[0] + (10.0 + n.depth as f32 * 16.0 + 50.0) * d - self.tree.hscroll, tr[1] + i as f32 * row_h - self.tree.scroll + row_h / 2.0);
                    s += &format!(" T[{}|{:.0}|{:.0}]", n.name, x, y);
                }
            }
            s += &format!(" TH[{:.0}/{:.0}]", self.tree.hscroll, self.tree.content_w);
        }
        if let Some(t) = &self.tip {
            s += &format!(" TIP[{}]", t.shown.join(" / "));
        }
        if let Some(m) = &self.pv.media {
            let (playing, pos) = m.player.as_ref().map(|p| (p.is_playing(), p.position_ms())).unwrap_or((false, 0));
            s += &format!(" MEDIA[open={} video={} frame={} playing={} pos={} dur={} err={}]", m.player.is_some(), m.has_video, m.got_frame, playing, pos, m.duration, m.error.clone().unwrap_or_default());
        }
        if let Some(dr) = &self.drag {
            s += &format!(" DRAG[{}]", dr.target.as_ref().map(|t| t.display().to_string()).unwrap_or_default());
        }
        if let Some(a) = &self.archive {
            s += &format!(" ARC[{}]", a.archive.display());
        }
        if let Some(c) = &self.listing.collection {
            s += &format!(" COL[{}|{}|{}]", c.name(), c.data.len(), self.listing.missing.len());
        }
        if self.help {
            s += &format!(" HELP[open credits={} links={}]", self.help_credits, self.help_links.len());
        }
        if !self.thumb_failed.is_empty() {
            s += &format!(" BROKEN[{}]", self.thumb_failed.len());
        }
        // The details columns and where they are drawn (so a script can click a header), the facts read so far, the
        // sort by a column and what the focused row is.
        let lay = self.columns_layout();
        let cols: Vec<String> = lay.iter().map(|(c, a, b)| format!("{}@{}-{}", c.id(), a.round() as i32, b.round() as i32)).collect();
        s += &format!(" COLS[{}]", cols.join(","));
        let (read, total, done) = self.facts_read();
        s += &format!(" FACTS[{read}/{total}{}]", if done { " done" } else { "" });
        s += &format!(" FSORT[{}]", match self.listing.fact_sort {
            Some(c) => format!("{}:{}", c.id(), if self.listing.order.descending { "desc" } else { "asc" }),
            None => "none".to_string(),
        });
        s += &format!(" FROW[{}]", self.focused_facts_text());
        s += &format!(" SIM[{} hashes={} done={}]", self.listing.sim_filter.id(), self.listing.hashes.len(), self.hash_done);
        s += &format!(" WATCH[{} events={} own={} refreshes={} overflow={}]", self.watch_state.id(), self.watch_events, self.watch_own, self.watch_refreshes, self.watch_overflow);
        s += &format!(
            " SEARCH[scope={} searching={} found={} unreadable={} stopped={} criteria={}]",
            self.search.scope.id(),
            if self.search.running { 1 } else { 0 },
            self.search.found,
            self.search.unreadable,
            if self.search.stopped { 1 } else { 0 },
            self.search.criteria.to_line()
        );
        s += &format!(" SHOW[{}]", self.listing.show.id());
        if let Some(a) = &self.active {
            let name = match a.focus {
                Focus::Search => "search",
                Focus::Path => "path",
                Focus::Rename(_) => "rename",
                Focus::NewFolder(_) => "newfolder",
                Focus::Meta(_) => "meta",
                Focus::Collection(_) => "collection",
            };
            s += &format!(" BOX[{name}]");
        }
        if let Some(rc) = self.chrome.rect_of(crate::chrome::Btn::Scope) {
            // The label's width too: a script checks the button is wide enough for it.
            let label = format!("{} ▾", nv_text::tr(self.search.scope.short()));
            let tw = nv_win::text::measure(&label, crate::draw::px(13.0, self.dpi));
            s += &format!(" SCOPE[{:.0}|{:.0}|{:.0}|{:.0}|{tw}]", rc[0], rc[1], rc[2], rc[3]);
        }
        let mut btns: Vec<String> = Vec::new();
        for (b, rc) in &self.chrome.buttons {
            let name = match b {
                crate::chrome::Btn::Scope => "scope",
                crate::chrome::Btn::Show => "show",
                crate::chrome::Btn::Sort => "sort",
                _ => continue,
            };
            btns.push(format!("{name}@{:.0},{:.0},{:.0},{:.0}", rc[0], rc[1], rc[2], rc[3]));
        }
        if !btns.is_empty() {
            s += &format!(" TB[{}]", btns.join(";"));
        }
        if let Some(e) = self.sel.cursor.and_then(|c| self.listing.get(c)) {
            // The focused row's folder as the Folder column shows it (a search cuts it at the start folder).
            s += &format!(" FOLDER[{}]", self.listing.folder_text(e));
        }
        s
    }

    pub fn update_title(&self) {
        set_title(self.hwnd, &self.title());
    }

    pub fn toast(&mut self, msg: impl Into<String>) {
        let msg: String = msg.into();
        self.toast = Some((nv_text::tr(&msg).into_owned(), Instant::now()));
        set_timer(self.hwnd, TIMER_TOAST, TOAST_MS);
        invalidate(self.hwnd);
    }

    // ---- folders -----------------------------------------------------------------------------------

    /// Open `dir` (selecting `select` in it). `history`: remember where we were so Back works. A `.lst` file is opened as
    /// the collection it is, not as a folder.
    pub fn go(&mut self, dir: PathBuf, select: Vec<PathBuf>, history: bool) {
        // Opening a folder (or a collection) leaves a search showing; its words and criteria go with it (the
        // dialog still remembers the last criteria for opening it again).
        self.end_search();
        self.set_search_criteria(nv_core::criteria::Criteria::default());
        self.active = None;
        if !dir.is_dir() && nv_core::collections::is_list_path(&dir) {
            self.open_collection(dir, select, history);
            return;
        }
        self.push_history(&dir, history);
        self.restore = None;
        self.listing.search.clear();
        self.timing.nav_start = Some(Instant::now());
        self.timing.reported = false;
        self.start_scan(dir, select, false);
    }

    /// Remember the view for Back, when this is a real move to another place.
    pub(crate) fn push_history(&mut self, dir: &Path, history: bool) {
        if history && !self.listing.dir.as_os_str().is_empty() && !same_dir(&self.listing.dir, dir) {
            let here = self.nav_point();
            self.back.push(here);
            if self.back.len() > 200 {
                self.back.remove(0);
            }
            self.forward.clear();
        }
    }

    pub fn start_scan(&mut self, dir: PathBuf, select: Vec<PathBuf>, keep_view: bool) {
        if !dir.is_dir() && nv_core::collections::is_list_path(&dir) {
            self.open_collection(dir, select, false);
            return;
        }
        // Watch before reading, so a file that changes while the folder is scanned is not missed.
        self.sync_watch(&dir);
        self.scan_gen += 1;
        self.hash_gen = 0;
        self.hash_done = false;
        let gen = self.scan_gen;
        self.loading = Some(dir.clone());
        // Another folder is being read: the detail reading of the old one stops now (it starts again when the new
        // listing is there, if the view still wants it).
        self.sync_facts();
        let (tx, wake, hidden) = (self.tx.clone(), self.wake.clone(), self.persist.hidden);
        std::thread::spawn(move || {
            let result = model::scan(&dir, hidden);
            let _ = tx.send(Msg::Scanned { gen, dir, result, select, keep_view });
            wake();
        });
        self.update_title();
    }

    /// The files were rewritten on disk (turned, flipped, burned in ...): throw away everything drawn from their old pixels, so
    /// the next folder read makes the thumbnail, the preview, the histogram and the info again.
    pub fn forget_rewritten(&mut self, paths: &[PathBuf]) {
        let ids: Vec<u64> = paths.iter().map(|p| model::path_id(p)).collect();
        self.forget_facts(&ids);
        for p in paths {
            let id = model::path_id(p);
            if let Some(r) = self.renderer.as_mut() {
                r.retain_thumbs(|t| t != id && t != info::preview_key(id));
            }
            self.staged.retain(|(i, _)| *i != id);
            self.thumb_failed.remove(&id);
            self.hist.remove(&id);
            if self.preview_id == Some(id) {
                self.preview_id = None;
            }
            if self.preview_wanted.as_ref().is_some_and(|(w, _)| *w == id) {
                self.preview_wanted = None;
            }
            if self.info_for == Some(id) {
                // The side panel looks at this picture: let it start over (info, big preview, histogram).
                self.pv_drop_textures();
                self.info_for = None;
            }
        }
    }

    /// Read the folder (or the collection file) again, keeping the view and the selection (plus `select`, e.g. a new copy).
    /// A search listing is not walked again: only the entries that may have changed are checked (`search.rs`).
    pub fn refresh(&mut self, select: Vec<PathBuf>) {
        // Whatever the watcher has waiting is what led here (our own writes, usually): the scan below reads the folder anyway.
        self.watch_absorb();
        if self.listing.is_search() {
            self.refresh_search(select);
            return;
        }
        if self.listing.is_collection() {
            self.reload_collection(select);
            return;
        }
        let dir = self.listing.dir.clone();
        if dir.as_os_str().is_empty() {
            return;
        }
        self.start_scan(dir, select, true);
    }

    fn on_scanned(&mut self, dir: PathBuf, result: Result<Vec<Entry>, String>, select: Vec<PathBuf>, keep_view: bool) {
        self.loading = None;
        let entries = match result {
            Ok(e) => e,
            Err(e) => {
                self.toast(nv_text::tf("toast.cant_open_folder", &[&e]));
                self.update_title();
                return;
            }
        };
        // A folder replaced whatever was shown (a collection, or another folder).
        self.listing.kind = model::ListingKind::Folder;
        self.listing.collection = None;
        self.listing.missing.clear();
        if self.timing.listing_ms.is_none() {
            self.timing.listing_ms = Some(self.ms_since_start());
        }
        let same = same_dir(&self.listing.dir, &dir);
        let old_scroll = self.scroll;
        let cursor_id = self.sel.cursor.and_then(|c| self.listing.get(c)).map(|e| e.id);
        // A read that asks to select something (a new copy, a renamed file, the picture the viewer ended on) replaces the old
        // selection; a plain refresh keeps it.
        let kept_ids: HashSet<u64> = if keep_view && same && select.is_empty() { self.sel.ids.clone() } else { HashSet::new() };
        let restore = self.restore.take().filter(|r| same_dir(&r.dir, &dir));
        self.listing.set_entries(dir.clone(), entries);
        // An archive of things the current filter hides (documents, sounds ... under "pictures only") would look empty.
        if self.archive.as_ref().is_some_and(|a| dir.starts_with(&a.dir)) && self.listing.len() == 0 && self.listing.all.iter().any(|e| !e.is_dir()) && self.listing.show != Show::All {
            self.archive_show.get_or_insert(self.listing.show);
            self.listing.show = Show::All;
            self.listing.rearrange();
        }
        self.sel = Selection::default();
        self.sel.ids = kept_ids;
        // Drop anything that is no longer in the folder.
        let present: HashSet<u64> = self.listing.all.iter().map(|e| e.id).collect();
        self.sel.ids.retain(|id| present.contains(id));
        for p in &select {
            let id = model::path_id(p);
            if present.contains(&id) {
                self.sel.ids.insert(id);
            }
        }
        // The focused item: the first of `select`, else the one that was focused, else the first item.
        let want = select.first().map(|p| model::path_id(p)).or(if keep_view && same { cursor_id } else { None });
        let hint = self.cursor_hint.take().map(|h| h.min(self.listing.len().saturating_sub(1)));
        self.sel.cursor = want.and_then(|id| self.listing.position_of(id)).or(hint).or(if self.listing.len() > 0 { Some(0) } else { None }).filter(|_| self.listing.len() > 0);
        self.sel.anchor = self.sel.cursor;
        if select.is_empty() && !(keep_view && same) {
            self.sel.ids.clear(); // opening a folder starts with nothing selected, only the focus on the first item
        }
        self.scroll = if keep_view && same { old_scroll } else { 0.0 };
        if !select.is_empty() {
            if let Some(c) = self.sel.cursor {
                let g = self.grid();
                self.scroll = g.scroll_to_center(c);
            }
        }
        if let Some(r) = restore {
            // Back / Forward: the folder as it was left.
            self.sel.ids = r.selected.iter().map(|p| model::path_id(p)).filter(|id| present.contains(id)).collect();
            if let Some(c) = r.cursor.as_ref().and_then(|c| self.listing.position_of(model::path_id(c))) {
                self.sel.cursor = Some(c);
                self.sel.anchor = Some(c);
            }
            self.scroll = r.scroll;
        }
        self.clamp_scroll();
        self.thumb_failed.clear();
        self.archive_check();
        // An archive's cache folder is not a place to start the next run in.
        if self.archive.is_none() {
            self.persist.dir = Some(dir.clone());
        }
        self.persist.save(); // the next start (also from nuviewer.exe alone) opens this folder, even if we are killed
        if !(keep_view && same) {
            self.warm_done.clear();
            self.warm.request(Vec::new());
            self.refine_list.clear();
            self.refine.request(Vec::new());
            self.folder_size = FolderSize { gen: self.folder_size.gen + 1, ..Default::default() };
            self.start_folder_size(dir.clone());
            self.timing.visible_ready_ms = None;
            self.timing.visible_count = 0;
        }
        self.request_thumbs();
        self.after_focus_change();
        self.reveal_tree();
        self.update_title();
        if self.renderer.is_none() {
            self.cpu_full();
        }
        self.start_ratings();
        self.start_hashes();
        self.sync_facts();
        // The first listing does not come through `start_scan` (the folder was read before the window existed).
        let dir = self.listing.dir.clone();
        self.sync_watch(&dir);
        invalidate(self.hwnd);
    }

    fn start_folder_size(&self, dir: PathBuf) {
        let gen = self.folder_size.gen;
        let (tx, wake) = (self.tx.clone(), self.wake.clone());
        std::thread::spawn(move || {
            let (mut bytes, mut files, mut folders) = (0u64, 0u64, 0u64);
            let mut stack = vec![dir];
            let mut last = Instant::now();
            while let Some(d) = stack.pop() {
                let Ok(rd) = std::fs::read_dir(&d) else { continue };
                for e in rd.flatten() {
                    let Ok(m) = e.metadata() else { continue };
                    if m.is_dir() {
                        folders += 1;
                        stack.push(e.path());
                    } else {
                        files += 1;
                        bytes += m.len();
                    }
                    if last.elapsed() > Duration::from_millis(250) {
                        last = Instant::now();
                        if tx.send(Msg::FolderSize { gen, bytes, files, folders, done: false }).is_err() {
                            return;
                        }
                        wake();
                    }
                }
            }
            let _ = tx.send(Msg::FolderSize { gen, bytes, files, folders, done: true });
            wake();
        });
    }

    pub fn go_up(&mut self) {
        if self.archive_up() {
            return;
        }
        if self.listing.is_collection() {
            // A collection has no parent folder of its own that means anything: go back to the folder we came from.
            if let Some(dir) = self.real_dir() {
                self.go(dir, Vec::new(), true);
            }
            return;
        }
        let from = self.listing.dir.clone();
        if let Some(parent) = from.parent().map(Path::to_path_buf).filter(|p| !p.as_os_str().is_empty()) {
            self.go(parent, vec![from], true);
        }
    }

    /// Where the view is now, for Back and Forward to return to.
    pub fn nav_point(&self) -> NavPoint {
        NavPoint {
            dir: self.listing.dir.clone(),
            scroll: self.scroll,
            cursor: self.sel.cursor.and_then(|c| self.listing.get(c)).map(|e| e.path.clone()),
            selected: self.sel.entries(&self.listing).into_iter().map(|e| e.path.clone()).collect(),
        }
    }

    /// Open a folder (or collection) from the history with the view the way it was left.
    fn go_restore(&mut self, p: NavPoint) {
        let collection = !p.dir.is_dir() && nv_core::collections::is_list_path(&p.dir);
        self.go(p.dir.clone(), Vec::new(), false);
        if collection {
            // Opening a collection is immediate, so there is no later scan to hand the saved view to.
            self.apply_nav_point(p);
        } else {
            self.restore = Some(p);
        }
    }

    /// Put a saved view (selection, focused item, scroll) back on the listing that is showing.
    fn apply_nav_point(&mut self, r: NavPoint) {
        let present: HashSet<u64> = self.listing.all.iter().map(|e| e.id).collect();
        self.sel.ids = r.selected.iter().map(|p| model::path_id(p)).filter(|id| present.contains(id)).collect();
        self.sel.cursor = r.cursor.as_ref().and_then(|c| self.listing.position_of(model::path_id(c)));
        self.sel.anchor = self.sel.cursor;
        self.scroll = r.scroll;
        self.clamp_scroll();
        self.request_thumbs();
        self.update_title();
        invalidate(self.hwnd);
    }

    pub fn go_back(&mut self) {
        // The search was not a place of its own in the history: Back leaves it for the folder it started from.
        if self.listing.is_search() {
            self.leave_search(true, false);
            return;
        }
        if let Some(prev) = self.back.pop() {
            let here = self.nav_point();
            self.forward.push(here);
            self.go_restore(prev);
        }
    }

    pub fn go_forward(&mut self) {
        if let Some(next) = self.forward.pop() {
            let here = self.nav_point();
            self.back.push(here);
            self.go_restore(next);
        }
    }

    /// Show whatever `path` is: a folder, or a file (its folder with the file selected).
    pub fn show_path(&mut self, path: &Path) {
        if path.is_dir() || nv_core::collections::is_list_path(path) {
            self.go(path.to_path_buf(), Vec::new(), true);
        } else if let Some(parent) = path.parent() {
            if same_dir(&self.listing.dir, parent) && self.listing.position_of(model::path_id(path)).is_some() {
                let i = self.listing.position_of(model::path_id(path)).unwrap_or(0);
                self.select_only(i);
            } else {
                self.go(parent.to_path_buf(), vec![path.to_path_buf()], true);
            }
        }
    }

    fn reveal_tree(&mut self) {
        if self.listing.is_collection() {
            return; // its .lst file is not a row of the folder tree
        }
        if !self.panels.left_shown() || self.tree_for == self.listing.dir {
            return;
        }
        self.tree_for = self.listing.dir.clone();
        let dir = self.listing.dir.clone();
        if let Some(i) = self.tree.reveal(&dir) {
            self.tree_show_row(i);
        }
    }

    // ---- selection ---------------------------------------------------------------------------------

    pub fn after_focus_change(&mut self) {
        // Another folder may be on screen now: the detail reading follows it (or stops).
        self.sync_facts();
        // The right panel describes the focused item, after a short rest.
        self.update_title();
        if self.panels.right_shown() {
            set_timer(self.hwnd, TIMER_INFO, INFO_DEBOUNCE_MS);
        }
        invalidate(self.hwnd);
    }

    pub fn select_only(&mut self, i: usize) {
        self.sel.only(&self.listing, i);
        self.show_cursor();
    }

    /// Scroll so the focused item is visible, fetch its thumbnail, and update the title / panel.
    pub fn show_cursor(&mut self) {
        if let Some(c) = self.sel.cursor {
            let g = self.grid();
            self.scroll = g.scroll_to_show(c, g.clamp(self.scroll));
        }
        self.request_thumbs();
        self.after_focus_change();
    }

    /// Move the focus by `delta` items (Shift extends the selection, Ctrl moves without selecting).
    pub fn move_cursor(&mut self, delta: isize) {
        let n = self.listing.len();
        if n == 0 {
            return;
        }
        let from = self.sel.cursor.unwrap_or(0) as isize;
        let to = (from + delta).clamp(0, n as isize - 1) as usize;
        self.move_cursor_to(to);
    }

    pub fn move_cursor_to(&mut self, to: usize) {
        let n = self.listing.len();
        if n == 0 {
            return;
        }
        let to = to.min(n - 1);
        let m = nv_win::modifiers();
        if m.shift {
            self.sel.range_to(&self.listing, to, false);
        } else if m.ctrl {
            self.sel.cursor = Some(to);
        } else {
            self.sel.only(&self.listing, to);
        }
        self.show_cursor();
    }

    pub fn page_items(&self) -> usize {
        let g = self.grid();
        let rows = ((g.area[3] - g.area[1]) / (g.item_h + g.gap_y)).floor() as usize;
        rows.saturating_sub(1).max(1) * g.cols
    }

    // ---- thumbnails --------------------------------------------------------------------------------

    pub fn has_thumb(&self, id: u64) -> bool {
        self.renderer.as_ref().map(|r| r.has_thumb(id)).unwrap_or(false) || self.staged.iter().any(|(i, _)| *i == id)
    }

    /// Keep thumbnails for the visible rows (plus a margin) and ask for the missing ones, visible first.
    pub fn request_thumbs(&mut self) {
        let g = self.grid();
        let scroll = g.clamp(self.scroll);
        let vis = g.visible(scroll);
        let near = g.visible_with_margin(scroll, PREFETCH_ROWS);
        let keep_range = g.visible_with_margin(scroll, KEEP_ROWS);
        let mut keep: HashSet<u64> = keep_range.filter_map(|i| self.listing.get(i)).map(|e| e.id).collect();
        if let Some(id) = self.preview_id {
            keep.insert(info::preview_key(id));
        }
        if let Some(r) = self.renderer.as_mut() {
            r.retain_thumbs(|id| keep.contains(&id));
        }
        self.staged.retain(|(id, _)| keep.contains(id));
        self.thumb_keep = keep;
        let order = vis.clone().chain(near.filter(|i| !vis.contains(i)));
        let todo: Vec<PathBuf> = order
            .filter_map(|i| self.listing.get(i))
            .filter(|e| e.wants_thumb() && !self.has_thumb(e.id) && !self.thumb_failed.contains_key(&e.id))
            .map(|e| e.path.clone())
            .collect();
        let foreground = !todo.is_empty();
        self.thumbs.request(todo);
        if foreground {
            // Something on screen needs a thumbnail: the warming gives way (its job in progress is cancelled).
            self.warm.request(Vec::new());
        }
        self.facts_visible_first();
        self.check_visible_ready();
    }

    /// Take finished thumbnails and put them on the GPU (within a time budget). True if anything changed.
    pub fn drain_thumbs(&mut self) -> bool {
        let t0 = Instant::now();
        let mut changed = false;
        while t0.elapsed() < UPLOAD_SLICE {
            let Some(l) = self.thumbs.try_recv() else { break };
            if l.cancelled {
                continue;
            }
            let id = model::path_id(&l.path);
            let quick = model::take_provisional(&l.path);
            match l.result {
                Ok(img) => {
                    if !self.thumb_keep.contains(&id) {
                        continue; // scrolled far away meanwhile
                    }
                    if quick {
                        self.timing.quick += 1;
                        // A stand-in: the real thumbnail is made next, in the background, and replaces it.
                        self.refine_list.push(l.path.clone());
                        self.refine.request(self.refine_list.clone());
                    }
                    if self.timing.first_thumb_ms.is_none() {
                        self.timing.first_thumb_ms = Some(self.ms_since_start());
                    }
                    match self.renderer.as_mut() {
                        Some(r) => {
                            if r.upload_thumb(id, &img).is_err() && r.is_lost() {
                                // The card is gone, not the picture: keep the pixels for the new device.
                                self.lost.keep(id, img);
                            }
                        }
                        None => {
                            self.staged.push((id, img));
                            self.cpu_thumb(id);
                        }
                    }
                    changed = true;
                }
                Err(e) => {
                    // Keep the decoder's message (with its NV code): the tile shows a warning and the hint explains it.
                    self.thumb_failed.insert(id, e);
                    changed = true;
                }
            }
        }
        if t0.elapsed() >= UPLOAD_SLICE {
            // More may be waiting: come back after the pending input. The workers' own wake-ups can't be counted on for
            // this (those that came in while a menu was open were folded into one).
            (self.wake)();
        }
        if changed {
            self.check_visible_ready();
            invalidate(self.hwnd);
            self.request_warm();
        }
        changed
    }

    /// The real thumbnails of photos that were shown by their stand-ins arrive.
    pub fn drain_refine(&mut self) {
        while let Some(l) = self.refine.try_recv() {
            self.refine_list.retain(|p| p != &l.path);
            if l.cancelled {
                continue;
            }
            let id = model::path_id(&l.path);
            if let (Ok(img), true) = (l.result, self.thumb_keep.contains(&id)) {
                self.timing.refined += 1;
                match self.renderer.as_mut() {
                    Some(r) => {
                        if r.upload_thumb(id, &img).is_err() && r.is_lost() {
                            // The card is gone, not the picture: keep the pixels for the new device.
                            self.lost.keep(id, img);
                        }
                    }
                    None => {
                        self.staged.retain(|(i, _)| *i != id);
                        self.staged.push((id, img));
                        self.cpu_thumb(id);
                    }
                }
                invalidate(self.hwnd);
            }
        }
        // What the warming made is in the disk cache; the pictures themselves are not wanted here.
        while let Some(l) = self.warm.try_recv() {
            if !l.cancelled {
                self.warm_done.insert(model::path_id(&l.path));
            }
        }
    }

    /// Nothing is waiting for the screen: make the thumbnails of the rest of the folder, nearest first (forward, then back), so
    /// that scrolling there finds them in the disk cache. A folder of over 4000 pictures is left alone.
    pub fn request_warm(&mut self) {
        if self.thumbs.pending() > 0 || !self.refine_list.is_empty() || self.warm.pending() > 0 {
            return;
        }
        let n = self.listing.len();
        if n == 0 || n > 4000 {
            return;
        }
        let g = self.grid();
        let range = g.visible_with_margin(g.clamp(self.scroll), KEEP_ROWS);
        let (lo, hi) = (range.start.min(n), range.end.min(n));
        let mut order: Vec<usize> = (hi..n.min(hi + 80)).collect();
        order.extend((lo.saturating_sub(40)..lo).rev());
        let mut todo: Vec<PathBuf> = Vec::new();
        for i in order {
            let Some(e) = self.listing.get(i) else { continue };
            if e.is_dir() || !e.has_thumb() || self.warm_done.contains(&e.id) {
                continue;
            }
            todo.push(e.path.clone());
            if todo.len() >= 40 {
                break;
            }
        }
        if !todo.is_empty() {
            self.warm.request(todo);
        }
    }

    pub fn upload_staged(&mut self) {
        let Some(r) = self.renderer.as_mut() else { return };
        for (id, img) in self.staged.drain(..) {
            if r.upload_thumb(id, &img).is_err() && r.is_lost() {
                // The card is gone, not the picture: keep the pixels for the new device.
                self.lost.keep(id, img);
            }
        }
    }

    /// Record how long it took for every visible thumbnail to be on screen (once per opened folder).
    pub fn check_visible_ready(&mut self) {
        if self.timing.visible_ready_ms.is_some() || self.listing.len() == 0 {
            return;
        }
        let g = self.grid();
        let vis = g.visible(g.clamp(self.scroll));
        // Only count what is really inside the window (the last row may be cut), and only what has a thumbnail to wait for.
        let (area_top, area_bottom) = (g.area[1], g.area[3]);
        let mut total = 0;
        let mut ready = 0;
        for i in vis {
            let r = g.rect(i, g.clamp(self.scroll));
            if r[3] <= area_top || r[1] >= area_bottom {
                continue;
            }
            let Some(e) = self.listing.get(i) else { continue };
            if !e.has_thumb() {
                continue;
            }
            total += 1;
            if self.has_thumb(e.id) || self.thumb_failed.contains_key(&e.id) {
                ready += 1;
            }
        }
        if ready < total || self.loading.is_some() {
            return;
        }
        // Wait for the GPU too: "on screen" needs a frame.
        if self.renderer.is_none() && self.cpu.is_none() {
            return;
        }
        let ms = match self.timing.nav_start {
            Some(t) => t.elapsed().as_secs_f64() * 1000.0,
            None => self.ms_since_start(),
        };
        self.timing.visible_ready_ms = Some(ms);
        self.timing.visible_count = total;
        self.update_title();
    }

    // ---- right panel: preview and details -------------------------------------------------------------

    /// The timer fired: load the preview / details of the focused item.
    pub fn load_info(&mut self) {
        kill_timer(self.hwnd, TIMER_INFO);
        if !self.panels.right_shown() {
            return;
        }
        let Some(e) = self.sel.cursor.and_then(|c| self.listing.get(c)) else {
            self.info = None;
            self.info_for = None;
            return;
        };
        let (id, path, is_dir, has_thumb, kind, ext) = (e.id, e.path.clone(), e.is_dir(), e.has_thumb(), e.kind, e.ext.clone());
        if self.info_for == Some(id) {
            return;
        }
        self.info_for = Some(id);
        self.info = None;
        self.right_scroll = 0.0;
        self.pv_begin(id, path.clone(), kind, &ext);
        if has_thumb && !self.hist.contains_key(&id) {
            self.preview_wanted = Some((id, path.clone()));
            self.previews.request(vec![path.clone()]);
        }
        if !is_dir {
            let (tx, wake) = (self.tx.clone(), self.wake.clone());
            std::thread::spawn(move || {
                let _ = tx.send(Msg::Info(info::collect(&path, id)));
                wake();
            });
        }
        invalidate(self.hwnd);
    }

    fn drain_previews(&mut self) {
        while let Some(l) = self.previews.try_recv() {
            if l.cancelled {
                continue;
            }
            let id = model::path_id(&l.path);
            if let Ok(img) = l.result {
                let wanted = self.preview_wanted.as_ref().map(|(w, _)| *w == id).unwrap_or(false);
                if !wanted {
                    continue;
                }
                self.hist.insert(id, info::histogram(&img));
                if self.hist.len() > 64 {
                    let keep = self.info_for;
                    self.hist.retain(|k, _| Some(*k) == keep);
                }
                if let Some(r) = self.renderer.as_mut() {
                    if r.upload_thumb(info::preview_key(id), &img).is_err() && r.is_lost() {
                        // The card is gone, not the picture: keep the pixels for the new device.
                        self.lost.keep(info::preview_key(id), img);
                    }
                }
                self.preview_id = Some(id);
                invalidate(self.hwnd);
            }
        }
    }

    // ---- events ------------------------------------------------------------------------------------

    pub fn handle(&mut self, ev: Event) {
        match ev {
            Event::Resize { width, height } => {
                self.size = (width, height);
                if let Some(r) = self.renderer.as_mut() {
                    let _ = r.resize(width, height);
                }
                self.recover_device(); // the resize may have found the device gone
                self.relayout();
                self.clamp_scroll();
                self.request_thumbs();
                if self.renderer.is_none() {
                    self.cpu_full();
                }
                invalidate(self.hwnd);
            }
            Event::Dpi(scale) => {
                self.dpi = scale;
                self.relayout();
                self.clamp_scroll();
                self.request_thumbs();
                invalidate(self.hwnd);
            }
            Event::Paint => {
                if self.renderer.is_none() {
                    self.cpu_full();
                } else {
                    self.draw();
                }
            }
            Event::User => self.on_user(),
            Event::Timer(id) => self.on_timer(id),
            // Test hook (only reachable through WM_NV_INJECT_KEY; no real key has this code): the graphics device is
            // lost as if the driver had restarted, so the recovery can be run.
            Event::Key(0xFF20) => {
                if let Some(r) = self.renderer.as_mut() {
                    r.simulate_loss();
                }
                self.recover_device();
            }
            Event::Key(vk) => {
                // The help page swallows the keys itself (including F10 / Alt menu keys), see on_key.
                if self.help || !self.menubar_key(vk) {
                    self.on_key(vk);
                }
            }
            Event::AltTap => {
                if self.active.is_none() && !self.help {
                    self.menubar.alt_tap();
                    invalidate(self.hwnd);
                }
            }
            Event::Char(c) => self.on_char(c),
            Event::Wheel { delta, x, y, ctrl } => self.on_wheel(delta, x, y, ctrl),
            Event::MouseDown { x, y, ctrl } => {
                if self.help {
                    // On the help page only the credit links do anything; a click elsewhere is swallowed.
                    if let Some((_, url)) = self.help_links.iter().find(|(r, _)| (x as f32) >= r[0] && (x as f32) < r[2] && (y as f32) >= r[1] && (y as f32) < r[3]) {
                        nv_win::shell::open_url(url);
                    }
                    return;
                }
                if !self.menubar_press(x, y) {
                    self.on_mouse_down(x, y, ctrl, false)
                }
            }
            Event::DoubleClick { x, y, ctrl } => {
                if self.help {
                    return;
                }
                if !self.menubar_press(x, y) {
                    self.on_mouse_down(x, y, ctrl, true)
                }
            }
            // A third quick click has nothing of its own here (its first press was handled as an ordinary click).
            Event::TripleClick { .. } => {}
            Event::MouseMove { x, y, left_down } => {
                if self.pick.on {
                    invalidate(self.hwnd); // the read-out follows the pointer
                }
                if !left_down && self.menubar.pointer(x, y, self.dpi) {
                    self.sync_menubar_inset();
                    invalidate(self.hwnd);
                }
                self.on_mouse_move(x, y, left_down)
            }
            Event::MouseUp => self.on_mouse_up(),
            Event::RightClick { x, y } => {
                if !self.help {
                    self.on_right_click(x, y)
                }
            }
            Event::MiddleClick => {
                if !self.help {
                    self.on_middle_click()
                }
            }
            Event::Open { path, enter, .. } => {
                // The viewer (or a second launch) says where we should be: window or fullscreen as it was.
                if let Some(s) = nv_win::winstate::load() {
                    if s.fullscreen != nv_win::is_fullscreen() {
                        crate::draw::toggle_fullscreen(self);
                    }
                }
                nv_win::instance::bring_to_front(self.hwnd);
                if let Some(p) = path {
                    // A picture may have been rewritten or a copy added meanwhile (NuEditor): read the folder again, on that picture.
                    let p = Path::new(&p);
                    if p.parent().map(|d| same_dir(&self.listing.dir, d)).unwrap_or(false) {
                        // Its thumbnail may be out of date (burned in, or its pair file changed): make it again.
                        self.forget_rewritten(&[p.to_path_buf()]);
                        self.refresh(vec![p.to_path_buf()]);
                    } else {
                        self.show_path(p);
                    }
                    if enter && p.is_file() && nv_core::archive_tools::opens_as_folder(p) {
                        self.open_archive(p.to_path_buf(), None);
                    }
                }
            }
            Event::Drop { paths, x, y } => self.on_drop(paths, x, y),
            Event::Close => {
                self.stop_watch(crate::watch::WatchState::Off);
                self.save_state();
                // Closing the gallery closes the program: a viewer it opened goes with it.
                if self.viewer_started {
                    nv_win::instance::close_window(nv_win::instance::Program::Viewer);
                }
                if self.editor_started {
                    nv_win::instance::close_window(nv_win::instance::Program::Editor);
                }
                if self.job.is_some() {
                    if let Some(j) = &self.job {
                        j.cancel.store(true, Ordering::Relaxed);
                    }
                }
            }
        }
    }

    pub fn save_state(&mut self) {
        self.persist.view = self.mode;
        self.persist.show = self.listing.show;
        self.persist.folders = self.listing.folders;
        self.persist.sort = self.listing.order.key;
        self.persist.sort_desc = self.listing.order.descending;
        self.persist.fact_sort = self.listing.fact_sort;
        self.persist.group = self.listing.group.by;
        self.persist.group_desc = self.listing.group.descending;
        self.persist.pin_top = self.panels.pin_top;
        self.persist.pin_left = self.panels.pin_left;
        self.persist.pin_right = self.panels.pin_right;
        self.persist.search_scope = self.search.scope;
        self.persist.save();
        // The viewer walks the folder in the same order as the gallery shows it. It has no fact columns: a sort by one
        // is handed over as name order (the honest nearest it knows).
        let s = Settings::load();
        let (key, descending) = if self.listing.fact_sort.is_some() { (SortKey::Name, false) } else { (self.listing.order.key, self.listing.order.descending) };
        if s.sort != key || s.sort_desc != descending {
            let _ = Settings::change(|s| (s.sort, s.sort_desc) = (key, descending));
        }
    }

    fn on_user(&mut self) {
        self.recover_device(); // the device-removed wait wakes us here
        // The GPU device arrives from its own thread.
        if self.renderer.is_none() {
            if let Ok(r) = self.gpu_rx.try_recv() {
                match r {
                    Ok(gpu) => match Renderer::from_device(gpu, self.hwnd, self.size.0, self.size.1) {
                        Ok(mut rend) => {
                            // The driver's "device removed" event wakes the window, so a loss is noticed without a frame being drawn.
                            rend.watch_loss(self.wake.clone());
                            self.renderer = Some(rend);
                            self.cpu = None;
                            self.timing.gpu_ms = Some(self.ms_since_start());
                            self.upload_staged();
                            invalidate(self.hwnd);
                        }
                        Err(e) => set_title(self.hwnd, &format!("NuGallery — renderer failed: {e}  [NV-5002]")),
                    },
                    Err(e) => set_title(self.hwnd, &format!("NuGallery — GPU init failed: {e}  [NV-5002]")),
                }
            }
        }
        // Changes another program made in the folder (the watcher wakes the window like any background work).
        self.watch_pump();
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::Scanned { gen, dir, result, select, keep_view } => {
                    if gen == self.scan_gen {
                        let mut select = select;
                        select.extend(std::mem::take(&mut self.pending_select));
                        self.on_scanned(dir, result, select, keep_view);
                        if let Some(p) = self.enter_pending.take() {
                            self.open_archive(p, None);
                        }
                    }
                }
                Msg::Ratings { gen, items } => self.on_ratings(gen, items),
                Msg::Hashes { gen, items } => self.on_hashes(gen, items),
                Msg::Facts { gen, items } => self.on_facts(gen, items),
                Msg::Info(data) => {
                    if self.info_for == Some(data.id) {
                        self.info = Some(data);
                        invalidate(self.hwnd);
                    }
                }
                Msg::FolderSize { gen, bytes, files, folders, done } => {
                    if gen == self.folder_size.gen {
                        self.folder_size = FolderSize { gen, bytes, files, folders, done };
                        if self.panels.left_shown() {
                            invalidate(self.hwnd);
                        }
                    }
                }
                Msg::AnimFrame { id, img, delay, total, label } => self.pv_frame(id, img, delay, total, label),
                Msg::Mesh { id, mesh } => self.pv_mesh(id, mesh),
                Msg::MeshFrame { id, img } => self.pv_mesh_frame(id, img),
                Msg::BigPreview { id, img } => self.pv_big(id, img),
                Msg::PickLoaded { id, data } => self.pick_loaded(id, *data),
                Msg::PreviewPlayer { id, result } => self.pv_media_ready(id, result),
                Msg::CollectionChecked { file, missing, total } => self.on_collection_checked(file, missing, total),
                Msg::SearchHits { gen, hits, folders, unreadable, current, found, hidden, online, capped, done } => {
                    self.on_search_hits(gen, hits, folders, unreadable, current, found, hidden, online, capped, done);
                }
                Msg::SearchChecked { gen, items } => self.on_search_checked(gen, items),
                Msg::DriveLabel { root, label } => {
                    self.tree.set_drive_label(&root, &label);
                    self.drive_labels.insert(root, label);
                    if self.panels.left_shown() {
                        invalidate(self.hwnd);
                    }
                }
                Msg::TreeReady(mut tree) => {
                    for (root, label) in &self.drive_labels {
                        tree.set_drive_label(root, label);
                    }
                    self.tree = tree;
                    self.tree_for = PathBuf::new();
                    self.reveal_tree();
                    if self.panels.left_shown() {
                        invalidate(self.hwnd);
                    }
                }
                Msg::JobProgress(text) => {
                    self.job_text = text;
                    invalidate(self.hwnd);
                }
                Msg::Archive(d) => self.archive_pending = Some(d),
                Msg::ArchiveShow { archive, dir, damaged, files, viewable } => self.enter_archive(archive, dir, damaged, Some((files, viewable))),
                Msg::ArchiveTick => {
                    if self.archive.is_some() && self.loading.is_none() {
                        self.refresh(Vec::new());
                    }
                }
                Msg::ComicReady { path, pages } => {
                    if pages.is_ok() {
                        self.launch_viewer(&path, false);
                    } else {
                        self.comic_fallback = Some(path); // the probe job still owns the only job slot
                    }
                }
                Msg::JobDone(r) => {
                    self.job = None;
                    self.job_text.clear();
                    let made = self.undo_pending.lock().map(|mut p| p.drain(..).collect::<Vec<_>>()).unwrap_or_default();
                    for step in made {
                        self.push_undo(step);
                    }
                    if !r.message.is_empty() {
                        self.toast(r.message);
                    }
                    let stale = std::mem::take(&mut self.rewritten);
                    if !stale.is_empty() {
                        self.forget_rewritten(&stale);
                    }
                    if r.refresh {
                        self.refresh(r.select);
                    }
                    if let Some(d) = self.archive_pending.take() {
                        self.archive_done(*d);
                    }
                    if let Some(path) = self.comic_fallback.take() {
                        self.open_archive(path, None);
                    }
                }
            }
        }
        self.drain_thumbs();
        self.drain_refine();
        self.drain_previews();
        self.pv_media_pump();
        // A frame is waiting for the GPU: draw it as soon as it exists.
        if self.renderer.is_some() && self.timing.first_frame_ms.is_none() {
            invalidate(self.hwnd);
        }
        self.check_visible_ready();
        self.maybe_report();
    }

    /// `--bench-out`: write the start-up timings once everything visible is ready (and optionally exit).
    fn maybe_report(&mut self) {
        let Some(path) = self.opts.bench_out.clone() else { return };
        if self.timing.reported || self.timing.visible_ready_ms.is_none() || self.timing.first_frame_ms.is_none() {
            return;
        }
        self.timing.reported = true;
        let f = |v: Option<f64>| v.map(|x| format!("{x:.1}")).unwrap_or_else(|| "n/a".into());
        let text = format!(
            "quick={} refined={}\nwindow_ms={}\nlisting_ms={}\ngpu_ms={}\nfirst_thumb_ms={}\ncpu_frame_ms={}\nfirst_frame_ms={}\nvisible_ready_ms={}\nvisible_count={}\nitems={}\n",
            self.timing.quick,
            self.timing.refined,
            f(self.timing.window_ms),
            f(self.timing.listing_ms),
            f(self.timing.gpu_ms),
            f(self.timing.first_thumb_ms),
            f(self.timing.cpu_frame_ms),
            f(self.timing.first_frame_ms),
            f(self.timing.visible_ready_ms),
            self.timing.visible_count,
            self.listing.len()
        );
        let _ = std::fs::write(&path, text);
        if self.opts.bench_exit {
            nv_win::quit();
        }
    }

    fn on_timer(&mut self, id: u32) {
        match id {
            TIMER_TOAST => {
                kill_timer(self.hwnd, TIMER_TOAST);
                self.toast = None;
                invalidate(self.hwnd);
            }
            TIMER_INFO => self.load_info(),
            crate::hints::TIMER_TIP => self.tip_tick(),
            crate::treeui::TIMER_DRAG => self.drag_tick(),
            crate::preview::TIMER_PREVIEW => self.pv_tick(),
            TIMER_EDGE => self.edge_tick(),
            TIMER_TASKBAR => self.taskbar_tick(),
            TIMER_UPSCALE => self.upscale_watch_tick(),
            TIMER_SETTINGS => self.follow_settings(),
            TIMER_SEARCH => {
                kill_timer(self.hwnd, TIMER_SEARCH);
                self.search_typing_timer();
            }
            crate::watch::TIMER_WATCH => self.watch_tick(),
            TIMER_LOST => self.recover_device(),
            TIMER_CURSOR => {
                kill_timer(self.hwnd, TIMER_CURSOR);
            }
            _ => {}
        }
    }

    // ---- edges: panels and the Windows taskbar -------------------------------------------------------

    pub fn fullscreen_timers(&mut self, on: bool) {
        if on {
            set_timer(self.hwnd, TIMER_TASKBAR, 80);
        } else {
            kill_timer(self.hwnd, TIMER_TASKBAR);
            self.taskbar_shown = false;
            self.edge_ticks = 0;
        }
    }

    /// Fullscreen: the pointer on the bottom row shows the Windows taskbar (the bottom edge's panel).
    pub fn taskbar_tick(&mut self) {
        if !nv_win::is_fullscreen() {
            kill_timer(self.hwnd, TIMER_TASKBAR);
            return;
        }
        let (cx, cy) = nv_win::cursor_pos();
        let (l, _, r, b) = nv_win::monitor_rect(self.hwnd);
        let in_x = cx >= l && cx < r;
        if !self.taskbar_shown {
            if !nv_win::is_foreground(self.hwnd) {
                return;
            }
            if in_x && cy >= b - 1 {
                self.edge_ticks = self.edge_ticks.saturating_add(1);
                if self.edge_ticks >= 2 {
                    nv_win::set_taskbar_hidden(self.hwnd, false);
                    self.taskbar_shown = true;
                }
            } else {
                self.edge_ticks = 0;
            }
        } else if !in_x || cy < b - nv_win::taskbar_height() - 6 {
            nv_win::set_taskbar_hidden(self.hwnd, true);
            self.taskbar_shown = false;
            self.edge_ticks = 0;
        }
    }

    /// Which edge (1 left, 2 right, 3 top) the pointer is on, if any.
    fn edge_of(&self, x: i32, y: i32) -> Option<u8> {
        let z = (chrome::EDGE_ZONE * self.dpi).max(2.0) as i32;
        let (w, _) = (self.size.0 as i32, self.size.1 as i32);
        if y < z {
            Some(3)
        } else if x < z {
            Some(1)
        } else if x >= w - z {
            Some(2)
        } else {
            None
        }
    }

    fn on_edge_move(&mut self, x: i32, y: i32) {
        match self.edge_of(x, y) {
            Some(e) if self.edge.map(|(k, _)| k) != Some(e) => {
                self.edge = Some((e, Instant::now()));
                set_timer(self.hwnd, TIMER_EDGE, 16);
            }
            None => {
                self.edge = None;
            }
            _ => {}
        }
        // The panel comes out the moment the pointer touches its edge (no waiting for the timer).
        if self.edge.is_some() {
            self.edge_tick();
        }
        if self.panels.top_open || self.panels.left_open || self.panels.right_open {
            set_timer(self.hwnd, TIMER_EDGE, 16);
        }
    }

    /// Slides panels out after the pointer has rested on their edge, and away after it has left them.
    pub fn edge_tick(&mut self) {
        let (x, y) = self.last_mouse;
        let (fx, fy) = (x as f32, y as f32);
        let mut changed = false;
        if let Some((e, since)) = self.edge {
            if since.elapsed() >= EDGE_DWELL {
                match e {
                    1 if !self.panels.left_open => {
                        self.panels.left_open = true;
                        changed = true;
                    }
                    2 if !self.panels.right_open => {
                        self.panels.right_open = true;
                        changed = true;
                    }
                    3 if !self.panels.top_open => {
                        self.panels.top_open = true;
                        changed = true;
                    }
                    _ => {}
                }
                self.edge = None;
            }
        }
        // Leaving: a panel stays while the pointer is on it (or on its edge) or a box inside it has the keyboard.
        let typing = self.active.is_some();
        let on_edge = self.edge_of(x, y);
        let slack = 3.0 * self.dpi;
        let near = |r: Option<[f32; 4]>| r.map(|r| fx >= r[0] - slack && fx < r[2] + slack && fy >= r[1] - slack && fy < r[3] + slack).unwrap_or(false);
        let keep_top = typing || near(self.chrome.top) || on_edge == Some(3);
        let keep_left = near(self.chrome.left) || on_edge == Some(1);
        let keep_right = (typing && matches!(self.active.as_ref().map(|a| &a.focus), Some(Focus::Meta(_)))) || near(self.chrome.right) || on_edge == Some(2);
        let mut any_open = false;
        for (open, keep) in [(&mut self.panels.top_open, keep_top), (&mut self.panels.left_open, keep_left), (&mut self.panels.right_open, keep_right)] {
            if *open {
                if keep {
                    self.left_since = None;
                    any_open = true;
                } else {
                    let since = *self.left_since.get_or_insert_with(Instant::now);
                    if since.elapsed() >= EDGE_LEAVE {
                        *open = false;
                        self.left_since = None;
                        changed = true;
                    } else {
                        any_open = true;
                    }
                }
            }
        }
        if !any_open && self.edge.is_none() {
            kill_timer(self.hwnd, TIMER_EDGE);
        }
        if changed {
            self.relayout();
            self.panels_changed();
        }
    }

    /// The set of visible panels changed: re-fit the items and refresh what a newly shown panel needs.
    pub fn panels_changed(&mut self) {
        self.relayout();
        self.clamp_scroll();
        self.reveal_tree();
        if self.panels.right_shown() {
            set_timer(self.hwnd, TIMER_INFO, INFO_DEBOUNCE_MS);
        }
        self.request_thumbs();
        invalidate(self.hwnd);
    }

    // ---- view settings --------------------------------------------------------------------------------

    pub fn set_mode(&mut self, m: ViewMode) {
        if self.mode == m {
            return;
        }
        self.mode = m;
        // Keep the focused item in view in the new layout.
        let g = self.grid();
        self.scroll = self.sel.cursor.map(|c| g.scroll_to_center(c)).unwrap_or(0.0);
        self.request_thumbs();
        self.sync_facts();
        // The details view wants facts the thumbnail view did not: read the rows now in view.
        self.queue_new_facts();
        self.save_state();
        invalidate(self.hwnd);
    }

    pub fn set_cell(&mut self, logical: f32) {
        let before = self.sel.cursor;
        self.persist.cell = logical.clamp(CELL_MIN, CELL_MAX);
        if self.mode != ViewMode::Thumbs {
            self.mode = ViewMode::Thumbs;
        }
        let g = self.grid();
        self.scroll = before.map(|c| g.scroll_to_show(c, g.clamp(self.scroll))).unwrap_or(0.0);
        self.clamp_scroll();
        self.request_thumbs();
        invalidate(self.hwnd);
    }

    /// Ctrl + wheel: a step bigger or smaller (about one column more or less).
    pub fn zoom_cells(&mut self, notches: f32) {
        self.set_cell(self.persist.cell * 1.1f32.powf(notches));
    }

    pub fn cell_level(&mut self, n: usize) {
        if let Some(&c) = CELL_LEVELS.get(n) {
            self.set_cell(c);
            self.toast(nv_text::tf("toast.thumbnail_size", &[&(n + 1)]));
        }
    }

    pub fn reset_cell(&mut self) {
        self.set_cell(CELL_DEFAULT);
        self.toast("Thumbnail size reset");
    }

    pub fn set_sort(&mut self, key: SortKey) {
        if self.listing.order.key == key && self.listing.order.shuffle.is_none() && self.listing.fact_sort.is_none() {
            self.listing.order.descending = !self.listing.order.descending;
        } else {
            self.listing.order.key = key;
            self.listing.order.descending = false;
        }
        self.listing.fact_sort = None;
        self.listing.order.shuffle = None;
        self.shuffle_seed = None;
        self.rearrange_keeping_focus();
        self.save_state();
    }

    /// A "Sort by" line: the shared folder key, or a details column.
    pub fn sort_by(&mut self, s: crate::columns::GallerySort) {
        match s {
            crate::columns::GallerySort::Key(k) => self.set_sort(k),
            crate::columns::GallerySort::Column(c) => self.sort_by_column(c),
        }
    }

    /// A "View" line: the view mode, or the details columns.
    pub fn run_view(&mut self, v: crate::state::ViewCmd) {
        use crate::state::ViewCmd;
        match v {
            ViewCmd::Mode(m) => self.set_mode(m),
            ViewCmd::Column(c) => self.toggle_column(c),
            ViewCmd::AllColumns => self.set_columns(crate::columns::Columns::all()),
            ViewCmd::DefaultColumns => self.set_columns(crate::columns::Columns::default_set()),
        }
    }

    /// A click on a details header (or a "Sort by" line): sort by that column, a second time reverses it. The plain
    /// columns keep using the shared `SortKey`; the others are the gallery's own key on top of it.
    pub fn sort_by_column(&mut self, col: crate::columns::Col) {
        let same = match col.base_key() {
            Some(k) => self.listing.fact_sort.is_none() && self.listing.order.key == k && self.listing.order.shuffle.is_none(),
            None => self.listing.fact_sort == Some(col) && self.listing.order.shuffle.is_none(),
        };
        if same {
            self.listing.order.descending = !self.listing.order.descending;
        } else {
            match col.base_key() {
                Some(k) => {
                    self.listing.fact_sort = None;
                    self.listing.order.key = k;
                }
                None => self.listing.fact_sort = Some(col),
            }
            self.listing.order.descending = false;
        }
        // Any header click ends a shuffle: the arrow on the column is what the order is now.
        self.listing.order.shuffle = None;
        self.shuffle_seed = None;
        self.rearrange_keeping_focus();
        self.sync_facts();
        self.save_state();
    }

    /// Show or hide a details column (the header menu, View > Columns).
    pub fn toggle_column(&mut self, col: crate::columns::Col) {
        self.set_columns(self.persist.columns.toggle(col));
    }

    pub fn set_columns(&mut self, columns: crate::columns::Columns) {
        self.persist.columns = columns;
        self.clamp_scroll();
        self.sync_facts();
        self.request_thumbs();
        self.save_state();
        invalidate(self.hwnd);
    }

    /// Is the Folder column useful here? Only when the listing is not one folder (a collection lists paths from
    /// many; a search does too); otherwise it is not shown and not offered.
    pub fn folder_column(&self) -> bool {
        self.listing.is_collection() || self.listing.is_search()
    }

    /// The columns of the details view, laid out for the window (see `columns::layout`).
    pub fn columns_layout(&self) -> Vec<(crate::columns::Col, f32, f32)> {
        // Tags only takes room when a listed file could show one.
        let tags = self.listing.facts.values().any(|f| !f.tags.is_empty());
        crate::columns::layout(self.chrome.area, self.dpi, &self.persist.columns, self.folder_column(), tags)
    }

    /// Group view: group by `by` (choosing the one that is already on keeps it).
    pub fn set_group(&mut self, by: crate::groups::GroupBy) {
        self.listing.group.by = by;
        self.after_group_change();
    }

    pub fn set_group_dir(&mut self, descending: bool) {
        self.listing.group.descending = descending;
        self.after_group_change();
    }

    /// None > Type > App > Name > Date > Size > None.
    pub fn cycle_group(&mut self) {
        self.listing.group.by = self.listing.group.by.next();
        self.after_group_change();
        let g = self.listing.group;
        self.toast(if g.on() {
            let by = nv_text::tr(g.by.label()).into_owned();
            let dir = nv_text::t(if g.descending { "sort.descending" } else { "sort.ascending" });
            nv_text::tf("toast.grouped_by", &[&by, &dir])
        } else {
            "Groups off".to_string()
        });
    }

    fn after_group_change(&mut self) {
        self.rearrange_keeping_focus();
        self.save_state();
    }

    /// Select every item of group `b` (a click on its header).
    pub fn select_group(&mut self, b: usize, add: bool) {
        let g = self.grid();
        let Some(band) = g.bands.get(b).copied() else { return };
        if !add {
            self.sel.clear();
        }
        for i in band.start..band.end {
            if let Some(e) = self.listing.get(i) {
                self.sel.ids.insert(e.id);
            }
        }
        self.sel.cursor = Some(band.start);
        self.sel.anchor = Some(band.start);
        self.update_title();
        invalidate(self.hwnd);
    }

    /// Arrow up / down: a row up or down, crossing group borders (in a plain list: `cols` items).
    fn move_vertical(&mut self, down: bool) {
        let g = self.grid();
        if g.has_groups() {
            if let Some(to) = g.vertical(self.sel.cursor.unwrap_or(0), down) {
                self.move_cursor_to(to);
            }
        } else {
            let cols = g.cols as isize;
            self.move_cursor(if down { cols } else { -cols });
        }
    }

    pub fn set_show(&mut self, show: Show) {
        self.listing.show = show;
        if self.listing.is_search() {
            // The walk counted with the old choice: run it again with the same words and criteria (so hits the
            // old Show hid can come back).
            self.start_walk(self.search.scope);
            self.save_state();
            return;
        }
        self.rearrange_keeping_focus();
        self.save_state();
    }

    pub fn toggle_shuffle(&mut self) {
        if self.listing.order.shuffle.is_some() {
            self.listing.order.shuffle = None;
            self.shuffle_seed = None;
            self.toast("Shuffle off");
        } else {
            self.rng ^= self.rng << 13;
            self.rng ^= self.rng >> 7;
            self.rng ^= self.rng << 17;
            self.listing.order.shuffle = Some(self.rng);
            self.shuffle_seed = Some(self.rng);
            self.toast("Shuffled — the viewer follows this order");
        }
        self.rearrange_keeping_focus();
    }

    /// Re-sort / re-filter, keeping the same item focused and the selection.
    pub fn rearrange_keeping_focus(&mut self) {
        let focused = self.sel.cursor.and_then(|c| self.listing.get(c)).map(|e| e.id);
        self.listing.rearrange();
        self.sel.cursor = focused.and_then(|id| self.listing.position_of(id)).or(if self.listing.len() > 0 { Some(0) } else { None });
        self.sel.anchor = self.sel.cursor;
        let g = self.grid();
        self.scroll = match self.sel.cursor {
            Some(c) => g.scroll_to_show(c, g.clamp(self.scroll)),
            None => 0.0,
        };
        self.clamp_scroll();
        self.request_thumbs();
        // The view may hold entries the facts pass never saw (a filter cleared): read them too.
        self.queue_new_facts();
        self.queue_new_ratings();
        self.update_title();
        invalidate(self.hwnd);
    }

    /// The search words: in scope "This folder" they filter the folder at once (with the criteria in force); in the
    /// other scopes they are what the next walk looks for. An emptied box never takes the focus away: it stays
    /// open for the next word (the folder comes back behind it, or the results stay when criteria are in force).
    pub fn set_search(&mut self, text: &str) {
        // Nothing at all when the text did not change (Delete or Backspace in a box that was already empty).
        if self.listing.search == text {
            return;
        }
        self.listing.search = text.to_string();
        match self.search.scope {
            crate::search::Scope::Folder => {
                self.listing.criteria = (!self.search.criteria.is_empty()).then(|| self.search.criteria.clone());
                self.rearrange_keeping_focus();
            }
            _ => {
                if text.trim().is_empty() && self.listing.is_search() && self.search.criteria.is_empty() {
                    // The folder comes back behind the box; the box (and its caret) stays for the next word.
                    let typing = self.active.take();
                    self.leave_search(true, false);
                    self.active = typing;
                }
                // With criteria in force the results stay: they are still an answer to them (Enter walks again).
                invalidate(self.hwnd);
            }
        }
    }

    // ---- text boxes -----------------------------------------------------------------------------------

    pub fn start_input(&mut self, focus: Focus, ti: TextInput) {
        self.active = Some(Active { focus, ti, error: None });
        invalidate(self.hwnd);
    }

    pub fn focus_path_box(&mut self) {
        self.panels.top_open = true;
        self.relayout();
        let text = self.listing.dir.display().to_string();
        self.start_input(Focus::Path, TextInput::selected(&text));
        set_timer(self.hwnd, TIMER_EDGE, 16);
        self.panels_changed();
    }

    pub fn focus_search(&mut self) {
        self.panels.top_open = true;
        self.relayout();
        let text = self.listing.search.clone();
        self.start_input(Focus::Search, TextInput::selected(&text));
        set_timer(self.hwnd, TIMER_EDGE, 16);
        self.panels_changed();
    }

    /// Typing letters with nothing in a text box jumps to the first item whose name starts with them (like Explorer);
    /// the same letter again goes on to the next one.
    fn type_ahead(&mut self, c: char) {
        let now = Instant::now();
        if self.typeahead_at.map(|t| now.duration_since(t) > Duration::from_millis(1000)).unwrap_or(true) {
            self.typeahead.clear();
        }
        self.typeahead_at = Some(now);
        self.typeahead.extend(c.to_lowercase());
        let n = self.listing.len();
        if n == 0 {
            return;
        }
        let first = self.typeahead.chars().next().unwrap_or(' ');
        let repeated = self.typeahead.chars().all(|x| x == first);
        let key: String = if repeated { first.to_string() } else { self.typeahead.clone() };
        let cur = self.sel.cursor.unwrap_or(0);
        let start = if repeated { (cur + 1) % n } else { cur };
        for k in 0..n {
            let i = (start + k) % n;
            if self.listing.get(i).map(|e| e.name.to_lowercase().starts_with(&key)).unwrap_or(false) {
                self.select_only(i);
                return;
            }
        }
    }

    fn on_char(&mut self, c: char) {
        if self.help {
            return; // the help page has no text of its own
        }
        if self.active.is_none() {
            if c.is_alphanumeric() && !('1'..='5').contains(&c) {
                self.type_ahead(c);
            }
            return;
        }
        let Some(a) = self.active.as_mut() else { return };
        a.ti.insert(c);
        a.error = None;
        self.after_text_change();
    }

    fn after_text_change(&mut self) {
        let typed = self.active.as_ref().filter(|a| a.focus == Focus::Search).map(|a| a.ti.text());
        if let Some(t) = typed {
            // Through `set_search`: an emptied box stays open, and the scope decides what happens behind it.
            self.set_search(&t);
            if !t.trim().is_empty() && self.search.scope == crate::search::Scope::Subfolders && t.trim().chars().count() >= 2 {
                // 400 ms after the last letter the walk starts by itself (Enter starts it at once).
                set_timer(self.hwnd, TIMER_SEARCH, 400);
            }
        }
        invalidate(self.hwnd);
    }

    /// Keys while a text box has the keyboard. Returns true if the key was used.
    fn input_key(&mut self, vk: u32) -> bool {
        let m = nv_win::modifiers();
        let Some(a) = self.active.as_mut() else { return false };
        let out = a.ti.key(vk, m.ctrl, m.shift);
        match out {
            Outcome::Ignored => {
                // Keys that mean something to the window even while typing: nothing; swallow plain letters (they come as chars).
                !m.ctrl && !m.alt
            }
            Outcome::Handled => {
                a.error = None;
                self.after_text_change();
                true
            }
            Outcome::Tab => true,
            Outcome::Escape => {
                // In the search box Esc first stops a running walk (the hits stay), then leaves the results; a plain
                // folder search just clears the words.
                let in_search = matches!(self.active.as_ref().map(|a| &a.focus), Some(Focus::Search));
                if in_search && (self.search.running || self.listing.is_search()) {
                    self.search_escape();
                } else {
                    let was = self.active.take();
                    if let Some(Active { focus: Focus::Search, .. }) = was {
                        self.set_search("");
                    }
                }
                invalidate(self.hwnd);
                true
            }
            Outcome::Enter => {
                self.commit_input();
                true
            }
            Outcome::Clipboard(op) => {
                self.box_clip(op);
                true
            }
        }
    }

    fn commit_input(&mut self) {
        let Some(a) = self.active.take() else { return };
        let text = a.ti.text();
        match a.focus.clone() {
            Focus::Search => {
                self.listing.search = text;
                self.search_commit();
            }
            Focus::Path => {
                let p = PathBuf::from(text.trim().trim_matches('"'));
                if p.exists() {
                    self.show_path(&p);
                } else {
                    self.toast(nv_text::tf("toast.not_found", &[&p.display().to_string()]));
                    self.active = Some(Active { focus: Focus::Path, ti: a.ti, error: Some("not found".into()) });
                }
            }
            Focus::Rename(path) => self.finish_rename(path, &text, a),
            Focus::NewFolder(path) => self.finish_new_folder(path, &text, a),
            Focus::Meta(field) => self.finish_meta(field, &text),
            Focus::Collection(file) => self.finish_collection_name(file, &text, a),
        }
        invalidate(self.hwnd);
    }

    // ---- keyboard ---------------------------------------------------------------------------------------

    fn on_key(&mut self, vk: u32) {
        self.tip_hide();
        if self.help {
            // The help page is its own page: its keys act, every other key is swallowed, so none of the file
            // commands behind it (Delete, F2, Ctrl+X / V ...) runs while it is open.
            let m = nv_win::modifiers();
            match vk {
                0x1B | 0x70 => self.toggle_help(), // Esc / F1
                0x43 if !m.ctrl && !m.alt => {
                    // C: the credits and their links.
                    self.help_credits = !self.help_credits;
                    invalidate(self.hwnd);
                }
                _ => {}
            }
            return;
        }
        if self.input_key(vk) {
            return;
        }
        // A text box has the keyboard: a key it did not use is still its own. Otherwise Ctrl+Z would undo a file
        // operation, Ctrl+N would open a folder box and throw the typed text away, and so on.
        if self.active.is_some() {
            // Except the advanced search: it opens from the search box too (the box does not use its key).
            let m = nv_win::modifiers();
            if self.keys.lookup(vk, m.ctrl, m.shift, m.alt) == Some(crate::keys::GAction::AdvancedSearch) {
                self.run_gallery(crate::keys::GAction::AdvancedSearch);
            }
            return;
        }
        if vk == 0x1B && self.drag.is_some() {
            self.drag = None;
            nv_win::kill_timer(self.hwnd, crate::treeui::TIMER_DRAG);
            nv_win::invalidate(self.hwnd);
            return;
        }
        if self.tree_focus && self.panels.left_shown() && self.tree_key(vk) {
            return;
        }
        let m = nv_win::modifiers();
        let (ctrl, shift, alt) = (m.ctrl, m.shift, m.alt);
        if self.rating_key(vk, ctrl, shift, alt) {
            return;
        }
        // Alt + arrows: history and "up".
        if alt && !ctrl {
            match vk {
                0x25 => return self.go_back(),
                0x27 => return self.go_forward(),
                0x26 => return self.go_up(),
                _ => {}
            }
        }
        // Test hooks (nothing on a keyboard sends these): the commands that live in menus and dialogs.
        match vk {
            0xFFF1 => return self.batch_rename(),
            0xFFF2 => return self.batch_convert(),
            0xFFF3 => return self.batch_times(),
            0xFFF4 => return self.batch_strip(),
            0xFFF5 => return self.compress_selected(),
            0xFFF6 => return self.quick_convert(crate::menus::Preset::Png),
            0xFFF7 => return self.quick_edit(crate::menus::QuickOp::RotateRight),
            0xFFF8 => return self.extract_selected(),
            0xFFF9 => return self.make_pdf(),
            // Collections: the name box, the missing check and the clean-up (no real key sends these).
            0xFFFA => return self.prompt_collection(None),
            0xFFFB => return self.check_collection(),
            0xFFFC => return self.clean_collection(),
            // Duplicate cleanup: the Keep-best window, and the Similar pictures filter for the test that drives it.
            0xFFFD => return self.keep_best_dialog(),
            0xFFFE => {
                let next = match self.listing.sim_filter {
                    crate::model::SimFilter::Off => crate::model::SimFilter::Exact,
                    crate::model::SimFilter::Exact => crate::model::SimFilter::Similar,
                    crate::model::SimFilter::Similar => crate::model::SimFilter::Off,
                };
                return self.set_sim_filter(next);
            }
            _ => {}
        }
        // Every command with a name in the keymap (the built-in keys keep the behaviour the gallery always had, and a remap made
        // in NuViewer's Settings applies here as well). See `keys.rs`.
        if let Some(a) = self.keys.lookup(vk, ctrl, shift, alt) {
            self.run_gallery(a);
            return;
        }
        // What the keymap does not name: Esc, Backspace, up / down, the thumbnail-size digits and the default size.
        match vk {
            0x1B => self.on_escape(),
            0x08 if !ctrl && !alt => self.go_up(),
            0x26 if !ctrl && !alt => self.move_vertical(false),
            0x28 if !ctrl && !alt => self.move_vertical(true),
            0x31..=0x35 if !ctrl && !alt && !shift => self.cell_level((vk - 0x31) as usize),
            0xC0 if !shift => self.reset_cell(),
            0x60 if ctrl => self.reset_cell(),
            _ => {}
        }
    }

    /// Open or close the help page (F1, or the Help menu line). It always opens on the key table, and while it is
    /// open it swallows every key but its own (see `on_key`).
    pub fn toggle_help(&mut self) {
        self.help = !self.help;
        self.help_credits = false;
        invalidate(self.hwnd);
    }

    fn on_escape(&mut self) {
        if self.pick_escape() {
            return;
        }
        if self.help {
            self.help = false;
        } else if self.listing.is_search() || self.search.running {
            // First stops the walk (the hits stay), then leaves the results for the folder.
            self.search_escape();
        } else if let Some(j) = &self.job {
            j.cancel.store(true, Ordering::Relaxed);
            self.toast("Cancelling…");
        } else if !self.sel.ids.is_empty() {
            self.sel.clear();
            self.update_title();
        } else if !self.listing.search.is_empty() {
            self.set_search("");
        } else if self.panels.left_open || self.panels.right_open || self.panels.top_open {
            self.panels.left_open = false;
            self.panels.right_open = false;
            self.panels.top_open = false;
            self.panels_changed();
        }
        invalidate(self.hwnd);
    }

    pub fn exit(&mut self) {
        self.save_state();
        if self.viewer_started {
            nv_win::instance::close_window(nv_win::instance::Program::Viewer);
        }
        if self.editor_started {
            nv_win::instance::close_window(nv_win::instance::Program::Editor);
        }
        nv_win::quit();
    }

    // ---- mouse ----------------------------------------------------------------------------------------------

    fn on_wheel(&mut self, delta: i32, x: i32, y: i32, ctrl: bool) {
        self.tip_hide();
        if self.help {
            return;
        }
        let (fx, fy) = (x as f32, y as f32);
        // Over a panel the wheel scrolls that panel.
        if let Some(l) = self.chrome.left.filter(|l| crate::gfx::contains(*l, fx, fy)) {
            let _ = l;
            let (row_h, view_h) = (crate::draw::TREE_ROW * self.dpi, self.chrome.left.map(|l| l[3] - l[1]).unwrap_or(400.0) - crate::draw::TREE_FOOT * self.dpi - 36.0 * self.dpi);
            if nv_win::modifiers().shift {
                // Shift + wheel (or a sideways wheel): the deep rows scroll sideways.
                self.tree.hscroll -= delta as f32 / 120.0 * 60.0 * self.dpi;
                let w = self.tree_rect().map(|r| r[2] - r[0]).unwrap_or(300.0);
                self.tree.clamp_h(w);
            } else {
                self.tree.scroll -= delta as f32 / 120.0 * 3.0 * crate::draw::TREE_ROW * self.dpi;
                self.tree.clamp(row_h, view_h);
            }
            self.tip_hide();
            invalidate(self.hwnd);
            return;
        }
        if self.chrome.right.map(|r| crate::gfx::contains(r, fx, fy)).unwrap_or(false) {
            if self.preview_wheel(delta, x, y) {
                return;
            }
            self.right_scroll = (self.right_scroll - delta as f32 / 120.0 * 60.0 * self.dpi).max(0.0);
            invalidate(self.hwnd);
            return;
        }
        if self.chrome.top.map(|r| crate::gfx::contains(r, fx, fy)).unwrap_or(false) {
            return;
        }
        if ctrl {
            self.zoom_cells(delta as f32 / 120.0);
            return;
        }
        // The wheel moves the scroll bar (three rows a notch); selecting the next file is what the arrow keys are for.
        let g = self.grid();
        let before = self.scroll;
        self.scroll = g.clamp(self.scroll - delta as f32 / 120.0 * 3.0 * (g.item_h + g.gap_y));
        if self.scroll != before {
            self.request_thumbs();
            invalidate(self.hwnd);
        }
    }

    pub fn item_at(&self, x: i32, y: i32) -> Option<usize> {
        if self.chrome.over_panel(x as f32, y as f32) {
            return None;
        }
        let g = self.grid();
        g.hit(x as f32, y as f32, g.clamp(self.scroll))
    }

    fn on_middle_click(&mut self) {
        let (x, y) = self.last_mouse;
        if let Some(i) = self.item_at(x, y) {
            self.select_only(i);
            self.open_selected(false);
        }
    }

    fn on_mouse_move(&mut self, x: i32, y: i32, left_down: bool) {
        let moved = self.last_mouse != (x, y);
        self.last_mouse = (x, y);
        if moved {
            self.on_edge_move(x, y);
            let busy = left_down || self.drag.is_some() || self.rubber.is_some() || self.menubar.keyboard();
            self.tip_move(x, y, busy);
        }
        if left_down {
            self.drag_move(x, y);
        }
    }

    /// The scroll bar of the items: (track, thumb), None when everything fits.
    pub fn scrollbar(&self) -> Option<([f32; 4], [f32; 4])> {
        let g = self.grid();
        let max = g.max_scroll();
        if max <= 0.0 {
            return None;
        }
        let d = self.dpi;
        let track = [g.area[2] - 16.0 * d, g.area[1], g.area[2] - 5.0 * d, g.area[3]];
        let th = track[3] - track[1];
        let view = g.area[3] - g.area[1];
        let thumb_h = (th * view / g.content_height()).clamp(36.0 * d, th);
        let y = track[1] + (g.clamp(self.scroll) / max) * (th - thumb_h);
        Some((track, [track[0], y, track[2], y + thumb_h]))
    }

    /// Put the top of the scroll thumb at window y.
    fn scroll_thumb_to(&mut self, thumb_top: f32) {
        let Some((track, thumb)) = self.scrollbar() else { return };
        let g = self.grid();
        let range = (track[3] - track[1]) - (thumb[3] - thumb[1]);
        if range <= 0.0 {
            return;
        }
        let frac = ((thumb_top - track[1]) / range).clamp(0.0, 1.0);
        self.scroll = frac * g.max_scroll();
        self.request_thumbs();
        invalidate(self.hwnd);
    }

    fn on_mouse_up(&mut self) {
        self.sb_drag = None;
        self.tree_sb_drag = None;
        self.tree_hsb_drag = None;
        self.box_drag = false;
        if self.drag.is_some() {
            self.finish_drag();
        }
        self.preview_release();
        self.drag_from = None;
        if self.rubber.take().is_some() {
            self.update_title();
            invalidate(self.hwnd);
        }
        self.facts_sort_after_drag();
    }

    fn drag_move(&mut self, x: i32, y: i32) {
        if (self.pv.drag.is_some() || self.pv.scrubbing) && self.preview_drag(x, y) {
            return;
        }
        if self.box_drag {
            self.box_drag_to(x);
            return;
        }
        if let Some(grab) = self.tree_hsb_drag {
            if let Some(tr) = self.tree_rect() {
                self.tree.hscroll_thumb_to(tr, self.dpi, x as f32 - grab);
                invalidate(self.hwnd);
            }
            return;
        }
        if self.drag.is_some() {
            self.drag_update(x, y);
            return;
        }
        if let Some(grab) = self.tree_sb_drag {
            if let Some(tr) = self.tree_rect() {
                self.tree.scroll_thumb_to(tr, crate::draw::TREE_ROW * self.dpi, self.dpi, y as f32 - grab);
                invalidate(self.hwnd);
            }
            return;
        }
        if let Some(grab) = self.sb_drag {
            self.scroll_thumb_to(y as f32 - grab);
            return;
        }
        if let Some((sx, sy)) = self.drag_from {
            let (dx, dy) = ((x - sx) as f32, (y - sy) as f32);
            if (dx * dx + dy * dy).sqrt() > 8.0 * self.dpi {
                self.drag_from = None;
                self.begin_drag();
            }
            return;
        }
        let Some(r) = self.rubber.as_mut() else { return };
        r.now = (x as f32, y as f32);
        let (start_x, start_y, scroll0) = (r.start.0, r.start.1, r.scroll0);
        let (additive, base) = (r.additive, r.base.clone());
        let g = self.grid();
        // Auto-scroll when the band is dragged past the top or bottom of the area.
        let (top, bottom) = (g.area[1], g.area[3]);
        let before = self.scroll;
        if (y as f32) < top + 12.0 {
            self.scroll = g.clamp(self.scroll - 24.0 * self.dpi);
        } else if (y as f32) > bottom - 12.0 {
            self.scroll = g.clamp(self.scroll + 24.0 * self.dpi);
        }
        if self.scroll != before {
            self.request_thumbs();
        }
        // The band's start moves with the content.
        let start_y_now = start_y - (self.scroll - scroll0);
        let hits = g.in_rect([start_x, start_y_now, x as f32, y as f32], self.scroll);
        let mut ids: HashSet<u64> = if additive { base } else { HashSet::new() };
        for i in hits {
            if let Some(e) = self.listing.get(i) {
                ids.insert(e.id);
            }
        }
        self.sel.ids = ids;
        invalidate(self.hwnd);
    }

    fn on_mouse_down(&mut self, x: i32, y: i32, ctrl: bool, double: bool) {
        let (fx, fy) = (x as f32, y as f32);
        self.last_mouse = (x, y);
        self.tip_hide();
        if let Some(chip) = self.criteria_chip {
            if crate::gfx::contains(chip, fx, fy) {
                self.clear_criteria();
                return;
            }
        }
        if (self.pick.on || self.pick.palette_on) && self.pick_press(fx, fy) {
            return;
        }
        if !self.chrome.left.map(|r| crate::gfx::contains(r, fx, fy)).unwrap_or(false) {
            self.tree_focus = false;
        }
        // A click anywhere else ends text editing (Enter commits, a click elsewhere does not).
        if let Some(a) = &self.active {
            let inside = match a.focus {
                Focus::Path => crate::gfx::contains(self.chrome.path_box, fx, fy),
                Focus::Search => crate::gfx::contains(self.chrome.search_box, fx, fy),
                _ => false,
            };
            if inside {
                self.click_in_box(x, double);
                return;
            }
            if !matches!(a.focus, Focus::Meta(_)) || !self.chrome.right.map(|r| crate::gfx::contains(r, fx, fy)).unwrap_or(false) {
                let was = self.active.take();
                if let Some(Active { focus: Focus::Search, .. }) = was {
                    // The search words stay applied.
                }
                invalidate(self.hwnd);
            }
        }
        if let Some(b) = self.chrome.button_at(fx, fy) {
            self.on_button(b);
            return;
        }
        if self.chrome.top.map(|r| crate::gfx::contains(r, fx, fy)).unwrap_or(false) {
            // The first click puts the box in use with everything selected (like Explorer's address bar); the next ones place
            // the caret, drag to select, and a double click takes a word.
            if crate::gfx::contains(self.chrome.path_box, fx, fy) {
                self.focus_path_box();
            } else if crate::gfx::contains(self.chrome.search_box, fx, fy) {
                self.focus_search();
            }
            return;
        }
        if self.chrome.left.map(|r| crate::gfx::contains(r, fx, fy)).unwrap_or(false) {
            self.left_click(fx, fy, double);
            return;
        }
        if self.chrome.right.map(|r| crate::gfx::contains(r, fx, fy)).unwrap_or(false) {
            if !self.preview_press(fx, fy, double) {
                self.right_click_panel(fx, fy);
            }
            return;
        }
        // The scroll bar.
        if let Some((track, thumb)) = self.scrollbar() {
            let d = self.dpi;
            if contains_f([track[0] - 5.0 * d, track[1], track[2] + 3.0 * d, track[3]], fx, fy) {
                if contains_f(thumb, fx, fy) {
                    self.sb_drag = Some(fy - thumb[1]);
                } else {
                    let half = (thumb[3] - thumb[1]) / 2.0;
                    self.sb_drag = Some(half);
                    self.scroll_thumb_to(fy - half);
                }
                return;
            }
        }
        // The details header sorts.
        if self.mode == ViewMode::Details && fy >= self.chrome.area[1] && fy < self.chrome.area[1] + self.header_h() {
            if let Some(col) = crate::draw::header_hit(self, fx) {
                self.sort_by_column(col);
            }
            return;
        }
        let m = nv_win::modifiers();
        // A group header selects its group.
        {
            let g = self.grid();
            if !self.chrome.over_panel(fx, fy) {
                if let Some(b) = g.header_at(fx, fy, g.clamp(self.scroll)) {
                    self.select_group(b, ctrl || m.shift);
                    return;
                }
            }
        }
        match self.item_at(x, y) {
            Some(i) => {
                if double {
                    let Some(e) = self.listing.get(i) else { return };
                    if e.is_dir() {
                        let p = e.path.clone();
                        self.go(p, Vec::new(), true);
                    } else {
                        self.select_only(i);
                        self.open_selected(false);
                    }
                    return;
                }
                if m.shift {
                    self.sel.range_to(&self.listing, i, ctrl);
                    self.show_cursor();
                } else if ctrl {
                    self.sel.toggle(&self.listing, i);
                    self.show_cursor();
                } else {
                    self.drag_from = Some((x, y));
                    if !self.sel.is_selected(self.listing.get(i).map(|e| e.id).unwrap_or(0)) || self.sel.count(&self.listing) <= 1 {
                        self.sel.only(&self.listing, i);
                    } else {
                        self.sel.cursor = Some(i);
                        self.sel.anchor = Some(i);
                    }
                    self.show_cursor();
                }
            }
            None => {
                // Empty space: start a rubber band (and clear unless Ctrl keeps the selection).
                if !(ctrl || m.shift) {
                    self.sel.clear();
                }
                let g = self.grid();
                if fy >= g.area[1] && fy < g.area[3] && fx >= g.area[0] && fx < g.area[2] {
                    self.rubber = Some(Rubber { start: (fx, fy), now: (fx, fy), scroll0: self.scroll, additive: ctrl || m.shift, base: self.sel.ids.clone() });
                }
                self.update_title();
                invalidate(self.hwnd);
            }
        }
    }

    /// The character boundary of the text box in use that is closest to window x (the way the box is drawn: scrolled so that
    /// the caret stays in view).
    fn box_index_at(&mut self, x: i32) -> Option<usize> {
        let px = (15.0 * self.dpi).round() as i32;
        let pad = 8.0 * self.dpi;
        let rect = match self.active.as_ref().map(|a| &a.focus) {
            Some(Focus::Path) => self.chrome.path_box,
            Some(Focus::Search) => self.chrome.search_box,
            _ => return None,
        };
        let chars = self.active.as_ref()?.ti.chars.clone();
        let cursor = self.active.as_ref()?.ti.cursor.min(chars.len());
        let view_w = (rect[2] - rect[0]) - 2.0 * pad;
        let caret_x = self.text.width(&chars[..cursor].iter().collect::<String>(), px) as f32;
        let shift = (caret_x - view_w + 2.0).max(0.0);
        let rel = x as f32 - rect[0] - pad + shift;
        let (mut best, mut best_d) = (0usize, f32::MAX);
        for i in 0..=chars.len() {
            let w = self.text.width(&chars[..i].iter().collect::<String>(), px) as f32;
            let d = (w - rel).abs();
            if d < best_d {
                best_d = d;
                best = i;
            }
        }
        Some(best)
    }

    /// A press inside the text box that is in use: put the caret there (Shift extends the selection), or take a word on a
    /// double click. Moving on with the button down selects.
    fn click_in_box(&mut self, x: i32, double: bool) {
        let Some(best) = self.box_index_at(x) else { return };
        let shift = nv_win::modifiers().shift;
        if let Some(a) = self.active.as_mut() {
            if double {
                a.ti.select_word_at(best.min(a.ti.chars.len().saturating_sub(1)));
            } else {
                a.ti.click_at(best, shift);
                self.box_drag = true;
            }
        }
        invalidate(self.hwnd);
    }

    /// The button is down and the pointer moves over the text box: the selection grows to it.
    fn box_drag_to(&mut self, x: i32) {
        let Some(best) = self.box_index_at(x) else { return };
        if let Some(a) = self.active.as_mut() {
            a.ti.click_at(best, true);
        }
        invalidate(self.hwnd);
    }

    /// Cut / copy / paste in the text box in use.
    pub fn box_clip(&mut self, op: Clip) {
        let hwnd = self.hwnd;
        let Some(a) = self.active.as_mut() else { return };
        match op {
            Clip::Copy => {
                let t = a.ti.selected_text();
                if !t.is_empty() {
                    let _ = nv_win::shell::clipboard_copy_text(hwnd, &t);
                }
            }
            Clip::Cut => {
                let t = a.ti.cut();
                if !t.is_empty() {
                    let _ = nv_win::shell::clipboard_copy_text(hwnd, &t);
                }
            }
            Clip::Paste => {
                if let Some(t) = nv_win::files::clipboard_text(hwnd) {
                    a.ti.insert_str(&t);
                }
            }
        }
        a.error = None;
        self.after_text_change();
    }

    /// Right click in the address or search box: Cut, Copy, Paste, Select all.
    pub fn box_menu(&mut self, x: i32, y: i32) {
        let path = crate::gfx::contains(self.chrome.path_box, x as f32, y as f32);
        let wanted = if path { Focus::Path } else { Focus::Search };
        if self.active.as_ref().map(|a| a.focus.clone()) != Some(wanted) {
            if path {
                self.focus_path_box();
            } else {
                self.focus_search();
            }
        }
        self.text_menu(x, y);
    }

    /// The Cut / Copy / Paste / Delete / Select all menu of the text box being edited (address, search, rename, new folder, a property field).
    pub fn text_menu(&mut self, x: i32, y: i32) {
        let Some(a) = self.active.as_ref() else { return };
        let (has_sel, has_text) = (a.ti.selection().is_some(), !a.ti.chars.is_empty());
        let paste_ok = nv_win::files::clipboard_text(self.hwnd).is_some();
        use nv_win::menu::Entry as Item;
        let menu = vec![
            Item::item(1, "Cut\tCtrl+X").enabled(has_sel),
            Item::item(2, "Copy\tCtrl+C").enabled(has_sel),
            Item::item(3, "Paste\tCtrl+V").enabled(paste_ok),
            Item::item(4, "Delete").enabled(has_sel),
            Item::Separator,
            Item::item(5, "Select all\tCtrl+A").enabled(has_text),
        ];
        match nv_win::menu::popup(self.hwnd, x, y, &menu) {
            Some(1) => self.box_clip(Clip::Cut),
            Some(2) => self.box_clip(Clip::Copy),
            Some(3) => self.box_clip(Clip::Paste),
            Some(4) => {
                if let Some(a) = self.active.as_mut() {
                    let _ = a.ti.cut();
                }
                self.after_text_change();
            }
            Some(5) => {
                if let Some(a) = self.active.as_mut() {
                    a.ti.select_all();
                }
                invalidate(self.hwnd);
            }
            _ => {}
        }
    }

    pub fn on_button(&mut self, b: Btn) {
        match b {
            Btn::Prev => self.move_cursor(-1),
            Btn::Next => self.move_cursor(1),
            Btn::Back => self.go_back(),
            Btn::Forward => self.go_forward(),
            Btn::Up => self.go_up(),
            Btn::ViewThumbs => self.set_mode(ViewMode::Thumbs),
            Btn::ViewDetails => self.set_mode(ViewMode::Details),
            Btn::ViewList => self.set_mode(ViewMode::List),
            Btn::PinTop => {
                self.panels.pin_top = !self.panels.pin_top;
                self.panels_changed();
            }
            Btn::PinLeft => {
                self.panels.pin_left = !self.panels.pin_left;
                self.panels_changed();
            }
            Btn::PinRight => {
                self.panels.pin_right = !self.panels.pin_right;
                self.panels_changed();
            }
            Btn::Sort | Btn::Show | Btn::Tools | Btn::Scope => self.toolbar_menu(b),
        }
    }

    fn on_right_click(&mut self, x: i32, y: i32) {
        self.last_mouse = (x, y);
        self.tip_hide();
        // A rename, new-folder or property field is being edited: the right click is its text menu.
        if matches!(self.active.as_ref().map(|a| &a.focus), Some(Focus::Rename(_) | Focus::NewFolder(_) | Focus::Meta(_))) {
            self.text_menu(x, y);
            return;
        }
        if self.tree_row_at(x as f32, y as f32).is_some() {
            self.tree_right_click(x, y);
            return;
        }
        if self.chrome.left.map(|r| crate::gfx::contains(r, x as f32, y as f32)).unwrap_or(false) {
            return;
        }
        self.tree_focus = false;
        if let Some(b) = self.chrome.top.filter(|r| crate::gfx::contains(*r, x as f32, y as f32)).and(Some(())) {
            let _ = b;
            if crate::gfx::contains(self.chrome.path_box, x as f32, y as f32) || crate::gfx::contains(self.chrome.search_box, x as f32, y as f32) {
                self.box_menu(x, y);
            }
            return;
        }
        // The details header: a menu to show and hide the columns.
        if self.mode == ViewMode::Details && y as f32 >= self.chrome.area[1] && (y as f32) < self.chrome.area[1] + self.header_h() {
            self.header_columns_menu(x, y);
            return;
        }
        if let Some(i) = self.item_at(x, y) {
            let id = self.listing.get(i).map(|e| e.id).unwrap_or(0);
            if !self.sel.is_selected(id) {
                self.sel.only(&self.listing, i);
                self.show_cursor();
            } else {
                self.sel.cursor = Some(i);
            }
        } else if !self.chrome.over_panel(x as f32, y as f32) && !nv_win::modifiers().ctrl {
            // Right click on empty space: the menu is about the folder, not about a selection.
            self.sel.clear();
        }
        self.context_menu(x, y);
    }
}

fn contains_f(r: [f32; 4], x: f32, y: f32) -> bool {
    x >= r[0] && x < r[2] && y >= r[1] && y < r[3]
}

pub fn same_dir(a: &Path, b: &Path) -> bool {
    let n = |p: &Path| p.to_string_lossy().to_lowercase().trim_end_matches('\\').to_string();
    n(a) == n(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn directories_compare_like_windows_does() {
        assert!(same_dir(Path::new("C:\\Pics\\"), Path::new("c:\\pics")));
        assert!(!same_dir(Path::new("C:\\Pics"), Path::new("C:\\Pics2")));
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("nv_gal_keys_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn idle_loader(wake: &Arc<dyn Fn() + Send + Sync>) -> Loader {
        Loader::new(1, false, wake.clone(), Arc::new(|_p: &Path| Err("unused".to_string())))
    }

    /// An App with no window: enough for the keyboard routing, which never touches the screen in these tests.
    fn test_app() -> App {
        let (tx, rx) = mpsc::channel();
        let (_gpu_tx, gpu_rx) = mpsc::channel();
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(|| {});
        App::new(
            WindowHandle(std::ptr::null_mut()),
            (800, 600),
            1.0,
            wake.clone(),
            gpu_rx,
            tx,
            rx,
            idle_loader(&wake),
            Persist::default(),
            Settings::default(),
            Options { windowed: true, bench_out: None, bench_exit: false },
            Instant::now(),
        )
    }

    #[test]
    fn a_lst_file_opens_as_a_collection_and_refresh_rereads_it() {
        let dir = temp_dir("collection");
        let list = dir.join("Picks.lst");
        let there = dir.join("there.jpg");
        let gone = dir.join("gone.jpg");
        std::fs::write(&there, b"x").unwrap();
        std::fs::write(&list, format!("{}\r\n{}\r\n", there.display(), gone.display())).unwrap();
        let mut app = test_app();
        // A .lst path goes to a collection, not to a folder scan of its parent.
        app.go(list.clone(), Vec::new(), false);
        assert!(app.listing.is_collection());
        assert_eq!(app.listing.dir, list);
        assert_eq!(app.listing.len(), 2);
        assert_eq!(app.listing.collection.as_ref().unwrap().name(), "Picks");
        // A missing entry is kept and can be flagged.
        app.listing.missing.insert(nv_core::collections::normalize_key(&gone));
        assert!(app.listing.missing_of(&gone));
        assert!(!app.listing.missing_of(&there));
        // A hand edit plus F5 shows the new list.
        std::fs::write(&list, format!("{}\n", there.display())).unwrap();
        app.refresh(Vec::new());
        assert_eq!(app.listing.len(), 1);
        assert_eq!(app.listing.get(0).unwrap().name, "there.jpg");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// An App showing a search listing of the files named in `names` (all in `dir`).
    fn search_app(dir: &Path, names: &[&str]) -> App {
        let mut app = test_app();
        app.listing.dir = dir.to_path_buf();
        app.listing.kind = model::ListingKind::Search;
        app.listing.search_root = dir.to_path_buf();
        app.listing.search_relative = true;
        app.listing.all = names
            .iter()
            .map(|n| {
                let p = dir.join(n);
                let mut e = model::entry_of_path(&p);
                e.size = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
                e
            })
            .collect();
        app.listing.rearrange();
        app
    }

    #[test]
    fn a_delete_in_a_search_takes_one_hit_out_without_a_new_walk() {
        let dir = temp_dir("search_delete");
        for n in ["a.jpg", "b.jpg", "c.jpg"] {
            std::fs::write(dir.join(n), b"x").unwrap();
        }
        let mut app = search_app(&dir, &["a.jpg", "b.jpg", "c.jpg"]);
        app.sel.only(&app.listing, 0);
        let gen = app.search.gen;
        std::fs::remove_file(dir.join("a.jpg")).unwrap();
        app.refresh(Vec::new());
        assert_eq!(app.search.gen, gen, "the walk is not started again");
        assert_eq!(app.listing.len(), 2);
        assert_eq!(app.listing.get(0).map(|e| e.name.as_str()), Some("b.jpg"), "the next hit gets the focus");
        assert_eq!(app.sel.cursor, Some(0));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn an_undone_hit_comes_back_into_the_search_list() {
        let dir = temp_dir("search_undo");
        for n in ["a.jpg", "b.jpg"] {
            std::fs::write(dir.join(n), b"x").unwrap();
        }
        let mut app = search_app(&dir, &["a.jpg", "b.jpg"]);
        app.sel.only(&app.listing, 0);
        let a = dir.join("a.jpg");
        std::fs::remove_file(&a).unwrap();
        app.refresh(Vec::new());
        assert_eq!(app.listing.len(), 1);
        std::fs::write(&a, b"xx").unwrap();
        app.refresh(vec![a.clone()]);
        assert_eq!(app.listing.len(), 2, "the undo's path is listed again");
        assert!(app.listing.all.iter().any(|e| e.path == a));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_hit_changed_while_results_are_showing_gets_its_details_read_again() {
        let dir = temp_dir("search_changed");
        for n in ["a.png", "b.png"] {
            std::fs::write(dir.join(n), b"x").unwrap();
        }
        let mut app = search_app(&dir, &["a.png", "b.png"]);
        app.mode = ViewMode::Details;
        let read_all = |app: &mut App| {
            let t = Instant::now();
            while !app.facts.done && t.elapsed().as_secs() < 10 {
                if let Ok(Msg::Facts { gen, items }) = app.rx.recv_timeout(std::time::Duration::from_millis(100)) {
                    app.on_facts(gen, items);
                }
            }
        };
        app.sync_facts();
        read_all(&mut app);
        assert_eq!(app.listing.facts.len(), 2);
        std::fs::write(dir.join("a.png"), b"longer").unwrap();
        app.refresh(vec![dir.join("a.png")]);
        read_all(&mut app);
        assert!(app.facts.done);
        assert_eq!(app.listing.facts.len(), 2, "the changed one was read again");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_folder_watcher_is_off_during_a_search_and_on_again_after() {
        let dir = temp_dir("search_watch");
        std::fs::write(dir.join("a.jpg"), b"x").unwrap();
        let mut app = test_app();
        app.settings.more.watch_folder = true;
        app.listing.dir = dir.clone();
        app.sync_watch(&dir);
        assert_eq!(app.watch_state, crate::watch::WatchState::On);
        app.start_walk(crate::search::Scope::Subfolders);
        assert!(app.listing.is_search());
        assert_eq!(app.watch_state, crate::watch::WatchState::Off, "no watcher while a listing from many folders is shown");
        app.leave_search(true, false);
        assert_eq!(app.watch_state, crate::watch::WatchState::On, "the folder is watched again");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn criteria_and_words_stay_in_step_through_scopes() {
        use nv_core::criteria::Criteria;
        let dir = temp_dir("search_step");
        std::fs::write(dir.join("beach.jpg"), b"x").unwrap();
        let mut app = test_app();
        app.listing.dir = dir.clone();
        // The dialog in "This folder": the criteria filter at once.
        let c = Criteria { name: vec!["beach".into()], ..Criteria::default() };
        app.set_search_criteria(c.clone());
        assert_eq!(app.listing.criteria, Some(c.clone()));
        app.listing.search = "sun".into();
        // Navigating drops the words and the criteria together (never one without the other).
        let other = temp_dir("search_step2");
        app.go(other.clone(), Vec::new(), false);
        assert!(app.listing.search.is_empty());
        assert!(app.listing.criteria.is_none() && app.search.criteria.is_empty());
        // Subfolders starts a walk; the criteria are in force in it too.
        app.listing.dir = dir.clone();
        app.set_search_criteria(c.clone());
        app.choose_scope(crate::search::Scope::Subfolders);
        assert!(app.listing.is_search());
        assert_eq!(app.listing.criteria, Some(c.clone()));
        // Back to "This folder": the folder comes back with the words and criteria still working.
        app.listing.search = "beach".into();
        app.choose_scope(crate::search::Scope::Folder);
        assert!(!app.listing.is_search());
        assert_eq!(app.listing.search, "beach");
        assert_eq!(app.listing.criteria, Some(c.clone()));
        assert_eq!(app.search.criteria, c);
        // Clear search: both go.
        app.clear_search();
        assert!(app.listing.search.is_empty() && app.listing.criteria.is_none() && app.search.criteria.is_empty());
        let _ = std::fs::remove_dir_all(dir);
        let _ = std::fs::remove_dir_all(other);
    }

    #[test]
    fn a_hit_removed_from_a_search_keeps_the_view_and_the_focus_right() {
        let names = ["z.jpg", "a.jpg", "m.jpg"];
        // z, a, m in `all` while the view is sorted a, m, z: every index the buggy code used would be wrong.
        for (gone, focus_on, expected) in [("m.jpg", "m.jpg", "z.jpg"), ("z.jpg", "z.jpg", "m.jpg"), ("a.jpg", "a.jpg", "m.jpg"), ("m.jpg", "a.jpg", "a.jpg")] {
            let dir = temp_dir(&format!("search_order_{}_{}", gone.replace('.', "_"), focus_on.replace('.', "_")));
            for n in names {
                std::fs::write(dir.join(n), b"x").unwrap();
            }
            let mut app = search_app(&dir, &names);
            let shown = |app: &App| app.listing.iter().map(|e| e.name.clone()).collect::<Vec<_>>();
            let focus = |app: &App| app.sel.cursor.and_then(|c| app.listing.get(c)).map(|e| e.name.clone());
            assert_eq!(shown(&app), ["a.jpg", "m.jpg", "z.jpg"], "the view is sorted while all keeps the given order");
            let at = app.listing.position_of(model::path_id(&dir.join(focus_on))).unwrap();
            app.sel.only(&app.listing, at);
            std::fs::remove_file(dir.join(gone)).unwrap();
            app.refresh(Vec::new());
            assert_eq!(focus(&app).as_deref(), Some(expected), "{gone} deleted with the focus on {focus_on}: {:?}", shown(&app));
            // Undo brings it back.
            std::fs::write(dir.join(gone), b"x").unwrap();
            app.refresh(vec![dir.join(gone)]);
            assert!(shown(&app).contains(&gone.to_string()), "{gone} is listed again: {:?}", shown(&app));
            let _ = std::fs::remove_dir_all(dir);
        }
        // Two at once, focused on one of them: the one after them takes the focus.
        let dir = temp_dir("search_order_two");
        for n in names {
            std::fs::write(dir.join(n), b"x").unwrap();
        }
        let mut app = search_app(&dir, &names);
        app.sel.only(&app.listing, 0); // a
        std::fs::remove_file(dir.join("a.jpg")).unwrap();
        std::fs::remove_file(dir.join("m.jpg")).unwrap();
        app.refresh(Vec::new());
        assert_eq!(app.listing.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["z.jpg"]);
        assert_eq!(app.sel.cursor.and_then(|c| app.listing.get(c)).map(|e| e.name.as_str()), Some("z.jpg"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn criteria_that_need_facts_filter_the_folder_in_the_thumbnails_view() {
        use nv_core::criteria::Criteria;
        use nv_core::facts::Facts;
        let dir = temp_dir("search_criteria_facts");
        for n in ["a.png", "b.png", "notes.txt"] {
            std::fs::write(dir.join(n), b"x").unwrap();
        }
        let mut app = test_app();
        assert_eq!(app.mode, ViewMode::Thumbs, "the thumbnails view is the default");
        app.listing.dir = dir.clone();
        app.listing.set_entries(dir.clone(), model::scan(&dir, false).unwrap());
        assert_eq!(app.listing.len(), 3);
        app.set_search_criteria(Criteria { width_from: Some(1000), ..Criteria::default() });
        assert!(app.facts.running(), "the details reader starts for the criteria, in the thumbnails view too");
        assert_eq!(app.listing.len(), 3, "nothing is known yet: everything stays");
        let id = |app: &App, n: &str| app.listing.all.iter().find(|e| e.name == n).unwrap().id;
        app.listing.facts.insert(id(&app, "a.png"), Facts { width: Some(1920), height: Some(1080), ..Facts::default() });
        app.listing.facts.insert(id(&app, "b.png"), Facts { width: Some(320), ..Facts::default() });
        app.listing.facts.insert(id(&app, "notes.txt"), Facts::default());
        app.rearrange_keeping_focus();
        assert_eq!(app.listing.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["a.png"], "only the wide one; a text file has no width at all");
        app.clear_criteria();
        assert_eq!(app.listing.len(), 3, "no criteria: everything");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn emptying_the_search_box_keeps_it_open_for_the_next_word() {
        use nv_core::criteria::Criteria;
        let dir = temp_dir("search_box");
        std::fs::write(dir.join("one.jpg"), b"x").unwrap();
        let mut app = search_app(&dir, &["one.jpg"]);
        app.listing.search = "cat".into();
        app.search.scope = crate::search::Scope::Subfolders; // the results came from a walk
        let box_with = |text: &str| Some(Active { focus: Focus::Search, ti: TextInput::new(text), error: None });
        // Results for "cat", the word selected and deleted: the box (and the caret) stay, the folder comes back behind it.
        app.active = box_with("cat");
        if let Some(a) = app.active.as_mut() {
            a.ti = TextInput::new("");
        }
        app.after_text_change();
        assert!(matches!(app.active.as_ref().map(|a| &a.focus), Some(Focus::Search)), "the box keeps the keyboard");
        assert!(!app.listing.is_search(), "the folder is back behind it");
        // Typing "dog": the box holds it, and the 400 ms rest (or Enter) starts a walk for it.
        if let Some(a) = app.active.as_mut() {
            a.ti = TextInput::new("dog");
        }
        app.after_text_change();
        assert_eq!(app.listing.search, "dog");
        assert_eq!(app.active.as_ref().map(|a| a.ti.text()), Some("dog".to_string()), "the box holds the new word");
        app.search_typing_timer();
        assert!(app.listing.is_search() && app.search.running, "a walk for dog starts");
        // The same with criteria: the results stay as they are (they still answer the criteria).
        app.stop_search();
        app.listing.search = "cat".into();
        app.set_search_criteria(Criteria { name: vec!["cat".into()], ..Criteria::default() });
        app.active = box_with("");
        app.set_search("");
        assert!(app.listing.is_search(), "the results stay for the criteria");
        assert!(matches!(app.active.as_ref().map(|a| &a.focus), Some(Focus::Search)));
        // Empty -> empty: nothing at all.
        let (gen, before) = (app.search.gen, app.listing.len());
        app.set_search("");
        assert_eq!((app.search.gen, app.listing.len()), (gen, before));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// With the real readers: a pass that started with an empty list (a search has no hits yet) must still read
    /// what comes later, the second pass of the same readers included.
    #[test]
    fn a_pass_that_started_empty_reads_the_files_that_come_later() {
        let dir = temp_dir("facts_empty_start");
        for n in ["a.png", "b.png"] {
            std::fs::write(dir.join(n), b"x").unwrap();
        }
        let mut app = test_app();
        app.mode = ViewMode::Details;
        for pass in 1..=2 {
            app.scan_gen += 1;
            app.listing.set_entries(dir.clone(), Vec::new());
            app.sync_facts();
            assert!(app.facts.done && app.facts.gen == app.scan_gen, "pass {pass} starts with nothing to read");
            app.listing.set_entries(dir.clone(), model::scan(&dir, false).unwrap());
            (app.facts_cache, app.listing.facts) = (Default::default(), Default::default());
            app.rearrange_keeping_focus();
            let t = Instant::now();
            while !app.facts.done && t.elapsed().as_secs() < 10 {
                if let Ok(Msg::Facts { gen, items }) = app.rx.recv_timeout(std::time::Duration::from_millis(100)) {
                    app.on_facts(gen, items);
                }
            }
            assert_eq!((app.facts.read, app.facts.total), (2, 2), "pass {pass}");
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn files_that_come_into_view_later_are_read_too() {
        use nv_core::criteria::Criteria;
        use nv_core::facts::Facts;
        let dir = temp_dir("facts_late");
        for n in ["wide.png", "small.png", "notes.txt"] {
            std::fs::write(dir.join(n), b"x").unwrap();
        }
        let mut app = test_app();
        app.listing.dir = dir.clone();
        app.listing.set_entries(dir.clone(), model::scan(&dir, false).unwrap());
        // A word that matches nothing: the view is empty and the pass ends at once.
        app.listing.search = "zzz".into();
        app.rearrange_keeping_focus();
        app.set_search_criteria(Criteria { width_from: Some(1000), ..Criteria::default() });
        app.sync_facts();
        assert!(app.facts.done, "nothing in view: the pass is over");
        let gen = app.facts.gen;
        assert_ne!(gen, 0);
        // The word is cleared: every file comes into view and is queued.
        app.listing.search.clear();
        app.rearrange_keeping_focus();
        assert_eq!(app.facts.total, 3, "the three files are queued now");
        assert!(!app.facts.done);
        // Nothing is queued twice.
        app.rearrange_keeping_focus();
        assert_eq!(app.facts.total, 3);
        // Their facts arrive: only the matching one stays under width >= 1000.
        let id = |app: &App, n: &str| app.listing.all.iter().find(|e| e.name == n).unwrap().id;
        let items = vec![
            crate::facts_ui::FactItem { id: id(&app, "wide.png"), meta: Some((1, 1)), facts: Facts { width: Some(1920), ..Facts::default() } },
            crate::facts_ui::FactItem { id: id(&app, "small.png"), meta: Some((1, 1)), facts: Facts { width: Some(100), ..Facts::default() } },
            crate::facts_ui::FactItem { id: id(&app, "notes.txt"), meta: Some((1, 1)), facts: Facts::default() },
        ];
        app.on_facts(gen, items);
        assert_eq!(app.listing.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["wide.png"]);

        // The same by Show: a filter that hides everything, then all files.
        let dir2 = temp_dir("facts_show");
        for n in ["a.png", "b.txt"] {
            std::fs::write(dir2.join(n), b"x").unwrap();
        }
        let mut app = test_app();
        app.listing.dir = dir2.clone();
        app.listing.set_entries(dir2.clone(), model::scan(&dir2, false).unwrap());
        app.listing.show = Show::Tiff; // nothing here is a TIFF
        app.rearrange_keeping_focus();
        app.set_search_criteria(Criteria { width_from: Some(1000), ..Criteria::default() });
        app.sync_facts();
        assert!(app.facts.done);
        app.set_show(Show::All);
        assert_eq!(app.facts.total, 2, "both files are queued after Show changed");
        // A file read earlier in this run is answered from the cache: the list is filtered with it at once.
        app.listing.facts.clear();
        app.facts.queued.clear();
        for n in ["a.png", "b.txt"] {
            let e = app.listing.all.iter().find(|e| e.name == n).unwrap();
            app.facts_cache.put(e.id, e.size, e.modified, Facts { width: Some(100), ..Facts::default() });
        }
        app.rearrange_keeping_focus();
        assert_eq!(app.listing.len(), 0, "both are known to be too small");
        let _ = std::fs::remove_dir_all(dir);
        let _ = std::fs::remove_dir_all(dir2);
    }

    #[test]
    fn ctrl_z_while_renaming_does_not_undo_a_file_change() {
        let dir = temp_dir("rename");
        let before = dir.join("before.txt");
        let after = dir.join("after.txt");
        std::fs::write(&before, b"x").unwrap();
        std::fs::rename(&before, &after).unwrap();
        let mut app = test_app();
        app.undo.push(crate::undo::Step::Moved(vec![(before.clone(), after.clone())]));
        app.active = Some(Active { focus: Focus::Rename(after.clone()), ti: TextInput::new("after.txt"), error: None });
        nv_win::call_with_mods(nv_win::Mods { ctrl: true, shift: false, alt: false }, || app.on_key(0x5A /* Z */));
        assert!(after.exists(), "the file must not be renamed back while a name is being typed");
        assert!(!before.exists());
        assert_eq!(app.undo.len(), 1, "the undo step must not have been used");
        let _ = std::fs::remove_dir_all(dir);
    }
}
