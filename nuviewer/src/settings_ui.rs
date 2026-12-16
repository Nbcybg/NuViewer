//! The Settings window (Ctrl+, / F9 / right click > Settings / `nuviewer.exe --settings`) with these pages:
//! Viewer, Colour, CMYK & RAW, 3D, File types, External programs, Mouse & keyboard. OK saves to the settings file and applies at once.

use super::*;
use nv_core::keys::{self, ImporterKeymap, ACTIONS, IMPORTER_ACTIONS};
use nv_codecs::model::{LightMode, Shading, UpAxis};
use nv_codecs::{Intent, RawMode};
use nv_core::settings::{CmykChoice, EditorFormat, EditorSave, External, HdrOutput, HoldZoom, ProfileChoice, RotateSave, Settings, WheelAction};
use super::settings_more as more;
use nv_win::ui::{Form, ID_CANCEL, ID_OK, SELECTION_CHANGED};

// Page tabs.
const TAB_VIEWER: u16 = 10;
const TAB_TYPES: u16 = 11;
const TAB_EXTERNAL: u16 = 12;
const TAB_INPUT: u16 = 13;
const TAB_3D: u16 = 14;
const TAB_COLOUR: u16 = 15;
const TAB_PRINT: u16 = 16;
const TAB_EDITOR: u16 = 17;
const TAB_QUICK: u16 = 18;
const TAB_UPSCALE: u16 = 24;
const PAGE_UPSCALE: u8 = 15;
// Upscale page.
const U_FACTOR: u16 = 960;
const U_ALGO: u16 = 961;
// Space preview (NuQuick) page.
const Q_RUN: u16 = 950;
const Q_STARTUP: u16 = 951;
const Q_STATUS: u16 = 952;
// NuEditor page.
const ED_SAVE: u16 = 901;
const ED_ASK: u16 = 902;
const ED_FORMAT: u16 = 903;
const ED_QUALITY: u16 = 904;
const ED_SUFFIX: u16 = 905;
const ED_EXIF: u16 = 906;
const ED_SHOW_PAIR: u16 = 907;
const ED_WATERMARK: u16 = 908;
const ED_HISTORY: u16 = 909;
const ED_RAW_SENSOR: u16 = 910;
// Viewer page.
const V_CANVAS: u16 = 101;
const V_PICK: u16 = 102;
const V_FULLSCREEN: u16 = 103;
const V_CONFIRM_DELETE: u16 = 117;
const V_HOLD: u16 = 105;
const V_SMALL: u16 = 106;
const V_SEQ: u16 = 107;
const V_SEQ_MIN: u16 = 108;
const V_FPS: u16 = 109;
const V_CONTROLS: u16 = 110;
const V_DISK: u16 = 111;
const V_MODEL_TEX: u16 = 112;
const V_SIDEBAR: u16 = 113;
const V_FIT_ENLARGE: u16 = 190;
const V_ROTATE_SAVE: u16 = 114;
const V_DOCS: u16 = 115;
const V_PAIRS: u16 = 116;
const V_GPU_SOFT: u16 = 191;
const V_GPU_HARD: u16 = 192;
const V_GPU_INFO: u16 = 193;
const V_WATCH: u16 = 118;
// Colour page.
const C_ENABLE: u16 = 701;
const C_OUT: u16 = 702;
const C_OUT_FILE: u16 = 703;
const C_OUT_BROWSE: u16 = 704;
const C_OUT_STATUS: u16 = 705;
const C_UNT: u16 = 706;
const C_UNT_FILE: u16 = 707;
const C_UNT_BROWSE: u16 = 708;
const C_UNT_STATUS: u16 = 709;
const C_HDR: u16 = 710;
// CMYK & RAW page.
const P_CMYK: u16 = 801;
const P_CMYK_FILE: u16 = 802;
const P_CMYK_BROWSE: u16 = 803;
const P_CMYK_STATUS: u16 = 804;
const P_INTENT: u16 = 805;
const P_BPC: u16 = 806;
const P_RAW: u16 = 807;
const P_RAW_THUMBS: u16 = 808;
// 3D page.
const D_SHADING: u16 = 601;
const D_TEXTURE: u16 = 602;
const D_NORMAL: u16 = 603;
const D_WIRE: u16 = 604;
const D_SHADOW: u16 = 605;
const D_LIGHT: u16 = 606;
const D_AZ: u16 = 607;
const D_EL: u16 = 608;
const D_PROJECTION: u16 = 609;
const D_UP: u16 = 610;
const D_TURN_X: u16 = 611;
const D_TURN_Y: u16 = 612;
const D_TURN_Z: u16 = 613;
const D_RESET: u16 = 614;
const D_OUTLINE: u16 = 615;
const D_SILHOUETTE: u16 = 616;
const D_SUPPORT: u16 = 617;
const D_BONES: u16 = 618;
const D_BONE_NAMES: u16 = 619;
const D_TURN_DPS: u16 = 620;
// File types page.
const T_APPLY: u16 = 210;
// External programs page.
const E_LIST: u16 = 300;
const E_NAME: u16 = 301;
const E_COMMAND: u16 = 302;
const E_BROWSE: u16 = 303;
const E_ADD: u16 = 304;
const E_UPDATE: u16 = 305;
const E_REMOVE: u16 = 306;
// Mouse & keyboard page.
const M_WHEEL: u16 = 401;
const M_TOPBAR: u16 = 404;
const M_TASKBAR: u16 = 405;
const K_LIST: u16 = 410;
const K_EDIT: u16 = 411;
const K_SET: u16 = 412;
const K_RESET: u16 = 413;
const K_RESET_ALL: u16 = 414;
// Order, film strip and read mode (on the Mouse & keyboard page).
const M_SORT: u16 = 420;
const M_SORT_DESC: u16 = 421;
const M_STRIP: u16 = 422;
const M_READ_START: u16 = 423;
const M_READ_RTL: u16 = 424;

const SORT_ITEMS: [&str; 4] = ["Name (natural: img2 before img10)", "Date modified", "Size", "Type (extension)"];

const HOLD_ITEMS: [&str; 5] = ["Automatic: 100%, 200% for small pictures", "Always 100%", "Always 200%", "Always 400%", "Off"];
const HOLD_VALUES: [HoldZoom; 5] = [HoldZoom::Auto, HoldZoom::X100, HoldZoom::X200, HoldZoom::X400, HoldZoom::Off];
const OUT_ITEMS: [&str; 3] = ["sRGB (the default: pictures stay as they are)", "This PC's display profile (the one Windows has for the screen)", "A profile file (.icc / .icm)"];
const OUT_VALUES: [ProfileChoice; 3] = [ProfileChoice::Srgb, ProfileChoice::System, ProfileChoice::File];
const UNT_ITEMS: [&str; 4] = ["sRGB (the default)", "Display P3", "Adobe RGB (1998)", "A profile file (.icc / .icm)"];
const UNT_VALUES: [ProfileChoice; 4] = [ProfileChoice::Srgb, ProfileChoice::DisplayP3, ProfileChoice::AdobeRgb, ProfileChoice::File];
const CMYK_ITEMS: [&str; 3] = ["Coated FOGRA39 (ISO 12647-2:2004), built in: the default", "SWOP (the reference profile that comes with Windows)", "A CMYK profile file (.icc / .icm)"];
const CMYK_VALUES: [CmykChoice; 3] = [CmykChoice::Fogra39, CmykChoice::Swop, CmykChoice::File];
const INTENT_ITEMS: [&str; 4] = ["Relative colorimetric (the default; what ColorSync does)", "Perceptual", "Saturation", "Absolute colorimetric (the paper's own white is shown)"];
const INTENT_VALUES: [Intent; 4] = [Intent::Relative, Intent::Perceptual, Intent::Saturation, Intent::Absolute];
const RAW_ITEMS: [&str; 3] = ["Sensor data, full resolution: no camera processing (the default; Shift+R switches the look)", "Sensor data, half size (faster)", "Camera look: the camera's own processing, from its embedded JPEG (fastest)"];
const RAW_VALUES: [RawMode; 3] = [RawMode::Full, RawMode::Half, RawMode::Preview];
const WHEEL_ITEMS: [&str; 3] = ["Previous / next picture (Ctrl+wheel zooms)", "Zoom (Ctrl+wheel: previous / next)", "Nothing"];
const WHEEL_VALUES: [WheelAction; 3] = [WheelAction::Pages, WheelAction::Zoom, WheelAction::Off];
const ROTATE_ITEMS: [&str; 2] = ["Ask me every time (Save / Discard / Stay)", "Save automatically"];
const EDITOR_ITEMS: [&str; 3] = ["Pair file next to the picture, picture untouched (the factory choice)", "New file next to the picture (name_edit.jpg)", "Burn in: replace the picture (the original is backed up for 7 days)"];
const EDITOR_VALUES: [EditorSave; 3] = [EditorSave::Pair, EditorSave::NewFile, EditorSave::Burn];
const FORMAT_ITEMS: [&str; 8] = ["Same as the picture (JPEG stays JPEG, everything else becomes PNG)", "JPEG", "PNG", "WebP (lossless)", "BMP", "TIFF", "TGA", "QOI (lossless)"];
const FORMAT_VALUES: [EditorFormat; 8] = [EditorFormat::Same, EditorFormat::Jpeg, EditorFormat::Png, EditorFormat::Webp, EditorFormat::Bmp, EditorFormat::Tiff, EditorFormat::Tga, EditorFormat::Qoi];
const ROTATE_VALUES: [RotateSave; 2] = [RotateSave::Ask, RotateSave::Auto];
const LIGHT_ITEMS: [&str; 2] = ["From the viewer (a headlight that follows the camera)", "Fixed in the scene (the model turns under it)"];
const LIGHT_VALUES: [LightMode; 2] = [LightMode::Viewer, LightMode::World];
const PROJECTION_ITEMS: [&str; 2] = ["Perspective", "Orthographic"];
const UP_ITEMS: [&str; 3] = ["Automatic (what the file format says)", "Y is up", "Z is up"];
const UP_VALUES: [UpAxis; 3] = [UpAxis::Auto, UpAxis::Y, UpAxis::Z];
const TURN_ITEMS: [&str; 4] = ["0\u{00B0}", "90\u{00B0}", "180\u{00B0}", "270\u{00B0}"];

fn hdr_label(h: HdrOutput) -> &'static str {
    match h {
        HdrOutput::Auto => "Automatic: HDR when Windows has the screen in HDR (the default)",
        HdrOutput::Off => "Off: always the standard 8-bit output",
        HdrOutput::Float => "Test: the HDR kind of buffer on any screen (highlights still tone mapped)",
    }
}

fn key_rows(s: &Settings) -> Vec<String> {
    let km = keys::Keymap::new(&s.keys);
    let mut rows: Vec<String> = ACTIONS
        .iter()
        .map(|a| {
            let chords = km.chords_of(a.action);
            let keys = if chords.is_empty() { "(none)".to_string() } else { keys::format_chords(&chords) };
            format!("{}    —    {}", a.label, keys)
        })
        .collect();
    // The importer's own commands follow the viewer's in the same list (same `key.*` overrides).
    let ikm = ImporterKeymap::new(&s.keys);
    for a in IMPORTER_ACTIONS {
        let chords = ikm.chords_of(a.action);
        let keys = if chords.is_empty() { "(none)".to_string() } else { keys::format_chords(&chords) };
        rows.push(format!("{}    —    {}", a.label, keys));
    }
    rows
}

/// Which catalog (viewer or importer) a keyboard-list row belongs to, and its index in it.
enum KeyRow {
    Viewer(usize),
    Importer(usize),
}

fn key_row(sel: usize) -> Option<KeyRow> {
    if sel < ACTIONS.len() {
        Some(KeyRow::Viewer(sel))
    } else {
        IMPORTER_ACTIONS.get(sel - ACTIONS.len()).map(|_| KeyRow::Importer(sel - ACTIONS.len()))
    }
}

fn key_row_id(sel: usize) -> Option<&'static str> {
    match key_row(sel)? {
        KeyRow::Viewer(i) => Some(ACTIONS[i].id),
        KeyRow::Importer(i) => Some(IMPORTER_ACTIONS[i].id),
    }
}

fn key_row_chords(s: &Settings, sel: usize) -> Vec<keys::Chord> {
    match key_row(sel) {
        Some(KeyRow::Viewer(i)) => keys::Keymap::new(&s.keys).chords_of(ACTIONS[i].action),
        Some(KeyRow::Importer(i)) => ImporterKeymap::new(&s.keys).chords_of(IMPORTER_ACTIONS[i].action),
        None => Vec::new(),
    }
}

fn key_row_defaults(sel: usize) -> Vec<keys::Chord> {
    match key_row(sel) {
        Some(KeyRow::Viewer(i)) => keys::default_chords(&ACTIONS[i]),
        Some(KeyRow::Importer(i)) => keys::importer_default_chords(&IMPORTER_ACTIONS[i]),
        None => Vec::new(),
    }
}

fn external_rows(s: &Settings) -> Vec<String> {
    s.external.iter().map(|e| format!("{}    —    {}", e.name, e.command)).collect()
}

/// Read the colour page's choices into `s`.
fn colour_fields(form: &Form, s: &mut Settings) {
    s.icc = form.is_checked(C_ENABLE);
    s.icc_output = OUT_VALUES[form.combo_index(C_OUT).min(OUT_VALUES.len() - 1)];
    s.icc_output_file = form.text(C_OUT_FILE).trim().trim_matches('"').to_string();
    s.icc_untagged = UNT_VALUES[form.combo_index(C_UNT).min(UNT_VALUES.len() - 1)];
    s.icc_untagged_file = form.text(C_UNT_FILE).trim().trim_matches('"').to_string();
    s.cmyk = CMYK_VALUES[form.combo_index(P_CMYK).min(CMYK_VALUES.len() - 1)];
    s.cmyk_file = form.text(P_CMYK_FILE).trim().trim_matches('"').to_string();
    s.intent = INTENT_VALUES[form.combo_index(P_INTENT).min(INTENT_VALUES.len() - 1)];
    s.bpc = form.is_checked(P_BPC);
    s.hdr_output = HdrOutput::ALL[form.combo_index(C_HDR).min(HdrOutput::ALL.len() - 1)];
    s.raw_mode = RAW_VALUES[form.combo_index(P_RAW).min(RAW_VALUES.len() - 1)];
    s.raw_thumbs = form.is_checked(P_RAW_THUMBS);
}

/// Refresh the "In use" lines of the colour page and grey out the file boxes that don't apply.
fn colour_status(form: &Form, base: &Settings) {
    let mut s = base.clone();
    colour_fields(form, &mut s);
    for (status, file_box, browse, choice, file) in [(C_OUT_STATUS, C_OUT_FILE, C_OUT_BROWSE, s.icc_output, &s.icc_output_file), (C_UNT_STATUS, C_UNT_FILE, C_UNT_BROWSE, s.icc_untagged, &s.icc_untagged_file)] {
        let text = match crate::colour::resolve(choice, file, Some(form.hwnd)) {
            Ok(found) => format!("In use: {}", found.text),
            Err(e) => format!("Can't use this yet: {e}"),
        };
        form.set_text(status, &text);
        form.enable(file_box, choice == ProfileChoice::File);
        form.enable(browse, choice == ProfileChoice::File);
    }
    let text = match crate::colour::resolve_cmyk(s.cmyk, &s.cmyk_file) {
        Ok(found) => format!("In use: {}", found.text),
        Err(e) => format!("Can't use this yet: {e}"),
    };
    form.set_text(P_CMYK_STATUS, &text);
    form.enable(P_CMYK_FILE, s.cmyk == CmykChoice::File);
    form.enable(P_CMYK_BROWSE, s.cmyk == CmykChoice::File);
}

fn parse_degrees(text: &str, lo: f32, hi: f32, fallback: f32) -> f32 {
    text.trim().trim_end_matches('\u{00B0}').trim().replace(',', ".").parse::<f32>().ok().filter(|v| v.is_finite()).map(|v| v.clamp(lo, hi)).unwrap_or(fallback)
}

fn parse_percent(text: &str, lo: u32, hi: u32, fallback: u32) -> u32 {
    text.trim().trim_end_matches('%').trim().parse::<u32>().map(|v| v.clamp(lo, hi)).unwrap_or(fallback)
}

/// The categories down the left side: a heading, then the pages under it. The rows come closer together when
/// the screen is too low for the whole list at their usual size, so all 15 pages stay in reach.
fn sidebar(form: &Form, room: i32) {
    use nv_core::i18n::t;
    let icon = |svg: &str| nv_codecs::render_icon(svg, 40, 0x3B4558).map(|b| (40i32, b));
    // Four headings and one row per page, starting 4 px from the top.
    let (headings, pages) = (4, 15);
    let head = if room < 560 { 18 } else { 24 };
    let row = ((room - 4 - headings * head) / pages).clamp(20, 32);
    macro_rules! entry {
        ($y:expr, $id:expr, $key:expr, $file:literal, $sel:expr) => {{
            let ic = icon(include_str!(concat!("../icons/", $file)));
            form.side_tab($id, 8, $y, 176, row, t($key), ic.as_ref().map(|(p, b)| (*p, b.as_slice())), $sel);
        }};
    }
    let mut y = 4;
    let heading = |form: &Form, y: &mut i32, key: &str| {
        form.label(18, *y + (head - 16).max(0) / 2, 170, 16, &t(key).to_uppercase());
        *y += head;
    };
    heading(form, &mut y, "settings.cat_look");
    entry!(y, TAB_VIEWER, "settings.tab_viewer", "image.svg", true);
    y += row;
    entry!(y, more::TAB_SCREEN, "settings.tab_screen", "monitor.svg", false);
    y += row;
    entry!(y, TAB_COLOUR, "settings.tab_colour", "palette.svg", false);
    y += row;
    entry!(y, TAB_PRINT, "settings.tab_cmyk", "camera.svg", false);
    y += row;
    entry!(y, TAB_3D, "settings.tab_3d", "box.svg", false);
    y += row;
    heading(form, &mut y, "settings.cat_media");
    entry!(y, more::TAB_SNAP, "settings.tab_snapshot", "video.svg", false);
    y += row;
    entry!(y, more::TAB_TOOLS, "settings.tab_archives", "archive.svg", false);
    y += row;
    heading(form, &mut y, "settings.cat_edit");
    entry!(y, TAB_EDITOR, "settings.tab_editor", "wand.svg", false);
    y += row;
    entry!(y, TAB_UPSCALE, "settings.tab_upscale", "image.svg", false);
    y += row;
    entry!(y, more::TAB_IMPORT, "settings.tab_import", "download.svg", false);
    y += row;
    heading(form, &mut y, "settings.cat_system");
    entry!(y, TAB_TYPES, "settings.tab_types", "file-type.svg", false);
    y += row;
    entry!(y, TAB_EXTERNAL, "settings.tab_external", "app-window.svg", false);
    y += row;
    entry!(y, TAB_INPUT, "settings.tab_input", "mouse.svg", false);
    y += row;
    entry!(y, TAB_QUICK, "settings.tab_quick", "scan.svg", false);
    y += row;
    entry!(y, more::TAB_GENERAL, "settings.tab_general", "globe.svg", false);
}

/// Show the window. Returns the new settings if the user pressed OK.
pub fn edit(current: &Settings, vram: u64) -> Option<Settings> {
    let form = Form::new(&format!("NuViewer {} — {}", env!("CARGO_PKG_VERSION"), nv_core::i18n::t("settings.title")), 1070, 704).ok()?;
    let (width, height) = form.size();
    let c = current;

    // The sidebar: categories, each with a two-tone icon (Keyline Icons, MIT: see docs/third-party). Always visible.
    form.begin_page(0);
    sidebar(&form, height - 44);
    form.set_origin(196, 0); // the pages sit to the right of it
    // The pages scroll in a pane (with a scroll bar when one is longer than it, e.g. on a screen too low for the whole form).
    form.set_scroll_area(196, 0, width - 196, height - 44);
    more::build(&form, c);
    more::build_more(&form, c);

    // ---- page 1: Viewer ----
    form.begin_page(1);
    form.group(12, 52, 696, 158, "Picture");
    form.label(28, 78, 230, 20, "Background colour (hex RRGGBB):");
    form.edit(V_CANVAS, 262, 74, 100, 24, &format!("{:06X}", c.canvas));
    form.button(V_PICK, 372, 73, 90, 26, "Choose…", false);
    form.check(V_FIT_ENLARGE, 476, 74, 224, 22, "Fit also enlarges small pictures", c.fit_enlarge);
    form.check(V_FULLSCREEN, 28, 106, 660, 22, "Open pictures fullscreen (Alt+Enter or F11 switches)", c.start_fullscreen);
    form.check(V_DOCS, 28, 134, 660, 22, "List documents too (zip / cbz, docx / xlsx / pptx / odt, txt, Affinity): their preview, or a card with name and size", c.documents);
    form.label(28, 164, 150, 20, "Hold the left button:");
    form.combo(V_HOLD, 182, 160, 270, 160, &HOLD_ITEMS, HOLD_VALUES.iter().position(|h| *h == c.hold_zoom).unwrap_or(0));
    form.label(464, 164, 170, 20, "\"Small\" = up to (% of screen):");
    form.edit(V_SMALL, 640, 160, 56, 24, &c.small_pct.to_string());
    form.check(V_PAIRS, 28, 186, 660, 22, "RAW + JPG of one shot as one picture (the JPG stands for both; delete, move, copy and rename act on both)  (Shift+Q)", c.pair_group);
    form.group(12, 212, 696, 130, "Image sequences and playback");
    form.check(V_SEQ, 28, 238, 660, 22, "Fold numbered pictures (shot_0001.png, shot_0002.png …) into one gallery entry  (Q toggles)", c.sequences);
    form.label(28, 270, 200, 20, "A run needs at least (frames):");
    form.edit(V_SEQ_MIN, 232, 266, 56, 24, &c.sequence_min.to_string());
    form.label(320, 270, 270, 20, "Sequence playback (frames per second):");
    form.edit(V_FPS, 600, 266, 56, 24, &c.fps.to_string());
    form.check(V_CONTROLS, 28, 302, 660, 22, "Show the playback controls all the time (otherwise only near the bottom edge; C pins them)", c.controls_always);
    form.group(12, 352, 696, 58, "Loading");
    form.check(V_DISK, 28, 378, 660, 22, "Show the disk's read / write speed on screen all the time  (D; it always appears while a picture loads)", c.disk_monitor);
    form.group(12, 420, 696, 58, "3D models");
    form.check(V_MODEL_TEX, 28, 446, 660, 22, nv_text::t("settings.model_textures_hint"), c.model_textures);
    form.group(12, 488, 696, 128, "Controls, rotation and deleting");
    form.check(V_SIDEBAR, 28, 514, 660, 22, "Show the viewer controls when the pointer touches the left edge  (V keeps them open)", c.sidebar);
    form.label(28, 550, 250, 20, "A rotated picture, when I move on:");
    form.combo(V_ROTATE_SAVE, 280, 546, 300, 90, &ROTATE_ITEMS, ROTATE_VALUES.iter().position(|r| *r == c.rotate_save).unwrap_or(0));
    form.check(V_CONFIRM_DELETE, 28, 584, 660, 22, "Ask before a file goes to the Recycle Bin (NuViewer and NuGallery; Ctrl+Z puts it back either way)", c.confirm_delete);
    form.label(28, 626, 660, 40, "RAW and JPG of the same shot are never folded together: a sequence only ever contains files with the same extension.");
    form.group(12, 670, 696, 118, "GPU memory");
    form.label(28, 696, 238, 20, nv_text::t("settings.pic_cache"));
    form.edit(V_GPU_SOFT, 272, 692, 64, 24, &c.more.gpu_limit_mb.to_string());
    form.label(352, 696, 250, 20, nv_text::t("settings.compare_ceiling"));
    form.edit(V_GPU_HARD, 606, 692, 64, 24, &c.more.compare_gpu_limit_mb.to_string());
    form.label_id(V_GPU_INFO, 28, 724, 660, 36, "");
    form.label(28, 760, 660, 28, "Compare may go over the cache size up to its ceiling while a reference is pinned. 0 uses 40% (cache) and 80% (compare) of the graphics memory; both stay 256 MB below it.");
    if vram > 0 {
        let (soft, hard) = crate::gpu_limits(vram, c.more.gpu_limit_mb, c.more.compare_gpu_limit_mb);
        form.set_text(V_GPU_INFO, &nv_text::tf("settings.gpu_detected", &[&(vram / MB as u64), &(soft / MB), &(hard / MB)]));
    } else {
        form.set_text(V_GPU_INFO, &nv_text::tr("Graphics memory could not be detected here; the automatic values are used."));
    }
    form.group(12, 796, 696, 118, "NuGallery: keeping the folder up to date");
    form.check(V_WATCH, 28, 822, 660, 22, "Refresh the gallery by itself when files in its folder change (folder watcher)", c.more.watch_folder);
    form.label(28, 850, 660, 52, &match std::env::var("NUVIEWER_WATCH_STATE").unwrap_or_default().as_str() {
        "on" => nv_text::tr("NuGallery is watching the folder it has open now: a file added, renamed or deleted by another program appears by itself.").into_owned(),
        "unavailable" => nv_text::tr("NuGallery can't watch the folder it has open (a network share that does not report changes, or a drive that went away): it turned watching off quietly and F5 still reads the folder.").into_owned(),
        "off" => nv_text::tr("NuGallery is not watching the folder it has open now (watching is off, or it shows a collection or an archive).").into_owned(),
        _ => nv_text::tr("NuGallery, the gallery program, watches the folder it shows and reads it again when files change outside it. Nothing polls: Windows reports the change.").into_owned(),
    });

    // ---- page 6: Colour ----
    form.begin_page(6);
    form.group(12, 52, 696, 62, "Colour management");
    form.check(C_ENABLE, 28, 78, 660, 22, nv_text::t("settings.icc_hint"), c.icc);
    form.group(12, 124, 696, 186, "Output: the profile of what the pictures are shown on");
    form.label(28, 152, 110, 20, "Output profile:");
    form.combo(C_OUT, 140, 148, 420, 110, &OUT_ITEMS, OUT_VALUES.iter().position(|v| *v == c.icc_output).unwrap_or(0));
    form.edit(C_OUT_FILE, 28, 182, 566, 24, &c.icc_output_file);
    form.button(C_OUT_BROWSE, 602, 181, 94, 26, "Browse…", false);
    form.label_id(C_OUT_STATUS, 28, 214, 660, 36, "");
    form.label(28, 252, 660, 52, "For a calibrated or wide-gamut screen, or to work in a profile of your own (grading, graphics) instead of whatever Windows has. Every picture is converted from its own profile to this one, sRGB pictures included.");
    form.group(12, 320, 696, 186, "Pictures that carry no profile");
    form.label(28, 348, 380, 20, "A JPEG, PNG or WebP without a profile is:");
    form.combo(C_UNT, 28, 372, 420, 110, &UNT_ITEMS, UNT_VALUES.iter().position(|v| *v == c.icc_untagged).unwrap_or(0));
    form.edit(C_UNT_FILE, 28, 404, 566, 24, &c.icc_untagged_file);
    form.button(C_UNT_BROWSE, 602, 403, 94, 26, "Browse…", false);
    form.label_id(C_UNT_STATUS, 28, 436, 660, 36, "");
    form.label(28, 474, 660, 28, "A picture with its own profile always uses it. SVG and other renders are always sRGB. CMYK pictures and rendering intent: see the CMYK && RAW tab.");
    form.label(14, 514, 690, 40, "Rotated pictures that are saved, and the clipboard, stay sRGB. Thumbnails and the picture on screen follow the output profile. A changed profile reloads the open pictures when you press OK.");

    form.group(12, 556, 696, 102, "HDR screens (NuViewer's picture window)");
    form.label(28, 582, 100, 20, "HDR output:");
    let hdr_items: Vec<&str> = HdrOutput::ALL.iter().map(|h| hdr_label(*h)).collect();
    form.combo(C_HDR, 132, 578, 560, 90, &hdr_items, HdrOutput::ALL.iter().position(|h| *h == c.hdr_output).unwrap_or(0));
    form.label(28, 612, 660, 40, &crate::hdr_ui::screen_line(&nv_render::display::query(form.hwnd)));

    // ---- page 9: Space preview (NuQuick) ----
    form.begin_page(9);
    form.group(12, 52, 696, 250, "NuQuick: press Space in Explorer to see the picture");
    form.label(28, 80, 660, 56, "NuQuick sits in the background (about 2 MB, no CPU while idle). With Explorer or the desktop in front, Space shows the selected picture at once, without taking the focus: the arrow keys keep moving the selection and the preview follows. Space or Esc closes it, Enter opens it in NuViewer.");
    form.check(Q_RUN, 28, 150, 660, 22, "Run NuQuick now", crate::quick_agent::running());
    form.check(Q_STARTUP, 28, 182, 660, 22, "Start NuQuick when I sign in to Windows", crate::quick_agent::startup());
    form.label_id(Q_STATUS, 28, 214, 660, 40, "");
    form.label(28, 262, 660, 36, "Its icon is near the clock (maybe behind the little arrow); right-click it for Pause, Settings and Quit.");
    form.group(12, 312, 696, 150, "What it does and does not do");
    form.label(28, 338, 660, 116, "It shows JPEG, PNG, WebP, GIF (first frame), BMP, TIFF, AVIF, HEIC, JPEG XL, PSD, SVG and camera RAW files. PDF, documents, 3D models and archives are left to NuViewer on purpose: a slow guess would make Space feel slow. Space is only taken while the file list has the focus (typing a file name still works), and the keyboard hook exists only while Explorer or the desktop is in front, so games never see it.");

    // ---- page 8: NuEditor ----
    form.begin_page(8);
    form.group(12, 52, 696, 190, "Keeping edits when I leave NuEditor");
    form.label(28, 82, 660, 20, "Keep my edits as:");
    form.combo(ED_SAVE, 28, 106, 600, 110, &EDITOR_ITEMS, EDITOR_VALUES.iter().position(|v| *v == c.editor_save).unwrap_or(0));
    form.check(ED_ASK, 28, 144, 660, 22, nv_text::t("settings.editor_ask_hint"), c.editor_ask);
    form.label(28, 180, 660, 56, "A pair file (IMG.jpg.nuedit) holds the edits as plain text next to the picture: the picture is never touched, the edits can be changed or removed later, and NuEditor applies them when the picture is opened again. Ctrl+S inside NuEditor follows the same choice.");
    form.group(12, 252, 696, 252, "New files, and pictures that are rewritten");
    form.label(28, 280, 200, 20, "A new file is saved as:");
    form.combo(ED_FORMAT, 28, 304, 600, 110, &FORMAT_ITEMS, FORMAT_VALUES.iter().position(|v| *v == c.editor_format).unwrap_or(0));
    form.label(28, 342, 150, 20, "JPEG quality (1-100):");
    form.edit(ED_QUALITY, 180, 340, 60, 24, &c.editor_quality.to_string());
    form.label(268, 342, 200, 20, "Name of a copy: picture +");
    form.edit(ED_SUFFIX, 450, 340, 110, 24, &c.editor_suffix);
    form.check(ED_EXIF, 28, 376, 660, 22, "Keep the camera information (EXIF) in JPEGs that NuEditor writes", c.editor_exif);
    form.label(28, 410, 150, 20, "Watermark text:");
    form.edit(ED_WATERMARK, 180, 408, 380, 24, &c.editor_watermark);
    form.label(28, 440, 660, 56, "Quality, EXIF and the format apply to a new file and to a picture that is burned in (a burned-in JPEG stays a JPEG, a PNG stays a PNG). \"Export copy\" in the NuEditor panel starts from these and can also resize, reduce colours, aim at a file size, stamp the watermark text and remove a plain background.");
    form.check(ED_SHOW_PAIR, 12, 516, 696, 22, "NuViewer and NuGallery show a picture with its pair file (.nuedit) applied", c.editor_show_pair);
    form.group(12, 548, 696, 112, "Undo history and camera RAW files");
    form.label(28, 578, 300, 20, "Steps Ctrl+Z can go back (10-5000):");
    form.edit(ED_HISTORY, 330, 576, 70, 24, &c.editor_history.to_string());
    form.check(ED_RAW_SENSOR, 28, 612, 660, 22, nv_text::t("settings.raw_sensor_hint"), c.editor_raw_sensor);

    // ---- Upscale ----
    form.begin_page(PAGE_UPSCALE);
    form.group(12, 52, 696, 132, "Quick upscale (right-click menu of NuViewer, NuGallery and NuEditor)");
    form.label(28, 82, 220, 20, "How many times larger (2 or more):");
    form.edit(U_FACTOR, 260, 78, 70, 24, &nv_core::upscale::factor_text(c.upscale.factor));
    form.label(28, 118, 220, 20, "Filter:");
    let filters: Vec<&str> = nv_core::upscale::ALGOS.iter().map(|&a| nv_core::upscale::enlarge_label(a)).collect();
    form.combo(U_ALGO, 260, 114, 360, 160, &filters, nv_core::upscale::ALGOS.iter().position(|a| *a == c.upscale.algo).unwrap_or(0));
    form.label(28, 150, 660, 22, "Both sides are multiplied: 2 makes four times as many pixels. No AI model is used, so no new detail is invented.");
    form.group(12, 196, 696, 132, "What happens");
    form.label(28, 222, 660, 96, "The work goes to NuTasks and runs in the background: you can keep working or close the other programs. Its icon near the clock shows the progress; a click opens the list with Pause and Cancel, and Windows tells you when a batch is finished. The copy is written next to the picture as name_x2 and never over a file that exists. JPEG, WebP, BMP, TIFF and TGA keep their format; other pictures become PNG. An animation gives its first frame.");
    form.group(12, 340, 696, 190, "Upscale by model (right-click menu, Ctrl+Alt+M)");
    let engine_line = match nv_core::ai_upscale::Engine::find() {
        Ok(e) => {
            let have = nv_core::ai_upscale::MODELS.iter().filter(|m| e.has(m)).count();
            format!("The AI engine is installed, with {have} of {} models.", nv_core::ai_upscale::MODELS.len())
        }
        Err(_) => "The AI engine is not installed (no \"upscale\" folder next to the programs). Quick upscale works without it.".to_string(),
    };
    form.label(28, 366, 660, 22, &engine_line);
    form.label(28, 394, 660, 128, "A window compares a part of the picture before and after, then sends every chosen picture to NuTasks. The AI runs on the graphics card (it needs a Vulkan driver) and is much slower than a filter: a weak card may need minutes for one picture, or run out of memory. It invents detail that was never in the picture, and small text often comes out wrong, so look at the preview first. The engine and the models are other people's work: their licences are in the upscale folder (Remacri may not be used commercially).");

    // ---- page 7: CMYK & RAW ----
    form.begin_page(7);
    form.group(12, 52, 696, 226, "CMYK pictures (JPEG, TIFF, PSD / PSB, JPEG 2000)");
    form.label(28, 80, 660, 20, "A CMYK picture without a profile of its own is read as:");
    form.combo(P_CMYK, 28, 104, 480, 110, &CMYK_ITEMS, CMYK_VALUES.iter().position(|v| *v == c.cmyk).unwrap_or(0));
    form.edit(P_CMYK_FILE, 28, 136, 566, 24, &c.cmyk_file);
    form.button(P_CMYK_BROWSE, 602, 135, 94, 26, "Browse…", false);
    form.label_id(P_CMYK_STATUS, 28, 168, 660, 36, "");
    form.label(28, 206, 660, 66, "A picture with its own profile always uses it. When a profile has to be assumed the viewer says so (a message when the picture opens, and a line in the info panel). Decoders hand the four inks over untouched; the colour engine converts them once, through the profile.");
    form.group(12, 288, 696, 150, "Rendering intent and black point compensation (every profile conversion)");
    form.label(28, 316, 150, 20, "Rendering intent:");
    form.combo(P_INTENT, 180, 312, 440, 110, &INTENT_ITEMS, INTENT_VALUES.iter().position(|v| *v == c.intent).unwrap_or(0));
    form.check(P_BPC, 28, 346, 660, 22, "Black point compensation (relative colorimetric, CMYK pictures)", c.bpc);
    form.label(28, 376, 660, 56, "The default is what ColorSync does. Perceptual and saturation already map the black of the profile; absolute colorimetric shows the paper's own white. PDF pages are drawn by Windows and are not converted by this program.");
    form.group(12, 448, 696, 150, "Camera RAW");
    form.label(28, 476, 200, 20, "Show RAW files as:");
    form.combo(P_RAW, 28, 500, 600, 110, &RAW_ITEMS, RAW_VALUES.iter().position(|v| *v == c.raw_mode).unwrap_or(0));
    form.check(P_RAW_THUMBS, 28, 532, 660, 22, "Develop the gallery thumbnails from the sensor data too (slow: whole files are read)", c.raw_thumbs);
    form.label(28, 562, 660, 32, "Development uses only what the camera wrote: black and white level, as-shot white balance, colour matrix. No automatic exposure, no tone curve.");

    // ---- page 5: 3D ----
    form.begin_page(5);
    form.group(12, 52, 696, 150, "Shading and effects");
    form.label(28, 80, 80, 20, "Shading:");
    form.combo(D_SHADING, 110, 76, 300, 160, &Shading::ALL.map(|m| m.label()), Shading::ALL.iter().position(|m| *m == c.model.shading).unwrap_or(0));
    form.check(D_TEXTURE, 28, 110, 320, 22, "Texture  (T)", c.model.texture);
    form.check(D_NORMAL, 360, 110, 320, 22, "Normal map  (N)", c.model.normal_map);
    form.check(D_WIRE, 28, 136, 320, 22, "Wireframe  (W)", c.model.wireframe);
    form.check(D_SHADOW, 360, 136, 320, 22, "Shadow on the floor  (Shift+S)", c.model.shadow);
    form.label(28, 164, 660, 34, "Shift+T steps through the shadings. A texture or normal map only shows if the model brings one (OBJ + MTL, glTF / GLB, PLY).");
    form.group(12, 212, 696, 160, "Light");
    form.label(28, 240, 60, 20, "Light:");
    form.combo(D_LIGHT, 90, 236, 400, 90, &LIGHT_ITEMS, LIGHT_VALUES.iter().position(|l| *l == c.model.light).unwrap_or(0));
    form.label(28, 272, 250, 20, "Angle to the right (-180 to 180):");
    form.edit(D_AZ, 280, 268, 70, 24, &format!("{}", c.model.light_az));
    form.label(380, 272, 220, 20, "Height above the horizon (-90 to 90):");
    form.edit(D_EL, 610, 268, 70, 24, &format!("{}", c.model.light_el));
    form.label(28, 304, 660, 60, "0 and 0 from the viewer shines straight at the model. A shadow needs the light above the horizon (height over about 15).");
    form.group(12, 382, 696, 180, "Camera and axes");
    form.label(28, 410, 80, 20, "Projection:");
    form.combo(D_PROJECTION, 110, 406, 200, 90, &PROJECTION_ITEMS, if c.model.ortho { 1 } else { 0 });
    form.label(340, 410, 70, 20, "Up axis:");
    form.combo(D_UP, 414, 406, 270, 90, &UP_ITEMS, UP_VALUES.iter().position(|u| *u == c.model.up).unwrap_or(0));
    form.label(28, 446, 660, 20, "Turn the model about its axes (for models that arrive face-down or lying on a side):");
    form.label(28, 480, 30, 20, "X:");
    form.combo(D_TURN_X, 56, 476, 90, 120, &TURN_ITEMS, c.model.turns[0] as usize % 4);
    form.label(180, 480, 30, 20, "Y:");
    form.combo(D_TURN_Y, 208, 476, 90, 120, &TURN_ITEMS, c.model.turns[1] as usize % 4);
    form.label(332, 480, 30, 20, "Z:");
    form.combo(D_TURN_Z, 360, 476, 90, 120, &TURN_ITEMS, c.model.turns[2] as usize % 4);
    form.button(D_RESET, 548, 475, 140, 26, "Reset 3D settings", false);
    form.label(28, 502, 660, 62, "While looking at a model, X / Y / Z turn it 90\u{00B0} about that axis (Shift = the other way) and U swaps the up axis; remembered for all models. Shift+A starts the turntable (the speed button on the playback bar multiplies the speed below). Bones need a rigged glTF / GLB / VRM.");
    form.group(12, 566, 696, 92, "Outline, support, skeleton, turntable");
    form.check(D_OUTLINE, 28, 590, 210, 22, "Outline  (Shift+O)", c.model.outline);
    form.check(D_SILHOUETTE, 244, 590, 210, 22, "Silhouette  (Shift+V)", c.model.silhouette);
    form.check(D_SUPPORT, 460, 590, 236, 22, "Support preview  (Shift+U)", c.model.support);
    form.check(D_BONES, 28, 618, 210, 22, "Bones  (Shift+W)", c.model.bones);
    form.check(D_BONE_NAMES, 244, 618, 210, 22, "Bone names  (Shift+N)", c.model.bone_names);
    form.label(460, 622, 176, 20, "Turntable, degrees a second:");
    form.edit(D_TURN_DPS, 640, 618, 46, 24, &format!("{}", c.model.turntable_dps));

    // ---- page 2: file types ----
    form.begin_page(2);
    form.label(14, 56, 680, 34, "Tick the formats Windows should offer to open with NuViewer. Windows only lets you confirm the default yourself: \"Apply\" registers the ticked formats and opens Settings > Default apps.");
    let registered = nv_win::registry::registered_exts(&nv_win::registry::Layout::real());
    let picked = if registered.is_empty() { nv_win::assoc::default_picks() } else { nv_win::assoc::picked_for(&registered) };
    let bottom = nv_win::assoc::build_checklist(&form, 12, 96, 696, &picked);
    // On the same row as OK / Cancel: the list of formats has grown, there is no room under it.
    let row = bottom - 2;
    form.button(nv_win::assoc::ID_SELECT_ALL, 12, row, 96, 26, "Select all", false);
    form.button(nv_win::assoc::ID_SELECT_NONE, 116, row, 96, 26, "Select none", false);
    form.button(T_APPLY, 224, row, 156, 26, "Apply file types", false);

    // ---- page 3: external programs ----
    form.begin_page(3);
    form.label(14, 56, 680, 34, "Programs the current picture can be sent to. They appear in the right-click menu under \"Open with\". In the command, {file} stands for the picture's path.");
    form.list(E_LIST, 12, 96, 696, 170);
    form.label(14, 280, 80, 20, "Name:");
    form.edit(E_NAME, 100, 276, 240, 24, "");
    form.label(14, 312, 80, 20, "Command:");
    form.edit(E_COMMAND, 100, 308, 520, 24, "");
    form.button(E_BROWSE, 628, 307, 80, 26, "Browse…", false);
    form.button(E_ADD, 100, 344, 90, 28, "Add", false);
    form.button(E_UPDATE, 198, 344, 90, 28, "Update", false);
    form.button(E_REMOVE, 296, 344, 90, 28, "Remove", false);
    form.label(14, 384, 690, 60, "Example:  \"C:\\Program Files\\Adobe\\Adobe Photoshop\\Photoshop.exe\" \"{file}\"");

    // ---- page 4: mouse and keyboard ----
    form.begin_page(4);
    form.group(12, 52, 696, 120, "Mouse");
    form.label(28, 78, 120, 20, "Mouse wheel:");
    form.combo(M_WHEEL, 132, 74, 330, 120, &WHEEL_ITEMS, WHEEL_VALUES.iter().position(|w| *w == c.wheel).unwrap_or(0));
    form.check(M_TOPBAR, 28, 106, 660, 22, "Show the info bar when the pointer touches the top edge", c.top_bar);
    form.check(M_TASKBAR, 28, 132, 660, 22, "Show the Windows taskbar when the pointer touches the bottom edge (fullscreen)", c.taskbar_edge);
    form.group(12, 182, 696, 360, "Keyboard shortcuts");
    form.list(K_LIST, 24, 206, 672, 250);
    form.label(24, 466, 150, 20, "Keys for the selected action:");
    form.edit(K_EDIT, 200, 462, 300, 24, "");
    form.button(K_SET, 508, 461, 60, 26, "Set", false);
    form.button(K_RESET, 574, 461, 60, 26, "Reset", false);
    form.button(K_RESET_ALL, 640, 461, 56, 26, "All", false);
    form.label(24, 494, 672, 40, "Separate several keys with commas (Right, Space). Modifiers: Ctrl+  Shift+  Alt+ (Ctrl+Shift+C). Leave it empty to unbind.");
    form.group(12, 548, 696, 108, "Order, film strip and read mode");
    form.label(28, 576, 120, 20, "Sort pictures by:");
    form.combo(M_SORT, 140, 572, 250, 120, &SORT_ITEMS, nv_core::SortKey::ALL.iter().position(|k| *k == c.sort).unwrap_or(0));
    form.check(M_SORT_DESC, 404, 574, 290, 22, "Descending (newest / largest / Z first)", c.sort_desc);
    form.check(M_STRIP, 28, 602, 660, 22, "Film strip when the pointer touches the right edge  (L keeps it open)", c.film_strip);
    form.label(28, 630, 270, 20, "Read mode (B): first pair starts at page:");
    form.edit(M_READ_START, 300, 626, 50, 24, &c.read_start.to_string());
    form.check(M_READ_RTL, 372, 628, 320, 22, "Right to left (manga): first page on the right", c.read_rtl);

    // Buttons (always visible), kept in the bottom right corner of whatever width the screen left.
    form.begin_page(0);
    form.button(ID_OK, width - 394, height - 38, 84, 28, nv_core::i18n::t("settings.ok"), true);
    form.button(ID_CANCEL, width - 302, height - 38, 80, 28, nv_core::i18n::t("settings.cancel"), false);
    form.show_page(1);

    let mut cur = c.clone();
    form.list_set(E_LIST, &external_rows(&cur), None);
    form.list_set(K_LIST, &key_rows(&cur), None);
    let mut result: Option<Settings> = None;

    form.run(&mut |form, id| {
        if nv_win::assoc::handle_select(form, id) {
            return false;
        }
        match id {
            TAB_VIEWER => form.show_page(1),
            TAB_COLOUR => {
                colour_status(form, &cur);
                form.show_page(6);
            }
            x if x == C_OUT | SELECTION_CHANGED || x == C_UNT | SELECTION_CHANGED => colour_status(form, &cur),
            C_OUT_BROWSE | C_UNT_BROWSE => {
                let file_box = if id == C_OUT_BROWSE { C_OUT_FILE } else { C_UNT_FILE };
                let current = form.text(file_box);
                if let Some(p) = nv_win::shell::pick_profile(form.hwnd, Some(std::path::Path::new(current.trim()))) {
                    form.set_text(file_box, &p.display().to_string());
                    colour_status(form, &cur);
                }
            }
            TAB_PRINT => {
                colour_status(form, &cur);
                form.show_page(7);
            }
            x if x == P_CMYK | SELECTION_CHANGED => colour_status(form, &cur),
            P_CMYK_BROWSE => {
                let current = form.text(P_CMYK_FILE);
                if let Some(p) = nv_win::shell::pick_profile(form.hwnd, Some(std::path::Path::new(current.trim()))) {
                    form.set_text(P_CMYK_FILE, &p.display().to_string());
                    colour_status(form, &cur);
                }
            }
            TAB_3D => form.show_page(5),
            D_RESET => {
                let m = nv_codecs::model::ModelStyle::default();
                form.combo_set(D_SHADING, Shading::ALL.iter().position(|x| *x == m.shading).unwrap_or(0));
                form.set_checked(D_TEXTURE, m.texture);
                form.set_checked(D_NORMAL, m.normal_map);
                form.set_checked(D_WIRE, m.wireframe);
                form.set_checked(D_SHADOW, m.shadow);
                form.set_checked(D_OUTLINE, m.outline);
                form.set_checked(D_SILHOUETTE, m.silhouette);
                form.set_checked(D_SUPPORT, m.support);
                form.set_checked(D_BONES, m.bones);
                form.set_checked(D_BONE_NAMES, m.bone_names);
                form.set_text(D_TURN_DPS, &format!("{}", m.turntable_dps));
                form.combo_set(D_LIGHT, 0);
                form.set_text(D_AZ, &format!("{}", m.light_az));
                form.set_text(D_EL, &format!("{}", m.light_el));
                form.combo_set(D_PROJECTION, 0);
                form.combo_set(D_UP, 0);
                form.combo_set(D_TURN_X, 0);
                form.combo_set(D_TURN_Y, 0);
                form.combo_set(D_TURN_Z, 0);
            }
            TAB_TYPES => form.show_page(2),
            more::TAB_SCREEN => form.show_page(more::PAGE_SCREEN),
            more::TAB_TOOLS => form.show_page(more::PAGE_TOOLS),
            more::TAB_SNAP => form.show_page(more::PAGE_SNAP),
            more::TAB_IMPORT => form.show_page(more::PAGE_IMPORT),
            more::TAB_GENERAL => form.show_page(more::PAGE_GENERAL),
            x if more::click_more(form, x) => {}
            x if more::click(form, x, &cur) => {}
            TAB_EXTERNAL => form.show_page(3),
            TAB_INPUT => form.show_page(4),
            TAB_EDITOR => form.show_page(8),
            TAB_UPSCALE => form.show_page(PAGE_UPSCALE),
            TAB_QUICK => {
                form.set_text(Q_STATUS, &crate::quick_agent::status());
                form.show_page(9);
            }
            x if x == Q_RUN || x == Q_STARTUP => form.set_text(Q_STATUS, &crate::quick_agent::status_after(form.is_checked(Q_RUN), form.is_checked(Q_STARTUP))),
            V_PICK => {
                let now = u32::from_str_radix(form.text(V_CANVAS).trim().trim_start_matches('#'), 16).unwrap_or(cur.canvas);
                if let Some(c) = nv_win::shell::pick_color(form.hwnd, now) {
                    form.set_text(V_CANVAS, &format!("{c:06X}"));
                }
            }
            T_APPLY => {
                let exe = std::env::current_exe().unwrap_or_default();
                let (text, open) = nv_win::assoc::apply_and_report(&exe, &nv_win::assoc::exts_of(&nv_win::assoc::read_picks(form)));
                nv_win::shell::message(&text);
                if open {
                    nv_win::assoc::open_default_apps_settings();
                }
            }
            x if x == E_LIST | SELECTION_CHANGED => {
                if let Some(i) = form.list_index(E_LIST).and_then(|i| cur.external.get(i)) {
                    form.set_text(E_NAME, &i.name);
                    form.set_text(E_COMMAND, &i.command);
                }
            }
            E_BROWSE => {
                if let Some(p) = nv_win::shell::pick_program(form.hwnd) {
                    form.set_text(E_COMMAND, &format!("\"{}\" \"{{file}}\"", p.display()));
                    if form.text(E_NAME).trim().is_empty() {
                        form.set_text(E_NAME, &p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default());
                    }
                }
            }
            E_ADD | E_UPDATE => {
                let (name, command) = (form.text(E_NAME).trim().to_string(), form.text(E_COMMAND).trim().to_string());
                if name.is_empty() || command.is_empty() {
                    nv_win::shell::message("Give the program a name and a command.");
                } else if id == E_UPDATE {
                    match form.list_index(E_LIST) {
                        Some(i) if i < cur.external.len() => {
                            cur.external[i] = External { name, command };
                            form.list_set(E_LIST, &external_rows(&cur), Some(i));
                        }
                        _ => nv_win::shell::message("Select the entry to update in the list first."),
                    }
                } else {
                    cur.external.push(External { name, command });
                    form.list_set(E_LIST, &external_rows(&cur), Some(cur.external.len() - 1));
                }
            }
            E_REMOVE => {
                if let Some(i) = form.list_index(E_LIST).filter(|&i| i < cur.external.len()) {
                    cur.external.remove(i);
                    form.list_set(E_LIST, &external_rows(&cur), None);
                    form.set_text(E_NAME, "");
                    form.set_text(E_COMMAND, "");
                }
            }
            x if x == K_LIST | SELECTION_CHANGED => {
                if let Some(i) = form.list_index(K_LIST) {
                    form.set_text(K_EDIT, &keys::format_chords(&key_row_chords(&cur, i)));
                }
            }
            K_SET => {
                let Some(sel) = form.list_index(K_LIST).filter(|&i| key_row(i).is_some()) else {
                    nv_win::shell::message("Select an action in the list first.");
                    return false;
                };
                let id = key_row_id(sel).expect("a selected row has an id");
                match keys::parse_chords(&form.text(K_EDIT)) {
                    Err(e) => nv_win::shell::message(&format!("Can't use that: {e}.")),
                    Ok(chords) => {
                        // A key can only do one thing in its program: refuse if another action
                        // of the same catalog already owns it.
                        let mut without = cur.keys.clone();
                        without.insert(id.to_string(), String::new());
                        let clash = match key_row(sel) {
                            Some(KeyRow::Viewer(_)) => {
                                let km = keys::Keymap::new(&without);
                                chords.iter().find_map(|ch| km.lookup(ch.vk, ch.ctrl, ch.shift, ch.alt).map(|other| (ch.format(), keys::info(other).label)))
                            }
                            Some(KeyRow::Importer(_)) => {
                                let km = ImporterKeymap::new(&without);
                                chords.iter().find_map(|ch| km.lookup(ch.vk, ch.ctrl, ch.shift, ch.alt).map(|other| (ch.format(), keys::importer_info(other).label)))
                            }
                            None => None,
                        };
                        if let Some((k, other)) = clash {
                            nv_win::shell::message(&format!("{k} is already used for \"{other}\". Change that one first."));
                        } else {
                            let text = keys::format_chords(&chords);
                            if chords == key_row_defaults(sel) {
                                cur.keys.remove(id);
                            } else {
                                cur.keys.insert(id.to_string(), text);
                            }
                            form.list_set(K_LIST, &key_rows(&cur), Some(sel));
                        }
                    }
                }
            }
            K_RESET | K_RESET_ALL => {
                let sel = form.list_index(K_LIST);
                if id == K_RESET_ALL {
                    cur.keys.clear();
                } else if let Some(i) = sel {
                    if let Some(rid) = key_row_id(i) {
                        cur.keys.remove(rid);
                    }
                }
                form.list_set(K_LIST, &key_rows(&cur), sel);
                if let Some(i) = sel {
                    form.set_text(K_EDIT, &keys::format_chords(&key_row_chords(&cur, i)));
                }
            }
            ID_OK => {
                let mut s = cur.clone();
                s.canvas = u32::from_str_radix(form.text(V_CANVAS).trim().trim_start_matches('#'), 16).map(|v| v & 0xFF_FFFF).unwrap_or(cur.canvas);
                s.start_fullscreen = form.is_checked(V_FULLSCREEN);
                s.confirm_delete = form.is_checked(V_CONFIRM_DELETE);
                colour_fields(form, &mut s);
                if s.icc {
                    if let Err(e) = crate::colour::check(&s, Some(form.hwnd)) {
                        nv_win::shell::message(&format!("{e}\n\nChoose another profile on the Colour or the CMYK && RAW tab."));
                        form.show_page(if e.contains("CMYK") { 7 } else { 6 });
                        colour_status(form, &cur);
                        return false;
                    }
                }
                s.hold_zoom = HOLD_VALUES[form.combo_index(V_HOLD).min(HOLD_VALUES.len() - 1)];
                s.small_pct = parse_percent(&form.text(V_SMALL), 5, 100, cur.small_pct);
                s.sequences = form.is_checked(V_SEQ);
                s.sequence_min = parse_percent(&form.text(V_SEQ_MIN), 2, 10_000, cur.sequence_min);
                s.fps = parse_percent(&form.text(V_FPS), 1, 240, cur.fps);
                s.controls_always = form.is_checked(V_CONTROLS);
                s.disk_monitor = form.is_checked(V_DISK);
                s.model_textures = form.is_checked(V_MODEL_TEX);
                s.documents = form.is_checked(V_DOCS);
                s.pair_group = form.is_checked(V_PAIRS);
                s.wheel = WHEEL_VALUES[form.combo_index(M_WHEEL).min(WHEEL_VALUES.len() - 1)];
                s.sidebar = form.is_checked(V_SIDEBAR);
                s.fit_enlarge = form.is_checked(V_FIT_ENLARGE);
                // A factor that can't be used must not be turned into another one without a word.
                let Some(factor) = nv_core::upscale::parse_factor(&form.text(U_FACTOR)) else {
                    nv_win::shell::message("Quick upscale: type a number of times that is 2 or more (for example 2, 2.5 or 4).");
                    form.show_page(PAGE_UPSCALE);
                    return false;
                };
                s.upscale.factor = factor;
                s.upscale.algo = nv_core::upscale::ALGOS[form.combo_index(U_ALGO).min(nv_core::upscale::ALGOS.len() - 1)];
                s.editor_save = EDITOR_VALUES[form.combo_index(ED_SAVE).min(EDITOR_VALUES.len() - 1)];
                s.editor_ask = form.is_checked(ED_ASK);
                s.editor_format = FORMAT_VALUES[form.combo_index(ED_FORMAT).min(FORMAT_VALUES.len() - 1)];
                s.editor_quality = parse_percent(&form.text(ED_QUALITY), 1, 100, cur.editor_quality as u32) as u8;
                s.editor_suffix = form.text(ED_SUFFIX).chars().filter(|c| !r#"\/:*?"<>|"#.contains(*c)).take(32).collect();
                s.editor_exif = form.is_checked(ED_EXIF);
                s.editor_show_pair = form.is_checked(ED_SHOW_PAIR);
                s.editor_history = parse_percent(&form.text(ED_HISTORY), 10, 5000, cur.editor_history);
                s.editor_raw_sensor = form.is_checked(ED_RAW_SENSOR);
                if let Err(e) = crate::quick_agent::apply(form.is_checked(Q_RUN), form.is_checked(Q_STARTUP)) {
                    nv_win::shell::message(&e);
                    form.show_page(9);
                    return false;
                }
                s.editor_watermark = form.text(ED_WATERMARK).chars().take(120).collect();
                s.rotate_save = ROTATE_VALUES[form.combo_index(V_ROTATE_SAVE).min(ROTATE_VALUES.len() - 1)];
                s.model.shading = Shading::ALL[form.combo_index(D_SHADING).min(Shading::ALL.len() - 1)];
                s.model.texture = form.is_checked(D_TEXTURE);
                s.model.normal_map = form.is_checked(D_NORMAL);
                s.model.wireframe = form.is_checked(D_WIRE);
                s.model.shadow = form.is_checked(D_SHADOW);
                s.model.outline = form.is_checked(D_OUTLINE);
                s.model.silhouette = form.is_checked(D_SILHOUETTE);
                s.model.support = form.is_checked(D_SUPPORT);
                s.model.bones = form.is_checked(D_BONES);
                s.model.bone_names = form.is_checked(D_BONE_NAMES);
                s.model.turntable_dps = parse_degrees(&form.text(D_TURN_DPS), 1.0, 360.0, cur.model.turntable_dps);
                s.model.light = LIGHT_VALUES[form.combo_index(D_LIGHT).min(LIGHT_VALUES.len() - 1)];
                s.model.light_az = parse_degrees(&form.text(D_AZ), -180.0, 180.0, cur.model.light_az);
                s.model.light_el = parse_degrees(&form.text(D_EL), -90.0, 90.0, cur.model.light_el);
                s.model.ortho = form.combo_index(D_PROJECTION) == 1;
                s.model.up = UP_VALUES[form.combo_index(D_UP).min(UP_VALUES.len() - 1)];
                s.model.turns = [form.combo_index(D_TURN_X).min(3) as u8, form.combo_index(D_TURN_Y).min(3) as u8, form.combo_index(D_TURN_Z).min(3) as u8];
                s.top_bar = form.is_checked(M_TOPBAR);
                s.taskbar_edge = form.is_checked(M_TASKBAR);
                s.sort = nv_core::SortKey::ALL[form.combo_index(M_SORT).min(nv_core::SortKey::ALL.len() - 1)];
                s.sort_desc = form.is_checked(M_SORT_DESC);
                s.film_strip = form.is_checked(M_STRIP);
                s.read_start = parse_percent(&form.text(M_READ_START), 1, 9999, cur.read_start);
                s.read_rtl = form.is_checked(M_READ_RTL);
                s.more.gpu_limit_mb = form.text(V_GPU_SOFT).trim().parse::<u32>().unwrap_or(0).min(1_000_000);
                s.more.compare_gpu_limit_mb = form.text(V_GPU_HARD).trim().parse::<u32>().unwrap_or(0).min(1_000_000);
                s.more.watch_folder = form.is_checked(V_WATCH);
                if vram > 0 {
                    let over = |mb: u32| mb > 0 && mb as u64 * MB as u64 * 100 > vram * 90;
                    if (over(s.more.gpu_limit_mb) || over(s.more.compare_gpu_limit_mb))
                        && !nv_win::shell::confirm(form.hwnd, "A GPU memory limit above 90% of the graphics card's memory can make Windows page pictures to system RAM (very slow) or fail to allocate. Keep it anyway?")
                    {
                        form.show_page(1);
                        return false;
                    }
                }
                more::read(form, &mut s);
                more::read_more(form, &mut s);
                result = Some(s);
                return true;
            }
            ID_CANCEL => return true,
            _ => {}
        }
        false
    });
    result
}

impl App {
    /// Open the Settings window and apply what the user chose.
    pub fn open_settings(&mut self) {
        nv_win::set_cursor_hidden(false);
        // The window shows what the file has now: another program may have set something since this one started.
        let opened = Settings::load();
        if let Some(s) = edit(&opened, self.renderer.video_memory()) {
            self.apply_settings(&opened, s);
        }
    }

    /// What was changed between `before` and `after` goes into the settings file; what the file then holds becomes the
    /// active settings, with everything that depends on them brought up to date.
    pub fn apply_settings(&mut self, before: &Settings, after: Settings) {
        // A file that can't be written or read still leaves the choice in force for this run.
        let (s, save_error) = match Settings::save_changes(before, &after) {
            Ok(now) => (now, None),
            Err(e) => (self.settings.with_changes(before, &after), Some(e)),
        };
        nv_core::skin::set(&s.skin);
        let sequences_changed = s.sequences != self.settings.sequences || s.sequence_min != self.settings.sequence_min;
        self.keymap = Keymap::new(&s.keys);
        CANVAS.store(s.canvas, Ordering::Relaxed);
        let colour_key = |s: &Settings| (s.icc, s.icc_output, s.icc_output_file.clone(), s.icc_untagged, s.icc_untagged_file.clone(), s.cmyk, s.cmyk_file.clone(), s.intent, s.bpc, s.raw_mode, s.raw_thumbs, s.editor_show_pair);
        let colour_changed = colour_key(&s) != colour_key(&self.settings);
        let colour_error = crate::colour::apply(&s, Some(self.hwnd)).err();
        let textures_changed = s.model_textures != self.settings.model_textures;
        let documents_changed = s.documents != self.settings.documents || s.pair_group != self.settings.pair_group;
        nv_core::folder::set_include_documents(s.documents);
        nv_core::rawpair::set_group(s.pair_group);
        nv_codecs::set_model_textures(s.model_textures);
        self.fps = s.fps;
        let order_changed = s.sort != self.settings.sort || s.sort_desc != self.settings.sort_desc;
        self.settings = s;
        self.apply_gpu_limits();
        self.trim_gpu_budget();
        if order_changed {
            // Shuffle (if it is on) stays on; the sort underneath it changes.
            let shuffle = self.folder.order.shuffle;
            self.apply_order(nv_core::Order { key: self.settings.sort, descending: self.settings.sort_desc, shuffle });
        }
        if !self.settings.film_strip {
            self.strip.hover = false;
        }
        self.sync_loading();
        if textures_changed || colour_changed {
            self.reload_models();
            if colour_changed && self.mode == Mode::Gallery {
                self.request_thumbs();
            }
        }
        if let Some(e) = colour_error {
            self.toast(crate::hud::failure(8001, nv_text::tf("toast.colour_not_applied", &[&e])));
        }
        if let Some(e) = save_error {
            self.toast(crate::hud::failure(7007, nv_text::tf("toast.settings_not_saved", &[&e])));
        }
        if !self.settings.top_bar {
            self.top_bar = false;
        }
        if !self.settings.sidebar {
            self.sidebar.hover = false;
        }
        FIT_ENLARGE.store(self.settings.fit_enlarge, Ordering::Relaxed);
        self.apply_hdr_setting();
        invalidate(self.hwnd);
        if documents_changed {
            // Another set of files belongs in the list: list the folder again, staying on the same picture.
            if let Some(cur) = self.folder.current().cloned() {
                let order = self.folder.order;
                if let Ok(list) = FolderList::open_with(&cur, order) {
                    let gallery = self.mode == Mode::Gallery;
                    self.replace_folder(list);
                    if gallery {
                        self.enter_gallery();
                    }
                }
            }
        }
        if sequences_changed {
            self.rebuild_items();
            if self.mode == Mode::Gallery {
                self.request_thumbs();
            }
        }
        invalidate(self.hwnd);
    }
}
