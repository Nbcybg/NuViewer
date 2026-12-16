//! NuImporter's logic, with no window: where an imported picture goes and what it is called, the formats it can be saved in,
//! the pictures inside a PowerPoint / Word / zip / ISO, the folder a tethered camera writes to, and the Windows Image
//! Acquisition scripts for a scanner or a USB camera. The window and the screen / clipboard calls are in `nuimporter`.

use crate::prefs::Prefs;
use nv_editor::convert::{self, Out};
use nv_editor::raster::Pixels;
use std::path::{Path, PathBuf};

/// Where a picture came from (it is in the file name and in the list).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Source {
    Scanner,
    Screenshot,
    Clipboard,
    Camera,
    Archive,
    Folder,
    Drive,
}

impl Source {
    pub fn name(self) -> &'static str {
        match self {
            Source::Scanner => "Scan",
            Source::Screenshot => "Screenshot",
            Source::Clipboard => "Clipboard",
            Source::Camera => "Camera",
            Source::Archive => "Import",
            Source::Folder => "Import",
            Source::Drive => "Card",
        }
    }
}

// ---- card-to-disk transfer: classifying and finding the files on a card ------------------------------------------
// The SD / External tab copies a whole card to one or more disk folders (ROBOCOPY does the
// copying; see `nuimporter`). These helpers decide what is on the card and what kind each
// file is, so each destination can take all of it, only pictures / video / sound, or an
// extension list of its own.

/// What kind of file a card file is, for a destination's filter.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FileCat {
    Pictures,
    Video,
    Audio,
    Other,
}

/// The category of an extension: video and sound first (some containers are in both the
/// picture formats and the media lists), then pictures, then everything else (sidecars,
/// documents, folders' junk — an "all files" destination still takes them).
pub fn file_category(ext: &str) -> FileCat {
    let e = ext.trim().trim_start_matches('.');
    match nv_codecs::media::media_kind(e) {
        Some(nv_codecs::media::MediaKind::Audio) => FileCat::Audio,
        Some(nv_codecs::media::MediaKind::Video) | Some(nv_codecs::media::MediaKind::Pro) => FileCat::Video,
        None => {
            if nv_codecs::is_supported_ext(e) && !nv_codecs::is_code_ext(e) {
                FileCat::Pictures
            } else {
                FileCat::Other
            }
        }
    }
}

/// An extension list as a person types it (`jpg, CR2 .heic`) as lower-case extensions
/// without dots, de-duplicated, in the order typed.
pub fn parse_ext_list(s: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for tok in s.split(|c: char| !c.is_alphanumeric()) {
        if tok.is_empty() {
            continue;
        }
        let e = tok.to_ascii_lowercase();
        if !out.contains(&e) {
            out.push(e);
        }
    }
    out
}

/// The order a transfer copies files in: as they lie on the card (the walk order), by name,
/// largest first, or by type (pictures, then video, then sound, then the rest — within a
/// type by extension, then by name).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TransferOrder {
    Card,
    Name,
    Size,
    Type,
}

impl TransferOrder {
    pub fn id(self) -> &'static str {
        match self {
            TransferOrder::Card => "card",
            TransferOrder::Name => "name",
            TransferOrder::Size => "size",
            TransferOrder::Type => "type",
        }
    }

    pub fn from_id(s: &str) -> TransferOrder {
        match s {
            "name" => TransferOrder::Name,
            "size" => TransferOrder::Size,
            "type" => TransferOrder::Type,
            _ => TransferOrder::Card,
        }
    }
}

/// One file found on a card: its path relative to the card root with `/` separators, its size,
/// and its modification time (unix seconds, 0 when unknown — a destination file counts as
/// already copied only when size *and* time match, which is how ROBOCOPY's `/COPY:DAT`
/// leaves it, so a same-size different file is a conflict, not a silent pass).
#[derive(Clone, Debug)]
pub struct CardFile {
    pub rel: String,
    pub size: u64,
    pub modified_secs: i64,
}

/// Directories a card/working disk holds that are never part of the shoot (compared lower-case).
const TRANSFER_SKIP_DIRS: &[&str] = &["$recycle.bin", "system volume information", ".trashes", "__macosx", "recycler"];

/// Every folder on the card at `root` (recursively, junk folders skipped, symlinks not
/// followed), as paths relative to the root with `/` separators, in walk order. The root
/// itself is not included. Mirrors the traversal of `scan_card_files`.
pub fn scan_card_folders(root: &Path) -> Vec<String> {
    fn visit(dir: &Path, prefix: &str, out: &mut Vec<String>) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        let mut entries: Vec<std::fs::DirEntry> = rd.flatten().collect();
        entries.sort_by_key(|e| e.file_name().to_string_lossy().to_ascii_lowercase());
        for e in entries {
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_symlink() || !ft.is_dir() {
                continue;
            }
            let name = e.file_name().to_string_lossy().into_owned();
            if TRANSFER_SKIP_DIRS.contains(&name.to_ascii_lowercase().as_str()) {
                continue;
            }
            let rel = if prefix.is_empty() { name.clone() } else { format!("{prefix}/{name}") };
            out.push(rel.clone());
            visit(&e.path(), &rel, out);
        }
    }
    let mut out = Vec::new();
    visit(root, "", &mut out);
    out
}

/// Every file on the card at `root` (all of it, recursively — a card-to-disk transfer keeps
/// the card's folder layout), in `order`. Symlinks are skipped (ROBOCOPY runs with /XJ, so
/// it would not follow them either), as are the junk folders in `TRANSFER_SKIP_DIRS`; a
/// folder that cannot be read is skipped. Only names and sizes are read.
pub fn scan_card_files(root: &Path, order: TransferOrder) -> Vec<CardFile> {
    fn visit(dir: &Path, prefix: &str, out: &mut Vec<CardFile>) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        let mut entries: Vec<std::fs::DirEntry> = rd.flatten().collect();
        entries.sort_by_key(|e| e.file_name().to_string_lossy().to_ascii_lowercase());
        for e in entries {
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_symlink() {
                continue;
            }
            let name = e.file_name().to_string_lossy().into_owned();
            let rel = if prefix.is_empty() { name.clone() } else { format!("{prefix}/{name}") };
            if ft.is_dir() {
                if TRANSFER_SKIP_DIRS.contains(&name.to_ascii_lowercase().as_str()) {
                    continue;
                }
                visit(&e.path(), &rel, out);
            } else if ft.is_file() {
                let md = e.metadata();
                let size = md.as_ref().map(|m| m.len()).unwrap_or(0);
                let modified_secs = md
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_secs() as i64)
                    .unwrap_or(0);
                out.push(CardFile { rel, size, modified_secs });
            }
        }
    }
    let mut out = Vec::new();
    visit(root, "", &mut out);
    match order {
        TransferOrder::Card => {}
        TransferOrder::Name => out.sort_by(|a, b| a.rel.to_ascii_lowercase().cmp(&b.rel.to_ascii_lowercase())),
        TransferOrder::Size => out.sort_by(|a, b| b.size.cmp(&a.size).then_with(|| a.rel.cmp(&b.rel))),
        TransferOrder::Type => {
            let key = |f: &CardFile| {
                let ext = f.rel.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
                let rank = match file_category(&ext) {
                    FileCat::Pictures => 0,
                    FileCat::Video => 1,
                    FileCat::Audio => 2,
                    FileCat::Other => 3,
                };
                (rank, ext, f.rel.to_ascii_lowercase())
            };
            out.sort_by(|a, b| key(a).cmp(&key(b)));
        }
    }
    out
}

/// What happens to a picture when it arrives.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum After {
    /// Saved at once.
    Save,
    /// Opened in NuEditor first; saved (or not) when it is closed.
    Confirm,
    /// Put on the clipboard, nothing saved.
    Clipboard,
}

impl After {
    pub fn from_id(s: &str) -> After {
        match s {
            "save" => After::Save,
            "clipboard" => After::Clipboard,
            _ => After::Confirm,
        }
    }
    pub fn id(self) -> &'static str {
        match self {
            After::Save => "save",
            After::Confirm => "confirm",
            After::Clipboard => "clipboard",
        }
    }
}

/// The formats an import can be saved in (the first word is the settings value).
pub const FORMATS: &[(&str, &str)] = &[("png", "PNG (lossless)"), ("jpg", "JPEG"), ("webp", "WebP (lossless)"), ("bmp", "BMP"), ("tiff", "TIFF"), ("qoi", "QOI (lossless)"), ("tga", "TGA"), ("same", "As it was (pictures inside a file keep their own format)")];

pub fn out_for(format: &str, quality: u8) -> Out {
    match format {
        "jpg" => Out::Jpeg(quality),
        "webp" => Out::Webp,
        "bmp" => Out::Bmp,
        "tiff" => Out::Tiff,
        "qoi" => Out::Qoi,
        "tga" => Out::Tga,
        _ => Out::Png,
    }
}

/// The folder imports go to: the setting, else `Pictures\NuViewer Imports`.
pub fn folder_for(prefs: &Prefs, pictures: Option<PathBuf>) -> PathBuf {
    let d = prefs.import_dir.trim();
    if !d.is_empty() {
        return PathBuf::from(d);
    }
    pictures.unwrap_or_else(|| PathBuf::from(".")).join("NuViewer Imports")
}

/// The file name for an import: `{source}`, `{date}` (2025-06-01), `{time}` (14-30-05), `{n}` (a running number).
pub fn file_name(pattern: &str, source: &str, unix: i64, utc_offset_minutes: i32, n: usize, ext: &str) -> String {
    let (y, mo, d, h, mi, s) = crate::batch::civil_from_unix(unix, utc_offset_minutes);
    let name = pattern
        .replace("{source}", source)
        .replace("{date}", &format!("{y:04}-{mo:02}-{d:02}"))
        .replace("{time}", &format!("{h:02}-{mi:02}-{s:02}"))
        .replace("{n}", &format!("{n:03}"));
    let name: String = name.chars().map(|c| if "<>:\"/\\|?*".contains(c) || c.is_control() { '_' } else { c }).collect();
    let name = name.trim().trim_end_matches('.').to_string();
    format!("{}.{ext}", if name.is_empty() { source.to_string() } else { name })
}

/// Save RGBA pixels as an import. Returns the new file.
pub fn save_picture(prefs: &Prefs, pictures: Option<PathBuf>, source: Source, w: u32, h: u32, rgba: Vec<u8>, utc_offset_minutes: i32) -> Result<PathBuf, String> {
    let format = if prefs.import_format == "same" { "png" } else { prefs.import_format.as_str() };
    let out = out_for(format, prefs.import_quality);
    let bytes = convert::encode(&Pixels::new(w, h, rgba), out, [255, 255, 255], None)?;
    let dir = folder_for(prefs, pictures);
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let unix = crate::batch::unix_of(std::time::SystemTime::now());
    let name = file_name(&prefs.import_name, source.name(), unix, utc_offset_minutes, 1, out.ext());
    let dst = crate::fileops::unique_path(&dir, std::ffi::OsStr::new(&name));
    nv_editor::save::write_atomic(&dst, &bytes).map_err(|e| format!("{}: {e}", dst.display()))?;
    Ok(dst)
}

/// Copy a picture file as it is (or converted, unless the setting is "as it was") into the import folder.
pub fn save_file(prefs: &Prefs, pictures: Option<PathBuf>, source: Source, name_hint: &str, bytes: &[u8], utc_offset_minutes: i32) -> Result<PathBuf, String> {
    let dir = folder_for(prefs, pictures.clone());
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    if prefs.import_format == "same" {
        let clean = Path::new(name_hint).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "picture.png".into());
        let dst = crate::fileops::unique_path(&dir, std::ffi::OsStr::new(&clean));
        nv_editor::save::write_atomic(&dst, bytes).map_err(|e| format!("{}: {e}", dst.display()))?;
        return Ok(dst);
    }
    let ext = Path::new(name_hint).extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    let img = nv_codecs::decode_bytes_hint(bytes, &ext)?.finish_for_cpu();
    save_picture(prefs, pictures, source, img.width, img.height, img.rgba, utc_offset_minutes)
}

// ---- pictures on a card / drive ------------------------------------------------------------------------------------
// An SD card or external drive has its pictures in the camera layout (`DCIM\100CANON\...`),
// sometimes in `Pictures`, sometimes loose in the root. Importing a drive means those three
// places and nothing else: walking a whole external disk would take in years of folders.

/// The picture files an import from the drive at `root` (an SD card, a USB stick or disk, a
/// card-reader letter) would take: everything under `DCIM` (a few levels down, the camera
/// layout), everything under `Pictures` (two levels), and the pictures loose in the root
/// itself. Sorted by path, at most `cap` of them. Only names are read, never the pictures.
pub fn drive_picture_files(root: &Path, cap: usize) -> Vec<PathBuf> {
    fn walk(dir: &Path, levels_left: u32, out: &mut Vec<PathBuf>, cap: usize) {
        if out.len() >= cap {
            return;
        }
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        let mut entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
        entries.sort();
        for p in entries {
            if out.len() >= cap {
                return;
            }
            if p.is_dir() {
                let name = p.file_name().map(|n| n.to_string_lossy()).unwrap_or_default();
                if levels_left > 0 && !name.starts_with('.') {
                    walk(&p, levels_left - 1, out, cap);
                }
            } else if p.extension().is_some_and(|e| {
                let e = e.to_string_lossy();
                nv_codecs::is_supported_ext(&e) && !nv_codecs::is_code_ext(&e)
            }) {
                out.push(p);
            }
        }
    }
    if cap == 0 {
        return Vec::new();
    }
    let mut out = Vec::new();
    walk(&root.join("DCIM"), 2, &mut out, cap);
    walk(&root.join("Pictures"), 2, &mut out, cap);
    walk(root, 0, &mut out, cap);
    out.sort();
    out.dedup();
    out
}

// ---- pictures inside a container ---------------------------------------------------------------------------------

const PICTURE_EXTS: &[&str] = &["jpg", "jpeg", "jpe", "png", "gif", "webp", "bmp", "tif", "tiff", "jxl", "avif", "heic", "emf", "wmf", "svg"];

pub fn is_picture_name(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    !n.contains("__macosx/") && n.rsplit('.').next().is_some_and(|e| PICTURE_EXTS.contains(&e))
}

/// Containers whose pictures can be taken out: Office files, OpenDocument, zip / cbz / epub, and ISO images.
pub fn is_container(path: &Path) -> bool {
    let e = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    matches!(e.as_str(), "pptx" | "pptm" | "ppsx" | "potx" | "docx" | "docm" | "xlsx" | "xlsm" | "odp" | "odt" | "ods" | "odg" | "zip" | "cbz" | "epub" | "iso" | "img" | "vsdx" | "pages" | "key" | "numbers" | "xps")
}

/// One picture of a container: its name inside and its bytes.
pub struct Piece {
    pub name: String,
    pub bytes: Vec<u8>,
}

/// Every picture inside `path`, biggest files last-cut at `limit` pieces. Office documents keep pictures in `ppt/media`,
/// `word/media` ...; any zip is searched whole; an ISO is read natively (ISO 9660 with Joliet names), anything else (UDF,
/// DVD images) goes through 7-Zip when it is installed.
pub fn pictures_in(path: &Path, limit: usize, seven_zip: &str) -> Result<Vec<Piece>, String> {
    let ext = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    if matches!(ext.as_str(), "iso" | "img") {
        return match iso_pictures(path, limit) {
            Ok(v) if !v.is_empty() => Ok(v),
            first => {
                if let Some(sz) = crate::archive_tools::seven_zip(seven_zip) {
                    seven_zip_pictures(path, &sz, limit)
                } else {
                    first.and_then(|_| Err("no pictures found (a UDF-only disc image needs 7-Zip to be read)".to_string()))
                }
            }
        };
    }
    nv_codecs::zip_pictures(path, limit).map(|v| v.into_iter().map(|(name, bytes)| Piece { name, bytes }).collect())
}

fn seven_zip_pictures(iso: &Path, sz: &Path, limit: usize) -> Result<Vec<Piece>, String> {
    let tmp = std::env::temp_dir().join(format!("nuviewer-iso-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
    let mut c = std::process::Command::new(sz);
    c.arg("x").arg("-y").arg(format!("-o{}", tmp.display()));
    for e in PICTURE_EXTS {
        c.arg(format!("-ir!*.{e}"));
    }
    c.arg(iso);
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000);
    }
    let _ = c.stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status().map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    fn walk(d: &Path, out: &mut Vec<Piece>, limit: usize) {
        if let Ok(rd) = std::fs::read_dir(d) {
            for e in rd.flatten() {
                if out.len() >= limit {
                    return;
                }
                let p = e.path();
                if p.is_dir() {
                    walk(&p, out, limit);
                } else if is_picture_name(&p.to_string_lossy()) {
                    if let Ok(b) = std::fs::read(&p) {
                        out.push(Piece { name: p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), bytes: b });
                    }
                }
            }
        }
    }
    walk(&tmp, &mut out, limit);
    let _ = std::fs::remove_dir_all(&tmp);
    if out.is_empty() { Err("no pictures found in this disc image".into()) } else { Ok(out) }
}

// ---- ISO 9660 ---------------------------------------------------------------------------------------------------------

const SECTOR: u64 = 2048;

struct Iso {
    file: std::fs::File,
    joliet: bool,
    root: (u32, u32),
}

fn read_at(f: &mut std::fs::File, off: u64, len: usize) -> Result<Vec<u8>, String> {
    use std::io::{Read, Seek, SeekFrom};
    f.seek(SeekFrom::Start(off)).map_err(|e| e.to_string())?;
    let mut b = vec![0u8; len];
    f.read_exact(&mut b).map_err(|e| e.to_string())?;
    Ok(b)
}

impl Iso {
    fn open(path: &Path) -> Result<Iso, String> {
        let mut file = std::fs::File::open(path).map_err(|e| e.to_string())?;
        let mut best: Option<(bool, (u32, u32))> = None;
        for sector in 16..40u64 {
            let Ok(d) = read_at(&mut file, sector * SECTOR, 2048) else { break };
            if &d[1..6] != b"CD001" {
                break;
            }
            let le32 = |o: usize| u32::from_le_bytes([d[o], d[o + 1], d[o + 2], d[o + 3]]);
            let root = (le32(156 + 2), le32(156 + 10));
            match d[0] {
                1 if best.is_none() => best = Some((false, root)),
                2 if d[88] == b'%' && d[89] == b'/' => best = Some((true, root)), // Joliet: long Unicode names
                255 => break,
                _ => {}
            }
        }
        let (joliet, root) = best.ok_or("not an ISO 9660 disc image")?;
        Ok(Iso { file, joliet, root })
    }

    fn dir(&mut self, lba: u32, size: u32) -> Result<Vec<(String, bool, u32, u32)>, String> {
        let data = read_at(&mut self.file, lba as u64 * SECTOR, (size as usize).min(1 << 20))?;
        let mut out = Vec::new();
        let mut p = 0;
        while p < data.len() {
            let len = data[p] as usize;
            if len == 0 {
                p = (p / 2048 + 1) * 2048; // records never cross a sector: skip the padding
                continue;
            }
            if p + len > data.len() || len < 34 {
                break;
            }
            let r = &data[p..p + len];
            let (ext, sz, flags, nl) = (u32::from_le_bytes([r[2], r[3], r[4], r[5]]), u32::from_le_bytes([r[10], r[11], r[12], r[13]]), r[25], r[32] as usize);
            if 33 + nl <= len && nl > 0 && !(nl == 1 && (r[33] == 0 || r[33] == 1)) {
                let raw = &r[33..33 + nl];
                let name = if self.joliet {
                    let u: Vec<u16> = raw.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
                    String::from_utf16_lossy(&u)
                } else {
                    String::from_utf8_lossy(raw).into_owned()
                };
                let name = name.split(';').next().unwrap_or("").to_string();
                out.push((name, flags & 2 != 0, ext, sz));
            }
            p += len;
        }
        Ok(out)
    }
}

pub fn iso_pictures(path: &Path, limit: usize) -> Result<Vec<Piece>, String> {
    let mut iso = Iso::open(path)?;
    let mut out = Vec::new();
    let mut stack = vec![(iso.root, 0usize)];
    let mut visited = 0;
    while let Some(((lba, size), depth)) = stack.pop() {
        visited += 1;
        if visited > 20_000 || depth > 12 {
            break;
        }
        for (name, is_dir, ext_lba, sz) in iso.dir(lba, size).unwrap_or_default() {
            if is_dir {
                stack.push(((ext_lba, sz), depth + 1));
            } else if is_picture_name(&name) && out.len() < limit {
                nv_codecs::resources::need_memory(sz as u64).map_err(|e| format!("{name}: {e}"))?;
                if let Ok(bytes) = read_at(&mut iso.file, ext_lba as u64 * SECTOR, sz as usize) {
                    out.push(Piece { name, bytes });
                }
            }
        }
    }
    Ok(out)
}

// ---- camera on a cable or a card: a folder the pictures appear in ---------------------------------------------------------

/// What a tether watch has seen: files whose size has stopped changing are reported once.
/// A file is only reported after its size stayed the same over two polls, so a writer that
/// pauses briefly mid-file (a slow Wi-Fi transfer) is not mistaken for finished; and when the
/// importer says a reported file could not be imported (`note_failed`), the watch reports it
/// again if its size later changes (the writer had only paused, then carried on).
#[derive(Default)]
pub struct Watch {
    seen: std::collections::HashSet<PathBuf>,
    /// path -> (size, consecutive polls at that size)
    pending: std::collections::HashMap<PathBuf, (u64, u32)>,
    /// path -> size at which its import last failed (see `note_failed`)
    failed: std::collections::HashMap<PathBuf, u64>,
}

impl Watch {
    /// Start from what is there now (only pictures that arrive afterwards count).
    pub fn new(dir: &Path) -> Watch {
        let mut w = Watch::default();
        for p in list_pictures(dir) {
            w.seen.insert(p);
        }
        w
    }

    /// Call every half second or so: the new, finished pictures since the last call.
    pub fn poll(&mut self, dir: &Path) -> Vec<PathBuf> {
        let mut ready = Vec::new();
        for p in list_pictures(dir) {
            let size = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
            if let Some(&was) = self.failed.get(&p) {
                if size != was && size > 0 {
                    // The writer resumed after the failed attempt: watch it again from the new size.
                    self.failed.remove(&p);
                    self.seen.remove(&p);
                    self.pending.insert(p, (size, 0));
                }
                continue;
            }
            if self.seen.contains(&p) {
                continue;
            }
            match self.pending.get(&p).copied() {
                // Same size for the second poll in a row (three sightings): finished.
                Some((was, stable)) if was == size && size > 0 && stable >= 1 => {
                    self.pending.remove(&p);
                    self.seen.insert(p.clone());
                    ready.push(p);
                }
                Some((was, stable)) if was == size && size > 0 => {
                    self.pending.insert(p, (size, stable + 1));
                }
                _ => {
                    self.pending.insert(p, (size, 0));
                }
            }
        }
        ready
    }

    /// An import of these files failed (unreadable, or not a picture yet). Remember their size:
    /// if a file later changes size its writer had only paused mid-file, and `poll` reports it
    /// again once it settles. A file whose size never changes is never reported twice.
    pub fn note_failed(&mut self, paths: &[PathBuf]) {
        for p in paths {
            let size = std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
            self.failed.insert(p.clone(), size);
        }
    }
}

fn list_pictures(dir: &Path) -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_file() && p.extension().is_some_and(|x| nv_codecs::is_supported_ext(&x.to_string_lossy())) && !nv_codecs::is_code_ext(&p.extension().unwrap().to_string_lossy()) {
                v.push(p);
            }
        }
    }
    v
}

// ---- Windows Image Acquisition (scanner, USB camera) via PowerShell ---------------------------------------------------------------

/// A PowerShell script that shows Windows' own scan / camera dialog and saves the result as PNG at `out` (the file is not
/// there when the user cancelled). `camera` = pictures from a camera instead of a scanner.
pub fn wia_script(out: &Path, camera: bool) -> String {
    format!(
        "$ErrorActionPreference='Stop'\n$dlg = New-Object -ComObject WIA.CommonDialog\n$img = $dlg.ShowAcquireImage({}, 1, 131072, '{{B96B3CAF-0728-11D3-9D7B-0000F81EF32E}}', $false, $true, $false)\nif ($img -ne $null) {{ $img.SaveFile('{}') }}\n",
        if camera { 2 } else { 1 },
        out.display().to_string().replace('\'', "''")
    )
}

/// A script that takes a picture with the first WIA camera that supports it and saves it at `out`.
/// Only items with a size count as pictures: a camera's item list can end with a folder item
/// (Canon ends with MISC), which has no picture to transfer. After the capture command the
/// script waits for a new sized item to appear (a RAW write can take seconds).
pub fn wia_take_picture_script(out: &Path) -> String {
    format!(
        "$ErrorActionPreference='Stop'\n$mgr = New-Object -ComObject WIA.DeviceManager\n$info = $mgr.DeviceInfos | Where-Object {{ $_.Type -eq 2 }} | Select-Object -First 1\nif ($info -eq $null) {{ Write-Output 'NO-CAMERA'; exit 3 }}\n$dev = $info.Connect()\n$sized = {{ param($d) @($d.Items | Where-Object {{ $sz = [int64]0; try {{ $sz = [int64]$_.Properties.Item('Item Size').Value }} catch {{}}; $sz -gt 0 }}) }}\n$before = @((& $sized $dev)).Count\n$null = $dev.ExecuteCommand('{{AF933CAC-ACAD-11D2-A093-00C04F72DC3C}}')\n$item = $null\nfor ($i = 0; $i -lt 20; $i++) {{ $now = @((& $sized $dev)); if ($now.Count -gt $before) {{ $item = $now | Select-Object -Last 1; break }}; Start-Sleep -Milliseconds 500 }}\nif ($item -eq $null) {{ $all = @((& $sized $dev)); if ($all.Count -gt 0) {{ $item = $all | Select-Object -Last 1 }} }}\nif ($item -eq $null) {{ exit 4 }}\n$img = $item.Transfer('{{B96B3CAF-0728-11D3-9D7B-0000F81EF32E}}')\n$img.SaveFile('{}')\n",
        out.display().to_string().replace('\'', "''")
    )
}

/// A PowerShell script that shoots with the first Canon EOS camera through the Canon EDSDK
/// (the runtime Canon ships with EOS Utility / DPP) and downloads the new picture(s) into
/// `out_dir`, printing one `FILE|<path>|<bytes>` line per downloaded file (exit 0 = captured,
/// 2 = no EDSDK library, 3 = no Canon camera, 4 = nothing captured). `dll_candidates` are the
/// EDSDK.dll paths to try in order (the script picks the first that exists for its own bitness).
///
/// WIA cannot do this on Canon bodies (their driver answers the capture command with
/// E_NOTIMPL and refuses transfers), so this is the remote-shooting path for Canon; the caller
/// falls back to the WIA scripts when it produces nothing. The script must run in a process
/// whose bitness matches the DLL (the caller picks 32-bit PowerShell when only the 32-bit
/// EOS Utility runtime is installed) and pumps Windows messages on its STA main thread, which
/// EDSDK event delivery on Windows requires. The flow follows the open-source tether apps
/// Where a captured picture is saved: downloaded to this PC, kept on the camera's card, or both.
/// The EDSDK values are `EdsSaveTo` (Camera 1, Host 2, Both = Camera|Host); libgphoto2 has no
/// both-switch of its own, so there "both" is download-plus-keep (see `gphoto2_capture_args`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CaptureSaveTo {
    Host,
    Card,
    Both,
}

impl CaptureSaveTo {
    /// The `EdsSaveTo` value for the EDSDK script.
    pub fn eds_value(self) -> u32 {
        match self {
            CaptureSaveTo::Card => 1,
            CaptureSaveTo::Host => 2,
            CaptureSaveTo::Both => 3,
        }
    }
}

/// (digiCamControl, edsdk-python): open session, SaveTo per `save_to`, EdsSetCapacity (without it the
/// camera answers CARD_NG), capture, download each transfer-requested item through a file
/// stream sized from its directory info, with an enumeration fallback for card-saved shots
/// (skipped for card-only captures, which are reported with a `CARDONLY|1` line instead).
pub fn eds_take_picture_script(out_dir: &Path, dll_candidates: &[PathBuf], cam_index: usize, save_to: CaptureSaveTo) -> String {
    let cands: Vec<String> = dll_candidates
        .iter()
        .map(|p| format!("'{}'", p.display().to_string().replace('\'', "''")))
        .collect();
    EDS_TAKE_PICTURE_SCRIPT
        .replace("__OUTDIR__", &out_dir.display().to_string().replace('\'', "''"))
        .replace("__CANDS__", &cands.join(", "))
        .replace("__CAMIDX__", &cam_index.to_string())
        .replace("__SAVE_TO__", &save_to.eds_value().to_string())
        .replace("__ENUM_DL__", if save_to == CaptureSaveTo::Card { "0" } else { "1" })
}

const EDS_TAKE_PICTURE_SCRIPT: &str = r##"$ErrorActionPreference='Continue'
$outDir = '__OUTDIR__'
New-Item -ItemType Directory -Force $outDir | Out-Null
$cands = @(__CANDS__)
$dll = $cands | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $dll) { Write-Output 'NO-EDSDK-DLL'; exit 2 }
$code = @'
using System;
using System.Collections.Generic;
using System.IO;
using System.Runtime.InteropServices;
public static class CanonEds {
  [DllImport("__DLLPATH__", CallingConvention=CallingConvention.StdCall)] public static extern uint EdsInitializeSDK();
  [DllImport("__DLLPATH__", CallingConvention=CallingConvention.StdCall)] public static extern uint EdsTerminateSDK();
  [DllImport("__DLLPATH__", CallingConvention=CallingConvention.StdCall)] public static extern uint EdsGetCameraList(out IntPtr outRef);
  [DllImport("__DLLPATH__", CallingConvention=CallingConvention.StdCall)] public static extern uint EdsGetChildCount(IntPtr inRef, out uint outCount);
  [DllImport("__DLLPATH__", CallingConvention=CallingConvention.StdCall)] public static extern uint EdsGetChildAtIndex(IntPtr inRef, int inIndex, out IntPtr outRef);
  [DllImport("__DLLPATH__", CallingConvention=CallingConvention.StdCall)] public static extern uint EdsOpenSession(IntPtr inRef);
  [DllImport("__DLLPATH__", CallingConvention=CallingConvention.StdCall)] public static extern uint EdsCloseSession(IntPtr inRef);
  [DllImport("__DLLPATH__", CallingConvention=CallingConvention.StdCall)] public static extern uint EdsRelease(IntPtr inRef);
  [DllImport("__DLLPATH__", CallingConvention=CallingConvention.StdCall)] public static extern uint EdsSetPropertyData(IntPtr inRef, uint inPropID, int inParam, int inSize, IntPtr inData);
  [DllImport("__DLLPATH__", CallingConvention=CallingConvention.StdCall)] public static extern uint EdsSendCommand(IntPtr inRef, uint inCommand, int inParam);
  [DllImport("__DLLPATH__", CallingConvention=CallingConvention.StdCall)] public static extern uint EdsGetDirectoryItemInfo(IntPtr inRef, byte[] outInfo);
  [DllImport("__DLLPATH__", CallingConvention=CallingConvention.StdCall)] public static extern uint EdsCreateFileStream([MarshalAs(UnmanagedType.LPStr)] string inFileName, uint inDisposition, uint inAccess, out IntPtr outStream);
  [DllImport("__DLLPATH__", CallingConvention=CallingConvention.StdCall)] public static extern uint EdsDownload(IntPtr inRef, uint inReadSize, IntPtr inStream);
  [DllImport("__DLLPATH__", CallingConvention=CallingConvention.StdCall)] public static extern uint EdsDownloadComplete(IntPtr inRef);
  [StructLayout(LayoutKind.Sequential, Pack=8)] public struct EdsCapacity { public int NumberOfFreeClusters; public uint BytesPerSector; public int Reset; }
  [DllImport("__DLLPATH__", CallingConvention=CallingConvention.StdCall)] public static extern uint EdsSetCapacity(IntPtr inRef, EdsCapacity inCapacity);
  public delegate uint Handler(uint inEvent, IntPtr inRef, IntPtr inContext);
  [DllImport("__DLLPATH__", CallingConvention=CallingConvention.StdCall)] public static extern uint EdsSetObjectEventHandler(IntPtr inRef, uint inEvent, Handler inHandler, IntPtr inContext);
  [DllImport("__DLLPATH__", CallingConvention=CallingConvention.StdCall)] public static extern uint EdsSetCameraStateEventHandler(IntPtr inRef, uint inEvent, Handler inHandler, IntPtr inContext);
  public static readonly List<string> Downloaded = new List<string>();
  public static readonly List<string> Log = new List<string>();
  public static string OutDir = "";
  private static readonly object _lock = new object();
  public static Handler ObjHandler = OnObject;
  public static Handler StateHandler = OnState;
  private static string AnsiZ(byte[] b, int off) { int end = off; while (end < b.Length && b[end] != 0) end++; return System.Text.Encoding.ASCII.GetString(b, off, end - off); }
  public static uint TryDownload(IntPtr item, string path) {
    byte[] info = new byte[512];
    uint ei = EdsGetDirectoryItemInfo(item, info);
    uint size = ei == 0 ? BitConverter.ToUInt32(info, 0) : 0;
    IntPtr stream = IntPtr.Zero;
    uint e = EdsCreateFileStream(path, 1, 2, out stream); // CreateAlways, ReadWrite
    if (e != 0) return e;
    uint last = EdsDownload(item, size, stream);
    EdsDownloadComplete(item);
    EdsRelease(stream);
    return last;
  }
  public static uint OnObject(uint ev, IntPtr r, IntPtr ctx) {
    try {
      lock (_lock) Log.Add("OBJ 0x" + ev.ToString("X"));
      if (ev == 0x208 && r != IntPtr.Zero) {
        byte[] info = new byte[512];
        uint e1 = EdsGetDirectoryItemInfo(r, info);
        string fn = AnsiZ(info, 16);
        if (fn.Length == 0) fn = "eds-download.bin";
        string path = Path.Combine(OutDir, fn);
        string orig = path; int n = 1;
        while (File.Exists(path)) { path = orig + "." + n; n++; }
        uint e2 = TryDownload(r, path);
        lock (_lock) { if (e2 == 0) Downloaded.Add(path); }
        EdsRelease(r);
      }
    } catch (Exception) { }
    return 0;
  }
  public static uint OnState(uint ev, IntPtr r, IntPtr ctx) { lock (_lock) Log.Add("STATE 0x" + ev.ToString("X")); return 0; }
}
'@
$code = $code.Replace('__DLLPATH__', $dll.Replace('\', '\\'))
Add-Type -ReferencedAssemblies System.Windows.Forms -TypeDefinition $code
[CanonEds]::OutDir = $outDir
$script:inited = $false; $script:opened = $false
$script:cam = [IntPtr]::Zero; $script:list = [IntPtr]::Zero; $script:allRefs = @()
function Cleanup {
    if ($script:opened) { [void][CanonEds]::EdsCloseSession($script:cam); $script:opened = $false }
    foreach ($r in $script:allRefs) { [void][CanonEds]::EdsRelease($r) }
    $script:allRefs = @()
    if ($script:cam -ne [IntPtr]::Zero) { [void][CanonEds]::EdsRelease($script:cam) }
    if ($script:list -ne [IntPtr]::Zero) { [void][CanonEds]::EdsRelease($script:list) }
    if ($script:inited) { [void][CanonEds]::EdsTerminateSDK(); $script:inited = $false }
}
function NoteErr($step, $e) { if ($e -ne 0) { Write-Output ("ERR|$step|0x{0:X8}" -f $e) } }
function Walk($refObj, $depth, $acc) {
    $c = 0; $e = [CanonEds]::EdsGetChildCount($refObj, [ref]$c)
    if ($e -ne 0) { $script:walkFailed = $true; return }
    for ($i = 0; $i -lt $c; $i++) {
        $child = [IntPtr]::Zero
        $e = [CanonEds]::EdsGetChildAtIndex($refObj, $i, [ref]$child); if ($e -ne 0 -or $child -eq [IntPtr]::Zero) { continue }
        $script:allRefs += $child
        $info = New-Object byte[] 512
        $e = [CanonEds]::EdsGetDirectoryItemInfo($child, $info)
        $fn = ""; $isf = -1
        if ($e -eq 0) {
            $isf = [BitConverter]::ToInt32($info, 4)
            $end = 16; while ($end -lt 512 -and $info[$end] -ne 0) { $end++ }
            $fn = [Text.Encoding]::ASCII.GetString($info, 16, $end - 16)
        }
        if ($isf -eq 0 -and $fn) { $null = $acc.Add(@{ ref = $child; name = $fn }) }
        elseif ($depth -lt 3) { Walk $child ($depth + 1) $acc }
    }
}
$e = [CanonEds]::EdsInitializeSDK(); NoteErr 'Init' $e
if ($e -ne 0) { Cleanup; exit 4 }
$script:inited = $true
$e = [CanonEds]::EdsGetCameraList([ref]$script:list); NoteErr 'GetCameraList' $e
$count = 0; [void][CanonEds]::EdsGetChildCount($script:list, [ref]$count)
if ($count -lt 1) { Write-Output 'NO-CAMERA'; Cleanup; exit 3 }
[void][CanonEds]::EdsGetChildAtIndex($script:list, __CAMIDX__, [ref]$script:cam)
$e = [CanonEds]::EdsOpenSession($script:cam); NoteErr 'OpenSession' $e
if ($e -ne 0) { Cleanup; exit 4 }
$script:opened = $true
[void][CanonEds]::EdsSetObjectEventHandler($script:cam, 0x200, [CanonEds]::ObjHandler, [IntPtr]::Zero)
[void][CanonEds]::EdsSetCameraStateEventHandler($script:cam, 0x300, [CanonEds]::StateHandler, [IntPtr]::Zero)
$buf = [Runtime.InteropServices.Marshal]::AllocHGlobal(16)
[Runtime.InteropServices.Marshal]::WriteInt32($buf, 0, __SAVE_TO__)
$e = [CanonEds]::EdsSetPropertyData($script:cam, 0x0B, 0, 4, $buf); NoteErr 'SetSaveTo' $e
[Runtime.InteropServices.Marshal]::FreeHGlobal($buf)
$cap = New-Object CanonEds+EdsCapacity
$cap.NumberOfFreeClusters = 2147483647
$cap.BytesPerSector = 512
$cap.Reset = 1
$e = [CanonEds]::EdsSetCapacity($script:cam, $cap); NoteErr 'SetCapacity' $e
$script:walkFailed = $false
$before = New-Object System.Collections.ArrayList
Walk $script:cam 0 $before
$beforeNames = @($before | ForEach-Object { $_.name })
foreach ($r in $script:allRefs) { [void][CanonEds]::EdsRelease($r) }
$script:allRefs = @()
function Pump($seconds) {
    $script:lastChange = [DateTime]::Now; $script:deadline = [DateTime]::Now.AddSeconds($seconds); $script:lastDl = [CanonEds]::Downloaded.Count
    $timer = New-Object System.Windows.Forms.Timer
    $timer.Interval = 300
    $timer.Add_Tick({
        $c = [CanonEds]::Downloaded.Count
        if ($c -ne $script:lastDl) { $script:lastDl = $c; $script:lastChange = [DateTime]::Now }
        $created = @([CanonEds]::Log | Where-Object { $_ -match 'OBJ 0x204' }).Count
        $settle = ($c -gt 0 -or $created -ge 2) -and (([DateTime]::Now - $script:lastChange).TotalSeconds -ge 4)
        if ($settle -or [DateTime]::Now -gt $script:deadline) { $timer.Stop(); [System.Windows.Forms.Application]::Exit() }
    })
    $timer.Start()
    [System.Windows.Forms.Application]::Run()
}
for ($attempt = 1; $attempt -le 3; $attempt++) {
    if ($attempt -lt 3) {
        $e = [CanonEds]::EdsSendCommand($script:cam, 0, 0); NoteErr "TakePicture#$attempt" $e
    } else {
        $e = [CanonEds]::EdsSendCommand($script:cam, 4, 3); NoteErr 'PressComplete' $e
        Start-Sleep -Milliseconds 300
        [void][CanonEds]::EdsSendCommand($script:cam, 4, 0)
    }
    Pump 14
    $createdNow = @([CanonEds]::Log | Where-Object { $_ -match 'OBJ 0x204' }).Count
    if ($createdNow -ge 1 -or [CanonEds]::Downloaded.Count -gt 0) { break }
    Start-Sleep -Milliseconds 800
}
if (-not $script:walkFailed) {
    Start-Sleep -Seconds 1
    $after = New-Object System.Collections.ArrayList
    Walk $script:cam 0 $after
    $dlNames = @([CanonEds]::Downloaded | ForEach-Object { [IO.Path]::GetFileName($_) })
    $newOnCard = @($after | Where-Object { ($beforeNames -notcontains $_.name) -and ($dlNames -notcontains $_.name) })
    if (__SAVE_TO__ -eq 1 -and $newOnCard.Count -gt 0) { Write-Output 'CARDONLY|1' }
    if (__ENUM_DL__ -eq 1) {
        foreach ($it in $newOnCard) {
            $path = Join-Path $outDir $it.name
            $dpath = $path; $n = 1
            while (Test-Path $dpath) { $dpath = $path + "." + $n; $n++ }
            $e = [CanonEds]::TryDownload($it.ref, $dpath)
            if ($e -eq 0 -and (Test-Path $dpath)) { [CanonEds]::Downloaded.Add($dpath) } else { NoteErr 'EnumDownload' $e }
        }
    }
}
foreach ($f in [CanonEds]::Downloaded) {
    if (Test-Path $f) { Write-Output ("FILE|" + $f + "|" + (Get-Item $f).Length) }
}
$got = [CanonEds]::Downloaded.Count
Cleanup
if ($got -gt 0) { exit 0 } else { exit 4 }
"##;

/// Arguments for capturing one picture with libgphoto2's command line tool, per save destination.
/// Host downloads the picture into the process's working directory (an empty temp folder prepared
/// by the caller, so every file in it afterwards came from this capture) and does not keep it on
/// the camera; Both adds `--keep` so the card copy stays too (best-effort: the caller also asks
/// for `capturetarget=Card`, which only some bodies offer); Card captures without downloading, so
/// nothing lands in the folder. This is the brand-independent PTP path (digiKam/darktable/
/// Entangle use the same library): Nikon, Sony, Fujifilm, OM System and other PTP cameras whose
/// vendor SDKs NuImporter does not speak. Capture support still varies by model in libgphoto2's
/// own support list.
pub fn gphoto2_capture_args(save_to: CaptureSaveTo) -> Vec<&'static str> {
    match save_to {
        CaptureSaveTo::Host => vec!["--capture-image-and-download"],
        CaptureSaveTo::Both => vec!["--keep", "--capture-image-and-download"],
        CaptureSaveTo::Card => vec!["--capture-image"],
    }
}

/// Camera (name, port) pairs from `gphoto2 --auto-detect` output (`Model` / `Port` columns,
/// port last): header and separator lines give nothing, a line without a port-like last token
/// neither. The port (`usb:001,005`) is what `--port` needs to address one of several cameras.
pub fn parse_gphoto2_detect_ports(out: &str) -> Vec<(String, String)> {
    out.lines()
        .filter_map(|line| {
            let toks: Vec<&str> = line.split_whitespace().collect();
            if toks.len() < 2 || !toks[toks.len() - 1].contains(':') {
                return None;
            }
            Some((toks[..toks.len() - 1].join(" "), toks[toks.len() - 1].to_string()))
        })
        .collect()
}

/// Camera names from `gphoto2 --auto-detect` output (see `parse_gphoto2_detect_ports`).
pub fn parse_gphoto2_detect(out: &str) -> Vec<String> {
    parse_gphoto2_detect_ports(out).into_iter().map(|(n, _)| n).collect()
}

/// A script that prints one line per WIA device: `scanner|name` or `camera|name`.
pub fn wia_list_script() -> &'static str {
    "$ErrorActionPreference='SilentlyContinue'\n$mgr = New-Object -ComObject WIA.DeviceManager\nforeach ($d in $mgr.DeviceInfos) { $t = if ($d.Type -eq 1) { 'scanner' } elseif ($d.Type -eq 2) { 'camera' } else { 'other' }; Write-Output ($t + '|' + $d.Properties.Item('Name').Value) }\n"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_follow_the_pattern_and_stay_safe() {
        let n = file_name("{source} {date} {time} {n}", "Screenshot", 1_748_790_605, 0, 7, "png");
        assert_eq!(n, "Screenshot 2025-06-01 15-10-05 007.png");
        assert_eq!(file_name("a/b:{source}", "Scan", 0, 0, 1, "jpg"), "a_b_Scan.jpg");
        assert_eq!(file_name("  ", "Scan", 0, 0, 1, "jpg"), "Scan.jpg");
    }

    #[test]
    fn a_picture_is_saved_in_the_chosen_format_and_never_overwrites() {
        let dir = std::env::temp_dir().join(format!("nv_import_{}", std::process::id()));
        let mut prefs = Prefs::default();
        prefs.import_dir = dir.display().to_string();
        prefs.import_name = "pic".into();
        prefs.import_format = "qoi".into();
        let rgba = vec![200u8; 4 * 4 * 4];
        let a = save_picture(&prefs, None, Source::Clipboard, 4, 4, rgba.clone(), 0).unwrap();
        let b = save_picture(&prefs, None, Source::Clipboard, 4, 4, rgba, 0).unwrap();
        assert_eq!(a.file_name().unwrap(), "pic.qoi");
        assert_eq!(b.file_name().unwrap(), "pic (2).qoi");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_iso_9660_image_gives_its_pictures() {
        // Build a tiny ISO by hand: PVD at sector 16, terminator at 17, root directory at 20 with one file, data at 21.
        let png = {
            let mut v = Vec::new();
            let mut e = png::Encoder::new(&mut v, 2, 2);
            e.set_color(png::ColorType::Rgb);
            e.set_depth(png::BitDepth::Eight);
            e.write_header().unwrap().write_image_data(&[255u8; 12]).unwrap();
            v
        };
        let mut iso = vec![0u8; 22 * 2048 + 2048];
        let rec = |name: &str, lba: u32, size: u32, dir: bool| {
            let mut r = vec![0u8; 33 + name.len() + (name.len() + 1) % 2];
            r[0] = r.len() as u8;
            r[2..6].copy_from_slice(&lba.to_le_bytes());
            r[10..14].copy_from_slice(&size.to_le_bytes());
            r[25] = if dir { 2 } else { 0 };
            r[32] = name.len() as u8;
            r[33..33 + name.len()].copy_from_slice(name.as_bytes());
            r
        };
        let pvd = 16 * 2048;
        iso[pvd] = 1;
        iso[pvd + 1..pvd + 6].copy_from_slice(b"CD001");
        let root = rec("\0", 20, 2048, true);
        iso[pvd + 156..pvd + 156 + root.len()].copy_from_slice(&root);
        iso[17 * 2048] = 255;
        iso[17 * 2048 + 1..17 * 2048 + 6].copy_from_slice(b"CD001");
        let file = rec("PHOTO.PNG;1", 21, png.len() as u32, false);
        iso[20 * 2048..20 * 2048 + file.len()].copy_from_slice(&file);
        iso[21 * 2048..21 * 2048 + png.len()].copy_from_slice(&png);
        let p = std::env::temp_dir().join(format!("nv_iso_{}.iso", std::process::id()));
        std::fs::write(&p, &iso).unwrap();
        let pieces = iso_pictures(&p, 10).unwrap();
        assert_eq!(pieces.len(), 1);
        assert_eq!(pieces[0].name, "PHOTO.PNG");
        assert_eq!(pieces[0].bytes, png);
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn a_tether_watch_reports_a_picture_once_it_stops_growing() {
        let dir = std::env::temp_dir().join(format!("nv_tether_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("old.png"), b"x").unwrap();
        let mut w = Watch::new(&dir);
        assert!(w.poll(&dir).is_empty(), "what was there before the watch is not new");
        std::fs::write(dir.join("new.jpg"), b"abc").unwrap();
        assert!(w.poll(&dir).is_empty(), "first sight: the size may still be changing");
        std::fs::write(dir.join("new.jpg"), b"abcdef").unwrap();
        assert!(w.poll(&dir).is_empty(), "it grew");
        assert!(w.poll(&dir).is_empty(), "first unchanged poll: a writer may only be pausing");
        let ready = w.poll(&dir);
        assert_eq!(ready.len(), 1);
        assert!(w.poll(&dir).is_empty(), "reported once");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_failed_tether_import_is_retried_after_the_writer_resumes() {
        let dir = std::env::temp_dir().join(format!("nv_tether_retry_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("part.jpg");
        let mut w = Watch::new(&dir);
        std::fs::write(&file, b"abc").unwrap();
        assert!(w.poll(&dir).is_empty());
        assert!(w.poll(&dir).is_empty());
        let ready = w.poll(&dir);
        assert_eq!(ready.len(), 1);
        // The import failed on this partial file: while its size does not change it is not retried.
        w.note_failed(&ready);
        assert!(w.poll(&dir).is_empty(), "unchanged size: not reported again");
        // The writer resumes and finishes: the file is watched and reported again.
        std::fs::write(&file, b"abcdef").unwrap();
        assert!(w.poll(&dir).is_empty(), "resumed: first sight at the new size");
        assert!(w.poll(&dir).is_empty(), "settling");
        let ready = w.poll(&dir);
        assert_eq!(ready.len(), 1, "the finished file is reported again");
        assert!(w.poll(&dir).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn scripts_name_the_wia_objects_and_quote_paths() {
        let s = wia_script(Path::new("C:\\Users\\O'Neil\\scan.png"), false);
        assert!(s.contains("WIA.CommonDialog") && s.contains("O''Neil"));
        assert!(wia_script(Path::new("x"), true).contains("ShowAcquireImage(2"));
        assert!(wia_take_picture_script(Path::new("x")).contains("AF933CAC"));
        // The transfer must pick a sized picture item, never a trailing folder item (Canon: MISC).
        let take = wia_take_picture_script(Path::new("x"));
        assert!(take.contains("Item Size") && take.contains("Select-Object -Last 1"));
        // The EDSDK capture script: right API calls (incl. the capacity notice without which a
        // Canon body answers CARD_NG), output folder and DLL candidates substituted, quotes escaped.
        let eds = eds_take_picture_script(
            Path::new("C:\\Users\\O'Neil\\eds"),
            &[PathBuf::from("C:\\Canon\\EU2\\EDSDK.dll"), PathBuf::from("C:\\Canon\\EU3\\EDSDK.dll")],
            2,
            CaptureSaveTo::Host,
        );
        assert!(eds.contains("EdsGetChildAtIndex($script:list, 2,"));
        assert!(eds.contains("EdsInitializeSDK") && eds.contains("EdsSetCapacity") && eds.contains("EdsDownload"));
        assert!(eds.contains("FILE|") && eds.contains("O''Neil\\eds") && eds.contains("EU2\\EDSDK.dll"));
        assert!(eds.contains("WriteInt32($buf, 0, 2)"), "Host is EdsSaveTo 2");
        assert!(!eds.contains("__OUTDIR__") && !eds.contains("__CANDS__") && !eds.contains("__SAVE_TO__") && !eds.contains("__ENUM_DL__"));
        // Card-only: SaveTo 1, no enumeration download, and the CARDONLY|1 report line.
        let eds_card = eds_take_picture_script(Path::new("C:\\eds"), &[PathBuf::from("C:\\Canon\\EU2\\EDSDK.dll")], 0, CaptureSaveTo::Card);
        assert!(eds_card.contains("WriteInt32($buf, 0, 1)"), "Card is EdsSaveTo 1");
        assert!(eds_card.contains("CARDONLY|1") && eds_card.contains("if (0 -eq 1)"), "card-only skips the enumeration download");
        let eds_both = eds_take_picture_script(Path::new("C:\\eds"), &[PathBuf::from("C:\\Canon\\EU2\\EDSDK.dll")], 0, CaptureSaveTo::Both);
        assert!(eds_both.contains("WriteInt32($buf, 0, 3)"), "Both is EdsSaveTo 3");
        // libgphoto2 auto-detect parsing and capture arguments per save destination.
        assert_eq!(gphoto2_capture_args(CaptureSaveTo::Host), ["--capture-image-and-download"]);
        assert_eq!(gphoto2_capture_args(CaptureSaveTo::Both), ["--keep", "--capture-image-and-download"]);
        assert_eq!(gphoto2_capture_args(CaptureSaveTo::Card), ["--capture-image"]);
        let detect = "Model                          Port\n----------------------------------------------------------\nCanon EOS 60D                  usb:001,005\nNikon DSC D5300                usb:001,006\n";
        assert_eq!(parse_gphoto2_detect(detect), ["Canon EOS 60D", "Nikon DSC D5300"]);
        assert!(parse_gphoto2_detect("").is_empty() && parse_gphoto2_detect("no cameras found\n").is_empty());
        assert!(wia_list_script().contains("DeviceInfos"));
    }

    #[test]
    fn container_and_picture_names() {
        assert!(is_container(Path::new("a.PPTX")) && is_container(Path::new("d.iso")) && !is_container(Path::new("a.jpg")));
        assert!(is_picture_name("ppt/media/image1.PNG") && !is_picture_name("ppt/slides/slide1.xml") && !is_picture_name("__MACOSX/x.jpg"));
    }

    #[test]
    fn a_card_gives_its_dcim_pictures_and_pictures_and_root() {
        // A fake card: DCIM\100CANON, Pictures\2026, loose files in the root, and a deep
        // folder tree that an import must not descend into.
        let root = std::env::temp_dir().join(format!("nv_card_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let put = |rel: &str| {
            let p = root.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, b"x").unwrap();
        };
        put("DCIM\\100CANON\\IMG_0001.JPG");
        put("DCIM\\100CANON\\IMG_0002.CR2");
        put("DCIM\\100CANON\\notes.txt");
        put("DCIM\\100CANON\\deep\\deeper\\IMG_0003.JPG");
        put("Pictures\\2026\\holiday.png");
        put("loose.webp");
        put("Videos\\2026\\clip.mp4");
        put("Photos\\IMG_0009.JPG");
        let got: Vec<String> = drive_picture_files(&root, 500)
            .iter()
            .map(|p| p.strip_prefix(&root).unwrap().to_string_lossy().replace('\\', "/"))
            .collect();
        assert_eq!(
            got,
            [
                "DCIM/100CANON/IMG_0001.JPG",
                "DCIM/100CANON/IMG_0002.CR2",
                "Pictures/2026/holiday.png",
                "loose.webp",
            ],
            "DCIM (deep enough for the camera layout), Pictures and the root only: not Videos, not Photos\\"
        );
        // The cap cuts the list, and a missing tree is simply empty.
        assert_eq!(drive_picture_files(&root, 2).len(), 2);
        assert!(drive_picture_files(&root.join("nope"), 10).is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_card_scan_finds_every_file_in_order_and_categories() {
        let root = std::env::temp_dir().join(format!("nv_scan_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let put = |rel: &str, bytes: usize| {
            let p = root.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, vec![b'x'; bytes]).unwrap();
        };
        put("DCIM\\100CANON\\IMG_0002.JPG", 30);
        put("DCIM\\100CANON\\IMG_0001.CR2", 10);
        put("DCIM\\100CANON\\IMG_0001.JPG", 20);
        put("PRIVATE\\clip.MP4", 40);
        put("notes.txt", 5);
        put("$RECYCLE.BIN\\old.jpg", 99);
        let rels = |v: &[CardFile]| v.iter().map(|f| f.rel.clone()).collect::<Vec<_>>();
        // Card order: the walk (names sorted, folders as met). Size order is largest first.
        assert_eq!(
            rels(&scan_card_files(&root, TransferOrder::Card)),
            ["DCIM/100CANON/IMG_0001.CR2", "DCIM/100CANON/IMG_0001.JPG", "DCIM/100CANON/IMG_0002.JPG", "notes.txt", "PRIVATE/clip.MP4"]
        );
        assert_eq!(
            rels(&scan_card_files(&root, TransferOrder::Size)),
            ["PRIVATE/clip.MP4", "DCIM/100CANON/IMG_0002.JPG", "DCIM/100CANON/IMG_0001.JPG", "DCIM/100CANON/IMG_0001.CR2", "notes.txt"]
        );
        assert_eq!(
            rels(&scan_card_files(&root, TransferOrder::Name)),
            ["DCIM/100CANON/IMG_0001.CR2", "DCIM/100CANON/IMG_0001.JPG", "DCIM/100CANON/IMG_0002.JPG", "notes.txt", "PRIVATE/clip.MP4"]
        );
        // By type: pictures first (extension, then name), then video, then the rest.
        assert_eq!(
            rels(&scan_card_files(&root, TransferOrder::Type)),
            ["DCIM/100CANON/IMG_0001.CR2", "DCIM/100CANON/IMG_0001.JPG", "DCIM/100CANON/IMG_0002.JPG", "PRIVATE/clip.MP4", "notes.txt"]
        );
        assert!(scan_card_files(&root, TransferOrder::Card).iter().all(|f| f.modified_secs > 0));
        assert_eq!(
            scan_card_folders(&root),
            ["DCIM", "DCIM/100CANON", "PRIVATE"],
            "every real folder in walk order, the recycle bin skipped"
        );
        assert_eq!(file_category("JPG"), FileCat::Pictures);
        assert_eq!(file_category(".mp4"), FileCat::Video);
        assert_eq!(file_category("wav"), FileCat::Audio);
        assert_eq!(file_category("xmp"), FileCat::Other);
        assert_eq!(file_category("txt"), FileCat::Other);
        assert_eq!(parse_ext_list("jpg, CR2 .heic*.jpg"), ["jpg", "cr2", "heic"]);
        assert!(parse_ext_list(" , . ").is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }
}
