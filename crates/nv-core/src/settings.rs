//! User settings, stored as a small `key = value` text file (`%APPDATA%\NuViewer\settings.ini`; the environment
//! variable `NUVIEWER_SETTINGS` points somewhere else, which is what the tests use). Unknown keys are kept out of the
//! way, bad values fall back to the defaults, so an old or hand-edited file never stops the viewer from starting.

use crate::folder::SortKey;
use nv_codecs::model::{LightMode, ModelStyle, Shading, UpAxis};
use nv_codecs::{Intent, RawMode};
use std::collections::HashMap;
use std::path::PathBuf;

/// What happens to a rotated picture when the user moves on (next / previous picture, gallery, close).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RotateSave {
    /// Ask every time: save, discard or stay.
    Ask,
    /// Save without asking.
    Auto,
}

/// How NuEditor keeps the edits of a picture when it is left (and what the leave question offers first).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum EditorSave {
    /// A pair file next to the picture (`IMG.jpg.nuedit`); the picture is untouched. The factory choice.
    Pair,
    /// A new file next to the picture (`IMG_edit.jpg`).
    NewFile,
    /// The picture itself is replaced (the original is backed up).
    Burn,
}

impl EditorSave {
    pub fn id(self) -> &'static str {
        match self {
            EditorSave::Pair => "pair",
            EditorSave::NewFile => "new",
            EditorSave::Burn => "burn",
        }
    }

    pub fn from_id(s: &str) -> Option<EditorSave> {
        match s.to_ascii_lowercase().as_str() {
            "pair" => Some(EditorSave::Pair),
            "new" => Some(EditorSave::NewFile),
            "burn" => Some(EditorSave::Burn),
            _ => None,
        }
    }
}

/// The file format of a copy NuEditor saves ("new file" and "save a copy as").
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum EditorFormat {
    /// The picture's own format when it can be written (JPEG, PNG), else PNG.
    Same,
    Jpeg,
    Png,
    Webp,
    Bmp,
    Tiff,
    Tga,
    Qoi,
}

impl EditorFormat {
    pub fn id(self) -> &'static str {
        match self {
            EditorFormat::Same => "same",
            EditorFormat::Jpeg => "jpeg",
            EditorFormat::Png => "png",
            EditorFormat::Webp => "webp",
            EditorFormat::Bmp => "bmp",
            EditorFormat::Tiff => "tiff",
            EditorFormat::Tga => "tga",
            EditorFormat::Qoi => "qoi",
        }
    }

    pub fn from_id(s: &str) -> Option<EditorFormat> {
        match s.to_ascii_lowercase().as_str() {
            "same" => Some(EditorFormat::Same),
            "jpeg" | "jpg" => Some(EditorFormat::Jpeg),
            "png" => Some(EditorFormat::Png),
            "webp" => Some(EditorFormat::Webp),
            "bmp" => Some(EditorFormat::Bmp),
            "tiff" | "tif" => Some(EditorFormat::Tiff),
            "tga" => Some(EditorFormat::Tga),
            "qoi" => Some(EditorFormat::Qoi),
            _ => None,
        }
    }
}

/// Which graph NuEditor shows at the top of its panel (and remembers for next time).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum EditorGraph {
    Histogram,
    Parade,
    Vector,
    Off,
}

impl EditorGraph {
    pub fn id(self) -> &'static str {
        match self {
            EditorGraph::Histogram => "histogram",
            EditorGraph::Parade => "parade",
            EditorGraph::Vector => "vector",
            EditorGraph::Off => "off",
        }
    }

    pub fn from_id(s: &str) -> Option<EditorGraph> {
        match s.to_ascii_lowercase().as_str() {
            "histogram" => Some(EditorGraph::Histogram),
            "parade" => Some(EditorGraph::Parade),
            "vector" | "vectorscope" => Some(EditorGraph::Vector),
            "off" | "none" => Some(EditorGraph::Off),
            _ => None,
        }
    }
}

/// Where a colour profile comes from.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ProfileChoice {
    Srgb,
    DisplayP3,
    AdobeRgb,
    /// The profile Windows has for the display (output only).
    System,
    /// An `.icc` / `.icm` file the user picked.
    File,
}

impl ProfileChoice {
    pub fn id(self) -> &'static str {
        match self {
            ProfileChoice::Srgb => "srgb",
            ProfileChoice::DisplayP3 => "p3",
            ProfileChoice::AdobeRgb => "adobe",
            ProfileChoice::System => "system",
            ProfileChoice::File => "file",
        }
    }

    pub fn from_id(v: &str) -> Option<ProfileChoice> {
        Some(match v.trim().to_ascii_lowercase().as_str() {
            "srgb" => ProfileChoice::Srgb,
            "p3" | "displayp3" => ProfileChoice::DisplayP3,
            "adobe" | "adobergb" => ProfileChoice::AdobeRgb,
            "system" => ProfileChoice::System,
            "file" => ProfileChoice::File,
            _ => return None,
        })
    }
}

/// How NuViewer puts pictures on an HDR screen (see `nv_render::HdrChoice`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HdrOutput {
    /// HDR when Windows drives the screen in HDR.
    Auto,
    Off,
    /// The floating-point buffer on any screen: a test of whether the kind of buffer changes how the screen shows things.
    Float,
}

impl HdrOutput {
    pub const ALL: [HdrOutput; 3] = [HdrOutput::Auto, HdrOutput::Off, HdrOutput::Float];

    pub fn id(self) -> &'static str {
        match self {
            HdrOutput::Auto => "auto",
            HdrOutput::Off => "off",
            HdrOutput::Float => "float",
        }
    }

    pub fn from_id(s: &str) -> Option<HdrOutput> {
        HdrOutput::ALL.into_iter().find(|h| h.id().eq_ignore_ascii_case(s.trim()))
    }
}

/// What a CMYK picture without a profile of its own is taken to be.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CmykChoice {
    /// Coated FOGRA39 (ISO 12647-2:2004), built in.
    Fogra39,
    /// Reference SWOP, the copy Windows ships (`RSWOP.icm`).
    Swop,
    /// A CMYK `.icc` / `.icm` file the user picked.
    File,
}

impl CmykChoice {
    pub fn id(self) -> &'static str {
        match self {
            CmykChoice::Fogra39 => "fogra39",
            CmykChoice::Swop => "swop",
            CmykChoice::File => "file",
        }
    }

    pub fn from_id(v: &str) -> Option<CmykChoice> {
        Some(match v.trim().to_ascii_lowercase().as_str() {
            "fogra39" | "fogra" => CmykChoice::Fogra39,
            "swop" => CmykChoice::Swop,
            "file" => CmykChoice::File,
            _ => return None,
        })
    }
}

/// What the mouse wheel does in the viewer.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum WheelAction {
    /// Previous / next picture (or page, or frame).
    Pages,
    Zoom,
    Off,
}

/// What holding the left button does.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HoldZoom {
    /// 100%, or 200% for a picture smaller than `small_pct` of the screen.
    Auto,
    X100,
    X200,
    X400,
    Off,
}

/// A program the current file can be sent to. `command` is a command line; `{file}` is replaced by the path
/// (if it is missing the quoted path is appended).
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct External {
    pub name: String,
    pub command: String,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Settings {
    // Viewer
    /// Background around the picture, 0xRRGGBB.
    pub canvas: u32,
    pub start_fullscreen: bool,
    /// Colour management on: pictures are converted from their own profile to the output profile (off = show the
    /// numbers as they are).
    pub icc: bool,
    /// The profile of what the pictures are shown on: sRGB, Windows' display profile, or a file (`icc_output_file`).
    pub icc_output: ProfileChoice,
    pub icc_output_file: String,
    /// What a JPEG / PNG / WebP without a profile is taken to be: sRGB, Display P3, Adobe RGB or a file.
    pub icc_untagged: ProfileChoice,
    pub icc_untagged_file: String,
    /// What a CMYK picture without a profile is: FOGRA39, SWOP or a file (`cmyk_file`). The viewer says when it assumes this.
    pub cmyk: CmykChoice,
    pub cmyk_file: String,
    /// Rendering intent of every profile conversion, and black point compensation (CMYK pictures, relative colorimetric).
    pub intent: Intent,
    pub bpc: bool,
    /// How camera RAW files are shown: developed from the sensor data (full / half size) or the embedded preview.
    pub raw_mode: RawMode,
    /// Gallery thumbnails of RAW files are developed too (slow: the whole file is read); off = from the embedded preview.
    pub raw_thumbs: bool,
    /// Folders also list documents (zip / cbz, Office, OpenDocument, Affinity, text), shown by their preview or a card.
    pub documents: bool,
    pub hold_zoom: HoldZoom,
    /// "Small picture" threshold for `HoldZoom::Auto`, percent of the screen in both directions.
    pub small_pct: u32,
    // Mouse
    pub wheel: WheelAction,
    /// The viewer controls (a vertical bar) appear when the pointer touches the left edge.
    pub sidebar: bool,
    /// "Fit to screen" also makes a picture that is smaller than the window larger (up to 8 times); off = never enlarged.
    pub fit_enlarge: bool,
    /// "Quick upscale" in the right-click menus: how many times larger, and with which filter.
    pub upscale: crate::upscale::Spec,
    /// What the "Upscale by model" window was last used with.
    pub upscale_model: crate::ai_upscale::Spec,
    pub hdr_output: HdrOutput,
    pub top_bar: bool,
    pub taskbar_edge: bool,
    // Image sequences and playback
    /// Fold runs of numbered files into one gallery entry.
    pub sequences: bool,
    pub sequence_min: u32,
    /// RAW + JPG pairs of one shot are listed as one picture (the JPG stands for both; delete / move / copy / rename act on both).
    /// Off = every file is its own picture, which is the factory rule.
    pub pair_group: bool,
    /// Load plug-ins from `%APPDATA%\NuViewer\plugins` (extra formats and menu commands, see `plugins`). Off loads nothing.
    pub plugins: bool,
    pub fps: u32,
    /// Keep the playback controls on screen instead of only near the bottom edge.
    pub controls_always: bool,
    /// Show the disk's read / write speed on screen all the time (it always appears while a picture is loading).
    pub disk_monitor: bool,
    /// Load the textures of 3D models (OBJ + MTL, glTF, FBX, PLY); off shows the plain grey surface.
    pub model_textures: bool,
    /// Rotating a picture: save it when moving on, or ask first.
    pub rotate_save: RotateSave,
    /// NuEditor: the way edits are kept by default, and whether leaving asks (otherwise the default is used without asking).
    pub editor_save: EditorSave,
    pub editor_ask: bool,
    /// Ask before a file is sent to the Recycle Bin (Ctrl+Z puts it back either way).
    pub confirm_delete: bool,
    /// The graph at the top of NuEditor's panel (its tabs change it, and it is remembered).
    pub editor_graph: EditorGraph,
    /// NuEditor copies: format, JPEG quality (1..=100), the text added to the file name, and whether EXIF is carried over.
    pub editor_format: EditorFormat,
    pub editor_quality: u8,
    pub editor_suffix: String,
    pub editor_exif: bool,
    /// The viewer and the gallery show a picture with its pair file (`.nuedit`) applied.
    pub editor_show_pair: bool,
    /// How many steps Ctrl+Z can go back in NuEditor (10..=5000).
    pub editor_history: u32,
    /// NuEditor opens a camera RAW file from its sensor data (true) or from the camera's own JPEG look (false).
    pub editor_raw_sensor: bool,
    /// Text of the watermark NuEditor can stamp on a copy.
    pub editor_watermark: String,
    /// How the pictures of a folder are ordered (next / previous, gallery, film strip), and whether that is reversed.
    pub sort: SortKey,
    pub sort_desc: bool,
    /// The colours of the interface: an id from `skin::SKINS`.
    pub skin: String,
    /// The film strip appears when the pointer touches the right edge of the window.
    pub film_strip: bool,
    /// Read mode (two pages side by side without a gap): right-to-left books (manga) put the first page on the right.
    pub read_rtl: bool,
    /// Read mode: the page (1-based) the first spread starts at. 2 = the cover stands alone and the pairs are 2+3, 4+5 ...;
    /// 1 = the pairs are 1+2, 3+4 ...
    pub read_start: u32,
    /// How 3D models are shaded, lit and projected.
    pub model: ModelStyle,
    pub external: Vec<External>,
    /// Screen, playback, archive and PDF settings (see `prefs`).
    pub more: crate::prefs::Prefs,
    /// Keyboard overrides: action id -> "Key, Key" (see `keys`).
    pub keys: HashMap<String, String>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            canvas: 0x1A1A1A,
            start_fullscreen: true,
            icc: true,
            icc_output: ProfileChoice::Srgb,
            icc_output_file: String::new(),
            icc_untagged: ProfileChoice::Srgb,
            icc_untagged_file: String::new(),
            cmyk: CmykChoice::Fogra39,
            cmyk_file: String::new(),
            intent: Intent::Relative,
            bpc: false,
            raw_mode: RawMode::Full,
            raw_thumbs: false,
            documents: false,
            hold_zoom: HoldZoom::Auto,
            small_pct: 50,
            wheel: WheelAction::Pages,
            sidebar: true,
            fit_enlarge: true,
            upscale: Default::default(),
            upscale_model: Default::default(),
            hdr_output: HdrOutput::Auto,
            top_bar: true,
            taskbar_edge: true,
            sequences: false,
            sequence_min: 10,
            pair_group: false,
            plugins: true,
            fps: 24,
            controls_always: false,
            disk_monitor: false,
            model_textures: true,
            rotate_save: RotateSave::Ask,
            editor_save: EditorSave::Pair,
            editor_ask: true,
            confirm_delete: true,
            editor_graph: EditorGraph::Histogram,
            editor_format: EditorFormat::Same,
            editor_quality: 95,
            editor_suffix: "_edit".to_string(),
            editor_exif: true,
            editor_show_pair: true,
            editor_history: 200,
            editor_raw_sensor: true,
            editor_watermark: String::new(),
            sort: SortKey::Name,
            sort_desc: false,
            skin: crate::skin::DEFAULT.to_string(),
            film_strip: true,
            read_rtl: false,
            read_start: 2,
            model: ModelStyle::default(),
            external: Vec::new(),
            more: Default::default(),
            keys: HashMap::new(),
        }
    }
}

fn parse_bool(v: &str) -> Option<bool> {
    match v.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Some(true),
        "0" | "false" | "no" | "off" => Some(false),
        _ => None,
    }
}

impl Settings {
    /// The RAW toggle, for a program that does not keep the settings in memory (NuQuick, NuImporter): flip camera look <-> sensor
    /// data in the shared settings file and make it the mode in force here. Returns the new mode.
    pub fn flip_raw_look_on_disk() -> RawMode {
        let mut mode = Settings::load().raw_mode.flipped();
        let _ = Settings::change(|s| {
            s.raw_mode = s.raw_mode.flipped();
            mode = s.raw_mode;
        });
        nv_codecs::set_raw_mode(mode);
        mode
    }

    /// Where the file lives.
    pub fn path() -> PathBuf {
        if let Some(p) = std::env::var_os("NUVIEWER_SETTINGS") {
            return PathBuf::from(p);
        }
        let base = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
        base.join("NuViewer").join("settings.ini")
    }

    pub fn load() -> Settings {
        let s: Settings = std::fs::read_to_string(Self::path()).map(|t| Self::parse(&t)).unwrap_or_default();
        // The sentence fonts are shown with is read by the decoders, in every program that loads the settings.
        nv_codecs::fontview::set_sample(&s.more.font_sample);
        // ... and where the decoders and the gallery keep what they can make again.
        nv_codecs::cachedir::configure(&s.more.cache_dir);
        // ... and the colours the menus and panels are drawn in.
        crate::skin::set(&s.skin);
        s
    }

    /// Write these settings as the whole file. A program that has been running a while must not do this: its copy may be
    /// old, and writing it all would take back what was set since (use `change` or `save_changes`).
    fn save(&self) -> Result<(), String> {
        let path = Self::path();
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("can't create {}: {e}", dir.display()))?;
        }
        // Whole or not at all: another program may be reading it at this moment. Windows refuses to replace a file that
        // some program holds open without allowing that (a virus scanner), which lasts a moment: try again for a while.
        let text = self.serialize();
        let mut tries = 0;
        loop {
            match nv_editor::save::write_atomic(&path, text.as_bytes()) {
                Err(_) if tries < 20 => {
                    tries += 1;
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                done => return done.map_err(|e| format!("can't write {}: {e}", path.display())),
            }
        }
    }

    /// The settings as the file has them now, without putting any of them into force. `Err` for a file that is there but
    /// can't be read: writing over it would lose what is in it.
    pub fn read_file() -> Result<Settings, String> {
        let path = Self::path();
        match std::fs::read_to_string(&path) {
            Ok(text) => Ok(Self::parse(&text)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Settings::default()),
            Err(e) => Err(format!("{} can't be read, so it was left as it is ({e})", path.display())),
        }
    }

    /// Change something in the settings file and nothing else: the file is read, changed and written.
    pub fn change(change: impl FnOnce(&mut Settings)) -> Result<(), String> {
        let mut s = Self::read_file()?;
        change(&mut s);
        s.save()
    }

    /// Write what differs between `before` and `after` (what the user changed in a window that showed `before`) into the
    /// settings file, leaving the rest as the file has it now. Returns the settings as the file has them afterwards.
    pub fn save_changes(before: &Settings, after: &Settings) -> Result<Settings, String> {
        let now = Self::read_file()?.with_changes(before, after);
        now.save()?;
        Ok(now)
    }

    /// These settings with every line of the file that differs between `before` and `after` taken from `after`.
    pub fn with_changes(&self, before: &Settings, after: &Settings) -> Settings {
        let lines = |s: &Settings| -> std::collections::BTreeMap<String, String> {
            s.serialize().lines().filter(|l| !l.starts_with('#')).filter_map(|l| l.split_once('=')).map(|(k, v)| (k.trim().to_string(), v.trim().to_string())).collect()
        };
        let (before, after) = (lines(before), lines(after));
        let mut out = lines(self);
        for key in before.keys().chain(after.keys()) {
            if before.get(key) != after.get(key) {
                match after.get(key) {
                    Some(value) => out.insert(key.clone(), value.clone()),
                    None => out.remove(key),
                };
            }
        }
        Settings::parse(&out.iter().map(|(k, v)| format!("{k} = {v}\n")).collect::<String>())
    }

    pub fn parse(text: &str) -> Settings {
        // Notepad can save the file with a byte order mark: without this the first line was lost.
        let text = text.trim_start_matches('\u{feff}');
        let mut s = Settings::default();
        let mut external: Vec<(usize, Option<String>, Option<String>)> = Vec::new();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
                continue;
            }
            let Some((k, v)) = line.split_once('=') else { continue };
            let (k, v) = (k.trim().to_ascii_lowercase(), v.trim());
            match k.as_str() {
                "canvas" => {
                    if let Ok(c) = u32::from_str_radix(v.trim_start_matches('#'), 16) {
                        s.canvas = c & 0xFF_FFFF;
                    }
                }
                "start_fullscreen" => s.start_fullscreen = parse_bool(v).unwrap_or(s.start_fullscreen),
                "icc" => s.icc = parse_bool(v).unwrap_or(s.icc),
                "icc_output" => s.icc_output = ProfileChoice::from_id(v).unwrap_or(s.icc_output),
                "icc_output_file" => s.icc_output_file = v.to_string(),
                "icc_untagged" => s.icc_untagged = ProfileChoice::from_id(v).filter(|c| *c != ProfileChoice::System).unwrap_or(s.icc_untagged),
                "icc_untagged_file" => s.icc_untagged_file = v.to_string(),
                "cmyk" => s.cmyk = CmykChoice::from_id(v).unwrap_or(s.cmyk),
                "cmyk_file" => s.cmyk_file = v.to_string(),
                "intent" => s.intent = Intent::from_id(v).unwrap_or(s.intent),
                "bpc" => s.bpc = parse_bool(v).unwrap_or(s.bpc),
                "raw_mode" => s.raw_mode = RawMode::from_id(v).unwrap_or(s.raw_mode),
                "raw_thumbs" => s.raw_thumbs = parse_bool(v).unwrap_or(s.raw_thumbs),
                "documents" => s.documents = parse_bool(v).unwrap_or(s.documents),
                "hold_zoom" => {
                    s.hold_zoom = match v.to_ascii_lowercase().as_str() {
                        "auto" => HoldZoom::Auto,
                        "100" => HoldZoom::X100,
                        "200" => HoldZoom::X200,
                        "400" => HoldZoom::X400,
                        "off" => HoldZoom::Off,
                        _ => s.hold_zoom,
                    }
                }
                "small_pct" => s.small_pct = v.parse().ok().filter(|p| (5..=100).contains(p)).unwrap_or(s.small_pct),
                "wheel" => {
                    s.wheel = match v.to_ascii_lowercase().as_str() {
                        "pages" => WheelAction::Pages,
                        "zoom" => WheelAction::Zoom,
                        "off" => WheelAction::Off,
                        _ => s.wheel,
                    }
                }
                "sidebar" => s.sidebar = parse_bool(v).unwrap_or(s.sidebar),
                "fit_enlarge" => s.fit_enlarge = parse_bool(v).unwrap_or(s.fit_enlarge),
                "upscale_factor" => s.upscale.factor = crate::upscale::parse_factor(v).unwrap_or(s.upscale.factor),
                "upscale_algo" => s.upscale.algo = nv_editor::resample::Algo::from_id(v).filter(|a| crate::upscale::ALGOS.contains(a)).unwrap_or(s.upscale.algo),
                "upscale_model" => s.upscale_model = crate::ai_upscale::Spec::parse(v).unwrap_or(s.upscale_model),
                "hdr_output" => s.hdr_output = HdrOutput::from_id(v).unwrap_or(s.hdr_output),
                "top_bar" => s.top_bar = parse_bool(v).unwrap_or(s.top_bar),
                "taskbar_edge" => s.taskbar_edge = parse_bool(v).unwrap_or(s.taskbar_edge),
                "sequences" => s.sequences = parse_bool(v).unwrap_or(s.sequences),
                "pair_group" => s.pair_group = parse_bool(v).unwrap_or(s.pair_group),
                "plugins" => s.plugins = parse_bool(v).unwrap_or(s.plugins),
                "sequence_min" => s.sequence_min = v.parse().ok().filter(|p| (2..=10_000).contains(p)).unwrap_or(s.sequence_min),
                "fps" => s.fps = v.parse().ok().filter(|p| (1..=240).contains(p)).unwrap_or(s.fps),
                "controls_always" => s.controls_always = parse_bool(v).unwrap_or(s.controls_always),
                "disk_monitor" => s.disk_monitor = parse_bool(v).unwrap_or(s.disk_monitor),
                "model_textures" => s.model_textures = parse_bool(v).unwrap_or(s.model_textures),
                "rotate_save" => {
                    s.rotate_save = match v.to_ascii_lowercase().as_str() {
                        "ask" => RotateSave::Ask,
                        "auto" => RotateSave::Auto,
                        _ => s.rotate_save,
                    }
                }
                "editor_save" => s.editor_save = EditorSave::from_id(v).unwrap_or(s.editor_save),
                "editor_ask" => s.editor_ask = parse_bool(v).unwrap_or(s.editor_ask),
                "confirm_delete" => s.confirm_delete = parse_bool(v).unwrap_or(s.confirm_delete),
                "editor_graph" => s.editor_graph = EditorGraph::from_id(v).unwrap_or(s.editor_graph),
                "editor_format" => s.editor_format = EditorFormat::from_id(v).unwrap_or(s.editor_format),
                "editor_quality" => s.editor_quality = v.parse().ok().filter(|q| (1..=100).contains(q)).unwrap_or(s.editor_quality),
                "editor_suffix" => s.editor_suffix = v.chars().filter(|c| !"\\/:*?\"<>|".contains(*c)).take(32).collect(),
                "editor_exif" => s.editor_exif = parse_bool(v).unwrap_or(s.editor_exif),
                "editor_show_pair" => s.editor_show_pair = parse_bool(v).unwrap_or(s.editor_show_pair),
                "editor_history" => s.editor_history = v.parse::<u32>().map(|n| n.clamp(10, 5000)).unwrap_or(s.editor_history),
                "editor_raw_sensor" => s.editor_raw_sensor = parse_bool(v).unwrap_or(s.editor_raw_sensor),
                "editor_watermark" => s.editor_watermark = v.chars().take(120).collect(),
                "sort" => s.sort = SortKey::from_id(v).unwrap_or(s.sort),
                "sort_desc" => s.sort_desc = parse_bool(v).unwrap_or(s.sort_desc),
                "skin" => s.skin = crate::skin::by_id(v).map(|i| crate::skin::SKINS[i].id.to_string()).unwrap_or_else(|| s.skin.clone()),
                "film_strip" => s.film_strip = parse_bool(v).unwrap_or(s.film_strip),
                "read_rtl" => s.read_rtl = parse_bool(v).unwrap_or(s.read_rtl),
                "read_start" => s.read_start = v.parse().ok().filter(|p| (1..=9999).contains(p)).unwrap_or(s.read_start),
                "model_shading" => s.model.shading = Shading::from_id(v).unwrap_or(s.model.shading),
                "model_light" => {
                    s.model.light = match v.to_ascii_lowercase().as_str() {
                        "viewer" => LightMode::Viewer,
                        "world" => LightMode::World,
                        _ => s.model.light,
                    }
                }
                "model_light_az" => s.model.light_az = v.parse::<f32>().ok().filter(|a| (-180.0..=180.0).contains(a)).unwrap_or(s.model.light_az),
                "model_light_el" => s.model.light_el = v.parse::<f32>().ok().filter(|a| (-90.0..=90.0).contains(a)).unwrap_or(s.model.light_el),
                "model_ortho" => s.model.ortho = parse_bool(v).unwrap_or(s.model.ortho),
                "model_up" => {
                    s.model.up = match v.to_ascii_lowercase().as_str() {
                        "auto" => UpAxis::Auto,
                        "y" => UpAxis::Y,
                        "z" => UpAxis::Z,
                        _ => s.model.up,
                    }
                }
                "model_turn_x" => s.model.turns[0] = v.parse::<u8>().ok().filter(|t| *t < 4).unwrap_or(s.model.turns[0]),
                "model_turn_y" => s.model.turns[1] = v.parse::<u8>().ok().filter(|t| *t < 4).unwrap_or(s.model.turns[1]),
                "model_turn_z" => s.model.turns[2] = v.parse::<u8>().ok().filter(|t| *t < 4).unwrap_or(s.model.turns[2]),
                "model_texture" => s.model.texture = parse_bool(v).unwrap_or(s.model.texture),
                "model_normal_map" => s.model.normal_map = parse_bool(v).unwrap_or(s.model.normal_map),
                "model_wireframe" => s.model.wireframe = parse_bool(v).unwrap_or(s.model.wireframe),
                "model_shadow" => s.model.shadow = parse_bool(v).unwrap_or(s.model.shadow),
                "model_outline" => s.model.outline = parse_bool(v).unwrap_or(s.model.outline),
                "model_silhouette" => s.model.silhouette = parse_bool(v).unwrap_or(s.model.silhouette),
                "model_support" => s.model.support = parse_bool(v).unwrap_or(s.model.support),
                "model_bones" => s.model.bones = parse_bool(v).unwrap_or(s.model.bones),
                "model_bone_names" => s.model.bone_names = parse_bool(v).unwrap_or(s.model.bone_names),
                "model_turntable_dps" => s.model.turntable_dps = v.parse::<f32>().ok().filter(|d| d.is_finite()).map(|d| d.clamp(1.0, 360.0)).unwrap_or(s.model.turntable_dps),
                _ if s.more.apply(&k, v) => {}
                _ => {
                    if let Some(rest) = k.strip_prefix("key.") {
                        s.keys.insert(rest.to_string(), v.to_string());
                    } else if let Some(rest) = k.strip_prefix("external.") {
                        let Some((n, field)) = rest.split_once('.') else { continue };
                        let Ok(n) = n.parse::<usize>() else { continue };
                        if external.iter().all(|e| e.0 != n) {
                            external.push((n, None, None));
                        }
                        let e = external.iter_mut().find(|e| e.0 == n).unwrap();
                        match field {
                            "name" => e.1 = Some(v.to_string()),
                            "command" => e.2 = Some(v.to_string()),
                            _ => {}
                        }
                    }
                }
            }
        }
        external.sort_by_key(|e| e.0);
        s.external = external.into_iter().filter_map(|(_, n, c)| Some(External { name: n?, command: c? })).filter(|e| !e.name.is_empty() && !e.command.is_empty()).collect();
        s
    }

    pub fn serialize(&self) -> String {
        let b = |v: bool| if v { "true" } else { "false" };
        let mut out = String::from("# NuViewer settings. Edit here or in the Settings window (Ctrl+,).\n");
        out += &format!("canvas = {:06X}\nstart_fullscreen = {}\nicc = {}\n", self.canvas, b(self.start_fullscreen), b(self.icc));
        out += &format!("icc_output = {}\nicc_output_file = {}\nicc_untagged = {}\nicc_untagged_file = {}\n", self.icc_output.id(), self.icc_output_file, self.icc_untagged.id(), self.icc_untagged_file);
        out += &format!("cmyk = {}\ncmyk_file = {}\nintent = {}\nbpc = {}\nraw_mode = {}\nraw_thumbs = {}\ndocuments = {}\n", self.cmyk.id(), self.cmyk_file, self.intent.id(), b(self.bpc), self.raw_mode.id(), b(self.raw_thumbs), b(self.documents));
        out += &format!(
            "hold_zoom = {}\nsmall_pct = {}\n",
            match self.hold_zoom {
                HoldZoom::Auto => "auto",
                HoldZoom::X100 => "100",
                HoldZoom::X200 => "200",
                HoldZoom::X400 => "400",
                HoldZoom::Off => "off",
            },
            self.small_pct
        );
        out += &format!(
            "wheel = {}\nsidebar = {}\ntop_bar = {}\ntaskbar_edge = {}\n",
            match self.wheel {
                WheelAction::Pages => "pages",
                WheelAction::Zoom => "zoom",
                WheelAction::Off => "off",
            },
            b(self.sidebar),
            b(self.top_bar),
            b(self.taskbar_edge)
        );
        out += &format!("sequences = {}\nsequence_min = {}\nfps = {}\ncontrols_always = {}\npair_group = {}\nplugins = {}\n", b(self.sequences), self.sequence_min, self.fps, b(self.controls_always), b(self.pair_group), b(self.plugins));
        out += &format!("disk_monitor = {}\nmodel_textures = {}\nfit_enlarge = {}\n", b(self.disk_monitor), b(self.model_textures), b(self.fit_enlarge));
        out += &format!("upscale_factor = {}\nupscale_algo = {}\n", crate::upscale::factor_text(self.upscale.factor), self.upscale.algo.id());
        out += &format!("upscale_model = {}\n", self.upscale_model.text());
        out += &format!("hdr_output = {}\n", self.hdr_output.id());
        out += &format!(
            "rotate_save = {}\n",
            match self.rotate_save {
                RotateSave::Ask => "ask",
                RotateSave::Auto => "auto",
            }
        );
        out += &format!("editor_save = {}\neditor_ask = {}\nconfirm_delete = {}\neditor_graph = {}\n", self.editor_save.id(), b(self.editor_ask), b(self.confirm_delete), self.editor_graph.id());
        out += &format!(
            "editor_format = {}\neditor_quality = {}\neditor_suffix = {}\neditor_exif = {}\neditor_show_pair = {}\neditor_watermark = {}\neditor_history = {}\neditor_raw_sensor = {}\n",
            self.editor_format.id(),
            self.editor_quality,
            self.editor_suffix,
            b(self.editor_exif),
            b(self.editor_show_pair),
            self.editor_watermark.replace(['\r', '\n'], " "),
            self.editor_history,
            b(self.editor_raw_sensor)
        );
        out += &format!("skin = {}\n", self.skin);
        out += &format!("sort = {}\nsort_desc = {}\nfilm_strip = {}\nread_rtl = {}\nread_start = {}\n", self.sort.id(), b(self.sort_desc), b(self.film_strip), b(self.read_rtl), self.read_start);
        let m = &self.model;
        out += &format!(
            "model_shading = {}\nmodel_light = {}\nmodel_light_az = {}\nmodel_light_el = {}\nmodel_ortho = {}\nmodel_up = {}\n",
            m.shading.id(),
            match m.light {
                LightMode::Viewer => "viewer",
                LightMode::World => "world",
            },
            m.light_az,
            m.light_el,
            b(m.ortho),
            match m.up {
                UpAxis::Auto => "auto",
                UpAxis::Y => "y",
                UpAxis::Z => "z",
            }
        );
        out += &format!(
            "model_turn_x = {}\nmodel_turn_y = {}\nmodel_turn_z = {}\nmodel_texture = {}\nmodel_normal_map = {}\nmodel_wireframe = {}\nmodel_shadow = {}\nmodel_outline = {}\nmodel_silhouette = {}\nmodel_support = {}\nmodel_bones = {}\nmodel_bone_names = {}\nmodel_turntable_dps = {}\n",
            m.turns[0],
            m.turns[1],
            m.turns[2],
            b(m.texture),
            b(m.normal_map),
            b(m.wireframe),
            b(m.shadow),
            b(m.outline),
            b(m.silhouette),
            b(m.support),
            b(m.bones),
            b(m.bone_names),
            m.turntable_dps
        );
        out += &self.more.serialize();
        for (i, e) in self.external.iter().enumerate() {
            out += &format!("external.{i}.name = {}\nexternal.{i}.command = {}\n", e.name, e.command);
        }
        let mut keys: Vec<_> = self.keys.iter().collect();
        keys.sort();
        for (k, v) in keys {
            out += &format!("key.{k} = {v}\n");
        }
        out
    }

    /// Zoom factor for the hold-left-button gesture on a picture of `img` pixels shown on a `screen`-pixel monitor
    /// (None = the gesture is switched off).
    pub fn hold_scale(&self, img: (u32, u32), screen: (u32, u32)) -> Option<f32> {
        match self.hold_zoom {
            HoldZoom::Off => None,
            HoldZoom::X100 => Some(1.0),
            HoldZoom::X200 => Some(2.0),
            HoldZoom::X400 => Some(4.0),
            HoldZoom::Auto => {
                let small = (img.0 as u64) * 100 <= screen.0 as u64 * self.small_pct as u64 && (img.1 as u64) * 100 <= screen.1 as u64 * self.small_pct as u64;
                Some(if small { 2.0 } else { 1.0 })
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_round_trip_through_the_file_format() {
        let d = Settings::default();
        assert_eq!(Settings::parse(&d.serialize()), d);
    }

    #[test]
    fn a_byte_order_mark_does_not_hide_the_first_line() {
        assert_eq!(Settings::parse("\u{feff}canvas = 203040\n").canvas, 0x203040);
    }

    #[test]
    fn everything_round_trips() {
        let mut s = Settings::default();
        s.canvas = 0x203040;
        s.start_fullscreen = false;
        s.icc = false;
        s.icc_output = ProfileChoice::File;
        s.icc_output_file = r"D:\Colour\My Monitor = calibrated.icc".into();
        s.icc_untagged = ProfileChoice::DisplayP3;
        s.cmyk = CmykChoice::File;
        s.cmyk_file = r"D:\Profiles\Press = Coated v2.icc".into();
        s.intent = Intent::Perceptual;
        s.bpc = true;
        s.raw_mode = RawMode::Half;
        s.raw_thumbs = true;
        s.documents = true;
        s.hold_zoom = HoldZoom::X400;
        s.small_pct = 30;
        s.wheel = WheelAction::Zoom;
        s.sidebar = false;
        s.rotate_save = RotateSave::Auto;
        s.editor_format = EditorFormat::Webp;
        s.editor_quality = 82;
        s.editor_suffix = "-web".into();
        s.editor_exif = false;
        s.editor_show_pair = false;
        s.editor_history = 77;
        s.editor_raw_sensor = false;
        s.editor_watermark = "(c) Me = 2026".into();
        s.sort = SortKey::Modified;
        s.sort_desc = true;
        s.film_strip = false;
        s.read_rtl = true;
        s.read_start = 5;
        s.model = ModelStyle {
            shading: Shading::Cartoon,
            light: LightMode::World,
            light_az: 40.0,
            light_el: -10.5,
            ortho: true,
            up: UpAxis::Z,
            turns: [1, 2, 3],
            texture: false,
            normal_map: false,
            wireframe: true,
            shadow: true,
            outline: true,
            silhouette: true,
            support: true,
            bones: true,
            bone_names: true,
            turntable_dps: 72.0,
        };
        s.top_bar = false;
        s.taskbar_edge = false;
        s.sequences = true;
        s.pair_group = true;
        s.plugins = false;
        s.sequence_min = 4;
        s.fps = 30;
        s.controls_always = true;
        s.disk_monitor = true;
        s.model_textures = false;
        s.upscale = crate::upscale::Spec { factor: 3.5, algo: nv_editor::resample::Algo::Mitchell };
        s.upscale_model = crate::ai_upscale::Spec::parse("remacri:mp:12.5:bicubic").unwrap();
        s.hdr_output = HdrOutput::Float;
        s.external = vec![
            External { name: "Photoshop".into(), command: "\"C:\\Program Files\\Adobe\\ps.exe\" \"{file}\"".into() },
            External { name: "Paint".into(), command: "mspaint.exe".into() },
        ];
        s.keys.insert("next".into(), "N, Ctrl+,".into());
        s.more.gpu_limit_mb = 1234;
        s.more.compare_gpu_limit_mb = 2345;
        s.more.watch_folder = false;
        assert_eq!(Settings::parse(&s.serialize()), s);
    }

    #[test]
    fn bad_values_and_unknown_keys_are_ignored() {
        let t = "canvas = zzz\nhold_zoom = banana\nsmall_pct = 5000\nfps = 0\nwheel = pages\nmystery = 1\nno equals sign\nsequence_min = 7\n# comment\n";
        let s = Settings::parse(t);
        let d = Settings::default();
        assert_eq!((s.canvas, s.hold_zoom, s.small_pct, s.fps, s.wheel), (d.canvas, d.hold_zoom, d.small_pct, d.fps, d.wheel));
        assert_eq!(s.sequence_min, 7, "valid values next to bad ones still apply");
        assert_eq!(Settings::parse(""), d);
    }

    #[test]
    fn external_entries_need_both_fields_and_keep_their_order() {
        let t = "external.1.name = B\nexternal.1.command = b.exe\nexternal.0.name = A\nexternal.0.command = a.exe\nexternal.2.name = NoCommand\n";
        let s = Settings::parse(t);
        assert_eq!(s.external.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["A", "B"]);
    }

    #[test]
    fn hold_zoom_levels() {
        let s = Settings::default();
        let screen = (2560, 1440);
        assert_eq!(s.hold_scale((1000, 600), screen), Some(2.0), "small picture doubles");
        assert_eq!(s.hold_scale((1281, 600), screen), Some(1.0), "just over half the width");
        assert_eq!(s.hold_scale((4000, 2000), screen), Some(1.0));
        let mut s2 = s.clone();
        s2.small_pct = 20;
        assert_eq!(s2.hold_scale((1000, 600), screen), Some(1.0));
        s2.hold_zoom = HoldZoom::X400;
        assert_eq!(s2.hold_scale((1000, 600), screen), Some(4.0));
        s2.hold_zoom = HoldZoom::Off;
        assert_eq!(s2.hold_scale((1000, 600), screen), None);
    }

    #[test]
    fn save_and_load_use_the_override_path() {
        let dir = std::env::temp_dir().join(format!("nv_settings_test_{}", std::process::id()));
        let file = dir.join("sub").join("s.ini");
        // This test owns the variable for its duration; nothing else in nv-core reads it.
        std::env::set_var("NUVIEWER_SETTINGS", &file);
        let mut s = Settings::default();
        s.fps = 12;
        s.save().unwrap();
        assert_eq!(Settings::load().fps, 12);
        // A program that loaded before that change makes one of its own: both are kept.
        Settings::change(|s| s.pair_group = true).unwrap();
        let now = Settings::load();
        assert_eq!((now.fps, now.pair_group), (12, true));
        let mut edited = Settings::default();
        edited.disk_monitor = true;
        let now = Settings::save_changes(&Settings::default(), &edited).unwrap();
        assert_eq!((now.fps, now.pair_group, now.disk_monitor), (12, true, true));
        assert_eq!(Settings::load(), now);
        // A file that can't be read (saved by hand in an old code page) is not replaced with the defaults.
        let theirs = b"fps = 30\n# caf\xE9\n";
        std::fs::write(&file, theirs).unwrap();
        assert!(Settings::change(|s| s.pair_group = true).unwrap_err().contains("left as it is"));
        assert!(Settings::save_changes(&Settings::default(), &edited).is_err());
        assert_eq!(std::fs::read(&file).unwrap(), theirs);
        std::env::remove_var("NUVIEWER_SETTINGS");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_what_was_changed_goes_over_what_the_file_has() {
        let external = |n: &str| External { name: n.into(), command: format!("{n}.exe") };
        // What a window showed when it opened.
        let mut before = Settings::default();
        before.external = vec![external("a"), external("b")];
        before.keys.insert("next".into(), "N".into());
        // What another program has put in the file since.
        let mut file = before.clone();
        file.upscale.factor = 4.0;
        file.fps = 30;
        file.editor_watermark = "a = b".into();
        // Nothing changed in the window: nothing of the file's moves.
        assert_eq!(file.with_changes(&before, &before), file);
        // What was changed in the window is taken over, also what was taken away.
        let mut after = before.clone();
        after.pair_group = true;
        after.external = vec![external("b")];
        after.keys.clear();
        let mut want = file.clone();
        want.pair_group = true;
        want.external = after.external.clone();
        want.keys.clear();
        assert_eq!(file.with_changes(&before, &after), want);
        // The window's own choice wins over the file's for the same setting.
        after.fps = 12;
        assert_eq!(file.with_changes(&before, &after).fps, 12);
    }
}
