#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod actions;
mod colour;
mod compare;
mod controls;
mod display;
mod device_lost;
mod document;
mod editor_ui;
mod extras;
mod frames_ui;
mod gifmake;
mod hdr_ui;
mod gallery;
mod hud;
mod icons;
mod layers_ui;
mod loading;
mod media;
mod menubar;
mod model3d;
mod mouse;
mod ops;
mod quick_agent;
mod order;
mod pick;
mod read;
mod rotate;
mod settings_more;
mod spine;
mod anim;
mod live2d;
mod settings_ui;
mod sidebar;
mod strip;
mod tasks;
mod ui;
mod turntable;
mod upscale_window;

use compare::ProxyCache;
use gallery::{Gallery, GALLERY_CELL, GALLERY_CELL_MAX, GALLERY_CELL_MIN, GALLERY_GAP};
use hud::Hud;
use nv_core::keys::Keymap;
use nv_core::prefs::{neighbours, MemoryUse};
use nv_core::sequence::{self, Run};
use nv_core::settings::{Settings, WheelAction};
use nv_core::{FolderList, Layout, Loaded, Loader, UndoOp};
use ops::{Rename, Slideshow};
use nv_render::{GpuDevice, Renderer};
use nv_win::{invalidate, kill_timer, quit, set_timer, set_title, Event, WindowHandle};
use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

/// `SetTimer` ids.
const TIMER_ANIM: u32 = 1;
const TIMER_TOAST: u32 = 2;
const TIMER_SLIDE: u32 = 3;
const TIMER_CURSOR: u32 = 4;
const TIMER_EDGE: u32 = 5;
const TIMER_SEQ: u32 = 6;
const TIMER_UI: u32 = 7;
/// Next band of a big picture going to the GPU.
const TIMER_UPLOAD: u32 = 8;
/// Redraws the loading panel / disk readout.
const TIMER_LOAD: u32 = 9;
const TIMER_MEDIA: u32 = 10;
/// A sharper PDF page is queued after zooming has stopped.
const TIMER_DOC_DETAIL: u32 = 14;
/// The playback bar's hint card: the pointer rested on a button.
const TIMER_BAR_TIP: u32 = 15;
/// Compare mode: blink swaps the reference and the picture on screen.
const TIMER_COMPARE: u32 = 16;
/// A lost graphics device: the next try at making a new one (see `device_lost.rs`).
const TIMER_LOST: u32 = 17;
/// Fullscreen: how often the pointer is checked against the bottom screen edge (taskbar reveal).
const EDGE_POLL_MS: u32 = 80;
/// In fullscreen the pointer disappears after this long without moving.
const CURSOR_IDLE_MS: u32 = 2000;

/// The viewer was started by NuGallery (`--from-gallery`): when it closes it brings the gallery back on the last picture seen.
static FROM_GALLERY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// The picture on screen most recently (path), for the gallery to select when it comes back.
static LAST_SEEN: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
/// `--slideshow`: start the slideshow as soon as the first picture is up.
static START_SLIDESHOW: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// NuGallery's executable: next to this one.
fn gallery_exe() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let p = exe.with_file_name("nugallery.exe");
    p.is_file().then_some(p)
}

/// An archive or a Unity bundle holds files: NuGallery shows it as a folder. False for anything else (a CBZ included: it is
/// read page by page here) and when NuGallery isn't installed next to us.
pub(crate) fn open_as_folder(path: &Path, windowed: bool) -> bool {
    path.is_file() && nv_core::archive_tools::opens_as_folder(path) && spawn_gallery(Some(path), windowed, true)
}

/// Start NuGallery (or hand it `path` if it is running). False if it isn't installed next to us.
pub(crate) fn launch_gallery(path: Option<&Path>, windowed: bool) -> bool {
    spawn_gallery(path, windowed, false)
}

fn spawn_gallery(path: Option<&Path>, windowed: bool, enter: bool) -> bool {
    let Some(exe) = gallery_exe() else { return false };
    let mut cmd = std::process::Command::new(exe);
    if enter {
        cmd.arg("--enter");
    }
    if let Some(p) = path {
        cmd.arg(p);
    }
    if windowed {
        cmd.arg("--windowed");
    }
    match cmd.spawn() {
        Ok(child) => {
            nv_win::instance::allow_foreground(child.id());
            true
        }
        Err(_) => false,
    }
}

/// Tell a running gallery to come up (on `path`) and give it the front, while this window still exists and is in
/// front. False if no gallery window is up.
fn tell_gallery(hwnd: WindowHandle, path: Option<String>) -> bool {
    let Some(g) = nv_win::instance::visible_window(nv_win::instance::Program::Gallery) else { return false };
    let req = nv_win::instance::OpenRequest { path, gallery: true, from_gallery: false, enter: false };
    let _ = nv_win::instance::send_to(nv_win::instance::Program::Gallery, &req);
    nv_win::instance::hand_over(hwnd, g);
    true
}

/// Start NuGallery and give it the front once its window is visible (at most 4 s, pumping messages so this window
/// stays alive meanwhile). False only if it could not be started at all: a slow start must not keep the viewer
/// open, and a close that came while waiting ends it too.
fn start_gallery_in_front(hwnd: WindowHandle, path: Option<&Path>, windowed: bool) -> bool {
    if !spawn_gallery(path, windowed, false) {
        return false;
    }
    nv_win::wait_pumping(Duration::from_secs(4), || nv_win::instance::visible_window(nv_win::instance::Program::Gallery).is_some());
    if let Some(g) = nv_win::instance::visible_window(nv_win::instance::Program::Gallery) {
        nv_win::instance::hand_over(hwnd, g);
    }
    true
}

/// This viewer is going back to the gallery (it was started by it): give the gallery the front and the picture seen
/// last, while this window still exists. Windows activates another program as soon as the window with the foreground
/// is destroyed, and after that the gallery can no longer be given the foreground. Does nothing if no gallery is up:
/// the end of `main` still tries to tell one.
fn hand_back_to_gallery(hwnd: WindowHandle) {
    if !FROM_GALLERY.load(Ordering::Relaxed) {
        return;
    }
    let Some(g) = nv_win::instance::visible_window(nv_win::instance::Program::Gallery) else { return };
    let path = LAST_SEEN.lock().ok().and_then(|l| l.clone());
    let req = nv_win::instance::OpenRequest { path, gallery: true, from_gallery: false, enter: false };
    let _ = nv_win::instance::send_to(nv_win::instance::Program::Gallery, &req);
    nv_win::instance::hand_over(hwnd, g);
    FROM_GALLERY.store(false, Ordering::Relaxed);
}

const VK_BACK: u32 = 0x08;
const VK_RETURN: u32 = 0x0D;
const VK_UP: u32 = 0x26;
const VK_DOWN: u32 = 0x28;
const VK_LEFT: u32 = 0x25;
const VK_RIGHT: u32 = 0x27;
const VK_ESCAPE: u32 = 0x1B;

/// Colour around the picture (0xRRGGBB), set from the settings; the CPU first frame and the GPU frames both use it.
static CANVAS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x1A1A1A);

fn canvas_rgb() -> u32 {
    CANVAS.load(Ordering::Relaxed)
}

/// The same colour as linear RGBA for the sRGB render target.
fn clear_color() -> [f32; 4] {
    srgb(canvas_rgb(), 1.0)
}
/// Cap on GPU memory spent on cached textures (incl. mips): a share of the card's memory, within these bounds.
const GPU_BUDGET_MIN: usize = 768 * 1024 * 1024;
const GPU_BUDGET_MAX: usize = 2560 * 1024 * 1024;
const MB: usize = 1024 * 1024;

/// The soft cache budget and the hard ceiling compare may reach, from the card's memory, the memory
/// choice (Low keeps less, Balanced caps the automatic size) and the user's overrides (`gpu_limit_mb`
/// for Custom, `compare_gpu_limit_mb`; 0 = automatic). Both stay 256 MB below the card's memory so
/// the compositor, the driver and other programs keep their share.
pub(crate) fn gpu_limits(vram: u64, mode: MemoryUse, soft_mb: u32, hard_mb: u32) -> (usize, usize) {
    let vram = vram as usize;
    let top = if vram > 512 * MB { vram - 256 * MB } else { GPU_BUDGET_MAX };
    let auto_soft = (vram / 10 * 4).clamp(GPU_BUDGET_MIN, GPU_BUDGET_MAX.min(top.max(GPU_BUDGET_MIN)));
    // The memory choice sets the cache size: Low keeps one picture ahead only, Balanced at most
    // 768 MB of the automatic size, Fast all of it and Custom the user's MB (0 = automatic).
    let soft = match mode {
        MemoryUse::Low => 256 * MB,
        MemoryUse::Balanced => auto_soft.min(768 * MB),
        MemoryUse::Fast => auto_soft,
        MemoryUse::Custom if soft_mb == 0 => auto_soft,
        MemoryUse::Custom => soft_mb as usize * MB,
    };
    let soft = soft.clamp(256 * MB, top.max(256 * MB));
    let auto_hard = if vram == 0 { GPU_BUDGET_MAX } else { vram / 10 * 8 };
    let hard = if hard_mb == 0 { auto_hard } else { hard_mb as usize * MB };
    (soft, hard.clamp(soft, top.max(soft)))
}

/// GPU bytes of recently seen pictures worth keeping: a share of the cache budget that follows the memory choice
/// (none with Low, a quarter with Balanced / Custom, half with Fast). None while compare is open (that room goes to
/// the reference) and none while the window is minimised: a window in the taskbar gives every picture back but the
/// one on screen, whatever the choice says about the normal window.
fn history_share(mode: MemoryUse, budget: usize, compare_open: bool, minimized: bool) -> usize {
    if compare_open || minimized {
        return 0;
    }
    match mode {
        MemoryUse::Low => 0,
        MemoryUse::Balanced | MemoryUse::Custom => budget / 4,
        MemoryUse::Fast => budget / 2,
    }
}
/// Max time spent uploading textures per wake-up, so key presses stay responsive.
const UPLOAD_SLICE: Duration = Duration::from_millis(8);

/// sRGB hex (0xRRGGBB) to linear RGBA, for use as a tint with the sRGB render target.
fn srgb(hex: u32, a: f32) -> [f32; 4] {
    let ch = |shift: u32| {
        let c = ((hex >> shift) & 0xFF) as f32 / 255.0;
        if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    };
    [ch(16), ch(8), ch(0), a]
}

#[derive(PartialEq, Clone, Copy)]
enum Mode {
    Viewer,
    Gallery,
}

fn file_name_of(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

fn path_id(p: &Path) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    p.hash(&mut h);
    h.finish()
}

/// Fit to screen also enlarges a picture that is smaller than the window (Settings > Viewer > "Fit also enlarges small
/// pictures"), by at most `FIT_ENLARGE_MAX` times.
static FIT_ENLARGE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
const FIT_ENLARGE_MAX: f32 = 8.0;

/// The scale that makes a picture of `img` pixels fill a `win` window as far as it can without cutting anything off.
fn fit_scale_for(img: (u32, u32), win: (u32, u32)) -> f32 {
    let s = (win.0 as f32 / img.0.max(1) as f32).min(win.1 as f32 / img.1.max(1) as f32);
    if FIT_ENLARGE.load(Ordering::Relaxed) { s.min(FIT_ENLARGE_MAX) } else { s.min(1.0) }
}

/// View state: either "fit" (scale to window; small pictures are enlarged unless that is switched off) or an explicit zoom with pan.
struct View {
    fit: bool,
    zoom: f32,
    pan: (f32, f32), // offset of image centre from window centre, in pixels
    /// Last pointer position while the left button is held (for panning).
    drag_last: Option<(i32, i32)>,
    /// Left button held: the view to go back to on release (fit, zoom, pan). While set, the picture is zoomed in.
    held: Option<(bool, f32, (f32, f32))>,
    /// Ctrl + left drag in progress: the rubber-band corners (start, current) in client pixels.
    area: Option<((i32, i32), (i32, i32))>,
    /// A press on an already zoomed picture: where it started. Released without moving it cancels the zoom (back to the
    /// base view); moving it pans instead.
    click_cancel: Option<(i32, i32)>,
    /// The base the zoom keys (1..5) multiply: false = the fitted view, true = 100%. Kept from picture to picture.
    base_actual: bool,
}

impl View {
    fn new() -> Self {
        View { fit: true, zoom: 1.0, pan: (0.0, 0.0), drag_last: None, held: None, area: None, click_cancel: None, base_actual: false }
    }

    /// The view a new picture starts with: nothing dragged or zoomed, in the same base mode (fit or 100%) as this one.
    fn fresh(&self) -> View {
        let mut v = View::new();
        v.base_actual = self.base_actual;
        v.reset_to_base();
        v
    }

    /// Back to the base view: the fitted picture, or 100% centred.
    fn reset_to_base(&mut self) {
        self.pan = (0.0, 0.0);
        self.zoom = 1.0;
        self.fit = !self.base_actual;
    }

    /// The view a newly shown picture starts with. Normally that is `fresh`; with the view locked the zoom, pan and
    /// base mode stay exactly as they are (clamping them to the new picture is the draw's job), so a detail can be
    /// followed from one picture to the next. A hold or rubber band in progress never carries over.
    fn next_picture(&mut self, locked: bool) {
        if !locked {
            *self = self.fresh();
            return;
        }
        // A hold-zoom is temporary (release goes back): keep the view it started from, not the held one.
        if let Some((fit, zoom, pan)) = self.held.take() {
            self.fit = fit;
            self.zoom = zoom;
            self.pan = pan;
        }
        self.drag_last = None;
        self.area = None;
        self.click_cancel = None;
    }

    /// The scale of the base view for a picture of `img` pixels in a `win` window.
    fn base_scale(&self, img: (u32, u32), win: (u32, u32)) -> f32 {
        if self.base_actual { 1.0 } else { Self::fit_scale(img, win) }
    }

    /// `n` times the base scale (keys 1..5), around the middle of the window.
    fn set_multiple(&mut self, img: (u32, u32), win: (u32, u32), n: f32) {
        if n <= 1.0 {
            self.reset_to_base();
            return;
        }
        let target = (self.base_scale(img, win) * n).clamp(0.02, 64.0);
        self.zoom_to(img, win, ((win.0 / 2) as i32, (win.1 / 2) as i32), target);
    }

    /// Keep the picture covering the window: when it is larger than the window an edge can never move inside it
    /// (no canvas shows), when it is smaller it stays centred. Only matters for an explicit zoom, not for "fit".
    fn clamp_pan(&mut self, img: (u32, u32), win: (u32, u32)) {
        if self.fit {
            return;
        }
        let limit = |size: f32, win: u32| ((size - win as f32) / 2.0).max(0.0);
        let (lx, ly) = (limit(img.0 as f32 * self.zoom, win.0), limit(img.1 as f32 * self.zoom, win.1));
        self.pan = (self.pan.0.clamp(-lx, lx), self.pan.1.clamp(-ly, ly));
    }

    /// The point a zoom is centred on: the pointer, but never outside the picture. Over the canvas it becomes the
    /// nearest picture edge, so zooming there goes to the border of the picture and not into empty space.
    fn anchor(&self, img: (u32, u32), win: (u32, u32), cursor: (i32, i32)) -> (f32, f32) {
        let r = self.dst_rect(img, win);
        ((cursor.0 as f32).clamp(r[0], r[2]), (cursor.1 as f32).clamp(r[1], r[3]))
    }

    /// Set the scale to `new` around the pointer (see `anchor`); the result is clamped so no canvas shows.
    fn zoom_to(&mut self, img: (u32, u32), win: (u32, u32), cursor: (i32, i32), new: f32) {
        let (ax, ay) = self.anchor(img, win, cursor);
        let old = self.scale(img, win);
        let (cx, cy) = self.centre(win);
        let k = new / old;
        let (nx, ny) = (ax - (ax - cx) * k, ay - (ay - cy) * k);
        self.fit = false;
        self.zoom = new;
        self.pan = (nx - win.0 as f32 / 2.0, ny - win.1 as f32 / 2.0);
        self.clamp_pan(img, win);
    }

    /// Zoom so the client-pixel rectangle `r` (l, t, r, b) fills the window, centred. Returns false if it is too small to mean it.
    fn zoom_to_rect(&mut self, img: (u32, u32), win: (u32, u32), r: [i32; 4]) -> bool {
        let (rw, rh) = ((r[2] - r[0]) as f32, (r[3] - r[1]) as f32);
        if rw < 8.0 || rh < 8.0 {
            return false;
        }
        let old = self.scale(img, win);
        let new = (old * (win.0 as f32 / rw).min(win.1 as f32 / rh)).clamp(0.02, 64.0);
        let k = new / old;
        let (cx, cy) = self.centre(win);
        let (rcx, rcy) = ((r[0] + r[2]) as f32 / 2.0, (r[1] + r[3]) as f32 / 2.0);
        self.fit = false;
        self.zoom = new;
        self.pan = (-(rcx - cx) * k, -(rcy - cy) * k);
        self.clamp_pan(img, win);
        true
    }

    fn fit_scale(img: (u32, u32), win: (u32, u32)) -> f32 {
        fit_scale_for(img, win)
    }

    fn scale(&self, img: (u32, u32), win: (u32, u32)) -> f32 {
        if self.fit { Self::fit_scale(img, win) } else { self.zoom }
    }

    fn centre(&self, win: (u32, u32)) -> (f32, f32) {
        if self.fit { (win.0 as f32 / 2.0, win.1 as f32 / 2.0) } else { (win.0 as f32 / 2.0 + self.pan.0, win.1 as f32 / 2.0 + self.pan.1) }
    }

    /// Destination rect in client pixels. Origin is snapped to whole pixels so 100% is texel-exact.
    fn dst_rect(&self, img: (u32, u32), win: (u32, u32)) -> [f32; 4] {
        let s = self.scale(img, win);
        let (w, h) = (img.0 as f32 * s, img.1 as f32 * s);
        let (cx, cy) = self.centre(win);
        let (l, t) = ((cx - w / 2.0).round(), (cy - h / 2.0).round());
        [l, t, l + w, t + h]
    }

    /// Ctrl + wheel: zoom around the pointer. Zooming out stops at the fitted view (and returns to "fit").
    fn zoom_at(&mut self, img: (u32, u32), win: (u32, u32), cursor: (i32, i32), notches: f32) {
        let old = self.scale(img, win);
        let floor = Self::fit_scale(img, win);
        let new = (old * 1.15f32.powf(notches)).clamp(floor, 64.0);
        if new <= floor * 1.001 {
            self.fit = true;
            self.pan = (0.0, 0.0);
            return;
        }
        self.zoom_to(img, win, cursor, new);
    }
}

struct Meta {
    width: u32,
    height: u32,
    decode_ms: f64,
    /// Original size if the image was scaled down to fit the GPU.
    reduced_from: Option<(u32, u32)>,
    /// (page, page count) for multi-page documents such as PDF.
    page: Option<(u32, u32)>,
    /// Triangle count for 3D models.
    tris: Option<usize>,
    /// Pictures a 3D model brings with it (0 = plain surface), and how many parts have a normal map.
    textures: usize,
    normal_maps: usize,
    /// Bytes read from disk and the seconds that took (whole-file reads only).
    read: Option<(u64, f64)>,
    /// How the colours were read (CMYK conversion, RAW development), for the info panel.
    colour_note: Option<String>,
    /// The brightest value of a picture with light (HDR, EXR), as a multiple of white.
    light_peak: Option<f32>,
    /// The picture had no profile and the user's CMYK choice was assumed.
    assumed: bool,
    /// Decode stage times in ms (decode, shrink, colour).
    stages: Vec<(&'static str, f32)>,
}

/// A decoded picture waiting for its turn to be copied to the GPU.
struct Staged {
    id: u64,
    img: nv_codecs::Image,
    decode_ms: f64,
    read: Option<(u64, f64)>,
}

/// What the picture being copied to the GPU came with: (id, decode ms, read).
type Uploading = (u64, f64, Option<(u64, f64)>);

/// Bytes a picture takes on the GPU (RGBA + mip chain), frames included.
fn gpu_bytes(img: &nv_codecs::Image) -> usize {
    img.width as usize * img.height as usize * 4 * 4 / 3 * img.frame_count()
}

struct App {
    hwnd: WindowHandle,
    renderer: Renderer,
    loader: Loader,
    /// Thumbnail workers, started the first time the gallery opens (see `gallery.rs`).
    thumb_loader: Option<Loader>,
    mode: Mode,
    gallery: Gallery,
    wake: Arc<dyn Fn() + Send + Sync>,
    folder: FolderList,
    /// The file asked for on the command line that is not there (its folder was listed instead): the error card
    /// names it until the next navigation or open.
    missing_file: Option<PathBuf>,
    view: View,
    /// Direction of the last navigation (+1/-1): prefetch leans this way.
    dir: isize,
    meta: HashMap<u64, Meta>,
    failed: HashMap<u64, String>,
    started: Instant,
    first_image_ms: Option<f64>,
    /// Set when a navigation begins; cleared once the new image has been presented.
    nav_start: Option<Instant>,
    last_nav_ms: Option<f64>,
    hud: Hud,
    rename: Option<Rename>,
    /// The colour picker and the palette bar (nothing is read until one is switched on).
    pick: pick::Pick,
    undo: Vec<UndoOp>,
    /// Last folder picked for move/copy; the next picker opens there.
    last_dest: Option<PathBuf>,
    slide: Slideshow,
    rng: u64,
    last_mouse: (i32, i32),
    /// Wheel movement not yet worth a whole step (high-resolution wheels send fractions of a notch).
    wheel_acc: i32,
    /// The file whose pages are being turned and how many it has (the count of the page on screen is unknown while a new page decodes).
    doc_total: Option<(PathBuf, u32)>,
    /// The pointer is on the top edge: the info bar is shown.
    top_bar: bool,
    top_bar_h: f32,
    /// File / Edit / View / Go / Tools / Help along the top edge (Alt or the pointer on the edge shows it).
    menubar: nv_win::menubar::MenuBar,
    /// Page (1-based) of the current multi-page document (PDF) being shown; 1 for everything else.
    doc_page: u32,
    /// A sharper render of the current document page, kept separate so the ordinary page stays visible while it loads.
    doc_detail: Option<document::DocDetail>,
    /// Camera for 3D models, and where a left-button drag that turns the model last was.
    cam: nv_render::Orbit,
    orbit_last: Option<(i32, i32)>,
    /// Alt + left button held: where it went down. Moving from there drags the file out of the window.
    drag_out: Option<(i32, i32)>,
    /// The drag in progress slides the model (Shift held at the press) instead of turning it.
    orbit_pan: bool,
    settings: Settings,
    keymap: Keymap,
    /// Gallery tiles as file indices: every file, or (sequences folded) the first frame of each run.
    items: Vec<usize>,
    runs: Vec<Run>,
    /// Playback of a numbered image sequence / an animation (see `controls.rs`).
    seq_playing: bool,
    /// The 3D turntable is turning (see `turntable.rs`), and when it last moved.
    turntable: bool,
    turntable_last: Instant,
    anim_paused: bool,
    /// Ping-pong play: the animation / sequence is currently running backward.
    pp_back: bool,
    anim_speed: f32,
    fps: u32,
    controls_pinned: bool,
    /// Turns applied to the picture on screen and not saved yet, and which picture they belong to (see `rotate.rs`).
    edits: nv_editor::EditStack,
    edits_for: Option<u64>,
    /// The viewer controls on the left edge (see `sidebar.rs`).
    sidebar: sidebar::Sidebar,
    /// The programs listed in the last "Open with" menu (their ids, in the order shown).
    open_with_ids: std::cell::RefCell<Vec<String>>,
    /// The film strip on the right edge (see `strip.rs`) and read mode, two pages without a gap (see `read.rs`).
    strip: strip::Strip,
    read: read::Read,
    /// The layer panel of a PSD / XCF / OpenRaster file (see `layers_ui.rs`).
    layers: layers_ui::Layers,
    /// The Spine player (see `spine.rs`).
    spine: spine::Spine,
    /// The Live2D player (see `live2d.rs`).
    l2d: live2d::L2d,
    /// Dragging the playback seek bar.
    seek_drag: bool,
    /// The playback bar's hint (what the pointer rested on), and the button the pointer is waiting on before it shows.
    bar_tip: Option<(String, [f32; 4])>,
    bar_tip_wait: u64,
    /// Dim, canvas picture / blur, 360 view (see `display.rs`).
    disp: display::Display,
    /// The video / sound player for the file on screen (see `media.rs`).
    media: media::Media,
    jobs: extras::Jobs,
    /// The next navigation keeps the zoom (stepping through a sequence).
    keep_view_once: bool,
    /// Keep the zoom, pan and base mode across pictures (view lock). Per run only, like the film strip pin.
    view_locked: bool,
    /// Compare mode: the pinned reference picture and how it is shown against the one on screen (see `compare.rs`).
    compare: compare::Compare,
    /// Dragging the compare divider, and whether the pointer is on it (it is drawn only then).
    compare_drag: bool,
    compare_hover: bool,
    /// A downscaled reference is being made on a worker: its id and the channel it comes back on.
    compare_rx: Option<(u64, mpsc::Receiver<nv_codecs::Image>)>,
    /// The reference could not be put on the GPU yet: the HUD says so and a later navigation tries again.
    compare_waiting: bool,
    /// The downscaled copy of a reference too big for compare's ceiling (under its own texture id).
    compare_reduced: compare::Reduced,
    /// CPU time the compare drawing took in the last frame (developer readout, milliseconds).
    compare_ms: f64,
    /// Fullscreen: the pointer touched the bottom edge, so the Windows taskbar is being shown.
    taskbar_shown: bool,
    edge_ticks: u8,
    /// Decoded pictures waiting to be copied to the GPU in bands (see `pump_uploads`) and the one being copied.
    staged: VecDeque<Staged>,
    uploading: Option<Uploading>,
    /// GPU bytes of every picture decoded so far, so a neighbour that wouldn't fit isn't decoded again and again.
    sizes: HashMap<u64, usize>,
    /// Ids of the pictures shown so far, most recent last: they stay on the GPU (within a share of the budget) after they
    /// are no longer neighbours, so going back to a picture seen a moment ago is instant.
    seen: Vec<u64>,
    gpu_budget: usize,
    /// The ceiling compare may briefly reach above `gpu_budget` (a user setting, else 80% of the card's memory).
    gpu_compare_ceiling: usize,
    /// The window is minimised and its pictures were given back (see `drop_all_but_current`).
    minimized: bool,
    /// A decode was cancelled while it was still wanted: ask for it again.
    retry: bool,
    /// The picture the user is waiting for, and since when (drives the loading panel).
    loading_since: Option<(u64, Instant)>,
    /// The exposure and the screen the window is on (see `hdr_ui.rs`).
    hdr: hdr_ui::Hdr,
    /// A lost graphics device and its retries (see `device_lost.rs`).
    lost: device_lost::DeviceLost,
}

impl App {
    fn id_at(&self, i: usize) -> u64 {
        if i == self.folder.index && (self.doc_page > 1 || self.doc_detail.is_some()) {
            path_id(&self.load_path(i))
        } else {
            path_id(&self.folder.files[i])
        }
    }

    /// What to ask the decoder for: the file itself, or "file.pdf?page=N" for a later page of the current document.
    /// True when the current picture is a 3D model whose geometry is on the GPU (drawn live, turned with the mouse).
    fn is_model(&self) -> bool {
        !self.folder.files.is_empty() && self.mode == Mode::Viewer && self.renderer.has_mesh(self.id_at(self.folder.index))
    }

    fn load_path(&self, i: usize) -> PathBuf {
        if i == self.folder.index {
            let file = &self.folder.files[i];
            if let Some(sharper) = self.doc_detail_active_path(file, self.doc_page) {
                return sharper;
            }
            if self.doc_page > 1 {
                return nv_codecs::page_path(file, self.doc_page);
            }
        }
        self.folder.files[i].clone()
    }

    /// (page, page count) of the current picture if it is a multi-page document.
    fn doc_pages(&self) -> Option<(u32, u32)> {
        if self.folder.files.is_empty() {
            return None;
        }
        if let Some(found) = self.meta.get(&self.id_at(self.folder.index)).and_then(|m| m.page).filter(|&(_, n)| n > 1) {
            return Some(found);
        }
        // A page just turned to is still decoding, so nothing is known about it yet: the count is the document's, remembered
        // from the page shown before. Without this a fast wheel loses the document half way and carries on into the next file.
        let (file, n) = self.doc_total.as_ref()?;
        (self.doc_page > 1 && *n > 1 && self.folder.files.get(self.folder.index) == Some(file)).then_some((self.doc_page, *n))
    }

    /// The pages right before and after the current one: kept decoded so turning a page is instant.
    fn wanted_pages(&self) -> Vec<PathBuf> {
        if self.minimized {
            return Vec::new(); // the window is in the taskbar: the page on screen is enough
        }
        let Some((p, n)) = self.doc_pages() else { return Vec::new() };
        let file = &self.folder.files[self.folder.index];
        let order: [i64; 2] = if self.dir >= 0 { [1, -1] } else { [-1, 1] };
        order.iter().map(|d| p as i64 + d).filter(|&q| q >= 1 && q <= n as i64).map(|q| nv_codecs::page_path(file, q as u32)).collect()
    }

    /// Ids of everything worth keeping decoded: neighbouring files and neighbouring pages.
    fn wanted_ids(&self) -> HashSet<u64> {
        let mut ids: HashSet<u64> = self.wanted().iter().map(|&i| self.wanted_id(i)).collect();
        // Compare's downscaled reference belongs to the reference; drop it with it.
        if self.reference_id().is_some_and(|id| self.compare_reduced.active_for(id)) {
            ids.insert(display::COMPARE_PROXY_ID);
        }
        ids.extend(self.wanted_pages().iter().map(|p| path_id(p)));
        if let Some(p) = self.doc_detail_pending_ready() {
            ids.insert(path_id(&p));
        }
        ids
    }

    /// Indices to keep decoded, most important first: current, next in travel direction, previous, then further ahead.
    /// The memory choice (Settings > Viewer) decides how many of those there are; a minimised window keeps only the
    /// picture on screen.
    fn wanted(&self) -> Vec<usize> {
        if self.read.on && self.mode == Mode::Viewer && !self.folder.files.is_empty() {
            return self.read_wanted(); // both pages of the spread on screen, then the neighbouring spreads
        }
        let n = self.folder.files.len() as isize;
        let cur = self.folder.index as isize;
        let mut out = Vec::new();
        let push = |i: isize, out: &mut Vec<usize>| {
            if (0..n).contains(&i) && !out.contains(&(i as usize)) {
                out.push(i as usize);
            }
        };
        push(cur, &mut out);
        // The pinned reference comes right after the picture on screen: compare must survive the
        // budget trimming that drops from the end of this list.
        if let Some(r) = self.compare.reference {
            push(r as isize, &mut out);
        }
        if self.minimized {
            return out; // the window is in the taskbar: nothing else stays decoded
        }
        if let (true, Some(next)) = (self.slide.on, self.slide.next) {
            push(next as isize, &mut out); // the slideshow knows exactly where it goes next
        }
        for i in neighbours(self.settings.more.memory_use, self.folder.files.len(), self.folder.index, self.dir) {
            push(i as isize, &mut out);
        }
        out
    }

    fn title(&self) -> String {
        if self.mode == Mode::Gallery {
            return self.gallery_title();
        }
        let Some(path) = self.folder.current() else { return hud::no_images_title() };
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        // While the device is gone the title says why (the HRESULT, not a parsed error text).
        if let Some(hr) = self.renderer.lost_reason() {
            return format!("{name} \u{2014} {} \u{2014} NuViewer", nv_text::tf("viewer.device_lost", &[&format!("0x{hr:08X}")]));
        }
        let pos = self.position_text();
        let id = self.id_at(self.folder.index); // the page being shown, not just the file
        let frames = match self.renderer.frame_count(id) {
            n if n > 1 => format!(" — frame {}/{n}", self.renderer.frame_index(id) + 1),
            _ => String::new(),
        };
        let slide = if self.slide.on { format!(" — slideshow {:.0}s", self.slide.secs) } else { String::new() };
        let slide = if self.folder.order.shuffle.is_some() { format!("{slide} — shuffled") } else { slide };
        let slide = if self.read.on { format!("{slide} — read mode") } else { slide };
        let first = if show_timings() {
            format!(
                "{frames}{slide}{}{}{} — gpu {:.1} MB",
                self.first_image_ms.map(|m| format!(" — first image {m:.0} ms")).unwrap_or_default(),
                self.last_nav_ms.map(|m| format!(" — nav {m:.1} ms")).unwrap_or_default(),
                if self.compare.is_open() { format!(" — compare {:.3} ms", self.compare_ms) } else { String::new() },
                self.renderer.texture_bytes() as f64 / (1024.0 * 1024.0)
            )
        } else {
            format!("{frames}{slide}")
        };
        if let Some(e) = self.failed.get(&id) {
            return format!("{name} — {pos} — cannot open: {e} — NuViewer");
        }
        match self.meta.get(&id) {
            Some(m) if self.renderer.has(id) => {
                let dims = match m.reduced_from {
                    Some((ow, oh)) => format!("{}x{} (reduced from {ow}x{oh})", m.width, m.height),
                    None => format!("{}x{}", m.width, m.height),
                };
                let page = m.page.filter(|&(_, n)| n > 1).map(|(p, n)| format!(" — page {p}/{n}")).unwrap_or_default();
                let dims = match m.tris {
                    Some(t) if m.textures > 0 => format!("3D, {t} triangles, {} texture{}", m.textures, if m.textures == 1 { "" } else { "s" }),
                    Some(t) => format!("3D, {t} triangles"),
                    None => dims,
                };
                let decode = if show_timings() { format!(" — decode {:.0} ms{first}", m.decode_ms) } else { first };
                format!("{name} — {dims}{page} — {pos}{decode} — NuViewer")
            }
            _ => format!("{name} — {pos} — loading… {} — NuViewer", self.loading_summary(id)),
        }
    }

    /// Take the GPU cache budget and compare's ceiling from the card and the settings.
    fn apply_gpu_limits(&mut self) {
        let (soft, hard) = gpu_limits(self.renderer.video_memory(), self.settings.more.memory_use, self.settings.more.gpu_limit_mb, self.settings.more.compare_gpu_limit_mb);
        self.gpu_budget = soft;
        self.gpu_compare_ceiling = hard;
    }

    /// GPU bytes queued for upload: they are about to take room too.
    fn staged_bytes(&self) -> usize {
        self.staged.iter().map(|s| gpu_bytes(&s.img)).sum()
    }

    /// Drop GPU textures (and their metadata) that are no longer wanted. The displayed texture is
    /// kept by the renderer even if unwanted, so call this again once a new image has been shown.
    fn evict(&mut self) {
        let mut want_ids = self.wanted_ids();
        // Recently shown pictures stay too, newest first, while together they take less than their share of the GPU
        // budget (see `history_share`). Nothing is kept while the window is minimised or compare is open.
        let history_limit = history_share(self.settings.more.memory_use, self.gpu_budget, self.compare.is_open(), self.minimized);
        let mut history = 0usize;
        for &id in self.seen.iter().rev() {
            if want_ids.contains(&id) {
                continue;
            }
            let Some(sz) = self.renderer.texture_size(id) else { continue };
            if history + sz <= history_limit {
                history += sz;
                want_ids.insert(id);
            }
        }
        self.renderer.retain(|id| id == display::BG_ID || want_ids.contains(&id));
        let r = &self.renderer;
        self.meta.retain(|id, _| r.has(*id));
    }

    /// Stay within the soft budget: first the pictures kept only because they were seen, then the
    /// lowest-priority neighbours. The current picture and (while compare is open) the reference are
    /// never dropped: compare may use its hard ceiling until it closes.
    fn trim_gpu_budget(&mut self) {
        if self.renderer.texture_bytes() > self.gpu_budget {
            let keep = self.wanted_ids();
            for id in self.seen.clone() {
                if self.renderer.texture_bytes() <= self.gpu_budget {
                    break;
                }
                if !keep.contains(&id) && self.renderer.current() != Some(id) {
                    self.renderer.remove(id);
                }
            }
        }
        if self.renderer.texture_bytes() > self.gpu_budget {
            let reference = self.reference_id();
            let want = self.wanted();
            for &i in want.iter().skip(1).rev() {
                if self.renderer.texture_bytes() <= self.gpu_budget {
                    break;
                }
                let id = self.wanted_id(i);
                if Some(id) == reference {
                    continue;
                }
                self.renderer.remove(id);
            }
        }
    }

    /// Minimising is not passed on as an event of its own (nv-win drops WM_SIZE with an empty size), so
    /// `watch_minimize` wakes the window when it changes and this gives the pictures back or fetches the
    /// neighbours again. A slideshow or a video keeps running (and keeps its pictures) while minimised.
    fn check_minimized(&mut self) {
        use windows::Win32::UI::WindowsAndMessaging::IsIconic;
        let now = unsafe { IsIconic(self.hwnd).as_bool() };
        if now == self.minimized {
            // Nothing changed. While the window stays in the taskbar, anything that came back anyway (a
            // decode that finished before its cancel, a texture kept as history) is given back here, so the
            // memory does not creep up again between two state changes.
            if now && self.mode == Mode::Viewer && !self.slide.on && !self.media_current() {
                self.drop_all_but_current();
            }
            return;
        }
        if self.mode == Mode::Gallery {
            return; // the gallery draws from thumbnails and has no full pictures to give back
        }
        if now && (self.slide.on || self.media_current()) {
            return;
        }
        self.minimized = now;
        if now {
            self.drop_all_but_current();
            // The driver keeps the dropped textures' memory in its own pool until asked to give it back.
            self.renderer.trim_driver_memory();
        }
        // Minimised this also cancels the prefetches still being decoded (and asks for nothing else);
        // restored it brings the neighbours back.
        self.refresh();
    }

    /// The ids of the pictures on screen: one, or both pages of a read-mode spread.
    fn current_ids(&self) -> Vec<u64> {
        if self.folder.files.is_empty() {
            return Vec::new();
        }
        if self.read.on && self.mode == Mode::Viewer {
            let (start, len) = self.current_spread();
            return (start..start + len).map(|i| self.wanted_id(i)).collect();
        }
        vec![self.id_at(self.folder.index)]
    }

    /// Give back every picture but the one on screen (and compare's reference while compare is open): the
    /// GPU textures, their metadata, and every decoded picture still waiting on the CPU. Restoring the
    /// window prefetches again.
    fn drop_all_but_current(&mut self) {
        let mut keep: HashSet<u64> = self.current_ids().into_iter().collect();
        if let Some(r) = self.reference_id() {
            keep.insert(r);
        }
        keep.insert(display::BG_ID); // the canvas picture is small next to a photo and would only be decoded again
        // Decoded pictures waiting for their turn on the GPU are whole RGBA pictures in RAM.
        self.staged.retain(|s| keep.contains(&s.id));
        // The bands of a picture being copied to the GPU right now live inside the renderer.
        if self.renderer.upload_progress().is_some_and(|(id, _)| !keep.contains(&id)) {
            let _ = self.renderer.cancel_upload();
            self.uploading = None;
        }
        // A downscaled reference being made on a worker would arrive for nobody.
        if self.reference_id().is_none() {
            self.compare_rx = None;
            self.compare_reduced.clear(&mut self.renderer);
        }
        self.renderer.retain(|id| keep.contains(&id)); // the displayed texture is always kept
        let r = &self.renderer;
        self.meta.retain(|id, _| r.has(*id));
        self.spine.rigs.retain(|id, _| r.has(*id));
        // The history goes with them. Left in, the next evict would keep a quarter of the budget (a half with
        // Fast) of recently seen pictures again - the very memory this gives back - whatever the mode is.
        self.seen.retain(|id| keep.contains(id));
    }

    /// The window's minimise / restore is not passed on as an event (see `check_minimized`), so a
    /// small watcher wakes the window while it is minimised. It ends with the window.
    fn watch_minimize(&self) {
        use windows::Win32::UI::WindowsAndMessaging::{IsIconic, IsWindow};
        let wake = self.wake.clone();
        let raw = self.hwnd.0 as isize;
        std::thread::spawn(move || {
            let hwnd = WindowHandle(raw as *mut std::ffi::c_void);
            let mut last = unsafe { IsIconic(hwnd).as_bool() };
            loop {
                std::thread::sleep(Duration::from_secs(1));
                if !unsafe { IsWindow(Some(hwnd)).as_bool() } {
                    return; // the viewer closed
                }
                let now = unsafe { IsIconic(hwnd).as_bool() };
                // While minimised, wake every time, not only on the change: one wake-up lost (the window busy,
                // a message coalesced) would otherwise leave the pictures on the GPU for good, and a mode that
                // has no other work left would never drop them. The check is cheap once minimised.
                if now != last || now {
                    last = now;
                    (wake)();
                }
            }
        });
    }

    /// Run the animation timer iff the displayed image is animated and we're in the viewer.
    fn sync_anim(&mut self) {
        if self.mode == Mode::Viewer && !self.folder.files.is_empty() {
            let id = self.id_at(self.folder.index);
            if self.renderer.current() == Some(id) {
                if let Some(ms) = self.renderer.frame_delay(id) {
                    if !self.anim_paused {
                        set_timer(self.hwnd, TIMER_ANIM, self.scaled_delay(ms));
                        return;
                    }
                }
            }
        }
        kill_timer(self.hwnd, TIMER_ANIM);
    }

    /// A frame delay stretched or squeezed by the animation speed setting.
    fn scaled_delay(&self, ms: u32) -> u32 {
        ((ms.max(10) as f32 / self.anim_speed).round() as u32).max(10)
    }

    fn on_timer(&mut self) {
        if self.mode == Mode::Viewer {
            if let Some(id) = self.renderer.current() {
                let last = self.renderer.frame_count(id).saturating_sub(1);
                let f = self.renderer.frame_index(id);
                let pingpong = self.settings.more.play_pingpong && last >= 1;
                // Loop off: a plain animation stays on its last frame, a ping-pong one ends back on its first.
                let finished = if pingpong { self.pp_back && f == 0 } else { f >= last };
                if !self.anim_paused && !self.settings.more.play_loop && finished {
                    self.anim_paused = true;
                    self.pp_back = false;
                    kill_timer(self.hwnd, TIMER_ANIM);
                    invalidate(self.hwnd);
                    return;
                }
                let next = if !pingpong {
                    self.renderer.advance_frame(id)
                } else {
                    if !self.pp_back && f >= last {
                        self.pp_back = true;
                    } else if self.pp_back && f == 0 {
                        self.pp_back = false;
                    }
                    let to = if self.pp_back { f - 1 } else { f + 1 };
                    self.renderer.set_frame(id, to);
                    self.renderer.frame_delay(id)
                };
                if let (false, Some(ms)) = (self.anim_paused, next) {
                    set_timer(self.hwnd, TIMER_ANIM, self.scaled_delay(ms));
                    set_title(self.hwnd, &self.title());
                    invalidate(self.hwnd);
                    return;
                }
            }
        }
        kill_timer(self.hwnd, TIMER_ANIM);
    }

    /// Show the current image if it's ready, evict textures nobody needs, and queue whatever is missing.
    fn refresh(&mut self) {
        if self.folder.files.is_empty() {
            set_title(self.hwnd, &hud::no_images_title());
            return;
        }
        let want = self.wanted();
        let cur_id = self.id_at(self.folder.index);
        if FROM_GALLERY.load(Ordering::Relaxed) {
            if let Ok(mut last) = LAST_SEEN.lock() {
                *last = self.folder.files.get(self.folder.index).map(|p| p.display().to_string());
            }
        }
        self.renderer.show(cur_id);
        self.exposure_belongs_to(cur_id);
        self.drop_proxy_unless(cur_id);
        self.seen.retain(|&i| i != cur_id);
        self.seen.push(cur_id);
        if self.seen.len() > 256 {
            self.seen.remove(0);
        }
        self.evict();
        self.retry_compare_small();

        // Neighbours are only worth loading while they fit in the GPU budget next to the picture on screen: a
        // 100-megapixel neighbour takes half a gigabyte, so a second one further out is left alone. The
        // reference may use the compare ceiling instead (see `gpu_limits`).
        let mut left = self.gpu_budget as isize;
        let mut left_hard = self.gpu_compare_ceiling.max(self.gpu_budget) as isize;
        let reference = self.reference_id();
        let mut todo: Vec<PathBuf> = Vec::new();
        for &i in &want {
            let id = self.wanted_id(i);
            let is_ref = Some(id) == reference;
            let est = self.renderer.texture_size(id).or_else(|| self.sizes.get(&id).copied()).unwrap_or(0) as isize;
            let room = if is_ref { left_hard } else { left };
            if !self.is_current_unit(i) && est > room {
                continue;
            }
            left -= est;
            left_hard -= est;
            // A reference already being downscaled (or one that was) is not decoded again at full size.
            if is_ref && (self.compare_reduced.active_for(id) || self.compare_rx.as_ref().is_some_and(|(rid, _)| *rid == id)) {
                continue;
            }
            if !self.renderer.has(id) && !self.failed.contains_key(&id) && !self.upload_busy_with(id) {
                if let Some(path) = self.wanted_path(i) {
                    todo.push(path);
                }
            }
        }
        // Next to a really big picture only one neighbour is prepared at a time: each is hundreds of megabytes of
        // pixels in memory while it decodes.
        let current_bytes = self.renderer.texture_size(self.id_at(self.folder.index)).or_else(|| self.sizes.get(&self.id_at(self.folder.index)).copied()).unwrap_or(0);
        if current_bytes > 256 * 1024 * 1024 {
            todo.truncate(2);
        }
        // A sharper document page goes first after the current picture; neighbouring pages follow before further-away files.
        let mut extra: Vec<PathBuf> = if self.read.on && self.is_cbz_document() {
            Vec::new() // read_wanted already contains the neighbouring CBZ pages
        } else {
            self.wanted_pages().into_iter().filter(|p| !self.renderer.has(path_id(p)) && !self.failed.contains_key(&path_id(p)) && !self.upload_busy_with(path_id(p))).collect()
        };
        if let Some(p) = self.doc_detail_pending_ready() {
            let id = path_id(&p);
            if !self.renderer.has(id) && !self.failed.contains_key(&id) && !self.upload_busy_with(id) && !todo.contains(&p) {
                extra.insert(0, p);
            }
        }
        let at = usize::from(todo.first().is_some_and(|p| path_id(p) == cur_id));
        todo.splice(at..at, extra);
        self.loader.request(todo);
        self.sync_anim();
        self.sync_compare_timer();
        self.sync_loading();
        self.media_sync();
        set_title(self.hwnd, &self.title());
        self.strip_follow(); // the film strip keeps the current picture in view
        invalidate(self.hwnd);
    }

    fn navigate(&mut self, to: isize) {
        let n = self.folder.files.len() as isize;
        if n == 0 {
            return;
        }
        let to = to.clamp(0, n - 1) as usize;
        if to == self.folder.index {
            return;
        }
        let dir = if to > self.folder.index { 1 } else { -1 };
        self.navigate_with_dir(to, dir);
    }

    /// Go to image `to`, prefetching in direction `dir` (slideshow wraps from last to first, which is still "forward").
    fn navigate_with_dir(&mut self, to: usize, dir: isize) {
        if to >= self.folder.files.len() {
            return;
        }
        // Read mode shows whole spreads: any page of one leads to the spread's first page. A CBZ is already a paged
        // document, so file navigation (Ctrl+arrows, Shift+wheel, slideshow) must leave it instead, and entering one must
        // not pair the archive with the ordinary picture beside it.
        let target_ext = self.folder.files.get(to).and_then(|p| p.extension()).and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).unwrap_or_default();
        let target_is_cbz = target_ext == "cbz";
        let target_is_pdf = matches!(target_ext.as_str(), "pdf" | "ai");
        let to = if self.read.on && self.mode == Mode::Viewer && !self.is_cbz_document() && !target_is_cbz { self.spread_at(to).0 } else { to };
        if to == self.folder.index {
            return;
        }
        // A rotated picture is saved (or dropped) first. Saving a copy adds a file to the list, so aim by path, not by number.
        let target = self.folder.files[to].clone();
        if !self.settle_rotation() {
            return;
        }
        let to = self.folder.position(&target).unwrap_or(to.min(self.folder.files.len().saturating_sub(1)));
        if to == self.folder.index {
            return;
        }
        self.dir = dir;
        // A reference that could not be put on the GPU is tried again now (the navigation evicts what it no longer needs).
        self.compare_waiting = false;
        self.folder.index = to;
        self.missing_file = None; // the card was about the file that could not be found; another picture is showing
        self.doc_page = 1;
        self.reset_document_detail();
        if self.read.on && target_is_pdf {
            self.read.on = false; // PDF pages are not folder spreads; do not invert arrows or suppress zoom refinement
        }
        if self.read.on && !target_is_cbz {
            self.read_settle(); // leaving a CBZ for ordinary pictures must settle on the new folder spread
        }
        self.cam = nv_render::Orbit::default();
        self.nav_start = Some(Instant::now());
        if !std::mem::take(&mut self.keep_view_once) {
            self.view.next_picture(self.view_locked);
            self.anim_paused = false;
            self.pp_back = false;
        }
        if self.slide.on {
            set_timer(self.hwnd, TIMER_SLIDE, self.slide_ms()); // manual navigation restarts the interval
        }
        self.refresh();
    }

    // ---- full-image + thumbnail completion -------------------------------------------------------

    /// Take one finished full-image decode: upload it if still wanted, and show it if it's the current image.
    /// Small pictures go to the GPU at once; big ones are queued and copied in bands (`pump_uploads`).
    /// Returns true when the current image was (re)shown.
    fn ingest(&mut self, l: Loaded) -> bool {
        let id = path_id(&l.path);
        if l.cancelled {
            self.retry = true; // it was told to stop and is wanted again by now (or not: refresh sorts that out)
            return false;
        }
        let wanted = self.folder.files.is_empty() || self.wanted_ids().contains(&id);
        if !wanted || self.renderer.has(id) || self.upload_busy_with(id) {
            return false;
        }
        let read = (l.snap.total > 0 && l.snap.read >= l.snap.total).then_some((l.snap.total, l.snap.read_secs));
        match l.result {
            Ok(img) => {
                let est = gpu_bytes(&img);
                self.sizes.insert(id, est);
                let is_current = !self.folder.files.is_empty() && id == self.id_at(self.folder.index);
                let is_ref = self.reference_id() == Some(id);
                let queued = self.staged_bytes();
                // A neighbour that doesn't fit next to what is already on the GPU isn't worth keeping. The
                // reference may reach compare's hard ceiling; past that even it is not uploaded.
                let limit = if is_ref { self.gpu_compare_ceiling } else { self.gpu_budget };
                if !is_current && self.renderer.texture_bytes() + queued + est > limit {
                    if is_ref {
                        self.compare_make_room(img, id);
                    }
                    return false;
                }
                if nv_render::Renderer::wants_staged_upload(&img) {
                    self.staged.push_back(Staged { id, img, decode_ms: l.decode_ms, read });
                    return false; // pump_uploads copies it
                }
                match self.renderer.upload(id, &img) {
                    Ok(()) => return self.finish_ingest(id, img, l.decode_ms, read),
                    Err(e) => {
                        if self.renderer.is_lost() {
                            // The card went away, not the picture: keep it for after the recovery and
                            // never mark it broken.
                            self.staged.push_front(Staged { id, img, decode_ms: l.decode_ms, read });
                            self.recover_device();
                            return false;
                        }
                        if is_ref {
                            // The driver refused it (allocation): keep compare open with the main
                            // picture and try again after a navigation, instead of a dead error.
                            self.compare_waiting = true;
                        } else {
                            self.document_detail_failed(id);
                            self.failed.insert(id, nv_codecs::errors::tag(5001, &e));
                        }
                    }
                }
            }
            Err(e) => {
                self.document_detail_failed(id);
                self.failed.insert(id, e);
                self.hud.info_for = None; // the info panel gains its "Error" rows
            }
        }
        false
    }

    /// The reference doesn't fit even in compare's hard ceiling: make a downscaled copy once, on a
    /// worker (a 100 MP picture must not block the window), and show the waiting badge until it
    /// is up. If there is no room at all, only the badge is shown and a later navigation retries.
    fn compare_make_room(&mut self, img: nv_codecs::Image, id: u64) {
        if self.compare_reduced.active_for(id) || self.compare_rx.as_ref().is_some_and(|(rid, _)| *rid == id) {
            self.compare_waiting = true;
            return;
        }
        // Pictures queued for upload are about to take room too.
        let free = self.gpu_compare_ceiling.saturating_sub(self.renderer.texture_bytes() + self.staged_bytes());
        let max_edge = compare::reduced_max_edge(free);
        if free < 32 * MB || max_edge >= img.width.max(img.height) {
            self.compare_waiting = true;
            return;
        }
        self.compare_reduced.for_id = Some(id);
        self.compare_waiting = true;
        let (tx, rx) = mpsc::channel();
        self.compare_rx = Some((id, rx));
        let wake = self.wake.clone();
        std::thread::spawn(move || {
            let small = nv_codecs::downscale(&img, max_edge);
            drop(img);
            let _ = tx.send(small);
            wake();
        });
    }

    /// The picture is on the GPU: remember its facts, and show it if it is the current one.
    fn finish_ingest(&mut self, id: u64, img: nv_codecs::Image, decode_ms: f64, read: Option<(u64, f64)>) -> bool {
        self.resume_frame(id); // an animation goes back to the frame the loss found it on
        if let Some(r) = &img.rig {
            self.spine.rigs.insert(id, r.clone());
        }
        let (dw, dh) = img.display_size();
        let swap = |(w, h): (u32, u32)| if img.orientation >= 5 { (h, w) } else { (w, h) };
        self.meta.insert(id, Meta { width: dw, height: dh, decode_ms, reduced_from: img.reduced_from.map(swap), page: img.page, tris: img.mesh.as_ref().map(|m| m.triangles()), textures: img.mesh.as_ref().map(|m| m.texture_count()).unwrap_or(0), normal_maps: img.mesh.as_ref().map(|m| m.parts.iter().filter(|p| p.normal_map.is_some()).count()).unwrap_or(0), read, colour_note: img.colour_note.clone(), light_peak: img.hdr.as_ref().map(|l| l.peak), assumed: img.colour_assumed, stages: img.stages.clone() });
        if let Some(mesh) = &img.mesh {
            if let Err(e) = self.renderer.upload_mesh(id, mesh) {
                if !self.renderer.is_lost() {
                    self.toast(nv_text::tf("toast.3d_failed", &[&e]));
                }
            }
        }
        self.activate_document_detail(id, (dw, dh));
        let shown = !self.folder.files.is_empty() && id == self.id_at(self.folder.index);

        // The second page of a spread arriving also needs a redraw (it is drawn next to the first, not shown by itself).
        let (spread_start, spread_len) = self.current_spread();
        let partner = self.read.on && spread_len == 2 && id == self.wanted_id(spread_start + 1);
        if shown {
            nv_win::reveal(self.hwnd); // (does nothing unless the window was kept hidden for a start from the gallery)
            self.hud.info_for = None; // the info panel gains the picture's own lines (it may have been made while there was none, as after a lost device)
            if let (Some((_, n)), Some(file)) = (img.page.filter(|&(_, n)| n > 1), self.folder.files.get(self.folder.index)) {
                self.doc_total = Some((file.clone(), n)); // see `doc_pages`
            }
            if self.read.on && self.is_cbz_document() {
                let before = self.doc_page;
                self.read_settle(); // the first page supplies the count; the cover may stand alone before page 2
                if before != self.doc_page {
                    self.view.next_picture(self.view_locked);
                    self.refresh();
                }
            }
            self.renderer.show(self.id_at(self.folder.index));
            if let Some((ow, oh)) = img.reduced_from {
                let (ow, oh) = swap((ow, oh));
                self.toast(nv_text::tf("toast.shown_reduced", &[&dw, &dh, &ow, &oh]));
            }
            // A CMYK picture that carries no profile: say what it was taken to be, and where to change that.
            if img.colour_assumed {
                if let Some(note) = &img.colour_note {
                    self.toast(nv_text::tf("toast.colour_note", &[&note]));
                }
            }
            if self.first_image_ms.is_none() {
                self.first_image_ms = Some(self.started.elapsed().as_secs_f64() * 1000.0);
            }
        }
        // Freeing hundreds of megabytes of pixels takes a moment: not on the UI thread.
        if img.rgba.len() >= 32 * 1024 * 1024 {
            std::thread::spawn(move || drop(img));
        }
        if self.reference_id() == Some(id) {
            self.compare_waiting = false;
            self.sync_compare_timer();
        }
        shown || partner
    }

    /// Copy queued big pictures to the GPU in bands, a few milliseconds at a time, so the window keeps answering.
    /// The picture on screen goes first. Returns true when the current image was shown.
    fn pump_uploads(&mut self) -> bool {
        let t0 = Instant::now();
        let mut shown = false;
        loop {
            let cur_id = if self.folder.files.is_empty() { None } else { Some(self.id_at(self.folder.index)) };
            // The user is waiting for another picture than the one being copied: set that one aside.
            if let (Some(c), Some((pid, _))) = (cur_id, self.renderer.upload_progress()) {
                if pid != c && self.staged.iter().any(|s| s.id == c) {
                    if let (Some((id, img, _)), Some((_, decode_ms, read))) = (self.renderer.cancel_upload(), self.uploading.take()) {
                        self.staged.push_back(Staged { id, img, decode_ms, read });
                    }
                }
            }
            if self.renderer.upload_progress().is_none() {
                let pos = cur_id.and_then(|c| self.staged.iter().position(|s| s.id == c)).unwrap_or(0);
                let Some(s) = self.staged.remove(pos) else { break };
                if self.renderer.has(s.id) || (Some(s.id) != cur_id && !self.wanted_ids().contains(&s.id)) {
                    continue; // not needed any more
                }
                match self.renderer.begin_upload(s.id, s.img, 0.0) {
                    Ok(()) => self.uploading = Some((s.id, s.decode_ms, s.read)),
                    Err((img, e)) => {
                        if self.renderer.is_lost() {
                            // Not the picture's fault: back into the queue, and wait for the new device.
                            self.staged.push_front(Staged { id: s.id, img, decode_ms: s.decode_ms, read: s.read });
                            self.recover_device();
                            break;
                        }
                        if s.id == display::COMPARE_PROXY_ID {
                            self.compare_waiting = true;
                        } else if self.reference_id() == Some(s.id) {
                            self.compare_waiting = true;
                        } else {
                            self.document_detail_failed(s.id);
                            self.failed.insert(s.id, nv_codecs::errors::tag(5001, &e));
                        }
                        continue;
                    }
                }
            }
            match self.renderer.step_upload(UPLOAD_SLICE.saturating_sub(t0.elapsed())) {
                Ok(Some(done)) => {
                    let (decode_ms, read) = self.uploading.take().map(|u| (u.1, u.2)).unwrap_or((0.0, None));
                    if done.id == display::COMPARE_PROXY_ID {
                        // The reduced reference is not a picture: no Meta, no showing by itself.
                        if self.reference_id().is_some_and(|r| self.compare_reduced.active_for(r)) {
                            self.compare_waiting = false;
                            self.sync_compare_timer();
                        } else {
                            self.renderer.drop_proxy();
                        }
                    } else {
                        shown |= self.finish_ingest(done.id, done.img, decode_ms, read);
                    }
                }
                Ok(None) => break,
                Err(e) => {
                    if self.renderer.is_lost() {
                        // The band failed because the card went away: take the picture back and wait.
                        if let Some((id, img, _)) = self.renderer.cancel_upload() {
                            let (decode_ms, read) = self.uploading.take().map(|u| (u.1, u.2)).unwrap_or((0.0, None));
                            self.staged.push_front(Staged { id, img, decode_ms, read });
                        }
                        self.recover_device();
                        break;
                    }
                    if let Some(u) = self.uploading.take() {
                        if u.0 == display::COMPARE_PROXY_ID {
                            self.compare_waiting = true;
                        } else if self.reference_id() == Some(u.0) {
                            self.compare_waiting = true;
                        } else {
                            self.document_detail_failed(u.0);
                            self.failed.insert(u.0, nv_codecs::errors::tag(5001, &e));
                        }
                    }
                }
            }
            if t0.elapsed() >= UPLOAD_SLICE {
                break;
            }
        }
        if self.renderer.upload_progress().is_some() || !self.staged.is_empty() {
            // A timer, not a posted message: Windows paints and handles input before it delivers timers, so the
            // window stays alive between bands.
            set_timer(self.hwnd, TIMER_UPLOAD, 1);
            invalidate(self.hwnd);
        } else {
            kill_timer(self.hwnd, TIMER_UPLOAD);
        }
        shown
    }

    /// Drain finished decodes, uploading to the GPU within a small time slice.
    fn on_user(&mut self) {
        self.recover_device(); // the device-removed wait wakes us here
        let t0 = Instant::now();
        self.poll_background();
        self.media_pump();
        self.jobs_pump();
        self.media_sync();
        let mut got_thumb = false;
        let mut slice_expired = false;
        while let Some(t) = self.next_thumb() {
            let id = path_id(&t.path);
            if self.gallery.keep.contains(&id) && !self.renderer.has_thumb(id) {
                match t.result {
                    Ok(img) => match self.renderer.upload_thumb(id, &img) {
                        Ok(()) => got_thumb = true,
                        Err(_) => {
                            // A card that is gone is not a broken thumbnail: it is asked for again after the recovery.
                            if !self.renderer.is_lost() {
                                self.gallery.failed.insert(id);
                            }
                        }
                    },
                    Err(_) => {
                        self.gallery.failed.insert(id);
                        got_thumb = true; // redraw to show the failed tile
                    }
                }
            }
            if t0.elapsed() > UPLOAD_SLICE {
                slice_expired = true;
                break;
            }
        }
        if got_thumb && self.mode == Mode::Gallery {
            if self.gallery.ready_ms.is_none() {
                let vis = self.layout().visible(self.gallery.scroll);
                let done = vis.clone().all(|i| {
                    let id = self.id_at(i);
                    self.renderer.has_thumb(id) || self.gallery.failed.contains(&id)
                });
                if done {
                    self.gallery.ready_ms = self.gallery.req_start.map(|s| s.elapsed().as_secs_f64() * 1000.0);
                }
            }
            set_title(self.hwnd, &self.title());
            invalidate(self.hwnd);
        }

        if got_thumb && self.strip_visible() {
            invalidate(self.hwnd); // a thumbnail for the film strip arrived
        }

        let mut shown_new = false;
        while let Some(l) = self.loader.try_recv() {
            shown_new |= self.ingest(l);
            if t0.elapsed() > UPLOAD_SLICE {
                slice_expired = true;
                break;
            }
        }
        if slice_expired {
            (self.wake)(); // more may be waiting: come back after pending input is handled
        }
        if !self.staged.is_empty() || self.renderer.upload_progress().is_some() {
            shown_new |= self.pump_uploads();
        }
        self.after_ingest(shown_new);
        if std::mem::take(&mut self.retry) && self.mode == Mode::Viewer {
            self.refresh(); // a stopped decode is wanted again
        }
    }

    /// Bookkeeping after pictures arrived: evict what nobody needs, restart animation timers, keep to the GPU budget.
    fn after_ingest(&mut self, shown_new: bool) {
        if shown_new {
            self.evict(); // the previously displayed texture may now be unwanted
            self.media_sync(); // the picture just shown may be a video whose player is not open yet
            self.sync_anim();
            // A document page just appeared: now that its page count is known, start on the neighbouring pages.
            if self.doc_pages().is_some() && !self.wanted_pages().is_empty() {
                self.refresh();
            }
        }
        // Stay within the GPU budget: first the oldest of the pictures kept only because they were seen, then the
        // lowest-priority neighbours. The reference keeps its place while compare is open (its hard ceiling).
        self.trim_gpu_budget();
        self.sync_loading();
        set_title(self.hwnd, &self.title());
        let current_failed = !self.folder.files.is_empty() && self.failed.contains_key(&self.id_at(self.folder.index));
        if shown_new || current_failed {
            invalidate(self.hwnd);
        }
    }

    /// The current picture's gallery thumbnail, scaled to fit the window: (texture id, destination rect).
    fn placeholder(&self, win: (u32, u32)) -> Option<(u64, [f32; 4])> {
        let id = self.id_at(self.folder.index.min(self.folder.files.len().checked_sub(1)?));
        let (tw, th) = self.renderer.thumb_size(id)?;
        let s = (win.0 as f32 / tw as f32).min(win.1 as f32 / th as f32);
        let (w, h) = ((tw as f32 * s).round(), (th as f32 * s).round());
        let (l, t) = (((win.0 as f32 - w) / 2.0).round(), ((win.1 as f32 - h) / 2.0).round());
        Some((id, [l, t, l + w, t + h]))
    }

    fn draw(&mut self) {
        self.recover_device(); // a loss noticed since the last frame gets its new device here
        if self.mode == Mode::Gallery {
            return self.draw_gallery();
        }
        self.maybe_refine_document();
        self.check_output(false);
        let win = self.renderer.size();
        if let Some(i) = self.view_size() {
            self.view.clamp_pan(i, win); // the window may have been resized since the pan was set
        }
        let turn = self.rotation();
        let (dst, nearest) = match self.view_size() {
            Some(i) => (Some(self.view.dst_rect(i, win)), self.view.scale(i, win) >= 4.0),
            None => (None, false),
        };
        // Nothing decoded for the current picture yet (opened from the gallery): show its thumbnail, enlarged, instead
        // of the previous picture or an empty window.
        let placeholder = if dst.is_none() { self.placeholder(win) } else { None };
        let model_id = if self.is_model() { Some(self.id_at(self.folder.index)) } else { None };
        let spread = if model_id.is_none() { self.spread_view() } else { None };
        let proxy = if model_id.is_none() && spread.is_none() && !self.pano_active() { self.proxy_rect(dst, win, turn) } else { None };
        self.disp.proxy_drawn = proxy.is_some();
        self.poll_background();
        self.maybe_hint_pano();
        if self.renderer.begin(clear_color()) {
            if self.pano_active() && model_id.is_none() && self.draw_pano_view() {
                // the 360 view fills the window by itself
            } else {
                self.draw_background(dst);
            }
            if self.pano_active() && model_id.is_none() {
                // already drawn above
            } else if let Some(mid) = model_id {
                let _ = self.renderer.draw_mesh(mid, &self.cam, &self.settings.model);
            } else if let Some(r) = proxy {
                let _ = self.renderer.draw_thumb_exact(display::PROXY_ID, r);
            } else if let (Some(sv), Some(d)) = (&spread, dst) {
                self.draw_spread(sv, d, nearest);
            } else if let Some(d) = dst {
                // From here the real picture is what is shown: the CPU-made first frame has done its job.
                if self.disp.proxy.is_some() {
                    self.disp.proxy = None;
                    self.renderer.retain_thumbs(|id| id != display::PROXY_ID);
                }
                if turn == 0.0 {
                    let _ = self.renderer.draw_current(d, nearest);
                } else if let Some((ow, oh)) = self.renderer.image_size() {
                    // `d` is the box around the turned picture; the quad is the picture's own shape, turned about the same centre.
                    let (cx, cy) = ((d[0] + d[2]) / 2.0, (d[1] + d[3]) / 2.0);
                    let s = self.view.scale(self.view_size().unwrap_or((ow, oh)), win);
                    let (hw, hh) = (ow as f32 * s / 2.0, oh as f32 * s / 2.0);
                    let _ = self.renderer.draw_current_turned([cx - hw, cy - hh, cx + hw, cy + hh], nearest, turn);
                }
            } else if let Some((id, rect)) = placeholder {
                let _ = self.renderer.draw_thumb(id, rect);
            }
            self.draw_compare(dst, nearest);
            self.draw_dim();
            if let Some(d) = dst {
                self.layers_draw_outline(d);
            }
            self.draw_loading();
            self.draw_error();
            if let Some((a, b)) = self.view.area {
                self.draw_area_box(a, b);
            }
            self.draw_hud();
            self.draw_layers();
            let _ = self.renderer.end();
        }
        if let (Some(t), Some(cur)) = (self.nav_start, self.renderer.current()) {
            if !self.folder.files.is_empty() && cur == self.id_at(self.folder.index) {
                self.last_nav_ms = Some(t.elapsed().as_secs_f64() * 1000.0);
                self.nav_start = None;
                set_title(self.hwnd, &self.title());
            }
        }
        // Developer readout: the compare cost of the frame just drawn (the title is otherwise set before drawing).
        if show_timings() && self.compare.is_open() {
            set_title(self.hwnd, &self.title());
        }
    }

    fn handle(&mut self, ev: Event) {
        self.check_minimized(); // the window may have gone to (or come back from) the taskbar
        // The card about a file that was not found belongs to the moment the viewer opened: the next key takes it
        // away (the rest of its folder is already listed and browsable behind it).
        if matches!(&ev, Event::Key(_)) && self.missing_file.take().is_some() {
            invalidate(self.hwnd);
        }
        // Any mouse activity brings the pointer back in fullscreen and restarts the idle countdown.
        // Windows also sends synthetic WM_MOUSEMOVEs at an unchanged position (e.g. after a repaint): those don't count.
        let activity = match ev {
            Event::MouseMove { x, y, .. } => std::mem::replace(&mut self.last_mouse, (x, y)) != (x, y),
            Event::MouseDown { .. } | Event::Wheel { .. } | Event::RightClick { .. } => true,
            _ => false,
        };
        if activity && nv_win::is_fullscreen() {
            nv_win::set_cursor_hidden(false);
            set_timer(self.hwnd, TIMER_CURSOR, CURSOR_IDLE_MS);
        }
        if self.pick.on && matches!(ev, Event::MouseMove { .. }) {
            invalidate(self.hwnd); // the read-out follows the pointer
        }
        if let Event::MouseMove { x, y, left_down } = &ev {
            self.sidebar_hover(*x, *y, *left_down);
            self.layers_hover(*x, *y, *left_down);
            self.strip_hover(*x, *y, *left_down);
            self.controls_hover(*x, *y);
            // Not while a button is held (a hold-zoom drag, a rubber band): the bar must not jump up over what is being dragged.
            if !*left_down {
                self.menubar_hover(*x, *y);
                if self.compare.is_open() && self.mode == Mode::Viewer {
                    let near = self.compare.on_divider(*x, self.renderer.size().0);
                    if near != self.compare_hover {
                        self.compare_hover = near;
                        invalidate(self.hwnd); // the divider is drawn only while it can be grabbed
                    }
                }
            }
        }
        if let Event::MouseMove { y, left_down: false, .. } = &ev {
            // Info bar: appears when the pointer touches the top edge, stays while it is over the bar.
            let y = *y as f32;
            // The name bar answers a strip of 1% of the window height along the top (at least 6 px); the menu bar answers only the
            // very edge (3 px) and pushes the name bar down when it shows.
            let zone = (nv_win::client_size(self.hwnd).1 as f32 * 0.01).max(6.0 * self.gallery.dpi.max(1.0));
            let want = self.settings.top_bar && (y <= zone || (self.top_bar && y <= self.top_bar_h + 8.0));
            if want != self.top_bar && self.mode == Mode::Viewer {
                self.top_bar = want;
                invalidate(self.hwnd);
            }
        }
        match ev {
            // Test hook (only reachable through WM_NV_INJECT_KEY; no real key has this code): proves panics are survivable.
            Event::Key(0xFFFE) => panic!("injected test panic"),
            // Test hook beside it: the graphics device is lost as if the driver had restarted, so the recovery can be run.
            Event::Key(0xFFFD) => {
                self.renderer.simulate_loss();
                self.recover_device();
            }
            Event::Resize { width, height } => {
                let _ = self.renderer.resize(width, height);
                self.recover_device(); // the resize may have found the device gone
                if self.mode == Mode::Gallery {
                    let lay = self.layout();
                    self.gallery.scroll = lay.clamp_scroll(self.gallery.scroll);
                    self.request_thumbs();
                }
                self.draw();
            }
            Event::Paint => self.draw(),
            Event::User => self.on_user(),
            Event::Open { path, gallery, from_gallery, .. } => {
                if from_gallery {
                    FROM_GALLERY.store(true, Ordering::Relaxed);
                }
                self.open_request(path, gallery)
            }
            Event::Timer(TIMER_ANIM) => self.on_timer(),
            Event::Timer(TIMER_TOAST) => self.on_toast_timer(),
            Event::Timer(TIMER_SLIDE) => self.slideshow_tick(),
            Event::Timer(TIMER_MEDIA) => self.media_timer(),
            Event::Timer(spine::TIMER_SPINE) => self.spine_tick(),
            Event::Timer(live2d::TIMER_L2D) => self.l2d_tick(),
            Event::Timer(turntable::TIMER_TURNTABLE) => self.turntable_tick(),
            Event::Timer(TIMER_CURSOR) => {
                if nv_win::is_fullscreen() {
                    nv_win::set_cursor_hidden(true);
                }
                kill_timer(self.hwnd, TIMER_CURSOR);
            }
            Event::Dpi(scale) => {
                let ratio = scale / self.gallery.dpi.max(0.01);
                self.gallery.dpi = scale;
                self.gallery.cell = (self.gallery.cell * ratio).clamp(GALLERY_CELL_MIN * scale, GALLERY_CELL_MAX * scale);
                if self.mode == Mode::Gallery {
                    self.request_thumbs();
                }
                invalidate(self.hwnd);
            }
            Event::Timer(TIMER_UPLOAD) => {
                let shown = self.pump_uploads();
                self.after_ingest(shown);
            }
            Event::Timer(TIMER_LOAD) => self.load_tick(),
            Event::Timer(TIMER_DOC_DETAIL) => self.document_detail_timer(),
            Event::Timer(TIMER_BAR_TIP) => self.bar_tip_tick(),
            Event::Timer(TIMER_COMPARE) => self.on_compare_timer(),
            Event::Timer(TIMER_LOST) => self.recover_device(),
            Event::Timer(TIMER_EDGE) => self.edge_tick(),
            Event::Timer(TIMER_SEQ) => self.seq_tick(),
            Event::Timer(TIMER_UI) => {
                if self.controls_visible() {
                    invalidate(self.hwnd); // slideshow progress
                }
            }
            Event::Timer(_) => {}
            // Middle click closes the viewer (not the gallery, and not while the rename box is open).
            Event::MiddleClick if self.mode == Mode::Viewer && self.rename.is_none() => self.request_quit(),
            Event::MiddleClick => {}
            // A third quick click: its first press already counted as an ordinary click.
            Event::TripleClick { x, y, .. } => {
                self.layers_triple(x, y);
            }
            // The rename box is a text box: click / drag / double click select, right click is the Cut / Copy / Paste menu.
            Event::MouseDown { x, y, .. } if self.rename.is_some() => self.rename_press(x, y),
            Event::DoubleClick { x, y, .. } if self.rename.is_some() => self.rename_double(x, y),
            Event::MouseMove { x, left_down: true, .. } if self.rename.is_some() => self.rename_drag(x),
            Event::MouseUp if self.rename.is_some() => {
                if let Some(r) = self.rename.as_mut() {
                    r.dragging = false;
                }
            }
            Event::RightClick { x, y } if self.rename.is_some() => self.rename_menu(x, y),
            Event::Char(c) if self.layers_typing() && self.rename.is_none() => {
                self.layers_char(c);
            }
            Event::Char(c) if self.hud.show_help && self.rename.is_none() => self.help_type(c),
            Event::Char(c) => self.rename_char(c),
            Event::Key(k) if self.rename.is_some() => self.rename_key(k),
            Event::Key(k) if self.layers_typing() && self.layers_key(k) => {}
            Event::Key(k) if self.hud.show_help && self.help_key(k) => {}
            Event::Key(k) => {
                self.bar_tip_hide();
                if !self.menubar_key(k) {
                    self.on_key(k);
                }
            }
            Event::AltTap => self.menubar_alt(),
            Event::Wheel { delta, .. } if self.hud.show_help => {
                // The wheel scrolls the help page (about three lines a notch), not the pictures behind it.
                self.help_scroll(-delta as f32 / 40.0);
            }
            Event::Wheel { delta, ctrl, .. } if self.mode == Mode::Gallery => {
                let notches = delta as f32 / 120.0;
                if ctrl {
                    self.gallery_zoom(notches);
                } else {
                    let step = (self.gallery.cell + GALLERY_GAP * self.gallery.dpi) * 0.8;
                    self.gallery_scroll_by(-notches * step);
                }
            }
            Event::MouseDown { x, y, .. } if self.mode == Mode::Gallery => {
                let lay = self.layout();
                if let Some(i) = lay.hit(x as f32, y as f32, lay.clamp_scroll(self.gallery.scroll)) {
                    self.gallery_select(i);
                }
            }
            Event::DoubleClick { x, y, .. } if self.mode == Mode::Gallery => {
                let lay = self.layout();
                if let Some(i) = lay.hit(x as f32, y as f32, lay.clamp_scroll(self.gallery.scroll)) {
                    self.gallery.selected = self.file_of(i);
                    self.leave_gallery(true);
                }
            }
            Event::MouseDown { .. } | Event::MouseUp | Event::MouseMove { .. } | Event::DoubleClick { .. } | Event::Wheel { .. }
                if self.mode == Mode::Gallery => {}
            // Viewer mouse: the wheel flips pictures (Ctrl+wheel zooms); holding the left button zooms to 100%
            // (200% for a small picture) and dragging pans while it is held; Ctrl + left drag zooms into an area.
            Event::Wheel { delta, x, y, ctrl } => {
                if self.layers_blocks(x, y) {
                    self.layers_wheel(delta);
                    return;
                }
                // The wheel over compare's divider changes the split or the onion opacity instead of the picture.
                if self.compare_wheel(x, delta) {
                    return;
                }
                if self.view.held.is_some() || self.view.area.is_some() {
                    return;
                }
                if self.pano_active() {
                    self.pano_wheel(delta as f32 / 120.0); // the wheel zooms the 360 view
                    return;
                }
                if self.is_model() {
                    self.cam.zoom_by(delta as f32 / 120.0); // the wheel zooms a 3D model instead of turning pages
                    invalidate(self.hwnd);
                    return;
                }
                if self.sidebar_blocks(x, y) {
                    return; // the wheel over the controls does nothing
                }
                if self.strip_blocks(x, y) {
                    self.strip_wheel(delta); // the wheel over the film strip scrolls it
                    return;
                }
                if self.spine_wheel(x, y, delta) {
                    return; // a Spine skeleton: the wheel always zooms
                }
                // Shift + wheel: straight to the previous / next file, never into the pages of a document.
                if nv_win::modifiers().shift && !ctrl {
                    self.wheel_file_step(delta);
                    return;
                }
                // Ctrl swaps what the wheel does (zoom <-> pages), whichever one the settings made the default.
                let zoom = match (self.settings.wheel, ctrl) {
                    (WheelAction::Pages, true) | (WheelAction::Zoom, false) => true,
                    (WheelAction::Off, _) => return,
                    _ => false,
                };
                if zoom {
                    if let Some(i) = self.view_size() {
                        self.view.zoom_at(i, self.renderer.size(), (x, y), delta as f32 / 120.0);
                        invalidate(self.hwnd);
                    }
                } else {
                    self.wheel_step(delta);
                }
            }
            // A double click on the picture opens the gallery (the first click of it already did its hold-zoom and let go).
            Event::DoubleClick { x, y, ctrl } => {
                if self.compare.is_open() && self.compare.mode == compare::CompareMode::Split && self.compare.on_divider(x, self.renderer.size().0) {
                    return; // the divider is being handled, not the picture
                }
                if self.layers_double(x, y) {
                    return;
                }
                if self.pick_press(x, y) {
                    return;
                }
                if !self.menubar_press(x, y) && !self.sidebar_press(x, y) && !self.strip_press(x, y) && !self.controls_press(x, y) {
                    if ctrl || self.is_model() || self.pano_active() {
                        self.viewer_press(x, y, ctrl); // on a 3D model / 360 view / with Ctrl held it is just another press
                    } else if self.spine_reset_view() {
                        // double click on a Spine skeleton: back to the whole picture
                    } else {
                        self.viewer_release();
                        self.perform(nv_core::keys::Action::Gallery);
                    }
                }
            }
            Event::MouseDown { x, y, ctrl } => {
                if self.hud.show_help {
                    if let Some((_, url)) = self.hud.links.iter().find(|(r, _)| (x as f32) >= r[0] && (x as f32) < r[2] && (y as f32) >= r[1] && (y as f32) < r[3]) {
                        nv_win::shell::open_url(url);
                        return;
                    }
                }
                if self.layers_press(x, y, ctrl) {
                    return;
                }
                if self.pick_press(x, y) {
                    return;
                }
                if !self.menubar_press(x, y) && !self.sidebar_press(x, y) && !self.strip_press(x, y) && !self.controls_press(x, y) && !self.spine_press(x, y) {
                    self.viewer_press(x, y, ctrl);
                }
            }
            Event::MouseUp => {
                // The film strip's scroll bar lets go here too (a lost capture arrives as MouseUp).
                self.strip.sb_drag = None;
                if !self.layers_release() && !self.spine_release() {
                    self.viewer_release();
                }
            }
            Event::MouseMove { x, y, left_down } => {
                // A grabbed film-strip scroll bar takes the drag, not the picture.
                if left_down && self.strip_drag(y) {
                    return;
                }
                if !self.layers_drag(x, left_down) && !self.spine_drag(x, y, left_down) {
                    self.viewer_drag(x, y, left_down);
                }
            }
            Event::RightClick { x, y } => {
                if !self.layers_right_click(x, y) {
                    self.context_menu(x, y);
                }
            }
            // Files dropped from Explorer (or another program): show the first one.
            Event::Drop { paths, .. } => {
                if let Some(p) = paths.into_iter().next() {
                    self.open_request(Some(p), false);
                }
            }
            // The window's close box / Alt+F4: a rotated picture is saved or dropped first; Cancel keeps the window.
            Event::Close => {
                if !self.settle_rotation() {
                    nv_win::veto_close();
                } else {
                    // Before the window goes: afterwards another program would own the foreground.
                    hand_back_to_gallery(self.hwnd);
                }
            }
        }
    }
}

/// Background colour used outside the image, as 0xRRGGBB (matches the renderer's clear colour).

impl App {
    #[allow(clippy::too_many_arguments)]
    fn new(
        hwnd: WindowHandle,
        renderer: Renderer,
        loader: Loader,
        wake: Arc<dyn Fn() + Send + Sync>,
        folder: FolderList,
        missing_file: Option<PathBuf>,
        started: Instant,
        dpi: f32,
        first: Option<Loaded>,
        first_image_ms: Option<f64>,
        start_gallery: bool,
        actual_size: bool,
    ) -> Self {
        let mut app = App {
            hwnd,
            renderer,
            loader,
            thumb_loader: None,
            mode: Mode::Viewer,
            gallery: Gallery {
                cell: GALLERY_CELL * dpi,
                selected: 0,
                scroll: 0.0,
                dpi,
                failed: HashSet::new(),
                keep: HashSet::new(),
                req_start: None,
                ready_ms: None,
            },
            wake,
            folder,
            missing_file,
            view: View::new(),
            dir: 1,
            meta: HashMap::new(),
            failed: HashMap::new(),
            started,
            first_image_ms,
            nav_start: None,
            last_nav_ms: None,
            hud: Hud::new(),
            rename: None,
            pick: Default::default(),
            undo: Vec::new(),
            last_dest: None,
            slide: Slideshow::new(),
            last_mouse: (i32::MIN, i32::MIN),
            wheel_acc: 0,
            doc_total: None,
            top_bar: false,
            top_bar_h: 40.0,
            menubar: menubar::new_bar(),
            doc_page: 1,
            doc_detail: None,
            cam: nv_render::Orbit::default(),
            orbit_last: None,
            drag_out: None,
            orbit_pan: false,
            keymap: Keymap::new(&Settings::load().keys),
            fps: Settings::load().fps,
            settings: Settings::load(),
            items: Vec::new(),
            runs: Vec::new(),
            seq_playing: false,
            turntable: false,
            turntable_last: Instant::now(),
            anim_paused: false,
            pp_back: false,
            anim_speed: 1.0,
            controls_pinned: false,
            edits: nv_editor::EditStack::new(),
            edits_for: None,
            sidebar: sidebar::Sidebar::new(),
            open_with_ids: std::cell::RefCell::new(Vec::new()),
            strip: strip::Strip::new(),
            read: read::Read::new(),
            layers: layers_ui::Layers::new(),
            spine: spine::Spine::new(),
            l2d: live2d::L2d::new(),
            seek_drag: false,
            bar_tip: None,
            bar_tip_wait: 0,
            disp: display::Display::new(),
            media: media::Media::new(),
            jobs: extras::Jobs::new(),
            keep_view_once: false,
            view_locked: false,
            compare: compare::Compare::new(),
            compare_drag: false,
            compare_hover: false,
            compare_rx: None,
            compare_waiting: false,
            compare_reduced: compare::Reduced::default(),
            compare_ms: 0.0,
            taskbar_shown: false,
            edge_ticks: 0,
            staged: VecDeque::new(),
            uploading: None,
            sizes: HashMap::new(),
            seen: Vec::new(),
            gpu_budget: GPU_BUDGET_MIN,
            gpu_compare_ceiling: GPU_BUDGET_MAX,
            minimized: false,
            retry: false,
            loading_since: None,
            hdr: hdr_ui::Hdr::new(),
            lost: device_lost::DeviceLost::new(),
            rng: 0x9E37_79B9_7F4A_7C15 ^ std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(1) | 1,
        };
        // The driver's "device removed" event wakes the window, so a loss is noticed without a frame being drawn.
        let wake = app.wake.clone();
        app.renderer.watch_loss(wake);
        app.watch_minimize();
        app.apply_gpu_limits();
        app.rebuild_items();
        // The first image was decoded while the GPU was starting: upload it before refresh() so it isn't re-requested.
        if let Some(l) = first {
            app.ingest(l);
            app.pump_uploads();
        }
        if actual_size {
            app.view = View { fit: false, base_actual: true, ..View::new() };
        }
        if nv_win::is_fullscreen() {
            app.fullscreen_timers(true);
        }
        app.refresh();
        if start_gallery {
            app.enter_gallery();
        }
        if START_SLIDESHOW.swap(false, Ordering::Relaxed) {
            app.toggle_slideshow();
        }
        app
    }
}

fn worker_threads() -> usize {
    std::thread::available_parallelism().map(|n| n.get().saturating_sub(1)).unwrap_or(1).clamp(2, 4)
}

/// CPU-rendered first frame: image already scaled to fit the window, as top-down BGRA (alpha flattened).
struct Preview {
    /// Top-left in client pixels, rounded exactly like `View::dst_rect` so the GPU frame that replaces
    /// this one lands on the same pixels (no 1 px jump when the window has an odd margin).
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    bgra: Vec<u8>,
}

fn make_preview(img: &nv_codecs::Image, win: (u32, u32)) -> Preview {
    // Same fit rule as the GPU path (using the displayed, i.e. rotated, size).
    let (dw, dh) = img.display_size();
    let s = fit_scale_for((dw, dh), win);
    // Shrunk the way the GPU shrinks (mip chain, then Catmull-Rom), turned while sampling, so that the GPU frame that follows, and every
    // later visit to this picture, looks the same as this first frame.
    let scaled;
    let src = if s != 1.0 {
        scaled = nv_codecs::fit_like_gpu(img, s);
        &scaled
    } else {
        scaled = img.to_oriented();
        &scaled
    };
    let bg_rgb = canvas_rgb();
    let bg = [(bg_rgb >> 16) as u32, ((bg_rgb >> 8) & 0xFF) as u32, (bg_rgb & 0xFF) as u32];
    let mut bgra = Vec::with_capacity(src.rgba.len());
    for p in src.rgba.chunks_exact(4) {
        let a = p[3] as u32;
        let mix = |c: u8, b: u32| ((c as u32 * a + b * (255 - a) + 127) / 255) as u8;
        bgra.extend_from_slice(&[mix(p[2], bg[2]), mix(p[1], bg[1]), mix(p[0], bg[0]), 255]);
    }
    let x = (win.0 as f32 / 2.0 - dw as f32 * s / 2.0).round() as i32;
    let y = (win.1 as f32 / 2.0 - dh as f32 * s / 2.0).round() as i32;
    Preview { x, y, w: src.width as i32, h: src.height as i32, bgra }
}

/// Start-up phase: the window is up and the first image is decoding, but the GPU device is still being
/// created on a background thread. We paint the first image on the CPU (GDI) the moment it's decoded,
/// then turn into a full `App` as soon as the GPU (and the folder listing) are ready.
struct Boot {
    hwnd: WindowHandle,
    size: (u32, u32),
    loader: Loader,
    wake: Arc<dyn Fn() + Send + Sync>,
    /// Folder listing; arrives from a background thread (big folders take a while to list and sort).
    folder: Option<FolderList>,
    folder_rx: mpsc::Receiver<Result<FolderList, String>>,
    /// The file asked for on the command line that is not there (its folder is listed instead).
    missing_file: Option<PathBuf>,
    /// True if the image to open was requested straight from the command line (before the folder was listed).
    early_request: bool,
    /// File name shown in the title until the folder listing is known.
    arg_name: String,
    gpu_rx: mpsc::Receiver<Result<GpuDevice, String>>,
    gpu: Option<GpuDevice>,
    /// A big JPEG's quick, DCT-scaled decode (see `nv_codecs::decode_jpeg_for_window`): the first picture is painted from it long
    /// before the full decode is done, and stays the picture on screen until the view changes.
    scaled_rx: mpsc::Receiver<Option<nv_codecs::Image>>,
    scaled: Option<nv_codecs::Image>,
    /// The quick decode has reported (or was never started): nothing more is coming on `scaled_rx`.
    scaled_done: bool,
    first: Option<Loaded>,
    preview: Option<Preview>,
    first_paint_ms: Option<f64>,
    started: Instant,
    start_gallery: bool,
    /// `--actual-size`: the first image opens at 100%. The CPU preview is a fitted picture, so it is skipped.
    actual_size: bool,
    dpi: f32,
    /// A second launch asked us to open something while we were still starting; applied once the App exists.
    pending_open: Option<(Option<String>, bool)>,
    /// Keys pressed while the window was still starting (Alt+Enter, Enter, arrows ...): replayed once the viewer exists.
    pending_keys: Vec<(u32, nv_win::Mods)>,
}

enum Step {
    Stay(Boot),
    Go(Box<App>),
}

impl Boot {
    fn rebuild_preview(&mut self) {
        // The scaled decode serves as long as the window does not need it enlarged (then the full picture is used).
        let scaled = self.scaled.as_ref().filter(|s| {
            let (dw, dh) = s.display_size();
            (self.size.0 as f32 / dw as f32).min(self.size.1 as f32 / dh as f32) <= 1.0
        });
        self.preview = if self.actual_size {
            None
        } else if let Some(s) = scaled {
            Some(make_preview(s, self.size))
        } else {
            self.first.as_ref().and_then(|l| l.result.as_ref().ok()).map(|img| make_preview(img, self.size))
        };
    }

    fn paint(&mut self) {
        let Some(p) = &self.preview else { return };
        nv_win::paint_bgra(self.hwnd, p.x, p.y, p.w, p.h, &p.bgra, canvas_rgb());
        nv_win::reveal(self.hwnd); // started from the gallery: the window appears now, already showing the picture
        if self.first_paint_ms.is_none() {
            let ms = self.started.elapsed().as_secs_f64() * 1000.0;
            self.first_paint_ms = Some(ms);
            let (name, pos) = match &self.folder {
                Some(f) => (
                    f.current().and_then(|p| p.file_name()).map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(),
                    format!("{}/{}", f.index + 1, f.files.len()),
                ),
                None => (self.arg_name.clone(), "1/?".to_string()),
            };
            let decode = self.first.as_ref().map(|l| l.decode_ms).unwrap_or(0.0);
            let title = if show_timings() {
                format!("{name} — {}x{} — {pos} — decode {decode:.0} ms — first image {ms:.0} ms — NuViewer", p.w, p.h)
            } else {
                format!("{name} — {}x{} — {pos} — NuViewer", p.w, p.h)
            };
            set_title(self.hwnd, &title);
        }
    }

    fn handle(mut self, ev: Event) -> Step {
        match ev {
            Event::Resize { width, height } => {
                self.size = (width, height);
                self.rebuild_preview();
                self.paint();
            }
            Event::Paint => self.paint(),
            Event::Key(VK_ESCAPE) | Event::MiddleClick => quit(),
            // The close box while still starting: the window is destroyed right after this, so hand over now.
            Event::Close => hand_back_to_gallery(self.hwnd),
            Event::Key(vk) => {
                if self.pending_keys.len() < 16 {
                    self.pending_keys.push((vk, nv_win::modifiers()));
                }
            }
            Event::Open { path, gallery, from_gallery, .. } => {
                if from_gallery {
                    FROM_GALLERY.store(true, Ordering::Relaxed);
                }
                nv_win::instance::bring_to_front(self.hwnd); // the request itself is applied once the viewer exists
                self.pending_open = Some((path, gallery))
            }
            Event::User => {
                // Folder listing (may arrive after the image; an unreadable folder just means "no images").
                if self.folder.is_none() {
                    if let Ok(r) = self.folder_rx.try_recv() {
                        if let Err(e) = &r {
                            set_title(self.hwnd, &format!("NuViewer — {e}"));
                        }
                        let f = r.unwrap_or(FolderList::empty());
                        if !self.early_request {
                            // Directory argument: now we know which image is first.
                            if let Some(p) = f.current() {
                                self.loader.request(vec![p.clone()]);
                            }
                        }
                        self.folder = Some(f);
                    }
                }
                while let Some(l) = self.loader.try_recv() {
                    self.first = Some(l);
                }
                if !self.scaled_done {
                    match self.scaled_rx.try_recv() {
                        Ok(r) => {
                            self.scaled_done = true;
                            if let Some(img) = r {
                                self.scaled = Some(img);
                                if self.preview.is_none() {
                                    self.rebuild_preview();
                                    self.paint();
                                }
                            }
                        }
                        Err(mpsc::TryRecvError::Disconnected) => self.scaled_done = true,
                        Err(mpsc::TryRecvError::Empty) => {}
                    }
                }
                if self.preview.is_none() && self.first.is_some() {
                    self.rebuild_preview();
                    self.paint();
                }
                if self.gpu.is_none() {
                    match self.gpu_rx.try_recv() {
                        Ok(Ok(gpu)) => self.gpu = Some(gpu),
                        Ok(Err(e)) => set_title(self.hwnd, &format!("NuViewer — GPU init failed: {e}  [NV-5002]")),
                        Err(_) => {}
                    }
                }
                // While the quick first picture is on screen or still on its way (a big JPEG scaled down, a drawing drawn at the
                // size of the screen) and the full one is still being made, the window stays as it is: the viewer proper would
                // have nothing to draw yet, and its loading panel would cover the quick picture.
                let waiting_on_full = self.first.is_none() && !self.actual_size && (self.preview.is_some() || !self.scaled_done);
                if self.gpu.is_some() && self.folder.is_some() && !waiting_on_full {
                    let (gpu, folder) = (self.gpu.take().unwrap(), self.folder.take().unwrap());
                    // The early request used the path as typed; the App identifies images by the listed path.
                    if let (Some(l), Some(cur)) = (self.first.as_mut(), folder.current()) {
                        l.path = cur.clone();
                    }
                    // The size the window has now, not the one last seen from a message: `reveal` (inside a paint) can
                    // have maximized it meanwhile, and that WM_SIZE came while this handler was busy.
                    let (width, height) = nv_win::client_size(self.hwnd);
                    match Renderer::from_device(gpu, self.hwnd, width, height) {
                        Ok(renderer) => {
                            let mut app = App::new(
                                self.hwnd,
                                renderer,
                                self.loader,
                                self.wake,
                                folder,
                                self.missing_file.take(),
                                self.started,
                                self.dpi,
                                self.first,
                                self.first_paint_ms,
                                self.start_gallery,
                                self.actual_size,
                            );
                            app.apply_hdr_setting();
                            if let Some(p) = self.preview.take() {
                                app.install_proxy(p);
                            }
                            if let Some((path, gallery)) = self.pending_open.take() {
                                app.open_request(path, gallery);
                            }
                            for (vk, mods) in std::mem::take(&mut self.pending_keys) {
                                nv_win::call_with_mods(mods, || app.handle(Event::Key(vk)));
                            }
                            return Step::Go(Box::new(app));
                        }
                        Err(e) => set_title(self.hwnd, &format!("NuViewer — renderer failed: {e}  [NV-5002]")),
                    }
                }
            }
            _ => {}
        }
        Step::Stay(self)
    }
}

/// What the command line asks to list: the path itself, or - when it is gone (a stale shortcut or recent entry) -
/// its folder, so the other pictures are still there; the gone path comes back too, for the error card.
fn list_target(arg: &Option<PathBuf>) -> (Option<PathBuf>, Option<PathBuf>) {
    let missing = arg.as_ref().filter(|p| !p.exists()).cloned();
    let list = match (arg, &missing) {
        (Some(p), Some(_)) => p.parent().filter(|d| d.is_dir()).map(Path::to_path_buf).or_else(|| Some(p.clone())),
        _ => arg.clone(),
    };
    (list, missing)
}

/// `--settings`: just the Settings window (no viewer).
fn settings_only() {
    unsafe {
        let _ = windows_com_init();
    }
    let opened = Settings::load();
    if let Some(s) = settings_ui::edit(&opened, 0) {
        // Only what was changed here: this window can stay open while another program sets something.
        if let Err(e) = Settings::save_changes(&opened, &s) {
            nv_win::shell::message(&hud::failure(7007, format!("Settings not saved: {e}")));
        }
    }
}

/// The file dialogs need COM on this thread.
unsafe fn windows_com_init() -> bool {
    nv_win::com_init()
}

/// `--associate`: tick which formats Windows should offer to open with NuViewer, apply, then open Settings > Default apps.
fn associate_dialog() {
    use nv_win::registry::{self, Layout};
    if nv_win::package::file_types(nv_win::package::is_packaged()) == nv_win::package::FileTypes::StoreManaged {
        // The package's manifest declares the types; writing HKCU would never be seen by Windows.
        nv_win::shell::message(nv_core::i18n::t("store.file_types"));
        nv_win::assoc::open_default_apps_settings();
        return;
    }
    let exe = std::env::current_exe().unwrap_or_default();
    let Some(chosen) = nv_win::assoc::choose(&registry::registered_exts(&Layout::real())) else { return };
    let (text, open_settings) = nv_win::assoc::apply_and_report(&exe, &chosen);
    nv_win::shell::message(&text);
    if open_settings {
        nv_win::assoc::open_default_apps_settings();
    }
}

/// `--register` / `--unregister`: add or remove NuViewer from "Open with" and Default apps (current user only).
fn file_associations(register: bool) {
    use nv_win::registry::{self, Layout};
    if nv_win::package::file_types(nv_win::package::is_packaged()) == nv_win::package::FileTypes::StoreManaged {
        // In a package HKCU is private to it: Windows would never see the registration.
        nv_win::shell::message(nv_core::i18n::t("store.file_types"));
        nv_win::assoc::open_default_apps_settings();
        return;
    }
    let exts: Vec<String> = nv_codecs::supported_extensions().iter().map(|e| format!(".{e}")).collect();
    let layout = Layout::real();
    let exe = std::env::current_exe().unwrap_or_default();
    if register {
        match registry::register(&layout, &exe, &exts) {
            Ok(()) => nv_win::shell::message(&format!(
                "NuViewer is now listed for {} image types.\n\nTo make it the default: Settings > Apps > Default apps > NuViewer, or right-click an image > Open with > Choose another app > NuViewer > Always.\n\nPick which formats with: nuviewer.exe --associate\n\nRemove it again with: nuviewer.exe --unregister",
                exts.len()
            )),
            Err(e) => nv_win::shell::message(&format!("Couldn't register file types: {e}")),
        }
    } else {
        let name = exe.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "nuviewer.exe".into());
        registry::unregister(&layout, &name, &exts);
        nv_win::shell::message("NuViewer's file type registration was removed.");
    }
}

/// `--to-png <file>` / `--to-jpg <file>`: what Explorer's right-click entries run.
fn convert_cli(target: nv_core::quick::Target, args: &[std::ffi::OsString]) {
    let files: Vec<PathBuf> = args.iter().filter(|a| !a.to_string_lossy().starts_with("--")).map(PathBuf::from).filter(|p| p.is_file()).collect();
    if files.is_empty() {
        return;
    }
    if let Some(report) = nv_core::quick::run_cli(target, files) {
        if !report.failed.is_empty() {
            nv_win::shell::message(&report.summary(target));
        }
    }
}

/// `--explorer-menu` / `--remove-explorer-menu`: add or remove "Convert to PNG / JPG" in Explorer's right-click menu.
fn explorer_menu(add: bool) {
    use nv_win::registry::Layout;
    if nv_win::package::is_packaged() {
        // The option is not offered in the Store version (its manifest owns the menu entries).
        nv_win::shell::message(nv_core::i18n::t("store.explorer_menu"));
        return;
    }
    let exts: Vec<String> = nv_codecs::convertible_extensions().iter().map(|e| format!(".{e}")).collect();
    let layout = Layout::real();
    if add {
        let exe = std::env::current_exe().unwrap_or_default();
        match nv_win::explorer_menu::install(&layout, &exe, &exts, nv_core::i18n::t("explorer.to_png"), nv_core::i18n::t("explorer.to_jpg")) {
            Ok(()) => nv_win::shell::message(nv_core::i18n::t("explorer.added")),
            Err(e) => nv_win::shell::message(&format!("{e}")),
        }
    } else {
        nv_win::explorer_menu::remove(&layout, &exts);
        nv_win::shell::message(nv_core::i18n::t("explorer.removed"));
    }
}

enum Shell {
    Boot(Boot),
    Run(Box<App>),
    Done,
}

/// Decode / first-image / navigation times are developer read-outs: the title bar shows them only while a test or a
/// profiling run asks for them (NUVIEWER_TEST, or NUVIEWER_TIMINGS for a normal window).
fn show_timings() -> bool {
    std::env::var_os("NUVIEWER_TEST").is_some() || std::env::var_os("NUVIEWER_TIMINGS").is_some()
}

fn main() {
    nv_win::crash::install();
    {
        let early = Settings::load();
        nv_core::ffmpeg::configure(&early.more.ffmpeg);
        nv_anim::cubism::configure(&early.more.cubism_core);
    }
    nv_core::posters::register(); // video frames and sound waveforms for the decoder (Media Foundation loads on first use)
    nv_core::i18n::init(&Settings::load().more.language, &nv_win::ui_language());
    // Flags may appear anywhere; the first argument that isn't a flag is the file or folder to open.
    let mut args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    // `--shuffle <seed>` (from the gallery): walk the folder in the same random order the gallery shows.
    let mut shuffle_seed: Option<u64> = None;
    if let Some(i) = args.iter().position(|a| a == "--shuffle") {
        shuffle_seed = args.get(i + 1).and_then(|v| v.to_string_lossy().parse().ok());
        args.drain(i..(i + 2).min(args.len()));
    }
    let flag = |name: &str| args.iter().any(|a| a == name);
    // NuTasks: the background work of all the programs, in a process of its own (see `tasks`).
    if flag("--tasks") {
        return tasks::run(flag("--show"));
    }
    // The "Upscale by model" window, with the pictures listed in the file that follows.
    if let Some(i) = args.iter().position(|a| a == "--upscale-window") {
        if let Some(list) = args.get(i + 1) {
            upscale_window::run(std::path::Path::new(list));
        }
        return;
    }
    // Command-line maintenance modes: no window, just a message.
    if flag("--settings") {
        return settings_only();
    }
    // Explorer's "Convert to PNG / JPG": no window, no questions (several files at once are folded into one batch).
    for target in [nv_core::quick::Target::Png, nv_core::quick::Target::Jpeg] {
        if flag(target.flag()) {
            return convert_cli(target, &args);
        }
    }
    if flag("--explorer-menu") {
        return explorer_menu(true);
    }
    if flag("--remove-explorer-menu") {
        return explorer_menu(false);
    }
    if flag("--associate") {
        return associate_dialog();
    }
    if flag("--register") {
        return file_associations(true);
    }
    if flag("--unregister") {
        return file_associations(false);
    }
    let arg: Option<PathBuf> = args.iter().find(|a| !a.to_string_lossy().starts_with("--")).map(|a| nv_win::instance::absolute(Path::new(a)));
    let (list_arg, missing_file) = list_target(&arg);
    let start_gallery = flag("--gallery");
    // Opening an archive or a bundle (from Explorer, say) goes to the gallery. "--new-window" asks for the viewer itself.
    if !flag("--new-window") && !flag("--from-gallery") && !flag("--slideshow") && arg.as_deref().is_some_and(|p| open_as_folder(p, flag("--windowed"))) {
        return;
    }
    // Started on its own (no picture asked for) or with --gallery: this is NuGallery's job now. The viewer is only for
    // looking at one picture; if the gallery isn't installed next to us, carry on as before.
    if !flag("--new-window") && (start_gallery || arg.is_none()) && launch_gallery(arg.as_deref(), flag("--windowed")) {
        return;
    }
    if flag("--from-gallery") {
        FROM_GALLERY.store(true, Ordering::Relaxed);
        nv_win::defer_show(); // the gallery stays on screen until the first picture is ready: no dark empty window in between
    }
    if flag("--slideshow") {
        START_SLIDESHOW.store(true, Ordering::Relaxed);
    }
    // Pictures open borderless-fullscreen from the first frame (--windowed opts out; --fullscreen is accepted and is the default). --actual-size starts at 100%.
    let startup_settings = Settings::load();
    FIT_ENLARGE.store(startup_settings.fit_enlarge, Ordering::Relaxed);
    CANVAS.store(startup_settings.canvas, Ordering::Relaxed);
    colour::apply_at_startup(&startup_settings);
    nv_codecs::set_model_textures(startup_settings.model_textures);
    nv_core::folder::set_include_documents(startup_settings.documents);
    nv_core::rawpair::set_group(startup_settings.pair_group);
    nv_core::plugins::load(startup_settings.plugins);
    // Window or fullscreen: as the last window was (shared with NuGallery), else the setting.
    let start_fullscreen = !flag("--windowed") && nv_win::winstate::load().map(|s| s.fullscreen).unwrap_or(startup_settings.start_fullscreen);
    let actual_size = flag("--actual-size");

    // One window: if NuViewer is already running, hand it this request and exit (--new-window opts out).
    if !flag("--new-window") {
        let request = nv_win::instance::OpenRequest { path: arg.as_ref().map(|p| p.display().to_string()), gallery: false, from_gallery: flag("--from-gallery"), enter: false };
        if let nv_win::instance::Instance::Forwarded = nv_win::instance::claim_or_forward(&request) {
            return;
        }
    }
    let started = Instant::now();

    // Everything slow starts *now*, before the window even exists. Worker threads can't post wake-ups until
    // the window handle is known, so they go through this slot; `Boot` also polls once the window is ready,
    // so a result that finished early is never missed.
    let hwnd_slot = Arc::new(AtomicIsize::new(0));
    let wake: Arc<dyn Fn() + Send + Sync> = {
        let slot = hwnd_slot.clone();
        Arc::new(move || {
            let h = slot.load(Ordering::Acquire);
            if h != 0 {
                nv_win::post_user_raw(h);
            }
        })
    };

    nv_win::prewarm_siblings();
    // Housekeeping well after startup so it never competes with showing the first image.
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_secs(5));
        nv_core::thumbs::prune_cache();
        nv_core::archive_tools::prune_cache(1024 * 1024 * 1024);
        nv_core::ffmpeg::prune_proxies(2 * 1024 * 1024 * 1024);
        nv_editor::save::prune_backups(&rotate::backup_dir(), std::time::Duration::from_secs(7 * 24 * 3600));
    });

    // 1. GPU driver load (~200+ ms) on its own thread.
    let (gpu_tx, gpu_rx) = mpsc::channel();
    {
        let wake = wake.clone();
        std::thread::spawn(move || {
            let _ = gpu_tx.send(nv_render::create_device());
            wake();
        });
    }
    // 2. Decode the requested image immediately, without waiting for the folder listing.
    let loader = Loader::full(worker_threads(), wake.clone());
    let is_file = arg.as_ref().map(|p| p.is_file()).unwrap_or(false);
    if let (true, Some(p)) = (is_file, arg.as_ref()) {
        nv_codecs::prewarm_for(p);
        loader.request(vec![p.clone()]);
    }
    // 3. List and sort the folder on a thread too (thousands of files take a noticeable while).
    let (folder_tx, folder_rx) = mpsc::channel();
    {
        let (wake, arg) = (wake.clone(), list_arg);
        let order = nv_core::Order { key: startup_settings.sort, descending: startup_settings.sort_desc, shuffle: shuffle_seed };
        std::thread::spawn(move || {
            let r = match &arg {
                Some(p) => FolderList::open_with(p, order),
                None => Ok(FolderList::empty()),
            };
            let _ = folder_tx.send(r);
            wake();
        });
    }
    // 2b. A big JPEG: a scaled-down decode for the first paint, in parallel with the full decode.
    let (scaled_tx, scaled_rx) = mpsc::channel();
    if let (true, Some(p), false) = (is_file, arg.clone(), actual_size) {
        let wake = wake.clone();
        std::thread::spawn(move || {
            // As big as the screen: a window can be restored to any size up to that, and a picture smaller than its window is not
            // used for the first paint (the full one is waited for instead).
            let r = nv_codecs::decode_quick_for_window(&p, nv_win::primary_screen_size());
            let _ = scaled_tx.send(r);
            wake();
        });
    }
    let arg_name = arg.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();

    let hwnd_after = hwnd_slot.clone(); // the window handle stays readable after `run` (the closure takes the other share)
    let result = nv_win::run("NuViewer", 1280, 800, start_fullscreen, move |hwnd, w, h| {
        hwnd_slot.store(hwnd.0 as isize, Ordering::Release);
        let mut shell = Shell::Boot(Boot {
            hwnd,
            size: (w, h),
            loader,
            wake,
            folder: None,
            folder_rx,
            missing_file,
            early_request: is_file,
            arg_name,
            gpu_rx,
            gpu: None,
            scaled_rx,
            scaled: None,
            scaled_done: !(is_file && !actual_size),
            first: None,
            preview: None,
            first_paint_ms: None,
            started,
            start_gallery,
            actual_size,
            dpi: nv_win::dpi_scale(hwnd),
            pending_open: None,
            pending_keys: Vec::new(),
        });
        Ok(Box::new(move |ev: Event| {
            shell = match std::mem::replace(&mut shell, Shell::Done) {
                Shell::Boot(b) => match b.handle(ev) {
                    Step::Stay(b) => Shell::Boot(b),
                    Step::Go(app) => Shell::Run(app),
                },
                Shell::Run(mut app) => {
                    app.handle(ev);
                    Shell::Run(app)
                }
                Shell::Done => Shell::Done,
            };
        }) as Box<dyn FnMut(Event)>)
    });

    // Closed after being opened from the gallery: bring it back, on the picture that was seen last.
    if FROM_GALLERY.load(Ordering::Relaxed) {
        let path = LAST_SEEN.lock().ok().and_then(|l| l.clone());
        // If the gallery was closed meanwhile, closing the viewer ends the program: it is not started again.
        let req = nv_win::instance::OpenRequest { path, gallery: true, from_gallery: false, enter: false };
        // Esc, the menu's Quit and the like only end the message loop: the window still exists and is still in front,
        // so the gallery can take its place. (The close box destroys the window first: Event::Close handed over.)
        let viewer = WindowHandle(hwnd_after.load(Ordering::Acquire) as *mut std::ffi::c_void);
        let gallery = nv_win::instance::visible_window(nv_win::instance::Program::Gallery);
        let _ = nv_win::instance::send_to(nv_win::instance::Program::Gallery, &req);
        if let Some(g) = gallery {
            if !viewer.is_invalid() {
                nv_win::instance::hand_over(viewer, g);
            }
        }
    }
    // The decode statistics of this session (per format and stage) for whoever wants to look at them.
    nv_codecs::stats::save(&nv_codecs::stats::default_path());
    if let Err(e) = result {
        eprintln!("NuViewer error: {e}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_file_is_listed_from_its_folder() {
        let dir = std::env::temp_dir().join(format!("nv-missing-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let present = dir.join("a.png");
        std::fs::write(&present, b"x").unwrap();
        // A file that is gone: its folder is listed (the other pictures), and it is remembered for the card.
        let gone = dir.join("nope.jpg");
        assert_eq!(list_target(&Some(gone.clone())), (Some(dir.clone()), Some(gone)));
        // A file that is there is opened as itself.
        assert_eq!(list_target(&Some(present.clone())), (Some(present), None));
        // A folder is opened as itself.
        assert_eq!(list_target(&Some(dir.clone())), (Some(dir.clone()), None));
        // Nothing on the command line: nothing listed.
        assert_eq!(list_target(&None), (None, None));
        // The path and its folder both gone: it is still named (the window then says no images).
        let nowhere = dir.join("no").join("such").join("x.png");
        assert_eq!(list_target(&Some(nowhere.clone())), (Some(nowhere.clone()), Some(nowhere)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn view_lock_keeps_zoom_pan_and_base_mode_across_pictures() {
        let mut v = View::new();
        v.base_actual = true;
        v.reset_to_base();
        v.zoom = 3.0;
        v.pan = (120.0, -40.0);
        v.fit = false;
        v.area = Some(((1, 2), (3, 4)));
        v.next_picture(true);
        assert_eq!((v.fit, v.zoom, v.pan, v.base_actual), (false, 3.0, (120.0, -40.0), true), "locked: the view is kept");
        assert!(v.area.is_none(), "a half-finished rubber band does not carry over");
        v.next_picture(false);
        assert_eq!((v.fit, v.zoom, v.pan, v.base_actual), (false, 1.0, (0.0, 0.0), true), "unlocked: back to the base view, in the same base mode");
    }

    #[test]
    fn view_lock_undoes_a_hold_zoom_instead_of_keeping_it() {
        let mut v = View::new();
        v.fit = false;
        v.zoom = 4.0;
        v.pan = (10.0, 10.0);
        v.held = Some((true, 1.0, (0.0, 0.0)));
        v.next_picture(true);
        assert_eq!((v.fit, v.zoom, v.pan), (true, 1.0, (0.0, 0.0)), "the temporary hold is not what gets locked in");
        assert!(v.held.is_none());
    }

    #[test]
    fn gpu_limits_follow_the_card_and_the_settings() {
        // 4 GB: the automatic values are 40% for the cache and 80% for compare's ceiling (Fast keeps them as they were).
        let vram = 4u64 << 30;
        let (soft, hard) = gpu_limits(vram, MemoryUse::Fast, 0, 0);
        assert_eq!(soft, vram as usize / 10 * 4);
        assert_eq!(hard, vram as usize / 10 * 8);
        // 1 GB: the 768 MB floor wins over 40%, and compare's ceiling is capped 256 MB below the card.
        let (soft, hard) = gpu_limits(1u64 << 30, MemoryUse::Fast, 0, 0);
        assert_eq!(soft, GPU_BUDGET_MIN);
        assert_eq!(hard, GPU_BUDGET_MIN);
        // Overrides are clamped to [256 MB, VRAM - 256 MB]; compare never goes below the cache size.
        assert_eq!(gpu_limits(vram, MemoryUse::Custom, 1, 1), (256 * MB, 256 * MB));
        assert_eq!(gpu_limits(vram, MemoryUse::Custom, 5000, 9000), (vram as usize - 256 * MB, vram as usize - 256 * MB));
        let (soft, hard) = gpu_limits(2u64 << 30, MemoryUse::Custom, 2000, 0);
        assert_eq!(soft, 2usize * 1024 * MB - 256 * MB, "clamped to the card minus the reserve");
        assert!(hard >= soft);
        // Unknown memory: the old fixed bounds still give a usable pair.
        let (soft, hard) = gpu_limits(0, MemoryUse::Fast, 0, 0);
        assert_eq!(soft, GPU_BUDGET_MIN);
        assert!(hard >= soft);
        // The memory choice lowers the cache: Low is 256 MB, Balanced at most 768 MB, Custom the user's MB.
        assert_eq!(gpu_limits(vram, MemoryUse::Low, 0, 0).0, 256 * MB);
        assert_eq!(gpu_limits(24u64 << 30, MemoryUse::Balanced, 0, 0).0, 768 * MB);
        assert_eq!(gpu_limits(24u64 << 30, MemoryUse::Fast, 0, 0).0, GPU_BUDGET_MAX);
        assert_eq!(gpu_limits(vram, MemoryUse::Custom, 512, 0).0, 512 * MB);
        assert_eq!(gpu_limits(vram, MemoryUse::Custom, 0, 0), gpu_limits(vram, MemoryUse::Fast, 0, 0), "0 = automatic");
        // The compare ceiling is not lowered with the cache: a pinned reference may still reach it.
        assert!(gpu_limits(vram, MemoryUse::Low, 0, 0).1 >= 256 * MB);
    }

    #[test]
    fn a_minimised_window_keeps_no_history() {
        let b = 1024 * MB;
        assert_eq!(history_share(MemoryUse::Low, b, false, false), 0);
        assert_eq!(history_share(MemoryUse::Balanced, b, false, false), b / 4);
        assert_eq!(history_share(MemoryUse::Custom, b, false, false), b / 4);
        assert_eq!(history_share(MemoryUse::Fast, b, false, false), b / 2);
        for mode in [MemoryUse::Low, MemoryUse::Balanced, MemoryUse::Fast, MemoryUse::Custom] {
            assert_eq!(history_share(mode, b, true, false), 0, "{mode:?}: compare open gives the room to the reference");
            assert_eq!(history_share(mode, b, false, true), 0, "{mode:?}: a minimised window keeps nothing but the picture on screen");
            assert_eq!(history_share(mode, b, true, true), 0, "{mode:?}: both");
        }
    }

    #[test]
    fn clamp_pan_keeps_big_pictures_covering_the_window_and_centres_small_ones() {        let win = (1000, 800);
        let mut v = View { fit: false, zoom: 1.0, pan: (900.0, 900.0), ..View::new() };
        v.clamp_pan((2000, 1600), win);
        assert_eq!(v.pan, (500.0, 400.0), "a larger picture may pan up to half the overhang");
        v.clamp_pan((400, 300), win);
        assert_eq!(v.pan, (0.0, 0.0), "a picture smaller than the window stays centred");
        v.fit = true;
        v.pan = (50.0, 50.0);
        v.clamp_pan((400, 300), win);
        assert_eq!(v.pan, (50.0, 50.0), "fit has no pan limit to apply");
    }
}
