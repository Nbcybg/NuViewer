//! File-type chooser: which image formats should Windows offer to open with NuViewer?
//! Shared by `nuviewer.exe --associate` and the installer. The check boxes only decide what NuViewer *registers*
//! (see `registry`): Windows 10/11 won't let a program make itself the default, so after applying we report which types
//! already open with NuViewer and send the user to Settings > Default apps for the rest.

use crate::registry::{self, Layout, PROG_ID};
use crate::ui::{Form, ID_CANCEL, ID_OK};

/// One line in the chooser: a format (or family of formats) and the extensions it covers (lowercase, no dot).
pub struct Format {
    /// The complete name, as it always was: a tooltip shows it with all the extensions.
    pub name: &'static str,
    /// The name in the table, short enough for its column: the same as `name` when nothing had to be left out.
    pub short: &'static str,
    pub exts: &'static [&'static str],
    /// Ticked by default in a first-time install (formats other programs usually own are left unticked).
    pub default_on: bool,
}

const fn f(name: &'static str, exts: &'static [&'static str], default_on: bool) -> Format {
    Format { name, short: name, exts, default_on }
}

/// A format whose table name is short and whose tooltip keeps the long one.
const fn fs(name: &'static str, short: &'static str, exts: &'static [&'static str], default_on: bool) -> Format {
    Format { name, short, exts, default_on }
}

/// Everything in `PICTURES` first, then the camera RAW families (`FORMATS[PICTURES..]`).
pub const FORMATS: &[Format] = &[
    f("JPEG", &["jpg", "jpeg", "jpe", "jfif"], true),
    f("PNG", &["png", "apng"], true),
    f("GIF", &["gif"], true),
    f("WebP", &["webp"], true),
    f("HEIC / HEIF", &["heic", "heif", "hif"], true),
    f("AVIF", &["avif"], true),
    f("BMP / DIB", &["bmp", "dib"], true),
    f("TIFF", &["tif", "tiff"], false),
    f("Icon / cursor", &["ico", "cur"], false),
    f("JPEG XR", &["jxr", "wdp", "hdp"], false),
    f("Photoshop", &["psd", "psb"], false),
    f("Targa (TGA)", &["tga", "icb", "vda", "vst"], false),
    f("DDS texture", &["dds"], false),
    fs("PNM (PPM, PGM, PBM, PAM)", "PNM", &["ppm", "pgm", "pbm", "pam", "pnm"], false),
    f("HDR / EXR / QOI", &["hdr", "rgbe", "exr", "qoi"], false),
    f("JPEG XL", &["jxl"], false),
    f("JPEG 2000", &["jp2", "j2k", "j2c", "jpf", "jpx", "jpc"], false),
    f("FLIF", &["flif"], false),
    f("Apple icon", &["icns"], false),
    f("PCX and old formats", &["pcx", "dcx", "pcd", "clp", "cin", "dpx", "wal", "wad"], false),
    f("DICOM", &["dcm", "dicom"], false),
    f("PDF / Illustrator", &["pdf", "ai"], false),
    f("SVG", &["svg", "svgz"], false),
    f("EPS / PostScript", &["eps", "ps"], false),
    fs("Flash (SWF movie, FLA project)", "Flash", &["swf", "fla"], false),
    f("Unity asset bundles", &["unity3d", "unityfs", "bundle", "ab", "assetbundle"], false),
    fs("Animation projects (Spine, Toon Boom, Moho, Animate, Pencil2D, Synfig, OpenToonz, TVPaint)", "Animation projects", &["atlas", "skel", "spine", "xstage", "sbpz", "moho", "anme", "xfl", "pclx", "sif", "sifz", "sfg", "tnz", "tvpp"], false),
    fs("Web page (HTML, as a picture)", "Web pages", &["html", "htm", "xhtml", "mhtml", "mht"], false),
    fs("Metafile, HP-GL, CGM", "Metafiles and plots", &["emf", "wmf", "hpgl", "hgl", "hpg", "plt", "cgm"], false),
    fs("Fonts (TTF, OTF, TTC, WOFF, WOFF2, EOT, Type 1)", "Fonts", &["ttf", "otf", "ttc", "otc", "woff", "woff2", "eot", "pfb", "pfa", "fon"], false),
    fs("Layered paint files (Krita, OpenRaster, GIMP, Paint Shop Pro, Chasys, SAI, Clip Studio)", "Layered paint files", &["kra", "ora", "xcf", "psp", "pspimage", "cd5", "sai", "clip", "lip", "oci", "pdn", "cpt"], false),
    f("CorelDRAW, XPS and DWF", &["cdr", "cdt", "xps", "oxps", "dwfx", "dwf"], false),
    f("STL", &["stl"], false),
    f("OBJ", &["obj"], false),
    f("PLY", &["ply"], false),
    f("glTF / VRM", &["glb", "gltf", "vrm"], false),
    f("FBX", &["fbx"], false),
    f("Blender", &["blend", "blend1"], false),
    fs("3DS / 3MF / AMF / DAE / DXF / LWO / LAS / USD / VRML / U3D", "Other 3D formats", &["3ds", "3mf", "amf", "dae", "dxf", "lwo", "lwo2", "las", "usda", "usdz", "ma", "unitypackage", "wrl", "vrml", "wrz", "u3d"], false),
    fs("CAD and interchange (STEP, IGES, Alembic, USD, DWG)", "CAD and interchange", &["step", "stp", "iges", "igs", "abc", "usd", "usdc", "dwg"], false),
    fs("3D scenes of other programs (max, c4d, lxo, ztl, spp ...)", "3D program scenes", &["max", "c4d", "lxo", "ztl", "zpr", "spp", "ms", "hrc", "uasset", "mb", "f3d", "xvl", "xv3", "xv0", "duf"], false),
    f("Video", &["mp4", "m4v", "mov", "mkv", "avi", "wmv", "webm", "mpg", "mpeg", "mpe", "ts", "mts", "m2ts", "3gp", "flv", "ogv", "m2t", "3g2", "f4v", "ogm", "vob", "asf", "dv", "rm", "rmvb", "divx", "m2v", "mod", "tod", "wtv"], false),
    f("Sound (waveform)", &["wav", "mp3", "flac", "aac", "m4a", "ogg", "oga", "opus", "wma", "aif", "aiff", "aifc", "au", "snd", "pcm", "alac", "ape", "dsf", "dff", "dsd", "wv", "tta", "mka", "mpc", "mp2", "amr", "ac3", "dts", "caf", "weba", "m4b", "mid", "midi", "rmi", "kar"], false),
    f("RED / MXF / BRAW", &["r3d", "mxf", "braw"], false),
    fs("Archives, disc images and packages (CAB, ISO, DMG, TAR, GZ, RPM, DEB, 7z, RAR ...)", "Archives and packages", &["cab", "dmg", "iso", "wim", "esd", "swm", "cpio", "arj", "lzh", "lha", "z", "taz", "lz", "lzma", "lz4", "tbz", "tbz2", "tb2", "txz", "tlz", "tzst", "rpm", "deb", "ar", "tar", "tgz", "gz", "bz2", "xz", "zst", "7z", "rar", "cb7", "cbr", "pak"], false),
    f("Canon RAW", &["cr2", "cr3", "crw"], true),
    f("Nikon RAW", &["nef", "nrw"], true),
    f("Sony RAW", &["arw", "sr2", "srf"], true),
    f("Fujifilm RAW", &["raf"], true),
    f("Olympus RAW", &["orf"], true),
    f("Panasonic RAW", &["rw2"], true),
    f("Pentax RAW", &["pef"], true),
    f("Samsung RAW", &["srw"], true),
    f("Adobe DNG", &["dng"], true),
    f("Other RAW", &["3fr", "erf", "kdc", "mrw", "raw", "rwl", "iiq", "x3f"], true),
];

/// The groups of the chooser: title and the range of `FORMATS` each one shows.
pub const GROUPS: &[(&str, std::ops::Range<usize>)] = &[
    ("Pictures", 0..21),
    ("Documents and vector art", 21..32),
    ("3D models", 32..41),
    ("Video and sound", 41..44),
    ("Archives and disc images", 44..45),
    ("Camera RAW", 45..55),
];

const ROW_HEIGHT: i32 = 20;
/// The gap between two groups, and between the list and the buttons under it.
const GROUP_GAP: i32 = 8;
/// The band above a group's first row: the frame's title and its padding.
const GROUP_TITLE: i32 = 30;
/// From the checklist's left edge to the first column: the frame's margin.
const SIDE: i32 = 14;
/// From a check box's left edge to its text (the glyph and the space after it).
const CHECK_TEXT: i32 = 20;
/// Between a row's name and its extensions, and between the two columns.
const NAME_GAP: i32 = 8;
const COL_GAP: i32 = 8;
/// The extensions of a column always keep at least this much, however wide the names are.
const MIN_EXT_WIDTH: i32 = 64;

/// Height in dips of the check-box list built by `build_checklist`.
pub fn checklist_height() -> i32 {
    GROUPS.iter().map(|(_, r)| (r.len() as i32 + 1) / 2 * ROW_HEIGHT + GROUP_TITLE + GROUP_GAP).sum()
}

const ID_FORMAT_BASE: u16 = 1000;
/// The extension label of row `i` is `ID_EXT_BASE + i`: a click on it toggles the row's box.
pub const ID_EXT_BASE: u16 = 1100;
pub const ID_SELECT_ALL: u16 = 900;
pub const ID_SELECT_NONE: u16 = 901;

/// Every extension NuViewer can register, with its leading dot.
pub fn all_exts() -> Vec<String> {
    FORMATS.iter().flat_map(|f| f.exts.iter().map(|e| format!(".{e}"))).collect()
}

/// The extensions (with dots) of the formats whose box is ticked in `picked` (one flag per `FORMATS` entry).
pub fn exts_of(picked: &[bool]) -> Vec<String> {
    FORMATS.iter().zip(picked).filter(|(_, on)| **on).flat_map(|(f, _)| f.exts.iter().map(|e| format!(".{e}"))).collect()
}

/// Which formats count as ticked for a set of registered extensions (a format is ticked if any of its extensions is).
pub fn picked_for(registered: &[String]) -> Vec<bool> {
    FORMATS.iter().map(|f| f.exts.iter().any(|e| registered.iter().any(|r| r.trim_start_matches('.') == *e))).collect()
}

pub fn default_picks() -> Vec<bool> {
    FORMATS.iter().map(|f| f.default_on).collect()
}

/// All extensions of a format with dots, as one text (".jpg .jpeg").
fn exts_text(exts: &[&str]) -> String {
    exts.iter().map(|e| format!(".{e}")).collect::<Vec<_>>().join(" ")
}

/// As many whole extensions as fit in `width` (measured by `measure`), the rest counted: ".mp4 .m4v +26".
/// Never cuts inside one; all of them when they all fit.
fn ext_text_measured(exts: &[&str], width: i32, measure: &dyn Fn(&str) -> i32) -> String {
    let all: Vec<String> = exts.iter().map(|e| format!(".{e}")).collect();
    let joined = all.join(" ");
    if measure(&joined) <= width {
        return joined;
    }
    for shown in (0..all.len()).rev() {
        let more = all.len() - shown;
        let text = if shown == 0 { format!("+{more}") } else { format!("{} +{more}", all[..shown].join(" ")) };
        if measure(&text) <= width {
            return text;
        }
    }
    String::new()
}

/// The width of the name part of a column: the widest short name, but never so much that the
/// extensions of the column would have nothing left.
fn name_column(form: &Form, col_w: i32) -> i32 {
    let widest = FORMATS.iter().map(|f| form.text_width(f.short)).max().unwrap_or(60);
    (CHECK_TEXT + widest + 4).min(col_w - MIN_EXT_WIDTH - NAME_GAP)
}

/// Lay the format chooser out as a table starting at (`x`,`y`), `width` dips wide: always two columns of
/// formats, every group on the same grid, the check box and its name at one x and the extensions at one x
/// per column. Returns the y just below the last group. Check box ids are private; use `read_picks` /
/// `handle_select` (a click on the extensions label toggles its row too).
pub fn build_checklist(form: &Form, x: i32, y: i32, width: i32, picked: &[bool]) -> i32 {
    let col_w = (width - 2 * SIDE - COL_GAP) / 2;
    let name_w = name_column(form, col_w);
    let ext_w = col_w - name_w - NAME_GAP;
    let mut top = y;
    for (title, range) in GROUPS.iter().cloned() {
        let rows = (range.len() as i32 + 1) / 2;
        let height = rows * ROW_HEIGHT + GROUP_TITLE;
        form.group(x, top, width, height, title);
        for (n, i) in range.enumerate() {
            let (col, row) = ((n as i32) % 2, (n as i32) / 2);
            let fmt = &FORMATS[i];
            let cx = x + SIDE + col * (col_w + COL_GAP);
            let cy = top + GROUP_TITLE - 8 + row * ROW_HEIGHT;
            form.check(ID_FORMAT_BASE + i as u16, cx, cy, name_w, ROW_HEIGHT - 2, fmt.short, picked.get(i).copied().unwrap_or(false));
            let ex = cx + name_w + NAME_GAP;
            let text = ext_text_measured(fmt.exts, ext_w, &|t| form.text_width(t));
            form.quiet_label(ID_EXT_BASE + i as u16, ex, cy, ext_w, ROW_HEIGHT - 2, &text);
            // Both parts of the row show the whole format on hover: the long name and every extension.
            let full = format!("{}: {}", nv_text::tr(fmt.name), exts_text(fmt.exts));
            for id in [ID_FORMAT_BASE + i as u16, ID_EXT_BASE + i as u16] {
                if let Some(c) = form.control(id) {
                    form.tooltip(c, &full, 420);
                }
            }
        }
        top += height + GROUP_GAP;
    }
    top
}

pub fn read_picks(form: &Form) -> Vec<bool> {
    (0..FORMATS.len()).map(|i| form.is_checked(ID_FORMAT_BASE + i as u16)).collect()
}

/// Handles the "Select all" / "Select none" buttons and a click on a row's extensions (which toggles
/// that row's box, as it did when name and extensions were one control); true if `id` was one of them.
pub fn handle_select(form: &Form, id: u16) -> bool {
    if let Some(i) = id.checked_sub(ID_EXT_BASE).map(usize::from).filter(|i| *i < FORMATS.len()) {
        let on = !form.is_checked(ID_FORMAT_BASE + i as u16);
        form.set_checked(ID_FORMAT_BASE + i as u16, on);
        return true;
    }
    let on = match id {
        ID_SELECT_ALL => true,
        ID_SELECT_NONE => false,
        _ => return false,
    };
    for i in 0..FORMATS.len() {
        form.set_checked(ID_FORMAT_BASE + i as u16, on);
    }
    true
}

/// The chooser window. `current` = extensions registered now (empty on first use: the defaults are pre-ticked).
/// Returns the extensions (with dots) to register, or None if cancelled.
pub fn choose(current: &[String]) -> Option<Vec<String>> {
    let picked = if current.is_empty() { default_picks() } else { picked_for(current) };
    let form = Form::new("NuViewer — file types", 560, 52 + checklist_height() + 124).ok()?;
    form.label(14, 12, 532, 34, "Choose the image formats NuViewer should open. Unticked formats are removed from NuViewer's \"Open with\" list.");
    let bottom = build_checklist(&form, 12, 52, 536, &picked);
    form.button(ID_SELECT_ALL, 12, bottom, 96, 26, "Select all", false);
    form.button(ID_SELECT_NONE, 116, bottom, 96, 26, "Select none", false);
    form.button(ID_OK, 372, bottom, 84, 26, "Apply", true);
    form.button(ID_CANCEL, 464, bottom, 84, 26, "Cancel", false);
    form.label(14, bottom + 34, 532, 34, "Windows only lets you confirm the default yourself: after Apply, NuViewer opens Settings > Default apps for you.");

    let mut result = None;
    form.run(&mut |form, id| {
        if handle_select(form, id) {
            return false;
        }
        match id {
            ID_OK => {
                result = Some(exts_of(&read_picks(form)));
                true
            }
            ID_CANCEL => true,
            _ => false,
        }
    });
    result
}

/// Split `enabled` into (types that already open with NuViewer, types still waiting for the user in Settings).
/// Reads Windows' own record of the user's choice; works only for the real registry (HKCU\...\FileExts).
pub fn default_status(enabled: &[String]) -> (Vec<String>, Vec<String>) {
    enabled.iter().cloned().partition(|e| registry::user_choice(e).as_deref() == Some(PROG_ID))
}

/// Open Settings > Apps > Default apps: the plain page in a package (Windows lists the Store version's types there),
/// NuViewer's own page otherwise (where each registered type has a "set default" button).
pub fn open_default_apps_settings() {
    use windows::core::{w, PCWSTR};
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let page: PCWSTR = if crate::package::is_packaged() { w!("ms-settings:defaultapps") } else { w!("ms-settings:defaultapps?registeredAppUser=NuViewer") };
    unsafe {
        ShellExecuteW(None, w!("open"), page, None, None, SW_SHOWNORMAL);
    }
}

/// Describe where the registered types stand, for a message box: how many already open with NuViewer and how many
/// still wait for the user in Settings. The bool says whether the caller should open that Settings page.
pub fn describe(enabled: &[String]) -> (String, bool) {
    if enabled.is_empty() {
        return ("NuViewer is not offered for any image type.".into(), false);
    }
    let (now, pending) = default_status(enabled);
    let mut text = format!("NuViewer is registered for {} file types.", enabled.len());
    if !now.is_empty() {
        text += &format!("\n{} of them already open with NuViewer.", now.len());
    }
    if !pending.is_empty() {
        text += &format!(
            "\n\n{} still open with another program. Windows only lets you change that yourself, so Settings > Default apps > NuViewer opens next: use \"Set default\" there.",
            pending.len()
        );
    }
    (text, !pending.is_empty())
}

/// Apply a choice to the real registry (HKCU), then `describe` it. `exe` is the installed nuviewer.exe.
/// In a package nothing is written (Windows shows the package a private HKCU): the Store version's types are managed
/// by Windows, and the Default apps page is offered instead.
pub fn apply_and_report(exe: &std::path::Path, enabled: &[String]) -> (String, bool) {
    if crate::package::file_types(crate::package::is_packaged()) == crate::package::FileTypes::StoreManaged {
        return (nv_text::t("store.file_types").to_string(), true);
    }
    if let Err(e) = registry::apply(&Layout::real(), exe, &all_exts(), enabled) {
        return (format!("Couldn't update the file types: {e}"), false);
    }
    describe(enabled)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_are_unique_lowercase_and_split_correctly() {
        let mut seen = std::collections::HashSet::new();
        for f in FORMATS {
            assert!(!f.exts.is_empty(), "{} has no extensions", f.name);
            for e in f.exts {
                assert_eq!(*e, e.to_ascii_lowercase());
                assert!(!e.starts_with('.'));
                assert!(seen.insert(*e), "duplicate extension {e}");
            }
        }
        assert_eq!(GROUPS.last().map(|g| g.1.end), Some(FORMATS.len()), "the groups cover every format");
        assert!(GROUPS.windows(2).all(|w| w[0].1.end == w[1].1.start));
        assert_eq!(FORMATS[GROUPS[1].1.start].name, "PDF / Illustrator");
        assert_eq!(FORMATS[GROUPS[5].1.start].name, "Canon RAW");
    }

    #[test]
    fn every_format_is_in_exactly_one_group() {
        let mut seen = vec![0u32; FORMATS.len()];
        for (_, r) in GROUPS {
            for i in r.clone() {
                seen[i] += 1;
            }
        }
        assert!(seen.iter().all(|n| *n == 1), "a format is in no group or in two");
        assert!(FORMATS.iter().all(|f| !f.short.is_empty() && !f.name.is_empty()));
    }

    #[test]
    fn extensions_are_shown_whole_and_the_rest_counted() {
        // Six dips a character stands in for the form's font.
        let measure = |t: &str| t.chars().count() as i32 * 6;
        let video = &["mp4", "m4v", "mov", "mkv", "avi"];
        let full = ".mp4 .m4v .mov .mkv .avi";
        assert_eq!(ext_text_measured(video, 1000, &measure), full, "all of them when they fit");
        assert_eq!(ext_text_measured(video, 80, &measure), ".mp4 .m4v +3");
        assert_eq!(ext_text_measured(video, 45, &measure), ".mp4 +4");
        assert_eq!(ext_text_measured(video, 40, &measure), "+5", "none fits: only how many there are");
        assert_eq!(ext_text_measured(video, 5, &measure), "", "not even that fits: nothing");
        // Never a piece of one: what is shown is a whole prefix of the list, the count the rest.
        for width in 0..200 {
            let text = ext_text_measured(video, width, &measure);
            if text.is_empty() {
                continue;
            }
            let (shown, more) = if let Some(rest) = text.strip_prefix('+') {
                ("", rest.parse::<usize>().unwrap())
            } else {
                match text.split_once(" +") {
                    Some((a, b)) => (a, b.parse::<usize>().unwrap()),
                    None => (text.as_str(), 0),
                }
            };
            let want: Vec<String> = video.iter().take(video.len() - more).map(|e| format!(".{e}")).collect();
            assert_eq!(shown, want.join(" "), "at width {width}");
            assert!(more < video.len() || shown.is_empty(), "at width {width}: the count would be pointless");
            assert!(measure(&text) <= width, "at width {width}: {text}");
        }
    }

    #[test]
    fn picks_round_trip() {
        let all = vec![true; FORMATS.len()];
        assert_eq!(exts_of(&all).len(), all_exts().len());
        let only_png = exts_of(&FORMATS.iter().map(|f| f.name == "PNG").collect::<Vec<_>>());
        assert_eq!(only_png, vec![".png", ".apng"]);
        let back = picked_for(&only_png);
        assert_eq!(back.iter().filter(|b| **b).count(), 1);
        assert!(picked_for(&[]).iter().all(|b| !b));
        // Off by default: TIFF, Icon, JPEG XR, Photoshop, the four game / render formats (TGA, DDS, PNM, HDR/EXR/QOI), the six
        // specialist ones (JPEG XL, JPEG 2000, FLIF, Apple icon, PCX, DICOM) and every document / vector / 3D format (other programs own those).
        assert_eq!(default_picks().iter().filter(|b| !**b).count(), FORMATS.iter().filter(|f| !f.default_on).count());
    }
}
