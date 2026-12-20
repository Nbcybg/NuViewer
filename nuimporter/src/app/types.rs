//! Shared data types of the importer window: what was hit, the text fields, the source tabs, the camera view state and the layout rectangles the drawing and hit-testing read.

use super::*;

/// Composition guides laid over the preview (the Overlay card cycles them; `G` does too, and
/// `Shift+G` / `Ctrl+G` flip the guide's sides). Session state, like the overlay stills.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Guide {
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
    pub(super) const CYCLE: [Guide; 13] = [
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

    pub(super) fn next(self) -> Guide {
        let i = Self::CYCLE.iter().position(|g| *g == self).unwrap_or(0);
        Self::CYCLE[(i + 1) % Self::CYCLE.len()]
    }

    pub(super) fn key(self) -> &'static str {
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
pub(super) fn guide_segments(guide: Guide, flip_h: bool, flip_v: bool) -> Vec<(f32, f32, f32, f32)> {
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
pub(super) fn draw_guide_line(r: &mut Renderer, x1: f32, y1: f32, x2: f32, y2: f32, th: f32, color: [f32; 4]) {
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
pub(super) enum OverlayMode {
    Xor,
    Add,
    Screen,
    Multiply,
    Normal,
}

impl OverlayMode {
    pub(super) fn label(self) -> &'static str {
        match self {
            OverlayMode::Xor => "XOR",
            OverlayMode::Add => "ADD",
            OverlayMode::Screen => "SCR",
            OverlayMode::Multiply => "MUL",
            OverlayMode::Normal => "NORM",
        }
    }
    /// The (mode, how many stills) states the overlay button cycles through, then off.
    pub(super) const CYCLE: [(OverlayMode, u32); 6] = [
        (OverlayMode::Xor, 1),
        (OverlayMode::Xor, 3),
        (OverlayMode::Add, 1),
        (OverlayMode::Screen, 1),
        (OverlayMode::Multiply, 1),
        (OverlayMode::Normal, 1),
    ];
}

/// A hover tooltip: what is hovered (`key`, stable while the pointer stays) and its lines.
#[derive(Clone, Debug)]
pub(super) struct Tip {
    pub(super) key: u64,
    pub(super) lines: Vec<String>,
    pub(super) at: (f32, f32),
}

/// Which measuring display the Exposure card shows.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum ScopeMode {
    Hist,
    Wave,
    Parade,
    Vector,
}

/// gphoto2 config widgets the Camera Control card edits and the info bar reads.
pub(super) const CFG_KEYS: &[&str] = &[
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
pub(super) const CARD_TITLES: [&str; 10] = [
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
pub(super) const CFG_ROWS: [(&str, &str); 6] = [
    ("/main/capturesettings/autoexposuremode", "importer.cam_mode"),
    ("/main/capturesettings/aperture", "importer.cam_aperture"),
    ("/main/capturesettings/shutterspeed", "importer.cam_shutter"),
    ("/main/imgsettings/iso", "importer.cam_iso"),
    ("/main/imgsettings/whitebalance", "importer.cam_wb"),
    ("/main/capturesettings/focusmode", "importer.focus_mode"),
];

impl ScopeMode {
    pub(super) fn from_index(i: usize) -> Self {
        match i {
            1 => ScopeMode::Wave,
            2 => ScopeMode::Parade,
            3 => ScopeMode::Vector,
            _ => ScopeMode::Hist,
        }
    }
    pub(super) fn label(self) -> &'static str {
        match self {
            ScopeMode::Hist => "HIST",
            ScopeMode::Wave => "WAVE",
            ScopeMode::Parade => "RGB",
            ScopeMode::Vector => "VEC",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Hit {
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
pub(super) enum Field {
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
pub(super) enum SrcTab {
    Screen,
    Clipboard,
    File,
    Drive,
    Camera,
}

pub(super) const TAB_KEYS: [&str; 5] = ["importer.tab_screen", "importer.tab_clipboard", "importer.tab_files", "importer.tab_drive", "importer.tab_camera"];
pub(super) const TAB_ICONS: [Icon; 5] = [Icon::Full, Icon::Clipboard, Icon::Folder, Icon::Drive, Icon::Camera];

/// What the Clipboard tab reports about the clipboard right now.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ClipStatus {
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
pub(super) enum TestAction {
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
pub(super) enum Thumb {
    Path(PathBuf),
    Pixels(Arc<Pixels>),
}

/// One thing that arrived (the preview, the film strip and the activity log read these).
pub(super) struct SessionItem {
    pub(super) source: Source,
    pub(super) label: String,
    pub(super) time: String,
    /// The picture's own size (0 until a saved file has been decoded once).
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) saved_path: Option<PathBuf>,
    pub(super) thumb: Thumb,
    /// A clipboard-history picture held in RAM as its encoded bytes (nothing is written to
    /// disk for it until the user bulk-saves). `None` for arrivals that came in as files.
    pub(super) ram_bytes: Option<Vec<u8>>,
    /// A real file a clipboard-history item points at (copied in Explorer, or a history
    /// storage item): its bytes are read when saved, never copied beforehand.
    pub(super) src_path: Option<PathBuf>,
    /// The name the picture had where it was copied from (an Explorer file, a browser download);
    /// the bulk-save "original name" mode saves under it.
    pub(super) orig_name: String,
    /// Kept by the user: bulk save + clear (and Clear session) leave kept items in the strip.
    pub(super) kept: bool,
}

/// The item's file on disk, if it has one: its saved destination, else the real file a
/// clipboard-history item points at.
pub(super) fn item_file(it: &SessionItem) -> Option<PathBuf> {
    it.saved_path.clone().or_else(|| it.src_path.clone())
}

/// A clipboard-history item held for management in RAM (bytes) or by reference (a real file):
/// bulk-save / clear / keep / delete all act on these.
pub(super) fn is_ram_item(it: &SessionItem) -> bool {
    it.ram_bytes.is_some() || it.src_path.is_some()
}

/// A cheap identity for held bytes (length + FNV-1a): history reads and bulk saves dedup by
/// it, so re-reading the same clipboard content never duplicates a strip item.
pub(super) fn bytes_key(b: &[u8]) -> (usize, u64) {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for &x in b {
        h ^= x as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01B3);
    }
    (b.len(), h)
}

/// The item's bytes for saving: held in RAM, or read from its file.
pub(super) fn item_bytes(it: &SessionItem) -> Option<Vec<u8>> {
    match &it.ram_bytes {
        Some(b) => Some(b.clone()),
        None => it.src_path.as_ref().and_then(|p| std::fs::read(p).ok()),
    }
}

/// One thing that arrived, still to be saved / copied / opened.
pub(super) enum Incoming {
    Pixels(Shot),
    /// A picture file's bytes and the name it had (inside a container, or on disk).
    File(String, Vec<u8>),
}

/// One destination card in the centre of the SD / External tab (no picture preview there:
/// the destinations and the checklist are the content).
#[derive(Clone, Copy)]
pub(super) struct DestCardLayout {
    pub(super) card: [f32; 4],
    pub(super) toggle: [f32; 4],
    pub(super) grip: [f32; 4],
    pub(super) explorer: [f32; 4],
    pub(super) remove: [f32; 4],
    pub(super) path: [f32; 4],
    pub(super) browse: [f32; 4],
    pub(super) filter_btn: [f32; 4],
    pub(super) ext_field: [f32; 4],
}

pub(super) struct Layout {
    pub(super) top: [f32; 4],
    pub(super) bottom: [f32; 4],
    pub(super) tab_bar: [f32; 4],
    pub(super) tab_btns: Vec<[f32; 4]>,
    pub(super) left: [f32; 4],
    pub(super) right: [f32; 4],
    pub(super) back_btn: [f32; 4],
    pub(super) close_btn: [f32; 4],
    pub(super) btn_shot_region: [f32; 4],
    pub(super) btn_shot_full: [f32; 4],
    pub(super) screen_hint: [f32; 4],
    pub(super) btn_clipboard: [f32; 4],
    pub(super) clip_status: [f32; 4],
    /// Clipboard temp-session rows under the status line: usage, bulk save, bulk save + clear,
    /// the name-mode cycle and clear-session buttons.
    pub(super) stage_info: [f32; 4],
    pub(super) btn_stage_save: [f32; 4],
    pub(super) btn_stage_save_clear: [f32; 4],
    pub(super) btn_stage_name: [f32; 4],
    pub(super) btn_stage_clear: [f32; 4],
    pub(super) btn_file: [f32; 4],
    pub(super) btn_folder: [f32; 4],
    pub(super) btn_scanner: [f32; 4],
    pub(super) drive_head: [f32; 4],
    pub(super) btn_drive_refresh: [f32; 4],
    pub(super) src_field: [f32; 4],
    pub(super) btn_src_browse: [f32; 4],
    pub(super) drive_list: [f32; 4],
    /// Visible drive rows as (drive index, rect); rows past what fits are simply not here.
    pub(super) drive_rows: Vec<(usize, [f32; 4])>,
    pub(super) btn_drive_add_dest: [f32; 4],
    pub(super) btn_drive_order: [f32; 4],
    pub(super) btn_drive_mode: [f32; 4],
    pub(super) btn_drive_build: [f32; 4],
    pub(super) btn_drive_start: [f32; 4],
    pub(super) btn_drive_pause: [f32; 4],
    pub(super) btn_drive_cancel: [f32; 4],
    pub(super) btn_drive_export: [f32; 4],
    pub(super) btn_drive_open_logs: [f32; 4],
    pub(super) drive_hint: [f32; 4],
    /// Centre of the SD / External tab: destination cards and the checklist under them.
    pub(super) dest_cards: Vec<DestCardLayout>,
    pub(super) drive_summary: [f32; 4],
    pub(super) btn_drive_overwrite: [f32; 4],
    pub(super) drive_log: [f32; 4],
    pub(super) btn_checklist_filter: [f32; 4],
    pub(super) checklist_rect: [f32; 4],
    pub(super) checklist_head: [f32; 4],
    pub(super) checklist_max_scroll: f32,
    pub(super) btn_cam_shoot: [f32; 4],
    pub(super) btn_watch: [f32; 4],
    pub(super) tether_label: [f32; 4],
    pub(super) tether_field: [f32; 4],
    pub(super) browse_tether_btn: [f32; 4],
    pub(super) cam_head: [f32; 4],
    pub(super) cam_list: [f32; 4],
    pub(super) folder_field: [f32; 4],
    pub(super) browse_btn: [f32; 4],
    pub(super) name_field: [f32; 4],
    pub(super) quality_field: [f32; 4],
    pub(super) after_btns: Vec<[f32; 4]>,
    pub(super) format_btn: [f32; 4],
    pub(super) toggle_edit: [f32; 4],
    pub(super) toggle_raw: [f32; 4],
    pub(super) show_folder_btn: [f32; 4],
    pub(super) preview: [f32; 4],
    pub(super) info_bar: [f32; 4],
    pub(super) vc_bar: [f32; 4],
    pub(super) vc_btns: Vec<[f32; 4]>,
    pub(super) zoom_out_btn: [f32; 4],
    pub(super) zoom_pct_btn: [f32; 4],
    pub(super) zoom_in_btn: [f32; 4],
    pub(super) right_max_scroll: f32,
    pub(super) card_rects: Vec<[f32; 4]>,
    pub(super) card_heads: Vec<[f32; 4]>,
    pub(super) card_bodies: Vec<[f32; 4]>,
    pub(super) hist_rect: [f32; 4],
    pub(super) scope_btns: Vec<[f32; 4]>,
    pub(super) cfg_btns: Vec<[f32; 4]>,
    pub(super) shoot_btns: Vec<[f32; 4]>,
    pub(super) cam_cycle_btns: Vec<[f32; 4]>,
    pub(super) winusb_btn: [f32; 4],
    pub(super) btn_shutter_card: [f32; 4],
    pub(super) btn_video_card: [f32; 4],
    pub(super) focus_btns: Vec<[f32; 4]>,
    pub(super) quality_field_adj: [f32; 4],
    pub(super) guide_btn: [f32; 4],
    pub(super) guide_fliph_btn: [f32; 4],
    pub(super) guide_flipv_btn: [f32; 4],
    pub(super) toggle_uvc: [f32; 4],
    pub(super) uvc_cycle_btn: [f32; 4],
    pub(super) toggle_left_btn: [f32; 4],
    pub(super) toggle_right_btn: [f32; 4],
    pub(super) live_badge: [f32; 4],
    pub(super) float_shutter: [f32; 4],
    pub(super) film_strip: [f32; 4],
    /// Visible slots as (session index, rect); the strip scrolls, so only the ones on screen are here.
    pub(super) film_slots: Vec<(usize, [f32; 4])>,
    pub(super) film_scroll: f32,
    pub(super) film_max_scroll: f32,
    // Headings / labels whose rectangles the drawing needs every frame.
    pub(super) count_rect: [f32; 4],
    pub(super) head_output: [f32; 4],
    pub(super) meta_head: [f32; 4],
    pub(super) meta_fields: Vec<[f32; 4]>,
    pub(super) meta_cam_btn: [f32; 4],
    pub(super) kw_head: [f32; 4],
    pub(super) kw_field: [f32; 4],
    pub(super) info_head: [f32; 4],
    pub(super) info_rect: [f32; 4],
    pub(super) name_hint: [f32; 4],
    pub(super) head_activity: [f32; 4],
    pub(super) head_after: [f32; 4],
    pub(super) head_format: [f32; 4],
    pub(super) quality_label: [f32; 4],
}
