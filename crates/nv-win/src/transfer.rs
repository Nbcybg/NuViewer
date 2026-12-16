//! What other programs hand us, by Ctrl+V or by a drag onto the window: real files, "virtual" files that exist only
//! inside the other program (a picture dragged out of a browser, a mail attachment, a file in Explorer's zip folder) and
//! bare pictures (a screenshot, "Copy image"). Virtual files and pictures are written under `incoming_dir()`, so the
//! programs only ever deal with paths. Also here: the window's OLE drop target and the test "has a drag left us?".

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use windows::core::{implement, w, Ref, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, POINTL, S_OK, WPARAM};
use windows::Win32::System::Com::{IDataObject, FORMATETC, STGMEDIUM, TYMED_HGLOBAL, TYMED_ISTREAM};
use windows::Win32::System::DataExchange::{IsClipboardFormatAvailable, RegisterClipboardFormatW};
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Ole::{IDropTarget, IDropTarget_Impl, OleGetClipboard, OleInitialize, RegisterDragDrop, ReleaseStgMedium, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_MOVE, DROPEFFECT_NONE};
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};

use crate::capture::{self, Shot};

const CF_DIB: u16 = 8;
const CF_HDROP: u16 = 15;
const CF_DIBV5: u16 = 17;
/// Left free on the disk that virtual files are written to. (There is no limit on their size besides that disk.)
const DISK_RESERVE: u64 = 200 << 20;
const DISK_FULL: &str = "not enough disk space in the temporary folder for these files";

/// How much may be written under `dir`; a disk that can't be asked is tried.
fn room_in(dir: &Path) -> u64 {
    use std::os::windows::ffi::OsStrExt;
    let wide: Vec<u16> = dir.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    let mut free = 0u64;
    match unsafe { windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(PCWSTR(wide.as_ptr()), Some(&mut free), None, None) } {
        Ok(()) => free.saturating_sub(DISK_RESERVE),
        Err(_) => u64::MAX,
    }
}
/// Files made here are only on their way somewhere: older ones are removed.
const KEEP: Duration = Duration::from_secs(7 * 24 * 3600);
/// `FILEDESCRIPTORW` is 592 bytes, packed; the offsets used from it.
const DESCRIPTOR: usize = 592;
const DESCRIPTOR_ATTRIBUTES: usize = 36;
const DESCRIPTOR_SIZE: usize = 64;
const DESCRIPTOR_NAME: usize = 72;

/// What arrived.
#[derive(Debug, PartialEq)]
pub enum Incoming {
    /// Files that exist on disk; `cut` = they are to be moved.
    Files { paths: Vec<PathBuf>, cut: bool },
    /// Files written here from virtual files or from a picture (top level only: a folder stands for what is in it).
    Made(Vec<PathBuf>),
}

pub fn incoming_dir() -> PathBuf {
    std::env::temp_dir().join("NuViewer").join("incoming")
}

/// Was this file made by a paste or a drop (so it can be moved to where it was wanted)?
pub fn is_incoming(path: &Path) -> bool {
    path.starts_with(incoming_dir())
}

/// A fresh folder for what one paste or drop brings, so names never collide.
fn new_batch() -> Result<PathBuf, String> {
    let root = incoming_dir();
    if let Ok(rd) = std::fs::read_dir(&root) {
        for e in rd.flatten() {
            let old = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age > KEEP);
            if old {
                let _ = std::fs::remove_dir_all(e.path());
            }
        }
    }
    let stamp = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let dir = root.join(format!("{}-{stamp:x}", std::process::id()));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
}

fn registered(name: PCWSTR) -> u16 {
    unsafe { RegisterClipboardFormatW(name) as u16 }
}

fn format_of(cf: u16, index: i32, tymed: u32) -> FORMATETC {
    FORMATETC { cfFormat: cf, ptd: std::ptr::null_mut(), dwAspect: 1 /* DVASPECT_CONTENT */, lindex: index, tymed }
}

unsafe fn offers(data: &IDataObject, cf: u16) -> bool {
    cf != 0 && data.QueryGetData(&format_of(cf, -1, TYMED_HGLOBAL.0 as u32)) == S_OK
}

unsafe fn copy_global(medium: &STGMEDIUM) -> Option<Vec<u8>> {
    let global = medium.u.hGlobal;
    let size = GlobalSize(global);
    let p = GlobalLock(global) as *const u8;
    if p.is_null() {
        return None;
    }
    let bytes = std::slice::from_raw_parts(p, size).to_vec();
    let _ = GlobalUnlock(global);
    Some(bytes)
}

unsafe fn global_bytes(data: &IDataObject, cf: u16) -> Option<Vec<u8>> {
    if cf == 0 {
        return None;
    }
    let mut medium = data.GetData(&format_of(cf, -1, TYMED_HGLOBAL.0 as u32)).ok()?;
    let bytes = if medium.tymed == TYMED_HGLOBAL.0 as u32 { copy_global(&medium) } else { None };
    ReleaseStgMedium(&mut medium);
    bytes
}

unsafe fn real_files(data: &IDataObject) -> Vec<PathBuf> {
    let Ok(mut medium) = data.GetData(&format_of(CF_HDROP, -1, TYMED_HGLOBAL.0 as u32)) else { return Vec::new() };
    let drop = HDROP(medium.u.hGlobal.0);
    let n = DragQueryFileW(drop, u32::MAX, None);
    let mut out = Vec::new();
    for i in 0..n {
        let len = DragQueryFileW(drop, i, None) as usize;
        let mut buf = vec![0u16; len + 1];
        let got = DragQueryFileW(drop, i, Some(&mut buf)) as usize;
        out.push(PathBuf::from(String::from_utf16_lossy(&buf[..got.min(len)])));
    }
    ReleaseStgMedium(&mut medium);
    out
}

/// A name another program chose, made safe to join onto our folder (no `..`, no drive, nothing Windows refuses).
fn safe_name(name: &str) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    for part in name.split(['\\', '/']) {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." || part.contains(':') {
            return None;
        }
        let clean: String = part.chars().map(|c| if "<>\"|?*".contains(c) || (c as u32) < 32 { '_' } else { c }).collect();
        let clean = clean.trim_end_matches(['.', ' ']);
        if clean.is_empty() {
            return None;
        }
        out.push(clean);
    }
    (out.components().count() > 0).then_some(out)
}

/// One line of a `FILEGROUPDESCRIPTORW`.
#[derive(Debug, PartialEq)]
struct Described {
    name: String,
    folder: bool,
    /// The length the other program states, if it does.
    size: Option<u64>,
}

/// The lines of a `FILEGROUPDESCRIPTORW`, in the order their contents are numbered.
fn descriptors(bytes: &[u8]) -> Vec<Described> {
    let Some(count) = bytes.get(0..4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize) else { return Vec::new() };
    bytes[4..]
        .chunks_exact(DESCRIPTOR)
        .take(count)
        .map(|d| {
            let word = |at: usize| u32::from_le_bytes([d[at], d[at + 1], d[at + 2], d[at + 3]]);
            let flags = word(0);
            let units: Vec<u16> = d[DESCRIPTOR_NAME..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect();
            Described {
                name: String::from_utf16_lossy(&units),
                folder: flags & 0x4 /* FD_ATTRIBUTES */ != 0 && word(DESCRIPTOR_ATTRIBUTES) & 0x10 != 0,
                size: (flags & 0x40 /* FD_FILESIZE */ != 0).then(|| (word(DESCRIPTOR_SIZE) as u64) << 32 | word(DESCRIPTOR_SIZE + 4) as u64),
            }
        })
        .collect()
}

/// Write virtual file number `index` to `out`. Returns how many bytes it had.
unsafe fn write_contents(data: &IDataObject, cf: u16, index: usize, size: Option<u64>, out: &mut std::fs::File, budget: u64) -> Result<u64, String> {
    let wanted = (TYMED_ISTREAM.0 | TYMED_HGLOBAL.0) as u32;
    let mut medium = data.GetData(&format_of(cf, index as i32, wanted)).map_err(|e| e.to_string())?;
    let result = (|| -> Result<u64, String> {
        if medium.tymed == TYMED_ISTREAM.0 as u32 {
            let stream = (*medium.u.pstm).as_ref().ok_or("an empty stream")?;
            let mut buf = vec![0u8; 1 << 16];
            let mut total = 0u64;
            loop {
                let mut got = 0u32;
                let hr = stream.Read(buf.as_mut_ptr() as *mut _, buf.len() as u32, Some(&mut got));
                if hr.is_err() {
                    return Err(format!("reading failed ({hr:?})"));
                }
                if got == 0 {
                    return Ok(total);
                }
                total += got as u64;
                if total > budget {
                    return Err(DISK_FULL.into());
                }
                out.write_all(&buf[..got as usize]).map_err(|e| e.to_string())?;
            }
        } else if medium.tymed == TYMED_HGLOBAL.0 as u32 {
            let mut bytes = copy_global(&medium).ok_or("no memory")?;
            // A block of memory may be bigger than the file in it.
            if let Some(n) = size {
                bytes.truncate(n.min(bytes.len() as u64) as usize);
            }
            if bytes.len() as u64 > budget {
                return Err(DISK_FULL.into());
            }
            out.write_all(&bytes).map_err(|e| e.to_string())?;
            Ok(bytes.len() as u64)
        } else {
            Err("a kind of data that is not understood".into())
        }
    })();
    ReleaseStgMedium(&mut medium);
    result
}

unsafe fn virtual_files(data: &IDataObject) -> Result<Vec<PathBuf>, String> {
    let Some(list) = global_bytes(data, registered(w!("FileGroupDescriptorW"))) else { return Ok(Vec::new()) };
    let contents = registered(w!("FileContents"));
    let mut dir = None;
    let mut top: Vec<PathBuf> = Vec::new();
    let mut left = 0u64;
    for (i, Described { name, folder, size }) in descriptors(&list).into_iter().enumerate() {
        // A dragged link comes with an Internet shortcut: that is not a file anyone asked for.
        if name.to_ascii_lowercase().ends_with(".url") {
            continue;
        }
        let Some(rel) = safe_name(&name) else { continue };
        if dir.is_none() {
            let made = new_batch()?;
            left = room_in(&made);
            dir = Some(made);
        }
        let base = dir.as_ref().unwrap();
        let target = base.join(&rel);
        if folder {
            std::fs::create_dir_all(&target).map_err(|e| e.to_string())?;
        } else {
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            let mut file = std::fs::File::create(&target).map_err(|e| e.to_string())?;
            match write_contents(data, contents, i, size, &mut file, left) {
                Ok(n) => left -= n,
                Err(e) => {
                    drop(file);
                    let _ = std::fs::remove_file(&target);
                    return Err(format!("{name}: {e}"));
                }
            }
        }
        if let Some(first) = rel.components().next() {
            let p = base.join(first);
            if !top.contains(&p) {
                top.push(p);
            }
        }
    }
    Ok(top)
}

unsafe fn bare_picture(data: &IDataObject) -> Option<Shot> {
    if let Some(shot) = global_bytes(data, registered(w!("PNG"))).and_then(|b| capture::decode_png(&b).ok()) {
        return Some(shot);
    }
    [CF_DIBV5, CF_DIB].into_iter().find_map(|cf| global_bytes(data, cf).and_then(|b| capture::parse_dib(&b)))
}

fn save_picture(shot: &Shot) -> Result<PathBuf, String> {
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    let name = format!("Pasted {:04}-{:02}-{:02} {:02}{:02}{:02}.png", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond);
    let path = new_batch()?.join(name);
    let file = std::io::BufWriter::new(std::fs::File::create(&path).map_err(|e| e.to_string())?);
    let mut enc = png::Encoder::new(file, shot.width, shot.height);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.set_compression(png::Compression::Fast);
    let mut writer = enc.write_header().map_err(|e| e.to_string())?;
    writer.write_image_data(&shot.rgba).map_err(|e| e.to_string())?;
    writer.finish().map_err(|e| e.to_string())?;
    Ok(path)
}

/// The best thing a data object offers: real files, else virtual files, else a picture. `Ok(None)` = nothing we take.
pub fn from_data_object(data: &IDataObject) -> Result<Option<Incoming>, String> {
    unsafe {
        let paths = real_files(data);
        if !paths.is_empty() {
            let effect = global_bytes(data, registered(w!("Preferred DropEffect")));
            let cut = effect.is_some_and(|b| b.first().is_some_and(|v| v & 2 != 0));
            return Ok(Some(Incoming::Files { paths, cut }));
        }
        let made = virtual_files(data)?;
        if !made.is_empty() {
            return Ok(Some(Incoming::Made(made)));
        }
        match bare_picture(data) {
            Some(shot) => Ok(Some(Incoming::Made(vec![save_picture(&shot)?]))),
            None => Ok(None),
        }
    }
}

/// What Ctrl+V would bring.
pub fn from_clipboard() -> Result<Option<Incoming>, String> {
    unsafe {
        let _ = OleInitialize(None);
        let data = OleGetClipboard().map_err(|e| format!("the clipboard is busy ({e})"))?;
        from_data_object(&data)
    }
}

/// One picture or file from the Windows clipboard history: a picture's encoded bytes, or a
/// real file's path. Either way nothing was written to disk to get it — the history itself
/// lives in Windows' own clipboard service (in RAM, up to 25 items).
#[derive(Debug, Clone)]
pub struct HistoryItemData {
    /// The name it had (a storage file's name; a generated `Pasted <date>.png` for a picture).
    pub name: String,
    /// A picture's (or virtual file's) encoded bytes.
    pub bytes: Option<Vec<u8>>,
    /// A real file's path (a file copied in Explorer).
    pub path: Option<PathBuf>,
    /// When Windows took it (unix seconds, 0 when unknown). Also the identity a caller dedups by.
    pub unix: i64,
}

/// `Pasted <when>.png` for a history picture without a name of its own.
fn pasted_name(unix: i64) -> String {
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::Foundation::SYSTEMTIME;
    use windows::Win32::System::Time::FileTimeToSystemTime;
    let (y, mo, d, h, mi, s) = if unix > 0 {
        let ticks = ((unix as u64) + 11_644_473_600) * 10_000_000;
        let ft = FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 };
        let mut st = SYSTEMTIME::default();
        if unsafe { FileTimeToSystemTime(&ft, &mut st) }.is_err() {
            return "Pasted picture.png".into();
        }
        (st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond)
    } else {
        let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
        (t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond)
    };
    format!("Pasted {y:04}-{mo:02}-{d:02} {h:02}{mi:02}{s:02}.png")
}

/// Read a whole WinRT stream into memory.
fn read_stream(stream: &windows::Storage::Streams::IRandomAccessStreamWithContentType) -> Result<Vec<u8>, String> {
    use windows::Storage::Streams::DataReader;
    use windows::core::Interface;
    let size = stream.Size().map_err(|e| e.to_string())?;
    if size == 0 || size > u32::MAX as u64 {
        return Err("an empty or oversized stream".into());
    }
    let input = stream.cast::<windows::Storage::Streams::IInputStream>().map_err(|e| e.to_string())?;
    let reader = DataReader::CreateDataReader(&input).map_err(|e| e.to_string())?;
    reader.LoadAsync(size as u32).and_then(|op| op.join()).map_err(|e| e.to_string())?;
    let mut buf = vec![0u8; size as usize];
    reader.ReadBytes(&mut buf).map_err(|e| e.to_string())?;
    Ok(buf)
}

/// What the Windows clipboard history currently holds, newest last (the order a film strip
/// wants), pictures and files only. Items whose timestamp is in `seen` are skipped without
/// touching their contents, so a re-read after one new copy only pays for that copy.
///
/// This is the operating system's own history (`Clipboard.GetHistoryItemsAsync`): no hook, no
/// polling and no disk writes on our side, and the list is the system's, so it is there whether
/// or not our window was open when the user copied. It does need this app in focus (that is
/// the API's rule), and it answers `AccessDenied` / `ClipboardHistoryDisabled` when it cannot
/// be read — the `Err` text carries the status name so a caller can fall back to the current
/// clipboard item. Call from any thread; COM is initialised here.
pub fn clipboard_history(seen: &std::collections::HashSet<i64>) -> Result<Vec<HistoryItemData>, String> {
    use windows::ApplicationModel::DataTransfer::{Clipboard, ClipboardHistoryItemsResultStatus, StandardDataFormats};
    use windows::Storage::StorageFile;
    use windows::core::Interface;
    unsafe {
        // The clipboard classes are single-threaded (STA): activating them from an MTA thread
        // is refused (0x8000001D, seen in the probe test), so the caller threads this through
        // an STA thread (the app's worker is one, like its window thread).
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
    }
    let result = Clipboard::GetHistoryItemsAsync().and_then(|op| op.join()).map_err(|e| format!("history: {e}"))?;
    match result.Status() {
        Ok(ClipboardHistoryItemsResultStatus::Success) => {}
        Ok(ClipboardHistoryItemsResultStatus::AccessDenied) => return Err("AccessDenied".into()),
        Ok(ClipboardHistoryItemsResultStatus::ClipboardHistoryDisabled) => return Err("ClipboardHistoryDisabled".into()),
        Ok(other) => return Err(format!("history status {other:?}")),
        Err(e) => return Err(format!("history: {e}")),
    }
    let items = result.Items().map_err(|e| e.to_string())?;
    let fmt_bitmap = StandardDataFormats::Bitmap().unwrap_or_else(|_| windows::core::HSTRING::from("Bitmap"));
    let fmt_storage = StandardDataFormats::StorageItems().unwrap_or_else(|_| windows::core::HSTRING::from("StorageItems"));
    let mut out: Vec<HistoryItemData> = Vec::new();
    for i in 0..items.Size().map_err(|e| e.to_string())? {
        let item = items.GetAt(i).map_err(|e| e.to_string())?;
        // DateTime is 100ns ticks since 1601; unix seconds = ticks / 10^7 - 11644473600.
        let unix = item.Timestamp().map(|t| t.UniversalTime / 10_000_000 - 11_644_473_600).unwrap_or(0);
        if unix != 0 && seen.contains(&unix) {
            continue;
        }
        let Ok(view) = item.Content() else { continue };
        if view.Contains(&fmt_bitmap).unwrap_or(false) {
            let Ok(stream_ref) = view.GetBitmapAsync().and_then(|op| op.join()) else { continue };
            let Ok(stream) = stream_ref.OpenReadAsync().and_then(|op| op.join()) else { continue };
            if let Ok(bytes) = read_stream(&stream) {
                out.push(HistoryItemData { name: pasted_name(unix), bytes: Some(bytes), path: None, unix });
            }
        } else if view.Contains(&fmt_storage).unwrap_or(false) {
            let Ok(files) = view.GetStorageItemsAsync().and_then(|op| op.join()) else { continue };
            for j in 0..files.Size().unwrap_or(0) {
                let Ok(storage_item) = files.GetAt(j) else { continue };
                let name = storage_item.Name().map(|n| n.to_string()).unwrap_or_default();
                let file = storage_item.cast::<StorageFile>().ok();
                let real = file.as_ref().and_then(|f| f.Path().ok()).filter(|p| !p.is_empty());
                match real {
                    Some(p) => out.push(HistoryItemData { name, bytes: None, path: Some(PathBuf::from(p.to_string())), unix }),
                    None => {
                        // A virtual file (no path): its contents, read from its stream.
                        if let Some(f) = &file {
                            if let Ok(stream) = f.OpenReadAsync().and_then(|op| op.join()) {
                                if let Ok(bytes) = read_stream(&stream) {
                                    out.push(HistoryItemData { name, bytes: Some(bytes), path: None, unix });
                                }
                            }
                        }
                    }
                }
            }
        }
        // Text-only history items are not pictures: skipped.
    }
    out.reverse();
    Ok(out)
}

/// Is there something on the clipboard that `from_clipboard` would take? (Cheap: for greying out "Paste".)
pub fn clipboard_has_content() -> bool {
    [CF_HDROP, CF_DIB, CF_DIBV5, registered(w!("FileGroupDescriptorW")), registered(w!("PNG"))].into_iter().any(|f| f != 0 && unsafe { IsClipboardFormatAvailable(f as u32) }.is_ok())
}

// ---- the window as a place to drop on ------------------------------------------------------------------------------

/// A drop waiting for the window procedure.
pub(crate) struct Dropped {
    pub paths: Vec<String>,
    pub x: i32,
    pub y: i32,
    pub mods: crate::Mods,
}

thread_local! {
    static DROPS: RefCell<VecDeque<Dropped>> = const { RefCell::new(VecDeque::new()) };
}

pub(crate) fn take_drop() -> Option<Dropped> {
    DROPS.with(|d| d.borrow_mut().pop_front())
}

#[implement(IDropTarget)]
struct Target {
    hwnd: isize,
    /// Does what is being dragged hold anything we take?
    wanted: Cell<bool>,
}

impl Target {
    /// What the pointer shows while the drag is over us.
    fn feedback(&self, keys: MODIFIERKEYS_FLAGS, allowed: DROPEFFECT) -> DROPEFFECT {
        if !self.wanted.get() {
            return DROPEFFECT_NONE;
        }
        if keys.0 & 0x0004 /* MK_SHIFT */ != 0 && allowed.0 & DROPEFFECT_MOVE.0 != 0 {
            return DROPEFFECT_MOVE;
        }
        answer(allowed)
    }
}

/// What the other program is told: never "moved" — it might delete its files before ours are done with them (a move is
/// carried out here, by the shell, after the drop).
fn answer(allowed: DROPEFFECT) -> DROPEFFECT {
    if allowed.0 & DROPEFFECT_COPY.0 != 0 {
        DROPEFFECT_COPY
    } else if allowed.0 & DROPEFFECT_LINK.0 != 0 {
        DROPEFFECT_LINK
    } else {
        DROPEFFECT_NONE
    }
}

impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(&self, data: Ref<IDataObject>, keys: MODIFIERKEYS_FLAGS, _pt: &POINTL, effect: *mut DROPEFFECT) -> windows::core::Result<()> {
        let wanted = data.as_ref().is_some_and(|d| unsafe {
            [CF_HDROP, CF_DIB, CF_DIBV5, registered(w!("FileGroupDescriptorW")), registered(w!("PNG"))].into_iter().any(|f| offers(d, f))
        });
        self.wanted.set(wanted);
        unsafe { *effect = self.feedback(keys, *effect) };
        Ok(())
    }

    fn DragOver(&self, keys: MODIFIERKEYS_FLAGS, _pt: &POINTL, effect: *mut DROPEFFECT) -> windows::core::Result<()> {
        unsafe { *effect = self.feedback(keys, *effect) };
        Ok(())
    }

    fn DragLeave(&self) -> windows::core::Result<()> {
        self.wanted.set(false);
        Ok(())
    }

    fn Drop(&self, data: Ref<IDataObject>, keys: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> windows::core::Result<()> {
        let allowed = unsafe { *effect };
        unsafe { *effect = DROPEFFECT_NONE };
        // The data object is only good during this call: everything is taken out of it now.
        let Some(Ok(Some(what))) = data.as_ref().map(from_data_object) else { return Ok(()) };
        let paths = match what {
            Incoming::Files { paths, .. } | Incoming::Made(paths) => paths,
        };
        let hwnd = HWND(self.hwnd as *mut _);
        let mut p = POINT { x: pt.x, y: pt.y };
        let _ = unsafe { windows::Win32::Graphics::Gdi::ScreenToClient(hwnd, &mut p) };
        let mods = crate::Mods { ctrl: keys.0 & 0x0008 != 0, shift: keys.0 & 0x0004 != 0, alt: keys.0 & 0x0020 != 0 };
        let paths = paths.into_iter().map(|p| p.to_string_lossy().into_owned()).collect();
        // Handled after this call returns, so the program the files come from is not kept waiting while they are copied.
        DROPS.with(|d| d.borrow_mut().push_back(Dropped { paths, x: p.x, y: p.y, mods }));
        unsafe {
            *effect = answer(allowed);
            let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(Some(hwnd), crate::WM_NV_DROP, WPARAM(0), LPARAM(0));
        }
        Ok(())
    }
}

/// Take drops on `hwnd` through OLE. False if Windows refuses (the caller falls back to plain file drops).
pub(crate) fn register_drop_target(hwnd: HWND) -> bool {
    unsafe {
        if OleInitialize(None).is_err() {
            return false;
        }
        let target: IDropTarget = Target { hwnd: hwnd.0 as isize, wanted: Cell::new(false) }.into();
        RegisterDragDrop(hwnd, &target).is_ok()
    }
}

/// During a drag inside one of our windows: is the left button really down with the pointer over another program's
/// window? (That window may lie on top of ours, so the pointer never "leaves" our window.) Posted test messages do
/// not hold the real button, so they never count.
pub fn dragged_over_another_program() -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, GetSystemMetrics, GetWindowThreadProcessId, WindowFromPoint, SM_SWAPBUTTON};
    unsafe {
        let button = if GetSystemMetrics(SM_SWAPBUTTON) != 0 { 2 } else { 1 };
        if GetAsyncKeyState(button) >= 0 {
            return false;
        }
        let mut pt = POINT::default();
        if GetCursorPos(&mut pt).is_err() {
            return false;
        }
        let under = WindowFromPoint(pt);
        if under.0.is_null() {
            return false;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(under, Some(&mut pid));
        pid != 0 && pid != std::process::id()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Com::{IAdviseSink, IDataObject_Impl, IEnumFORMATETC, IEnumSTATDATA};

    /// Manual probe (no window in the test harness, so the history service may well deny it):
    /// proves the WinRT reading mechanics when it answers. Run with `--ignored --nocapture`.
    #[test]
    #[ignore]
    fn clipboard_history_probe() {
        match clipboard_history(&std::collections::HashSet::new()) {
            Ok(items) => {
                for it in &items {
                    eprintln!("history item: {} bytes={} path={:?} unix={}", it.name, it.bytes.as_ref().map(|b| b.len()).unwrap_or(0), it.path, it.unix);
                }
                eprintln!("history items: {}", items.len());
            }
            Err(e) => eprintln!("history refused: {e}"),
        }
    }

    #[test]
    fn names_from_other_programs_stay_inside_our_folder() {
        assert_eq!(safe_name("photo.jpg"), Some(PathBuf::from("photo.jpg")));
        assert_eq!(safe_name("a\\b/c.png"), Some(PathBuf::from("a").join("b").join("c.png")));
        assert_eq!(safe_name("what?.png"), Some(PathBuf::from("what_.png")));
        assert_eq!(safe_name("..\\evil.exe"), None);
        assert_eq!(safe_name("C:\\evil.exe"), None);
        assert_eq!(safe_name(""), None);
    }

    #[test]
    fn a_file_group_descriptor_is_read() {
        let one = |name: &str, folder: bool| {
            let mut d = vec![0u8; DESCRIPTOR];
            if folder {
                d[0] = 4;
                d[DESCRIPTOR_ATTRIBUTES] = 0x10;
            }
            for (i, u) in name.encode_utf16().enumerate() {
                d[DESCRIPTOR_NAME + i * 2..DESCRIPTOR_NAME + i * 2 + 2].copy_from_slice(&u.to_le_bytes());
            }
            d
        };
        let mut bytes = 2u32.to_le_bytes().to_vec();
        bytes.extend(one("pics", true));
        bytes.extend(one("pics\\รูป 1.jpg", false));
        let line = |name: &str, folder| Described { name: name.to_string(), folder, size: None };
        assert_eq!(descriptors(&bytes), vec![line("pics", true), line("pics\\รูป 1.jpg", false)]);
        assert!(descriptors(&[1, 0]).is_empty());
    }

    /// An empty data object of the shell's own, as Explorer would make one.
    unsafe fn empty_data() -> IDataObject {
        let _ = OleInitialize(None);
        windows::Win32::UI::Shell::SHCreateDataObject(None, None, None::<&IDataObject>).unwrap()
    }

    /// Put bytes into a data object under (format, index), as a block of global memory.
    unsafe fn put(data: &IDataObject, cf: u16, index: i32, bytes: &[u8]) {
        use windows::Win32::System::Com::STGMEDIUM_0;
        use windows::Win32::System::Memory::{GlobalAlloc, GMEM_MOVEABLE};
        let global = GlobalAlloc(GMEM_MOVEABLE, bytes.len()).unwrap();
        let p = GlobalLock(global) as *mut u8;
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), p, bytes.len());
        let _ = GlobalUnlock(global);
        let medium = STGMEDIUM { tymed: TYMED_HGLOBAL.0 as u32, u: STGMEDIUM_0 { hGlobal: global }, pUnkForRelease: std::mem::ManuallyDrop::new(None) };
        data.SetData(&format_of(cf, index, TYMED_HGLOBAL.0 as u32), &medium, true).unwrap();
    }

    /// A `DROPFILES` block naming `paths`.
    fn file_list(paths: &[&Path]) -> Vec<u8> {
        use std::os::windows::ffi::OsStrExt;
        let mut b = 20u32.to_le_bytes().to_vec();
        b.extend([0u8; 12]);
        b.extend(1u32.to_le_bytes()); // wide
        for p in paths {
            b.extend(p.as_os_str().encode_wide().chain(std::iter::once(0)).flat_map(u16::to_le_bytes));
        }
        b.extend([0, 0]);
        b
    }

    #[test]
    fn real_files_are_taken_as_they_are_and_a_cut_is_noticed() {
        unsafe {
            let data = empty_data();
            let (a, b) = (Path::new("C:\\x\\a.png"), Path::new("C:\\x\\รูป b.png"));
            put(&data, CF_HDROP, -1, &file_list(&[a, b]));
            assert_eq!(from_data_object(&data).unwrap(), Some(Incoming::Files { paths: vec![a.into(), b.into()], cut: false }));
            put(&data, registered(w!("Preferred DropEffect")), -1, &2u32.to_le_bytes());
            assert!(matches!(from_data_object(&data).unwrap(), Some(Incoming::Files { cut: true, .. })));
        }
    }

    /// A source of virtual files like a mail program's: contents are told apart by their number (the shell's own data
    /// object can't be used for that, it keeps one block per format). The first comes as memory, the others as streams.
    #[implement(IDataObject)]
    struct Mail {
        list: Vec<u8>,
        files: Vec<Vec<u8>>,
    }

    impl IDataObject_Impl for Mail_Impl {
        fn GetData(&self, format: *const FORMATETC) -> windows::core::Result<STGMEDIUM> {
            use windows::Win32::System::Com::STGMEDIUM_0;
            use windows::Win32::System::Memory::{GlobalAlloc, GMEM_MOVEABLE};
            let f = unsafe { *format };
            let memory = |bytes: &[u8]| unsafe {
                // 64 spare bytes of rubbish: the stated size must cut them off.
                let global = GlobalAlloc(GMEM_MOVEABLE, bytes.len() + 64)?;
                let p = GlobalLock(global) as *mut u8;
                std::ptr::write_bytes(p, 0xEE, bytes.len() + 64);
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), p, bytes.len());
                let _ = GlobalUnlock(global);
                Ok(STGMEDIUM { tymed: TYMED_HGLOBAL.0 as u32, u: STGMEDIUM_0 { hGlobal: global }, pUnkForRelease: std::mem::ManuallyDrop::new(None) })
            };
            if f.cfFormat == registered(w!("FileGroupDescriptorW")) {
                return memory(&self.list);
            }
            if f.cfFormat == registered(w!("FileContents")) {
                if let Some(bytes) = self.files.get(f.lindex as usize) {
                    if f.lindex == 0 {
                        return memory(bytes);
                    }
                    let stream = unsafe { windows::Win32::UI::Shell::SHCreateMemStream(Some(bytes)) };
                    return Ok(STGMEDIUM { tymed: TYMED_ISTREAM.0 as u32, u: STGMEDIUM_0 { pstm: std::mem::ManuallyDrop::new(stream) }, pUnkForRelease: std::mem::ManuallyDrop::new(None) });
                }
            }
            Err(windows::Win32::Foundation::DV_E_FORMATETC.into())
        }
        fn GetDataHere(&self, _: *const FORMATETC, _: *mut STGMEDIUM) -> windows::core::Result<()> {
            Err(windows::Win32::Foundation::E_NOTIMPL.into())
        }
        fn QueryGetData(&self, _: *const FORMATETC) -> windows::core::HRESULT {
            windows::Win32::Foundation::E_NOTIMPL
        }
        fn GetCanonicalFormatEtc(&self, _: *const FORMATETC, _: *mut FORMATETC) -> windows::core::HRESULT {
            windows::Win32::Foundation::E_NOTIMPL
        }
        fn SetData(&self, _: *const FORMATETC, _: *const STGMEDIUM, _: windows::core::BOOL) -> windows::core::Result<()> {
            Err(windows::Win32::Foundation::E_NOTIMPL.into())
        }
        fn EnumFormatEtc(&self, _: u32) -> windows::core::Result<IEnumFORMATETC> {
            Err(windows::Win32::Foundation::E_NOTIMPL.into())
        }
        fn DAdvise(&self, _: *const FORMATETC, _: u32, _: Ref<IAdviseSink>) -> windows::core::Result<u32> {
            Err(windows::Win32::Foundation::E_NOTIMPL.into())
        }
        fn DUnadvise(&self, _: u32) -> windows::core::Result<()> {
            Err(windows::Win32::Foundation::E_NOTIMPL.into())
        }
        fn EnumDAdvise(&self) -> windows::core::Result<IEnumSTATDATA> {
            Err(windows::Win32::Foundation::E_NOTIMPL.into())
        }
    }

    #[test]
    fn virtual_files_are_written_out_with_their_contents() {
        let contents: [(&str, &[u8]); 3] = [("mail attachment.txt", b"hello"), ("photos\\second.bin", b"world!"), ("page.url", b"[InternetShortcut]")];
        let mut list = (contents.len() as u32).to_le_bytes().to_vec();
        for (name, bytes) in contents {
            let mut d = vec![0u8; DESCRIPTOR];
            d[0] = 0x40; // the size is stated
            d[DESCRIPTOR_SIZE + 4..DESCRIPTOR_SIZE + 8].copy_from_slice(&(bytes.len() as u32).to_le_bytes());
            for (i, u) in name.encode_utf16().enumerate() {
                d[DESCRIPTOR_NAME + i * 2..DESCRIPTOR_NAME + i * 2 + 2].copy_from_slice(&u.to_le_bytes());
            }
            list.extend(d);
        }
        let data: IDataObject = Mail { list, files: contents.iter().map(|c| c.1.to_vec()).collect() }.into();
        let Some(Incoming::Made(made)) = from_data_object(&data).unwrap() else { panic!("no virtual files") };
        // The file and the folder; the Internet shortcut is left out.
        assert_eq!(made.len(), 2);
        assert!(made.iter().all(|p| is_incoming(p)));
        assert_eq!(std::fs::read(&made[0]).unwrap(), b"hello");
        assert_eq!(std::fs::read(made[1].join("second.bin")).unwrap(), b"world!");
        let _ = std::fs::remove_dir_all(made[0].parent().unwrap());
    }

    #[test]
    fn a_bare_picture_becomes_a_png_file() {
        unsafe {
            let data = empty_data();
            let mut dib = Vec::new();
            for v in [40u32, 2, 1] {
                dib.extend(v.to_le_bytes());
            }
            dib.extend(1u16.to_le_bytes());
            dib.extend(32u16.to_le_bytes());
            dib.extend([0u8; 24]);
            dib.extend([0, 0, 255, 0, 255, 0, 0, 0]); // B G R A: red, blue
            put(&data, CF_DIB, -1, &dib);
            let Some(Incoming::Made(made)) = from_data_object(&data).unwrap() else { panic!("no picture") };
            let shot = capture::decode_png(&std::fs::read(&made[0]).unwrap()).unwrap();
            assert_eq!((shot.width, shot.height), (2, 1));
            assert_eq!(shot.rgba, vec![255, 0, 0, 255, 0, 0, 255, 255]);
            let _ = std::fs::remove_dir_all(made[0].parent().unwrap());
        }
    }

    #[test]
    fn a_drop_on_the_window_is_queued_with_its_keys_and_answered_with_copy() {
        unsafe {
            let data = empty_data();
            let a = Path::new("C:\\x\\a.png");
            put(&data, CF_HDROP, -1, &file_list(&[a]));
            let target: IDropTarget = Target { hwnd: 0, wanted: Cell::new(false) }.into();
            let both = DROPEFFECT(DROPEFFECT_COPY.0 | DROPEFFECT_MOVE.0);
            let at = POINTL { x: 10, y: 20 };
            let mut effect = both;
            target.DragEnter(&data, MODIFIERKEYS_FLAGS(0), at, &mut effect).unwrap();
            assert_eq!(effect, DROPEFFECT_COPY);
            effect = both;
            target.DragOver(MODIFIERKEYS_FLAGS(0x0004), at, &mut effect).unwrap();
            assert_eq!(effect, DROPEFFECT_MOVE, "Shift shows a move");
            effect = both;
            target.Drop(&data, MODIFIERKEYS_FLAGS(0x0004), at, &mut effect).unwrap();
            assert_eq!(effect, DROPEFFECT_COPY, "but the other program is not told to delete");
            let dropped = take_drop().expect("queued");
            assert_eq!(dropped.paths, vec![a.to_string_lossy().into_owned()]);
            assert!(dropped.mods.shift && !dropped.mods.ctrl);
            // Something we do not take (text) is refused.
            let text = empty_data();
            put(&text, 13, -1, &[65, 0, 0, 0]);
            effect = both;
            target.DragEnter(&text, MODIFIERKEYS_FLAGS(0), at, &mut effect).unwrap();
            assert_eq!(effect, DROPEFFECT_NONE);
        }
    }

    #[test]
    fn the_other_program_is_never_told_to_delete() {
        assert_eq!(answer(DROPEFFECT(DROPEFFECT_COPY.0 | DROPEFFECT_MOVE.0)), DROPEFFECT_COPY);
        assert_eq!(answer(DROPEFFECT_MOVE), DROPEFFECT_NONE);
        assert_eq!(answer(DROPEFFECT_LINK), DROPEFFECT_LINK);
    }
}
