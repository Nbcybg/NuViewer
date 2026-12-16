//! File-type chooser: which image formats should Windows offer to open with NuViewer?
//! Shared by `nuviewer.exe --associate` and the installer. The check boxes only decide what NuViewer *registers*
//! (see `registry`): Windows 10/11 won't let a program make itself the default, so after applying we report which types
//! already open with NuViewer and send the user to Settings > Default apps for the rest.

use crate::registry::{self, Layout, PROG_ID};
use crate::ui::{Form, ID_CANCEL, ID_OK};

/// One line in the chooser: a format (or family of formats) and the extensions it covers (lowercase, no dot).
pub struct Format {
    pub name: &'static str,
    pub exts: &'static [&'static str],
    /// Ticked by default in a first-time install (formats other programs usually own are left unticked).
    pub default_on: bool,
}

const fn f(name: &'static str, exts: &'static [&'static str], default_on: bool) -> Format {
    Format { name, exts, default_on }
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
    f("PNM (PPM, PGM, PBM, PAM)", &["ppm", "pgm", "pbm", "pam", "pnm"], false),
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
    f("Flash (SWF movie, FLA project)", &["swf", "fla"], false),
    f("Unity asset bundles", &["unity3d", "unityfs", "bundle", "ab", "assetbundle"], false),
    f("Animation projects (Spine, Toon Boom, Moho, Animate, Pencil2D, Synfig, OpenToonz, TVPaint)", &["atlas", "skel", "spine", "xstage", "sbpz", "moho", "anme", "xfl", "pclx", "sif", "sifz", "sfg", "tnz", "tvpp"], false),
    f("Web page (HTML, as a picture)", &["html", "htm", "xhtml", "mhtml", "mht"], false),
    f("Metafile, HP-GL, CGM", &["emf", "wmf", "hpgl", "hgl", "hpg", "plt", "cgm"], false),
    f("Fonts (TTF, OTF, TTC, WOFF, WOFF2, EOT, Type 1)", &["ttf", "otf", "ttc", "otc", "woff", "woff2", "eot", "pfb", "pfa", "fon"], false),
    f("Layered paint files (Krita, OpenRaster, GIMP, Paint Shop Pro, Chasys, SAI, Clip Studio)", &["kra", "ora", "xcf", "psp", "pspimage", "cd5", "sai", "clip", "lip", "oci", "pdn", "cpt"], false),
    f("CorelDRAW, XPS and DWF", &["cdr", "cdt", "xps", "oxps", "dwfx", "dwf"], false),
    f("STL", &["stl"], false),
    f("OBJ", &["obj"], false),
    f("PLY", &["ply"], false),
    f("glTF / VRM", &["glb", "gltf", "vrm"], false),
    f("FBX", &["fbx"], false),
    f("Blender", &["blend", "blend1"], false),
    f("3DS / 3MF / AMF / DAE / DXF / LWO / LAS / USD / VRML / U3D", &["3ds", "3mf", "amf", "dae", "dxf", "lwo", "lwo2", "las", "usda", "usdz", "ma", "unitypackage", "wrl", "vrml", "wrz", "u3d"], false),
    f("CAD and interchange (STEP, IGES, Alembic, USD, DWG)", &["step", "stp", "iges", "igs", "abc", "usd", "usdc", "dwg"], false),
    f("3D scenes of other programs (max, c4d, lxo, ztl, spp ...)", &["max", "c4d", "lxo", "ztl", "zpr", "spp", "ms", "hrc", "uasset", "mb", "f3d", "xvl", "xv3", "xv0", "duf"], false),
    f("Video", &["mp4", "m4v", "mov", "mkv", "avi", "wmv", "webm", "mpg", "mpeg", "mpe", "ts", "mts", "m2ts", "3gp", "flv", "ogv", "m2t", "3g2", "f4v", "ogm", "vob", "asf", "dv", "rm", "rmvb", "divx", "m2v", "mod", "tod", "wtv"], false),
    f("Sound (waveform)", &["wav", "mp3", "flac", "aac", "m4a", "ogg", "oga", "opus", "wma", "aif", "aiff", "aifc", "au", "snd", "pcm", "alac", "ape", "dsf", "dff", "dsd", "wv", "tta", "mka", "mpc", "mp2", "amr", "ac3", "dts", "caf", "weba", "m4b", "mid", "midi", "rmi", "kar"], false),
    f("RED / MXF / BRAW", &["r3d", "mxf", "braw"], false),
    f("Archives, disc images and packages (CAB, ISO, DMG, TAR, GZ, RPM, DEB, 7z, RAR ...)", &["cab", "dmg", "iso", "wim", "esd", "swm", "cpio", "arj", "lzh", "lha", "z", "taz", "lz", "lzma", "lz4", "tbz", "tbz2", "tb2", "txz", "tlz", "tzst", "rpm", "deb", "ar", "tar", "tgz", "gz", "bz2", "xz", "zst", "7z", "rar", "cb7", "cbr", "pak"], false),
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

/// Height in dips of the check-box list built by `build_checklist`.
pub fn checklist_height() -> i32 {
    GROUPS.iter().map(|(_, r)| (r.len() as i32 + 1) / 2 * ROW_HEIGHT + 30 + 8).sum()
}

const ID_FORMAT_BASE: u16 = 1000;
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

/// Lay the format check boxes out in two groups ("Pictures", "Camera RAW") starting at (`x`,`y`), `width` dips wide.
/// Returns the y just below the last group. Check box ids are private; use `read_picks` / `handle_select`.
pub fn build_checklist(form: &Form, x: i32, y: i32, width: i32, picked: &[bool]) -> i32 {
    const ROW: i32 = ROW_HEIGHT;
    // A wide list (the Settings page) takes three columns, a narrow one (setup, the chooser) two.
    let cols: i32 = if width >= 640 { 3 } else { 2 };
    let col_w = (width - 36) / cols;
    let mut top = y;
    for (title, range) in GROUPS.iter().cloned() {
        let rows = (range.len() as i32 + cols - 1) / cols;
        let height = rows * ROW + 30;
        form.group(x, top, width, height, title);
        for (n, i) in range.enumerate() {
            let (col, row) = ((n as i32) % cols, (n as i32) / cols);
            let shown: Vec<&str> = FORMATS[i].exts.iter().take(if cols == 3 { 3 } else { 4 }).copied().collect();
            let more = if FORMATS[i].exts.len() > shown.len() { " …" } else { "" };
            let label = format!("{}   .{}{more}", FORMATS[i].name, shown.join(" ."));
            form.check(ID_FORMAT_BASE + i as u16, x + 14 + col * (col_w + 8), top + 22 + row * ROW, col_w, ROW - 2, &label, picked.get(i).copied().unwrap_or(false));
        }
        top += height + 8;
    }
    top
}

pub fn read_picks(form: &Form) -> Vec<bool> {
    (0..FORMATS.len()).map(|i| form.is_checked(ID_FORMAT_BASE + i as u16)).collect()
}

/// Handles the "Select all" / "Select none" buttons; returns true if `id` was one of them.
pub fn handle_select(form: &Form, id: u16) -> bool {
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
    form.button(ID_SELECT_ALL, 12, bottom + 4, 96, 26, "Select all", false);
    form.button(ID_SELECT_NONE, 116, bottom + 4, 96, 26, "Select none", false);
    form.button(ID_OK, 372, bottom + 4, 84, 26, "Apply", true);
    form.button(ID_CANCEL, 464, bottom + 4, 84, 26, "Cancel", false);
    form.label(14, bottom + 38, 532, 34, "Windows only lets you confirm the default yourself: after Apply, NuViewer opens Settings > Default apps for you.");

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

/// Open Settings > Apps > Default apps on NuViewer's own page (where each registered type has a "set default" button).
pub fn open_default_apps_settings() {
    use windows::core::w;
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    unsafe {
        ShellExecuteW(None, w!("open"), w!("ms-settings:defaultapps?registeredAppUser=NuViewer"), None, None, SW_SHOWNORMAL);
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
pub fn apply_and_report(exe: &std::path::Path, enabled: &[String]) -> (String, bool) {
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
