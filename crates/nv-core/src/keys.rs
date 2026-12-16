//! Keyboard shortcuts: the list of things the viewer can do (`Action`), key chords ("Ctrl+Shift+C"), and the
//! `Keymap` that turns a pressed key into an action. Defaults reproduce the built-in keys; the settings file
//! (see `settings`) only stores what the user changed. Platform independent: keys are Windows virtual-key codes.

use std::collections::HashMap;

/// A key plus the modifiers that must be held (exactly these, no more).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Chord {
    pub vk: u32,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

/// Key names accepted and produced (the first name of a code is the canonical one).
const NAMES: &[(&str, u32)] = &[
    ("Backspace", 0x08),
    ("Tab", 0x09),
    ("Enter", 0x0D),
    ("Esc", 0x1B),
    ("Space", 0x20),
    ("PgUp", 0x21),
    ("PgDn", 0x22),
    ("End", 0x23),
    ("Home", 0x24),
    ("Left", 0x25),
    ("Up", 0x26),
    ("Right", 0x27),
    ("Down", 0x28),
    ("Insert", 0x2D),
    ("Delete", 0x2E),
    ("PrintScreen", 0x2C),
    ("Num+", 0x6B),
    ("Num-", 0x6D),
    ("Num*", 0x6A),
    ("Num/", 0x6F),
    ("=", 0xBB),
    ("+", 0xBB), // the key that types "=" and "+"
    (",", 0xBC),
    ("-", 0xBD),
    (".", 0xBE),
    ("/", 0xBF),
    ("[", 0xDB),
    ("]", 0xDD),
    ("`", 0xC0),
    // aliases
    ("Escape", 0x1B),
    ("PageUp", 0x21),
    ("PageDown", 0x22),
    ("Del", 0x2E),
    ("Plus", 0xBB),
    ("Minus", 0xBD),
    ("Comma", 0xBC),
    ("Period", 0xBE),
    ("Return", 0x0D),
    ("Backtick", 0xC0),
    ("Tilde", 0xC0),
    ("~", 0xC0),
];

/// Names for the first entries above that must not come out as aliases when formatting.
const CANONICAL_END: usize = 31;

fn key_name(vk: u32) -> String {
    if (0x30..=0x39).contains(&vk) || (0x41..=0x5A).contains(&vk) {
        return (vk as u8 as char).to_string();
    }
    if (0x70..=0x87).contains(&vk) {
        return format!("F{}", vk - 0x6F);
    }
    // "+" shares its code with "=": show the unshifted symbol.
    if vk == 0xBB {
        return "+".into();
    }
    NAMES[..CANONICAL_END].iter().find(|(_, c)| *c == vk).map(|(n, _)| n.to_string()).unwrap_or_else(|| format!("0x{vk:02X}"))
}

fn key_code(name: &str) -> Option<u32> {
    let n = name.trim();
    if n.chars().count() == 1 {
        let c = n.chars().next()?.to_ascii_uppercase();
        if c.is_ascii_alphanumeric() {
            return Some(c as u32);
        }
    }
    if let Some(num) = n.strip_prefix(['F', 'f']).and_then(|d| d.parse::<u32>().ok()).filter(|d| (1..=24).contains(d)) {
        return Some(0x6F + num);
    }
    NAMES.iter().find(|(k, _)| k.eq_ignore_ascii_case(n)).map(|(_, c)| *c)
}

impl Chord {
    pub const fn new(vk: u32) -> Chord {
        Chord { vk, ctrl: false, shift: false, alt: false }
    }

    /// "Ctrl+Shift+C", "Right", "F11", "Alt+Enter", "Num+", "Ctrl++". Case-insensitive, modifiers in any order.
    /// Modifier prefixes are peeled off one at a time; whatever is left is the key name (which may itself be "+").
    pub fn parse(text: &str) -> Option<Chord> {
        let mut c = Chord::new(0);
        let mut rest = text.trim();
        loop {
            let lower = rest.to_ascii_lowercase();
            let (flag, len) = if lower.starts_with("ctrl+") {
                (&mut c.ctrl, 5)
            } else if lower.starts_with("control+") {
                (&mut c.ctrl, 8)
            } else if lower.starts_with("shift+") {
                (&mut c.shift, 6)
            } else if lower.starts_with("alt+") {
                (&mut c.alt, 4)
            } else {
                break;
            };
            *flag = true;
            rest = &rest[len..];
        }
        c.vk = key_code(rest)?;
        Some(c)
    }

    pub fn format(&self) -> String {
        let mut s = String::new();
        if self.ctrl {
            s += "Ctrl+";
        }
        if self.shift {
            s += "Shift+";
        }
        if self.alt {
            s += "Alt+";
        }
        s + &key_name(self.vk)
    }
}

/// Parse "Right, Space, PgDn" into chords. Returns an error naming the first word that isn't a key.
pub fn parse_chords(text: &str) -> Result<Vec<Chord>, String> {
    let mut out = Vec::new();
    // Split on commas, but a lone "," (the comma key) written as "Ctrl+," or "Comma" survives: split on ", " / "," followed by space or end.
    for piece in text.split(';').flat_map(|p| split_list(p)) {
        let piece = piece.trim();
        if piece.is_empty() {
            continue;
        }
        out.push(Chord::parse(piece).ok_or_else(|| format!("\"{piece}\" is not a key"))?);
    }
    Ok(out)
}

/// Split "A, B, Ctrl+," into ["A", "B", "Ctrl+,"]: a comma that is the key itself is not a separator.
fn split_list(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let chars: Vec<char> = s.chars().collect();
    for (i, &ch) in chars.iter().enumerate() {
        let key_comma = ch == ',' && (cur.is_empty() || cur.ends_with('+')) && (i + 1 == chars.len() || chars[i + 1] == ',' || chars[i + 1] == ' ' || cur.ends_with('+'));
        if ch == ',' && !key_comma {
            out.push(std::mem::take(&mut cur));
        } else {
            cur.push(ch);
        }
    }
    out.push(cur);
    out
}

pub fn format_chords(chords: &[Chord]) -> String {
    chords.iter().map(|c| c.format()).collect::<Vec<_>>().join(", ")
}

/// Everything a key can be bound to.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Action {
    Next,
    Prev,
    PageNext,
    PagePrev,
    First,
    Last,
    NextFile,
    PrevFile,
    FirstFile,
    LastFile,
    Gallery,
    FitReset,
    ActualSize,
    Fullscreen,
    Borderless,
    PickColour,
    Palette,
    Slideshow,
    Shuffle,
    SortCycle,
    SortReverse,
    FilmStrip,
    ReadMode,
    ReadStartHere,
    ReadDirection,
    ToggleViewLock,
    ComparePin,
    CompareMode,
    CompareLess,
    CompareMore,
    SpeedUp,
    SpeedDown,
    PlayPause,
    ToggleSequences,
    TogglePairs,
    Rate0,
    Rate1,
    Rate2,
    Rate3,
    Rate4,
    Rate5,
    Reject,
    LabelRed,
    LabelYellow,
    LabelGreen,
    LabelBlue,
    LabelPurple,
    LabelNone,
    ToggleControls,
    Dim,
    Pano,
    MediaLoop,
    MediaPingPong,
    RawLook,
    MediaMute,
    MediaSpeed,
    DiskMonitor,
    FlipUp,
    Zoom1,
    Zoom2,
    Zoom3,
    Zoom4,
    Zoom5,
    ZoomReset,
    ZoomIn,
    ZoomOut,
    RotatePlus45,
    RotateMinus45,
    RotateCw90,
    RotateCcw90,
    SaveRotation,
    QuickRotateLeft,
    QuickRotateRight,
    QuickFlipH,
    QuickFlipV,
    ToggleSidebar,
    Layers,
    Edit,
    ToggleTexture,
    ToggleNormalMap,
    ToggleWireframe,
    ToggleShadow,
    ToggleOutline,
    ToggleSilhouette,
    ToggleSupport,
    ToggleBones,
    ToggleBoneNames,
    ToggleTurntable,
    CycleShading,
    ToggleProjection,
    ModelRotX,
    ModelRotY,
    ModelRotZ,
    Info,
    Help,
    Rename,
    CopyTo,
    MoveTo,
    CopyImage,
    CopyPath,
    CutFile,
    Paste,
    Reveal,
    Delete,
    DeletePermanently,
    Undo,
    Settings,
    Back,
    Quit,
    FrameBack,
    FrameForward,
    Snapshot,
    MarkIn,
    MarkOut,
    SaveTrim,
    SaveGif,
    ConvertPng,
    ConvertJpeg,
    QuickUpscale,
    UpscaleModel,
    ExposureUp,
    ExposureDown,
    ExposureReset,
    Share,
    ExtractFrames,
    OpenFile,
    SaveAs,
    Refresh,
    NextSkin,
}

pub struct ActionInfo {
    pub action: Action,
    /// Stable name used in the settings file.
    pub id: &'static str,
    pub label: &'static str,
    /// Built-in keys, in `Chord::parse` syntax.
    pub defaults: &'static [&'static str],
}

macro_rules! a {
    ($action:ident, $id:expr, $label:expr, [$($k:expr),*]) => {
        ActionInfo { action: Action::$action, id: $id, label: $label, defaults: &[$($k),*] }
    };
}

pub const ACTIONS: &[ActionInfo] = &[
    a!(Next, "next", "Next picture / frame / page", ["Right", "Space"]),
    a!(Prev, "prev", "Previous picture / frame / page", ["Left", "Backspace"]),
    a!(PageNext, "page_next", "Page down (next; gallery: one screen)", ["PgDn"]),
    a!(PagePrev, "page_prev", "Page up (previous; gallery: one screen)", ["PgUp"]),
    a!(First, "first", "First page (documents) or first picture", ["Home"]),
    a!(Last, "last", "Last page (documents) or last picture", ["End"]),
    a!(NextFile, "next_file", "Next file (skips document pages)", ["Ctrl+Right"]),
    a!(PrevFile, "prev_file", "Previous file (skips document pages)", ["Ctrl+Left"]),
    a!(FirstFile, "first_file", "First file", ["Ctrl+Home"]),
    a!(LastFile, "last_file", "Last file", ["Ctrl+End"]),
    a!(Gallery, "gallery", "Gallery on / off", ["G", "Tab", "Enter"]),
    a!(FitReset, "fit", "Fit to screen; again = 100% (3D: reset camera)", ["F"]),
    a!(ActualSize, "actual_size", "Actual size 100%; again = fit (3D: reset camera)", ["A"]),
    a!(Fullscreen, "fullscreen", "Fullscreen / window", ["F11", "Alt+Enter"]),
    a!(Borderless, "borderless", "Borderless window on / off (Alt + drag moves it, its edges resize it)", ["Shift+F11"]),
    a!(PickColour, "pick_colour", "Pick a colour from the picture: a click copies its value", ["K"]),
    a!(Palette, "palette", "Palette: the picture's dominant colours, a click copies one", ["Ctrl+K"]),
    a!(Slideshow, "slideshow", "Slideshow on / off", ["S"]),
    a!(Shuffle, "shuffle", "Shuffle: pictures in random order on / off", ["R"]),
    a!(SortCycle, "sort_cycle", "Sort by: name, date, size, type (next one)", ["J"]),
    a!(SortReverse, "sort_reverse", "Sort ascending / descending", ["Shift+J"]),
    a!(FilmStrip, "film_strip", "Film strip (right edge) on / off", ["L"]),
    a!(ReadMode, "read_mode", "Read mode: two pages side by side, no gap", ["B"]),
    a!(ReadStartHere, "read_start_here", "Read mode: pairs start at this page", ["Shift+B"]),
    a!(ReadDirection, "read_direction", "Reading style: Western (left to right) / Japanese (right to left)", ["Ctrl+B"]),
    a!(ToggleViewLock, "view_lock", "View lock: keep zoom and pan when the picture changes", ["Ctrl+Shift+L"]),
    a!(ComparePin, "compare_pin", "Compare: pin / unpin the reference picture", ["Ctrl+Shift+P"]),
    a!(CompareMode, "compare_mode", "Compare: split, blink, onion skin (next mode)", ["Ctrl+Shift+M"]),
    a!(CompareLess, "compare_less", "Compare: less split / opacity", ["Ctrl+Shift+Left"]),
    a!(CompareMore, "compare_more", "Compare: more split / opacity", ["Ctrl+Shift+Right"]),
    a!(SpeedUp, "speed_up", "Slideshow / playback faster", ["+", "Num+"]),
    a!(SpeedDown, "speed_down", "Slideshow / playback slower", ["-", "Num-"]),
    a!(PlayPause, "play_pause", "Play / pause animation or sequence", ["P"]),
    a!(ToggleSequences, "sequences", "Fold image sequences / show every picture", ["Q"]),
    a!(TogglePairs, "pairs", "RAW + JPG pairs: one picture for the pair / two separate pictures", ["Shift+Q", "Ctrl+Shift+G"]),
    a!(Rate0, "rate_0", "Rating: clear the stars (XMP sidecar)", ["Shift+0"]),
    a!(Rate1, "rate_1", "Rating: 1 star (the same key again clears it)", ["Shift+1"]),
    a!(Rate2, "rate_2", "Rating: 2 stars", ["Shift+2"]),
    a!(Rate3, "rate_3", "Rating: 3 stars", ["Shift+3"]),
    a!(Rate4, "rate_4", "Rating: 4 stars", ["Shift+4"]),
    a!(Rate5, "rate_5", "Rating: 5 stars", ["Shift+5"]),
    a!(Reject, "reject", "Rating: reject on / off", ["Ctrl+Shift+X"]),
    a!(LabelRed, "label_red", "Colour label: red (again removes it)", ["Shift+6"]),
    a!(LabelYellow, "label_yellow", "Colour label: yellow", ["Shift+7"]),
    a!(LabelGreen, "label_green", "Colour label: green", ["Shift+8"]),
    a!(LabelBlue, "label_blue", "Colour label: blue", ["Shift+9"]),
    a!(LabelPurple, "label_purple", "Colour label: purple", ["Shift+`"]),
    a!(LabelNone, "label_none", "Colour label: remove", ["Ctrl+Shift+`"]),
    a!(ToggleControls, "controls", "Keep the playback controls visible", ["C"]),
    a!(Dim, "dim", "Dim the screen on / off (how much: Settings)", ["Shift+D"]),
    a!(Pano, "pano", "360 view on / off (pictures twice as wide as high)", ["Shift+P"]),
    a!(MediaLoop, "media_loop", "Playback: loop on / off", ["Shift+L"]),
    a!(RawLook, "raw_look", "RAW files: camera look (the camera's own processing) / sensor data", ["Shift+R"]),
    a!(MediaPingPong, "media_pingpong", "Playback: ping-pong (forward, then backward) on / off, animations and sequences", ["Shift+K"]),
    a!(MediaMute, "media_mute", "Playback: sound on / off", ["Shift+M"]),
    a!(MediaSpeed, "media_speed", "Playback: speed 1x, 2x, 4x, 0.5x", ["Shift+."]),
    a!(DiskMonitor, "disk_monitor", "Disk read / write speed on screen", ["D"]),
    a!(FlipUp, "flip_up", "3D: other axis is up", ["U"]),
    a!(Zoom1, "zoom_1", "Zoom 1x (of fit, or of 100% - whichever is selected)", ["1"]),
    a!(Zoom2, "zoom_2", "Zoom 2x", ["2"]),
    a!(Zoom3, "zoom_3", "Zoom 3x", ["3"]),
    a!(Zoom4, "zoom_4", "Zoom 4x", ["4"]),
    a!(Zoom5, "zoom_5", "Zoom 5x", ["5"]),
    a!(ZoomReset, "zoom_reset", "Reset zoom", ["`", "Ctrl+0"]),
    a!(ZoomIn, "zoom_in", "Zoom in (3D: closer)", ["Ctrl++", "Ctrl+Shift++", "Ctrl+Num+"]),
    a!(ZoomOut, "zoom_out", "Zoom out (3D: farther)", ["Ctrl+-", "Ctrl+Num-"]),
    a!(RotatePlus45, "rotate_plus", "Rotate +45 degrees", ["]"]),
    a!(RotateMinus45, "rotate_minus", "Rotate -45 degrees", ["["]),
    a!(RotateCw90, "rotate_cw90", "Rotate +90 degrees", ["Shift+]"]),
    a!(RotateCcw90, "rotate_ccw90", "Rotate -90 degrees", ["Shift+["]),
    a!(SaveRotation, "save_rotation", "Save the rotated picture", ["Ctrl+S"]),
    a!(QuickRotateLeft, "quick_rotate_left", "Quick edit: turn the file 90 degrees left now (original kept, Ctrl+Z)", ["Ctrl+Alt+["]),
    a!(QuickRotateRight, "quick_rotate_right", "Quick edit: turn the file 90 degrees right now (original kept, Ctrl+Z)", ["Ctrl+Alt+]"]),
    a!(QuickFlipH, "quick_flip_h", "Quick edit: flip the file left-right now (original kept, Ctrl+Z)", ["Ctrl+Alt+H"]),
    a!(QuickFlipV, "quick_flip_v", "Quick edit: flip the file top-bottom now (original kept, Ctrl+Z)", ["Ctrl+Alt+V"]),
    a!(ToggleSidebar, "sidebar", "Viewer controls (left edge bar) on / off", ["V"]),
    a!(Layers, "layers", "Layer panel (PSD, XCF, OpenRaster): on / off, opacity, filter, highlight, save", ["Ctrl+L"]),
    a!(Edit, "edit", "NuEditor", ["E"]),
    a!(ToggleTexture, "model_texture", "3D: texture on / off", ["T"]),
    a!(ToggleNormalMap, "model_normal_map", "3D: normal map on / off", ["N"]),
    a!(ToggleWireframe, "model_wireframe", "3D: wireframe on / off", ["W"]),
    a!(ToggleShadow, "model_shadow", "3D: shadow on / off", ["Shift+S"]),
    a!(ToggleOutline, "model_outline", "3D: outline on / off", ["Shift+O"]),
    a!(ToggleSilhouette, "model_silhouette", "3D: silhouette (one flat shape) on / off", ["Shift+V"]),
    a!(ToggleSupport, "model_support", "3D: support preview (what a printer needs support under, in red) on / off", ["Shift+U"]),
    a!(ToggleBones, "model_bones", "3D: show the skeleton (bones) on / off", ["Shift+W"]),
    a!(ToggleBoneNames, "model_bone_names", "3D: bone names on / off", ["Shift+N"]),
    a!(ToggleTurntable, "model_turntable", "3D: turntable (the model turns by itself) on / off; speed on the playback bar", ["Shift+A"]),
    a!(CycleShading, "model_shading", "3D: next shading (combined, diffuse, cartoon ...)", ["Shift+T"]),
    a!(ToggleProjection, "model_projection", "3D: perspective / orthographic", ["O"]),
    a!(ModelRotX, "model_rot_x", "3D: turn the model 90 degrees about X (Shift = other way)", ["X", "Shift+X"]),
    a!(ModelRotY, "model_rot_y", "3D: turn the model 90 degrees about Y (Shift = other way)", ["Y", "Shift+Y"]),
    a!(ModelRotZ, "model_rot_z", "3D: turn the model 90 degrees about Z (Shift = other way)", ["Z", "Shift+Z"]),
    a!(Info, "info", "Info / EXIF panel", ["I"]),
    a!(Help, "help", "Help", ["F1", "H"]),
    a!(Rename, "rename", "Rename", ["F2"]),
    a!(CopyTo, "copy_to", "Copy to folder", ["F5"]),
    a!(MoveTo, "move_to", "Move to folder", ["F6", "M"]),
    a!(CopyImage, "copy_image", "Copy picture + file to the clipboard", ["Ctrl+C"]),
    a!(CopyPath, "copy_path", "Copy file path", ["Ctrl+Shift+C"]),
    a!(CutFile, "cut_file", "Cut the file (paste it in Explorer or elsewhere to move it)", ["Ctrl+X"]),
    a!(Paste, "paste", "Open what is on the clipboard (copied files, or a copied picture)", ["Ctrl+V"]),
    a!(Reveal, "reveal", "Show in Explorer", ["Ctrl+E"]),
    a!(Delete, "delete", "Delete (Recycle Bin)", ["Delete"]),
    a!(DeletePermanently, "delete_permanently", "Delete permanently", ["Shift+Delete"]),
    a!(Undo, "undo", "Undo", ["Ctrl+Z"]),
    a!(Settings, "settings", "Settings", ["Ctrl+,", "F9"]),
    a!(Back, "back", "Back / close panel / stop (Esc)", ["Esc"]),
    a!(Quit, "quit", "Close the viewer", ["Ctrl+Q"]),
    a!(FrameBack, "frame_back", "Video: one frame back", [","]),
    a!(FrameForward, "frame_forward", "Video: one frame forward", ["."]),
    a!(Snapshot, "snapshot", "Video: save the frame on screen as a picture", ["Ctrl+Shift+S"]),
    a!(MarkIn, "mark_in", "Video / sound: mark the start of the range to save", ["Shift+Home"]),
    a!(MarkOut, "mark_out", "Video / sound: mark the end of the range to save", ["Shift+End"]),
    a!(SaveTrim, "save_trim", "Save the marked range as a new MP4 (trim)", ["Ctrl+Shift+T"]),
    a!(SaveGif, "save_gif", "Save the marked range (or the whole clip) as an animated GIF", ["Ctrl+Shift+I"]),
    a!(Share, "share", "Share to... (the Windows share sheet: mail, nearby sharing, other apps)", ["Ctrl+Shift+H"]),
    a!(ExtractFrames, "extract_frames", "Extract frames: a video / animation as numbered pictures, a PDF as one picture per page, a 3D model as its turntable from this view", ["Ctrl+Shift+F"]),
    a!(ConvertPng, "convert_png", "Convert to PNG next to the file (no questions)", ["Ctrl+Alt+P"]),
    a!(ConvertJpeg, "convert_jpeg", "Convert to JPEG next to the file (no questions)", ["Ctrl+Alt+J"]),
    a!(QuickUpscale, "quick_upscale", "Quick upscale: a larger copy next to the file, made in the background (Settings > Upscale: how large, which filter)", ["Ctrl+Alt+U"]),
    a!(UpscaleModel, "upscale_model", "Upscale by model: compare the AI models on a part of the picture, then make it larger in the background", ["Ctrl+Alt+M"]),
    a!(ExposureUp, "exposure_up", "HDR / EXR pictures: half a stop brighter", ["Ctrl+Alt+."]),
    a!(ExposureDown, "exposure_down", "HDR / EXR pictures: half a stop darker (brings highlights back into range)", ["Ctrl+Alt+,"]),
    a!(ExposureReset, "exposure_reset", "HDR / EXR pictures: exposure back to the file's own", ["Ctrl+Alt+/"]),
    a!(OpenFile, "open_file", "Open a picture or a folder (the Windows Open dialog)", ["Ctrl+O"]),
    a!(SaveAs, "save_as", "Save a copy of the picture under another name or in another format (PNG, JPEG, WebP, BMP, TIFF, TGA)", ["Ctrl+Alt+S"]),
    a!(Refresh, "refresh", "Read the folder again (new, removed and changed files)", ["Ctrl+R", "Ctrl+F5"]),
    a!(NextSkin, "next_skin", "Next skin (the colours of the menus and panels)", ["Ctrl+Alt+K"]),
];

pub fn info(action: Action) -> &'static ActionInfo {
    ACTIONS.iter().find(|i| i.action == action).expect("every action is listed")
}

/// Active bindings: defaults, with the user's overrides (action id -> chord list) replacing them per action.
pub struct Keymap {
    map: HashMap<Chord, Action>,
    /// Bindings in definition order (the first key of an action is the one shown in menus).
    ordered: Vec<(Chord, Action)>,
}

impl Keymap {
    pub fn new(overrides: &HashMap<String, String>) -> Keymap {
        let mut map = HashMap::new();
        let mut ordered = Vec::new();
        for info in ACTIONS {
            let chords: Vec<Chord> = match overrides.get(info.id) {
                Some(text) => parse_chords(text).unwrap_or_else(|_| default_chords(info)),
                None => default_chords(info),
            };
            for c in chords {
                if !map.contains_key(&c) {
                    map.insert(c, info.action);
                    ordered.push((c, info.action));
                }
            }
        }
        Keymap { map, ordered }
    }

    pub fn lookup(&self, vk: u32, ctrl: bool, shift: bool, alt: bool) -> Option<Action> {
        self.map.get(&Chord { vk, ctrl, shift, alt }).copied()
    }

    /// The chords bound to `action` right now, for display.
    pub fn chords_of(&self, action: Action) -> Vec<Chord> {
        self.ordered.iter().filter(|(_, a)| *a == action).map(|(c, _)| *c).collect()
    }
}

pub fn default_chords(info: &ActionInfo) -> Vec<Chord> {
    info.defaults.iter().filter_map(|d| Chord::parse(d)).collect()
}

/// Everything NuImporter's keyboard can be bound to. Its defaults reproduce the keys the importer
/// window always had (plus the camera tab's); the user's remaps live in the same `key.*` settings
/// entries as the viewer's, edited on Settings > Mouse & keyboard, and are read at importer start.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum ImporterAction {
    TabScreen,
    TabClipboard,
    TabFiles,
    TabDrive,
    TabCamera,
    Help,
    ShotRegion,
    ShotFull,
    ImportFile,
    ImportClipboard,
    EditSelected,
    PrimaryEnter,
    ToggleLeftPanel,
    ToggleRightPanel,
    ZoomIn,
    ZoomOut,
    ZoomFit,
    Prev,
    Next,
    First,
    Last,
    Shutter,
    RecordVideo,
    LiveToggle,
    CentreAf,
    FocusNearSmall,
    FocusFarSmall,
    FocusNearBig,
    FocusFarBig,
    OverlayCycle,
    GuideCycle,
    GuideFlipH,
    GuideFlipV,
}

pub struct ImporterActionInfo {
    pub action: ImporterAction,
    /// Stable name used in the settings file (`key.<id>`).
    pub id: &'static str,
    pub label: &'static str,
    /// Built-in keys, in `Chord::parse` syntax.
    pub defaults: &'static [&'static str],
}

macro_rules! ia {
    ($action:ident, $id:expr, $label:expr, [$($k:expr),*]) => {
        ImporterActionInfo { action: ImporterAction::$action, id: $id, label: $label, defaults: &[$($k),*] }
    };
}

pub const IMPORTER_ACTIONS: &[ImporterActionInfo] = &[
    ia!(TabScreen, "importer.tab_screen", "NuImporter: Screen tab", ["Ctrl+1"]),
    ia!(TabClipboard, "importer.tab_clipboard", "NuImporter: Clipboard tab", ["Ctrl+2"]),
    ia!(TabFiles, "importer.tab_files", "NuImporter: Files tab", ["Ctrl+3"]),
    ia!(TabDrive, "importer.tab_drive", "NuImporter: SD / External tab", ["Ctrl+4"]),
    ia!(TabCamera, "importer.tab_camera", "NuImporter: Camera tab", ["Ctrl+5"]),
    ia!(Help, "importer.help", "NuImporter: keys page (F1)", ["F1"]),
    ia!(ShotRegion, "importer.shot_region", "NuImporter: screenshot a region", ["PrintScreen"]),
    ia!(ShotFull, "importer.shot_full", "NuImporter: screenshot the whole screen", ["Shift+PrintScreen"]),
    ia!(ImportFile, "importer.import_file", "NuImporter: import from a file", ["Ctrl+O"]),
    ia!(ImportClipboard, "importer.import_clipboard", "NuImporter: import the clipboard picture", ["Ctrl+V"]),
    ia!(EditSelected, "importer.edit_selected", "NuImporter: edit the selected picture in NuEditor", ["Ctrl+E"]),
    ia!(PrimaryEnter, "importer.primary", "NuImporter: open the selected picture in NuViewer (SD tab: build / start the transfer; Camera tab without a saved picture: shutter)", ["Enter"]),
    ia!(ToggleLeftPanel, "importer.toggle_left", "NuImporter: left panel on / off", ["Ctrl+B"]),
    ia!(ToggleRightPanel, "importer.toggle_right", "NuImporter: right panel on / off", ["Ctrl+I"]),
    ia!(ZoomIn, "importer.zoom_in", "NuImporter: zoom the preview in", ["+", "Num+"]),
    ia!(ZoomOut, "importer.zoom_out", "NuImporter: zoom the preview out", ["-", "Num-"]),
    ia!(ZoomFit, "importer.zoom_fit", "NuImporter: fit the preview to its area", ["0"]),
    ia!(Prev, "importer.prev", "NuImporter: previous picture in the strip", ["Left"]),
    ia!(Next, "importer.next", "NuImporter: next picture in the strip", ["Right"]),
    ia!(First, "importer.first", "NuImporter: first picture in the strip", ["Home"]),
    ia!(Last, "importer.last", "NuImporter: last picture in the strip (Camera tab: back to live)", ["End"]),
    ia!(Shutter, "importer.shutter", "NuImporter (Camera tab): take the picture", ["Space"]),
    ia!(RecordVideo, "importer.record_video", "NuImporter (Camera tab): record / stop video of the live stream", ["V"]),
    ia!(LiveToggle, "importer.live_toggle", "NuImporter (Camera tab): live view on / off", ["L"]),
    ia!(CentreAf, "importer.centre_af", "NuImporter (Camera tab): autofocus on the centre", ["A"]),
    ia!(FocusNearSmall, "importer.focus_near_small", "NuImporter (Camera tab): manual focus, small step in", [","]),
    ia!(FocusFarSmall, "importer.focus_far_small", "NuImporter (Camera tab): manual focus, small step out", ["."]),
    ia!(FocusNearBig, "importer.focus_near_big", "NuImporter (Camera tab): manual focus, big step in", ["Shift+,"]),
    ia!(FocusFarBig, "importer.focus_far_big", "NuImporter (Camera tab): manual focus, big step out", ["Shift+."]),
    ia!(OverlayCycle, "importer.overlay_cycle", "NuImporter (Camera tab): onion-skin overlay cycle", ["O"]),
    ia!(GuideCycle, "importer.guide_cycle", "NuImporter: composition guide cycle (thirds, golden, spiral, …)", ["G"]),
    ia!(GuideFlipH, "importer.guide_fliph", "NuImporter: flip the composition guide left-right", ["Shift+G"]),
    ia!(GuideFlipV, "importer.guide_flipv", "NuImporter: flip the composition guide top-bottom", ["Ctrl+G"]),
];

pub fn importer_info(action: ImporterAction) -> &'static ImporterActionInfo {
    IMPORTER_ACTIONS.iter().find(|i| i.action == action).expect("every importer action is listed")
}

pub fn importer_default_chords(info: &ImporterActionInfo) -> Vec<Chord> {
    info.defaults.iter().filter_map(|d| Chord::parse(d)).collect()
}

/// NuImporter's active bindings: defaults, with the user's overrides (action id -> chord list)
/// replacing them per action — the same rule and storage as the viewer's `Keymap`.
pub struct ImporterKeymap {
    map: HashMap<Chord, ImporterAction>,
    ordered: Vec<(Chord, ImporterAction)>,
}

impl ImporterKeymap {
    pub fn new(overrides: &HashMap<String, String>) -> ImporterKeymap {
        let mut map = HashMap::new();
        let mut ordered = Vec::new();
        for info in IMPORTER_ACTIONS {
            let chords: Vec<Chord> = match overrides.get(info.id) {
                Some(text) => parse_chords(text).unwrap_or_else(|_| importer_default_chords(info)),
                None => importer_default_chords(info),
            };
            for c in chords {
                if !map.contains_key(&c) {
                    map.insert(c, info.action);
                    ordered.push((c, info.action));
                }
            }
        }
        ImporterKeymap { map, ordered }
    }

    pub fn lookup(&self, vk: u32, ctrl: bool, shift: bool, alt: bool) -> Option<ImporterAction> {
        self.map.get(&Chord { vk, ctrl, shift, alt }).copied()
    }

    /// The chords bound to `action` right now, for display (tooltips, the Settings list).
    pub fn chords_of(&self, action: ImporterAction) -> Vec<Chord> {
        self.ordered.iter().filter(|(_, a)| *a == action).map(|(c, _)| *c).collect()
    }

    /// The first key bound to `action`, for a hint ("" when it has none).
    pub fn hint(&self, action: ImporterAction) -> String {
        self.chords_of(action).first().map(|c| c.format()).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chords_parse_and_format() {
        let c = Chord::parse("ctrl+shift+c").unwrap();
        assert_eq!((c.vk, c.ctrl, c.shift, c.alt), (0x43, true, true, false));
        assert_eq!(c.format(), "Ctrl+Shift+C");
        assert_eq!(Chord::parse("Alt+Enter").unwrap().format(), "Alt+Enter");
        assert_eq!(Chord::parse("f11").unwrap().vk, 0x7A);
        assert_eq!(Chord::parse("Ctrl+,").unwrap().vk, 0xBC);
        assert_eq!(Chord::parse("+").unwrap().format(), "+");
        assert_eq!(Chord::parse("Ctrl++").unwrap().format(), "Ctrl++");
        assert_eq!(Chord::parse("PageDown").unwrap().format(), "PgDn");
        assert_eq!(Chord::parse("`").unwrap().vk, 0xC0);
        assert_eq!(Chord::parse("~").unwrap().format(), "`");
        assert_eq!(Chord::parse("Shift+]").unwrap().format(), "Shift+]");
        assert!(Chord::parse("Hyper+X").is_none());
        assert!(Chord::parse("Ctrl+Banana").is_none());
        assert!(Chord::parse("").is_none());
    }

    #[test]
    fn every_default_parses_and_round_trips() {
        for info in ACTIONS {
            assert!(!info.defaults.is_empty(), "{} has no default", info.id);
            for d in info.defaults {
                let c = Chord::parse(d).unwrap_or_else(|| panic!("default {d:?} of {} doesn't parse", info.id));
                assert_eq!(Chord::parse(&c.format()), Some(c), "{d}");
            }
        }
    }

    #[test]
    fn defaults_do_not_clash() {
        let mut seen: HashMap<Chord, &str> = HashMap::new();
        for info in ACTIONS {
            for c in default_chords(info) {
                if let Some(other) = seen.insert(c, info.id) {
                    panic!("{} is bound to both {other} and {}", c.format(), info.id);
                }
            }
        }
    }

    #[test]
    fn lists_with_a_comma_key() {
        let v = parse_chords("Right, Space, Ctrl+,").unwrap();
        assert_eq!(format_chords(&v), "Right, Space, Ctrl+,");
        assert_eq!(parse_chords("").unwrap().len(), 0);
        assert!(parse_chords("Right, Nope").unwrap_err().contains("Nope"));
    }

    #[test]
    fn overrides_replace_the_defaults_of_that_action_only() {
        let km = Keymap::new(&HashMap::new());
        assert_eq!(km.lookup(0x27, false, false, false), Some(Action::Next));
        let mut o = HashMap::new();
        o.insert("next".to_string(), "N".to_string());
        let km = Keymap::new(&o);
        assert_eq!(km.lookup(0x4E, false, false, false), Some(Action::Next));
        assert_eq!(km.lookup(0x27, false, false, false), None, "Right no longer does anything");
        assert_eq!(km.lookup(0x25, false, false, false), Some(Action::Prev), "other actions keep their keys");
        assert_eq!(km.lookup(0x27, true, false, false), Some(Action::NextFile));
        // A broken override falls back to the defaults instead of leaving the action unreachable.
        o.insert("next".to_string(), "Nonsense".to_string());
        assert_eq!(Keymap::new(&o).lookup(0x27, false, false, false), Some(Action::Next));
    }

    #[test]
    fn importer_defaults_parse_round_trip_and_do_not_clash() {
        let mut seen: HashMap<Chord, &str> = HashMap::new();
        for info in IMPORTER_ACTIONS {
            assert!(!info.defaults.is_empty(), "{} has no default", info.id);
            for d in info.defaults {
                let c = Chord::parse(d).unwrap_or_else(|| panic!("default {d:?} of {} doesn't parse", info.id));
                assert_eq!(Chord::parse(&c.format()), Some(c), "{d}");
                if let Some(other) = seen.insert(c, info.id) {
                    panic!("{} is bound to both {other} and {}", c.format(), info.id);
                }
            }
        }
        assert_eq!(Chord::parse("PrintScreen").map(|c| c.vk), Some(0x2C));
        assert_eq!(Chord::parse("Shift+PrintScreen").map(|c| c.format()), Some("Shift+PrintScreen".to_string()));
    }

    #[test]
    fn importer_overrides_replace_and_hints_follow() {
        let km = ImporterKeymap::new(&HashMap::new());
        assert_eq!(km.lookup(0x35, true, false, false), Some(ImporterAction::TabCamera));
        assert_eq!(km.hint(ImporterAction::TabCamera), "Ctrl+5");
        assert_eq!(km.hint(ImporterAction::RecordVideo), "V");
        assert_eq!(km.hint(ImporterAction::ShotRegion), "PrintScreen");
        let mut o = HashMap::new();
        o.insert("importer.tab_camera".to_string(), "F5".to_string());
        o.insert("importer.record_video".to_string(), "".to_string());
        let km = ImporterKeymap::new(&o);
        assert_eq!(km.lookup(0x74, false, false, false), Some(ImporterAction::TabCamera), "F5 now opens the Camera tab");
        assert_eq!(km.lookup(0x35, true, false, false), None, "Ctrl+5 was replaced");
        assert_eq!(km.lookup(0x56, false, false, false), None, "an empty override unbinds");
        assert_eq!(km.hint(ImporterAction::RecordVideo), "");
        assert_eq!(km.lookup(0x31, true, false, false), Some(ImporterAction::TabScreen), "other actions keep their keys");
    }
}
