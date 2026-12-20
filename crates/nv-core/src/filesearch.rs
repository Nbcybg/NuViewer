//! Searching many folders at once (NuGallery's "search this folder" / "the whole computer"): an explicit-stack walk
//! (no recursion, so a deep tree is just a long stack), with a filter closure tested on every entry from the data the
//! directory listing already gives (name, folder or file, size, date, attributes) - never a second `stat` per file.
//!
//! Windows specifics this handles:
//! - paths longer than 260 characters: `\\?\` is added for the calls only, the paths handed out are shown without it;
//! - junctions / symbolic links / mount points: a reparse point whose tag has the name-surrogate bit is listed but never
//!   walked into, so there are no loops and no file is seen twice. OneDrive placeholders are reparse points too but
//!   without that bit: they are listed without being opened, so an online-only file is never downloaded;
//! - hidden and system entries only when asked; `$RECYCLE.BIN` and `System Volume Information` never at a drive's root;
//! - broken UTF-16 names: the real (wide) name is kept for the path, the shown name is a lossy conversion (no panic).
//!
//! Hits arrive in batches (at most every 100 ms or 200 hits, see [`Options`]) together with the progress counters, so a
//! UI thread can show what is going on. [`run`] calls the callback on its own thread, so a worker that forwards to a
//! channel is the intended use. Cancel is an [`AtomicBool`] checked on every entry: it is noticed within a few
//! milliseconds even inside a folder of 100 000 files.

use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

/// Most root folders walked at the same time (one thread each).
pub const MAX_ROOTS: usize = 4;

/// Most threads inside one root. More than one only helps when the disk can serve several folders at once.
pub const MAX_WORKERS_PER_ROOT: usize = 4;

const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;
const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;
const FILE_ATTRIBUTE_SYSTEM: u32 = 0x4;
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;

/// The bit in a reparse tag that says "this stands for another folder/file" (junctions, symlinks, mount points).
const IO_REPARSE_TAG_IS_NAME_SURROGATE: u32 = 0x2000_0000;

const INVALID_HANDLE_VALUE: isize = -1;
const ERROR_NO_MORE_FILES: u32 = 18;

/// One file or folder the walk saw.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// The full path, without a `\\?\` prefix.
    pub path: PathBuf,
    /// The file name only, as text (a name that is not valid UTF-16 is shown with replacement characters).
    pub name: String,
    pub is_dir: bool,
    /// Bytes; 0 for a folder.
    pub size: u64,
    /// Last write time, seconds since 1970 (UTC); `None` when the listing has no date.
    pub modified: Option<i64>,
    /// The raw Windows attributes (`FILE_ATTRIBUTE_*`).
    pub attributes: u32,
}

/// How far a walk has got. Shared by every thread of the walk, so the numbers are totals.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Progress {
    /// Folders whose listing was read.
    pub folders_read: u64,
    /// Files (not folders) seen.
    pub files_seen: u64,
    /// Entries the filter said yes to.
    pub hits: u64,
    /// Folders that could not be read (no rights, gone, bad path). The walk goes on.
    pub unreadable: u64,
    /// The folder this batch's thread was reading.
    pub current: PathBuf,
    /// The walk is over: this is the last batch.
    pub done: bool,
}

/// The hits since the last batch, with the progress at that moment.
#[derive(Clone, Debug)]
pub struct Batch {
    pub hits: Vec<Entry>,
    pub progress: Progress,
}

/// What a walk does and how.
#[derive(Clone, Debug)]
pub struct Options {
    /// Also list hidden and system entries (and walk into hidden folders).
    pub show_hidden: bool,
    /// Threads inside one root folder, 1..=[`MAX_WORKERS_PER_ROOT`]. 1 unless a measurement says more helps.
    pub threads_per_root: usize,
    /// Longest wait before a batch (with or without hits) is handed over.
    pub batch_ms: u64,
    /// Most hits in one batch.
    pub batch_hits: usize,
}

impl Default for Options {
    fn default() -> Options {
        Options { show_hidden: false, threads_per_root: 1, batch_ms: 100, batch_hits: 200 }
    }
}

// ---- the narrow (but long-path-safe) Win32 side -------------------------------------------------------------------

#[repr(C)]
#[derive(Clone, Copy)]
struct FileTime {
    low: u32,
    high: u32,
}

#[repr(C)]
struct FindData {
    attributes: u32,
    creation: FileTime,
    accessed: FileTime,
    written: FileTime,
    size_high: u32,
    size_low: u32,
    reserved0: u32,
    reserved1: u32,
    name: [u16; 260],
    alternate: [u16; 14],
}

// nv-core does not depend on the `windows` crate, so the three kernel32 entry points the walk needs are declared
// here directly (same shape as the windows crate: HANDLE is a pointer, BOOL an i32). kernel32 is linked already.
extern "system" {
    fn FindFirstFileExW(name: *const u16, level: i32, data: *mut FindData, op: i32, filter: *mut core::ffi::c_void, flags: u32) -> isize;
    fn FindNextFileW(find: isize, data: *mut FindData) -> i32;
    fn FindClose(find: isize) -> i32;
    fn GetLastError() -> u32;
    fn GetLogicalDrives() -> u32;
    fn GetDriveTypeW(root: *const u16) -> u32;
    fn GetVolumeInformationW(root: *const u16, label: *mut u16, label_len: u32, serial: *mut u32, max_len: *mut u32, flags: *mut u32, fs: *mut u16, fs_len: u32) -> i32;
}

const FIND_EX_INFO_BASIC: i32 = 1;
const FIND_EX_SEARCH_NAME: i32 = 0;
const FIND_FIRST_EX_LARGE_FETCH: u32 = 2;

fn zeroed_find_data() -> FindData {
    // Every field is plain data (integers and a fixed array), so all-zero is a valid value.
    unsafe { std::mem::zeroed() }
}

/// The u16 buffer of a path, with `\\?\` (or `\\?\UNC\`) in front so 260+ character paths work, `/` turned into `\`
/// (the verbatim prefix turns off the usual separator conversion) and a terminating 0.
fn wide(path: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    let mut w: Vec<u16> = path.as_os_str().encode_wide().map(|c| if c == b'/' as u16 { b'\\' as u16 } else { c }).collect();
    let verbatim = w.len() >= 4 && w[0] == b'\\' as u16 && w[1] == b'\\' as u16 && w[2] == b'?' as u16 && w[3] == b'\\' as u16;
    let mut out = Vec::with_capacity(w.len() + 8);
    if !verbatim {
        if w.len() >= 2 && w[0] == b'\\' as u16 && w[1] == b'\\' as u16 {
            out.extend([b'\\', b'\\', b'?', b'\\', b'U', b'N', b'C', b'\\'].iter().map(|c| *c as u16));
            w.drain(..2);
        } else {
            out.extend([b'\\', b'\\', b'?', b'\\'].iter().map(|c| *c as u16));
        }
    }
    out.extend_from_slice(&w);
    out.push(0);
    out
}

fn wide_len(a: &[u16]) -> usize {
    a.iter().position(|&c| c == 0).unwrap_or(a.len())
}

fn unix_of_filetime(t: FileTime) -> Option<i64> {
    let v = (t.high as u64) << 32 | t.low as u64;
    if v == 0 {
        return None; // no date (a file system that keeps none)
    }
    // 100 ns steps since 1601-01-01; 11 644 473 600 s between then and 1970.
    Some((v / 10_000_000) as i64 - 11_644_473_600)
}

/// One entry as the listing gives it, before it is made into an [`Entry`]: borrowing the listing's name buffer
/// avoids copying 520 bytes per entry.
struct RawEntry<'a> {
    name: &'a [u16],
    attributes: u32,
    size: u64,
    modified: Option<i64>,
    /// The reparse tag (`dwReserved0`) for a reparse point, else 0.
    reparse_tag: u32,
}

/// List one folder; `each` gets every entry except `.` and `..`, and returning false from it stops the listing.
/// Returns false when the folder could not be opened or the listing failed midway (it is then counted unreadable).
fn read_folder(path: &Path, each: &mut dyn FnMut(RawEntry) -> bool) -> bool {
    let mut pattern = wide(path);
    pattern.pop(); // the terminator goes after the `*`
    if pattern.last() != Some(&(b'\\' as u16)) {
        pattern.push(b'\\' as u16);
    }
    pattern.push(b'*' as u16);
    pattern.push(0);
    let mut data = zeroed_find_data();
    let find = unsafe { FindFirstFileExW(pattern.as_ptr(), FIND_EX_INFO_BASIC, &mut data, FIND_EX_SEARCH_NAME, std::ptr::null_mut(), FIND_FIRST_EX_LARGE_FETCH) };
    if find == INVALID_HANDLE_VALUE {
        return false;
    }
    let mut failed = false;
    loop {
        let len = wide_len(&data.name);
        let name = &data.name[..len];
        let dot = [b'.' as u16];
        let dotdot = [b'.' as u16, b'.' as u16];
        if name != dot && name != dotdot {
            let reparse = data.attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0;
            let raw = RawEntry {
                name,
                attributes: data.attributes,
                size: (data.size_high as u64) << 32 | data.size_low as u64,
                modified: unix_of_filetime(data.written),
                reparse_tag: if reparse { data.reserved0 } else { 0 },
            };
            if !each(raw) {
                break;
            }
        }
        if unsafe { FindNextFileW(find, &mut data) } == 0 {
            if unsafe { GetLastError() } != ERROR_NO_MORE_FILES {
                failed = true;
            }
            break;
        }
    }
    unsafe { FindClose(find) };
    !failed
}

// ---- paths -------------------------------------------------------------------------------------------------------

/// Collapse `.` / `..` and doubled separators without touching the disk (`\\?\` paths are not normalized by Windows,
/// so the walk has to do it itself before adding the prefix).
fn normalize(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::Prefix(x) => out.push(x.as_os_str()),
            Component::RootDir => out.push(std::path::MAIN_SEPARATOR_STR),
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            Component::Normal(x) => out.push(x),
        }
    }
    out
}

/// The same path without a `\\?\` / `\\?\UNC\` prefix, for showing and for keys.
fn show_path(p: &Path) -> PathBuf {
    let s = p.as_os_str().to_string_lossy();
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        return PathBuf::from(format!(r"\\{rest}"));
    }
    if let Some(rest) = s.strip_prefix(r"\\?\") {
        // Only a drive ("C:\...") is a verbatim path we added: a volume GUID path must keep its prefix.
        if rest.len() >= 2 && rest.as_bytes()[1] == b':' {
            return PathBuf::from(rest);
        }
    }
    p.to_path_buf()
}

/// An absolute, normalized root to walk, or None for an empty path.
fn clean_root(p: &Path) -> Option<PathBuf> {
    if p.as_os_str().is_empty() {
        return None;
    }
    let abs = std::path::absolute(p).ok()?;
    let root = show_path(&normalize(&abs));
    root.has_root().then_some(root)
}

/// The two folders nobody wants in a whole-drive search (they are skipped at a drive's root even with "show hidden").
fn is_system_folder(name: &str) -> bool {
    name.eq_ignore_ascii_case("$RECYCLE.BIN") || name.eq_ignore_ascii_case("System Volume Information")
}

/// Is `p` `root` or inside it? Compared by components, ignoring case (Windows paths are case-insensitive).
fn inside(p: &Path, root: &Path) -> bool {
    let mut r = root.components();
    let mut q = p.components();
    loop {
        match r.next() {
            None => return true,
            Some(a) => match q.next() {
                Some(b) if a.as_os_str().to_string_lossy().to_lowercase() == b.as_os_str().to_string_lossy().to_lowercase() => {}
                _ => return false,
            },
        }
    }
}

// ---- computer_roots ----------------------------------------------------------------------------------------------

const DRIVE_REMOVABLE: u32 = 2;
const DRIVE_FIXED: u32 = 3;

/// The drive roots worth walking: fixed disks, and removable ones with a medium in (no network drives, no optical
/// drive without a disk, no empty card reader).
fn drive_roots() -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mask = unsafe { GetLogicalDrives() };
    for i in 0..26u32 {
        if mask & (1 << i) == 0 {
            continue;
        }
        let letter = (b'A' + i as u8) as char;
        let root = format!("{letter}:\\");
        let w: Vec<u16> = root.encode_utf16().chain(std::iter::once(0)).collect();
        match unsafe { GetDriveTypeW(w.as_ptr()) } {
            DRIVE_FIXED => out.push(PathBuf::from(root)),
            DRIVE_REMOVABLE => {
                // A card reader without a card is still a drive; GetVolumeInformationW fails when there is no medium.
                let has_medium = unsafe { GetVolumeInformationW(w.as_ptr(), std::ptr::null_mut(), 0, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), 0) };
                if has_medium != 0 {
                    out.push(PathBuf::from(root));
                }
            }
            _ => {}
        }
    }
    out
}

/// The roots for a search of the whole computer, in the order to work on them: the user's profile first (where their
/// own files are), then every drive, the Windows folder last. A drive that holds the profile or Windows is still
/// walked: [`run`] never enters a root from inside another root, so the profile, each drive and Windows are each
/// walked exactly once, and nothing is left out.
pub fn computer_roots() -> Vec<PathBuf> {
    let profile = std::env::var_os("USERPROFILE").map(PathBuf::from);
    let windows = std::env::var_os("SystemRoot").or_else(|| std::env::var_os("WINDIR")).map(PathBuf::from);
    order_roots(profile.as_deref(), windows.as_deref(), &drive_roots())
}

/// The pure part of [`computer_roots`] (the environment and the drive list come in as arguments).
fn order_roots(profile: Option<&Path>, windows: Option<&Path>, drives: &[PathBuf]) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    let mut add = |p: &Path| {
        if let Some(p) = clean_root(p) {
            if !out.iter().any(|r| same(&p, r)) {
                out.push(p);
            }
        }
    };
    if let Some(p) = profile {
        add(p);
    }
    for d in drives {
        add(d);
    }
    if let Some(w) = windows {
        add(w);
    }
    out
}

/// The same path, ignoring case.
fn same(a: &Path, b: &Path) -> bool {
    inside(a, b) && inside(b, a)
}

/// The drive a path is on ("c:", "\\server\share"), lower case. Roots of one drive are walked one after the other (a
/// hard disk would only seek if they ran at the same time); roots of different drives run together.
fn drive_key(p: &Path) -> String {
    match p.components().next() {
        Some(Component::Prefix(x)) => x.as_os_str().to_string_lossy().to_lowercase(),
        _ => String::new(),
    }
}

/// Folders that are roots of their own: a parent root must not walk into them again (nothing twice). The profile,
/// the drive root and Windows overlap, and each is still reached exactly once.
struct Skip {
    paths: Vec<PathBuf>,
    /// The fewest components a skipped folder has: a shorter path cannot be one, so it is not compared at all.
    min_depth: usize,
}

impl Skip {
    fn from_roots(roots: &[PathBuf]) -> Skip {
        let mut paths: Vec<PathBuf> = Vec::new();
        for r in roots {
            if roots.iter().any(|other| !same(r, other) && inside(r, other)) && !paths.iter().any(|p| same(p, r)) {
                paths.push(r.clone());
            }
        }
        let min_depth = paths.iter().map(|p| p.components().count()).min().unwrap_or(usize::MAX);
        Skip { paths, min_depth }
    }

    /// Is `p` a skipped folder (or in one)? Only ever asked for folders, never for files.
    fn contains(&self, p: &Path) -> bool {
        if self.paths.is_empty() || p.components().count() < self.min_depth {
            return false;
        }
        self.paths.iter().any(|s| inside(p, s))
    }

    /// What still applies while walking `root`: a skipped folder that is `root` or inside it is not skipped - the
    /// walk is already where that folder belongs (the profile's own subfolders are walked under the profile).
    fn for_root(&self, root: &Path) -> Skip {
        let paths: Vec<PathBuf> = self.paths.iter().filter(|s| !inside(root, s)).cloned().collect();
        let min_depth = paths.iter().map(|p| p.components().count()).min().unwrap_or(usize::MAX);
        Skip { paths, min_depth }
    }
}

// ---- the walk -----------------------------------------------------------------------------------------------------

#[derive(Default)]
struct Counters {
    folders_read: AtomicU64,
    files_seen: AtomicU64,
    hits: AtomicU64,
    unreadable: AtomicU64,
}

fn progress(counters: &Counters, current: &Path, done: bool) -> Progress {
    Progress {
        folders_read: counters.folders_read.load(Ordering::Relaxed),
        files_seen: counters.files_seen.load(Ordering::Relaxed),
        hits: counters.hits.load(Ordering::Relaxed),
        unreadable: counters.unreadable.load(Ordering::Relaxed),
        current: current.to_path_buf(),
        done,
    }
}

fn send_batch(tx: &Sender<Batch>, pending: &mut Vec<Entry>, counters: &Counters, current: &Path, done: bool) -> bool {
    let batch = Batch { hits: std::mem::take(pending), progress: progress(counters, current, done) };
    tx.send(batch).is_ok()
}

/// The folders still to read, shared by the threads of one root.
struct Shared {
    state: Mutex<SharedState>,
    wake: Condvar,
}

#[derive(Default)]
struct SharedState {
    stack: Vec<PathBuf>,
    /// Threads that took a folder and have not finished it: the stack may be empty while they still add children.
    active: usize,
}

/// Decrements `active` when the folder is done, also when the filter panics: the other threads must not wait forever.
struct Active<'a>(&'a Shared);

impl Drop for Active<'_> {
    fn drop(&mut self) {
        let mut st = self.0.state.lock().unwrap_or_else(|p| p.into_inner());
        st.active -= 1;
        self.0.wake.notify_all();
    }
}

impl Shared {
    fn new(root: PathBuf) -> Shared {
        Shared { state: Mutex::new(SharedState { stack: vec![root], active: 0 }), wake: Condvar::new() }
    }

    fn push(&self, folder: PathBuf) {
        let mut st = self.state.lock().unwrap_or_else(|p| p.into_inner());
        st.stack.push(folder);
        self.wake.notify_one();
    }

    /// The next folder to read, or None when there is no work left or the search was cancelled. Waits (at most a few
    /// milliseconds at a time, so a cancel is noticed quickly) while another thread may still add folders.
    fn next(&self, cancel: &AtomicBool) -> Option<PathBuf> {
        let mut st = self.state.lock().unwrap_or_else(|p| p.into_inner());
        loop {
            if cancel.load(Ordering::Relaxed) {
                return None;
            }
            if let Some(p) = st.stack.pop() {
                st.active += 1;
                return Some(p);
            }
            if st.active == 0 {
                return None;
            }
            let (guard, _) = self.wake.wait_timeout(st, Duration::from_millis(10)).unwrap_or_else(|p| p.into_inner());
            st = guard;
        }
    }
}

/// One thread of a walk: takes folders from `shared` until there are none.
fn worker(opts: &Options, filter: &(dyn Fn(&Entry) -> bool + Sync), cancel: &AtomicBool, counters: &Counters, tx: &Sender<Batch>, shared: &Shared, skip: &Skip) {
    let batch_ms = Duration::from_millis(opts.batch_ms.max(1));
    let batch_hits = opts.batch_hits.max(1);
    let mut pending: Vec<Entry> = Vec::new();
    let mut last = Instant::now();
    let mut dead = false;
    while let Some(dir) = shared.next(cancel) {
        let _active = Active(shared);
        // The drive's root, where two system folders are always skipped, whatever "show hidden" says.
        let at_root = dir.parent().is_none();
        let readable = read_folder(&dir, &mut |raw: RawEntry| {
            if cancel.load(Ordering::Relaxed) {
                return false;
            }
            if raw.attributes & (FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM) != 0 && !opts.show_hidden {
                return true;
            }
            let is_dir = raw.attributes & FILE_ATTRIBUTE_DIRECTORY != 0;
            let name = OsString::from_wide(raw.name);
            if at_root && is_system_folder(&name.to_string_lossy()) {
                return true;
            }
            let path = dir.join(&name);
            if !is_dir {
                counters.files_seen.fetch_add(1, Ordering::Relaxed);
            }
            let entry = Entry {
                name: name.to_string_lossy().into_owned(),
                path: path.clone(),
                is_dir,
                size: if is_dir { 0 } else { raw.size },
                modified: raw.modified,
                attributes: raw.attributes,
            };
            if filter(&entry) {
                counters.hits.fetch_add(1, Ordering::Relaxed);
                pending.push(entry);
            }
            // Junctions, symlinks and mount points stand for another folder: list them, never walk into them.
            // A folder that is another root (the profile, Windows) is listed here but walked as that root.
            let stands_for_another = is_dir && raw.reparse_tag & IO_REPARSE_TAG_IS_NAME_SURROGATE != 0;
            if is_dir && !stands_for_another && !skip.contains(&path) {
                shared.push(path);
            }
            if pending.len() >= batch_hits || last.elapsed() >= batch_ms {
                last = Instant::now();
                if !send_batch(tx, &mut pending, counters, &dir, false) {
                    dead = true;
                    return false;
                }
            }
            true
        });
        if readable {
            counters.folders_read.fetch_add(1, Ordering::Relaxed);
        } else {
            counters.unreadable.fetch_add(1, Ordering::Relaxed);
        }
        if dead {
            break;
        }
    }
    let _ = send_batch(tx, &mut pending, counters, Path::new(""), false);
}

/// Walk one root (a folder, or a single file) with [`Options::threads_per_root`] threads.
fn walk_root(root: &Path, opts: &Options, filter: &(dyn Fn(&Entry) -> bool + Sync), cancel: &AtomicBool, counters: &Counters, tx: &Sender<Batch>, skip: &Skip) {
    // One stat for the root itself (not per file): a file root is the one entry to test, a missing one is unreadable.
    let meta = std::fs::metadata(root);
    match meta {
        Ok(m) if !m.is_dir() => {
            use std::os::windows::fs::MetadataExt;
            counters.files_seen.fetch_add(1, Ordering::Relaxed);
            let entry = Entry {
                name: root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
                path: root.to_path_buf(),
                is_dir: false,
                size: m.len(),
                modified: m.modified().ok().map(|t| crate::batch::unix_of(t)),
                attributes: m.file_attributes(),
            };
            let mut pending = Vec::new();
            if filter(&entry) {
                counters.hits.fetch_add(1, Ordering::Relaxed);
                pending.push(entry);
            }
            let _ = send_batch(tx, &mut pending, counters, root, false);
            return;
        }
        Ok(_) => {}
        Err(_) => {
            counters.unreadable.fetch_add(1, Ordering::Relaxed);
            let _ = send_batch(tx, &mut Vec::new(), counters, root, false);
            return;
        }
    }
    let shared = Shared::new(root.to_path_buf());
    let skip = skip.for_root(root);
    let threads = opts.threads_per_root.clamp(1, MAX_WORKERS_PER_ROOT);
    if threads == 1 {
        worker(opts, filter, cancel, counters, tx, &shared, &skip);
        return;
    }
    std::thread::scope(|s| {
        for _ in 0..threads {
            let tx = tx.clone();
            let shared = &shared;
            let skip = &skip;
            s.spawn(move || worker(opts, filter, cancel, counters, &tx, shared, skip));
        }
    });
}

/// Walk every root, handing batches of hits (with progress) to `found` as they come.
///
/// Roots on the same drive are walked one after the other in the order given (one thread per drive, at most
/// [`MAX_ROOTS`] drives at a time); a root that lies inside another root is not walked twice. `filter` is called on
/// each entry with what the listing knows (never opening the entry), and must be thread-safe. `cancel` stops the
/// walk (the batches already made are still delivered); `found` runs on this thread, one batch at a time, and its
/// last batch has `progress.done`.
pub fn run(roots: &[PathBuf], opts: &Options, filter: &(dyn Fn(&Entry) -> bool + Sync), cancel: &AtomicBool, found: &mut dyn FnMut(Batch)) {
    // One cleaned copy per root, in the order given (the same folder twice is walked once).
    let mut list: Vec<PathBuf> = Vec::new();
    for r in roots {
        if let Some(r) = clean_root(r) {
            if !list.iter().any(|x| same(x, &r)) {
                list.push(r);
            }
        }
    }
    let skip = Skip::from_roots(&list);
    // The roots of one drive stay together, in order; each drive is a lane.
    let mut groups: Vec<Vec<PathBuf>> = Vec::new();
    let mut keys: Vec<String> = Vec::new();
    for r in list {
        let key = drive_key(&r);
        match keys.iter().position(|k| *k == key) {
            Some(i) => groups[i].push(r),
            None => {
                keys.push(key);
                groups.push(vec![r]);
            }
        }
    }
    let counters = Counters::default();
    let next = AtomicUsize::new(0);
    let lanes = groups.len().min(MAX_ROOTS);
    let (tx, rx) = mpsc::channel::<Batch>();
    std::thread::scope(|s| {
        for _ in 0..lanes {
            let tx = tx.clone();
            let groups = &groups;
            let next = &next;
            let counters = &counters;
            let skip = &skip;
            s.spawn(move || loop {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some(group) = groups.get(i) else { break };
                for root in group {
                    if cancel.load(Ordering::Relaxed) {
                        break;
                    }
                    walk_root(root, opts, filter, cancel, counters, &tx, skip);
                }
            });
        }
        // The main thread only listens: the receive loop below ends when every lane has dropped its sender.
        drop(tx);
        for batch in rx {
            found(batch);
        }
    });
    found(Batch { hits: Vec::new(), progress: progress(&counters, Path::new(""), true) });
}

// ---- tests --------------------------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;
    use std::fs;
    use std::process::Command;
    use std::sync::atomic::AtomicUsize;

    /// A scratch folder under %TEMP%, removed when dropped.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(tag: &str) -> Scratch {
            let dir = std::env::temp_dir().join(format!("nv-filesearch-{}-{tag}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).expect("a scratch folder");
            Scratch(dir)
        }

        fn path(&self) -> PathBuf {
            self.0.clone()
        }

        fn at(&self, rel: &str) -> PathBuf {
            self.0.join(rel)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// Walk `roots` with everything shown, collecting hits and the final progress.
    fn walk_roots(roots: &[PathBuf], opts: &Options, filter: &(dyn Fn(&Entry) -> bool + Sync)) -> (Vec<Entry>, Progress) {
        let cancel = AtomicBool::new(false);
        let mut hits = Vec::new();
        let mut last = Progress::default();
        run(roots, opts, filter, &cancel, &mut |b| {
            hits.extend(b.hits);
            last = b.progress;
        });
        assert!(last.done, "the last batch says done");
        (hits, last)
    }

    fn walk(root: &Path, opts: &Options, filter: &(dyn Fn(&Entry) -> bool + Sync)) -> (Vec<Entry>, Progress) {
        walk_roots(&[root.to_path_buf()], opts, filter)
    }

    fn all(_: &Entry) -> bool {
        true
    }

    fn names(hits: &[Entry]) -> Vec<String> {
        let mut v: Vec<String> = hits.iter().map(|e| e.name.clone()).collect();
        v.sort();
        v
    }

    #[test]
    fn walks_nested_folders_and_counts() {
        let s = Scratch::new("nested");
        fs::create_dir_all(s.at("a/b/c")).expect("tree");
        fs::write(s.at("a/one.txt"), b"1").expect("file");
        fs::write(s.at("a/b/two.txt"), b"22").expect("file");
        fs::write(s.at("a/b/c/three.txt"), b"333").expect("file");
        let (hits, pr) = walk(&s.path(), &Options::default(), &all);
        assert_eq!(names(&hits), ["a", "b", "c", "one.txt", "three.txt", "two.txt"]);
        assert_eq!((pr.files_seen, pr.folders_read, pr.hits, pr.unreadable), (3, 4, 6, 0));
        let two = hits.iter().find(|e| e.name == "two.txt").expect("two.txt");
        assert_eq!(two.size, 2);
        assert!(!two.is_dir);
        assert!(two.modified.is_some());
        assert!(hits.iter().find(|e| e.name == "b").is_some_and(|e| e.is_dir));
    }

    #[test]
    fn filter_hits_are_batched() {
        let s = Scratch::new("batch");
        for i in 0..25 {
            fs::write(s.at(&format!("f{i:02}.txt")), b"x").expect("file");
        }
        let opts = Options { batch_hits: 7, batch_ms: 60_000, ..Options::default() };
        let cancel = AtomicBool::new(false);
        let mut sizes = Vec::new();
        run(&[s.path()], &opts, &all, &cancel, &mut |b| {
            if !b.progress.done {
                sizes.push(b.hits.len());
            }
        });
        assert!(sizes.len() >= 4, "several batches: {sizes:?}");
        assert!(sizes.iter().take(sizes.len()).all(|n| *n <= 7), "no batch over the limit: {sizes:?}");
        assert_eq!(sizes.iter().sum::<usize>(), 25);
    }

    #[test]
    fn only_matching_entries_are_hits() {
        let s = Scratch::new("filter");
        fs::write(s.at("keep.jpg"), b"x").expect("file");
        fs::write(s.at("drop.png"), b"x").expect("file");
        let (hits, pr) = walk(&s.path(), &Options::default(), &|e: &Entry| e.name.ends_with(".jpg"));
        assert_eq!(names(&hits), ["keep.jpg"]);
        assert_eq!((pr.files_seen, pr.hits), (2, 1));
    }

    #[test]
    fn cancel_before_start_gives_no_hits() {
        let s = Scratch::new("cancel0");
        for i in 0..50 {
            fs::write(s.at(&format!("f{i}.txt")), b"x").expect("file");
        }
        let cancel = AtomicBool::new(true);
        let mut hits = 0;
        run(&[s.path()], &Options::default(), &all, &cancel, &mut |b| hits += b.hits.len());
        assert_eq!(hits, 0);
    }

    #[test]
    fn cancel_inside_a_big_folder_is_quick() {
        let s = Scratch::new("cancel1");
        for i in 0..1500 {
            fs::write(s.at(&format!("f{i:04}.txt")), b"x").expect("file");
        }
        let cancel = AtomicBool::new(false);
        let hits = AtomicUsize::new(0);
        let started = Instant::now();
        let filter = |_: &Entry| {
            if hits.fetch_add(1, Ordering::Relaxed) + 1 >= 5 {
                cancel.store(true, Ordering::Relaxed);
            }
            true
        };
        let mut delivered = 0;
        run(&[s.path()], &Options::default(), &filter, &cancel, &mut |b| delivered += b.hits.len());
        assert!(started.elapsed() < Duration::from_secs(5), "stopped quickly");
        assert!(delivered <= 5, "nothing after the cancel: {delivered}");
    }

    #[test]
    fn hidden_entries_need_show_hidden() {
        let s = Scratch::new("hidden");
        fs::write(s.at("plain.txt"), b"x").expect("file");
        fs::write(s.at("secret.txt"), b"x").expect("file");
        let ok = Command::new("attrib").arg("+H").arg(s.at("secret.txt")).status().map(|st| st.success()).unwrap_or(false);
        assert!(ok, "attrib +H works");
        let (shown, _) = walk(&s.path(), &Options::default(), &all);
        assert_eq!(names(&shown), ["plain.txt"]);
        let opts = Options { show_hidden: true, ..Options::default() };
        let (all_hits, _) = walk(&s.path(), &opts, &all);
        assert_eq!(names(&all_hits), ["plain.txt", "secret.txt"]);
    }

    #[test]
    fn junction_is_listed_but_not_followed() {
        let s = Scratch::new("junction");
        fs::create_dir_all(s.at("sub")).expect("folder");
        fs::write(s.at("sub/file.txt"), b"x").expect("file");
        let link = s.at("sub/loop");
        let made = Command::new("cmd").args(["/C", "mklink", "/J"]).arg(&link).arg(&s.0).output();
        let made = made.map(|o| o.status.success()).unwrap_or(false);
        if !made {
            eprintln!("note: mklink /J not allowed here, the loop part is not tested");
            return;
        }
        // If the walk followed the loop it would never end: stop it after 5000 hits and fail on the count.
        let seen = AtomicUsize::new(0);
        let cancel = AtomicBool::new(false);
        let filter = |_: &Entry| {
            if seen.fetch_add(1, Ordering::Relaxed) >= 5000 {
                cancel.store(true, Ordering::Relaxed);
            }
            true
        };
        let mut hits: Vec<Entry> = Vec::new();
        run(&[s.path()], &Options::default(), &filter, &cancel, &mut |b| hits.extend(b.hits));
        assert!(hits.len() < 5000, "the loop was followed: {} entries", hits.len());
        let paths: HashSet<PathBuf> = hits.iter().map(|e| e.path.clone()).collect();
        assert_eq!(paths.len(), hits.len(), "no path twice");
        assert!(hits.iter().any(|e| e.name == "loop" && e.is_dir), "the junction itself is listed");
        fs::remove_dir(&link).expect("remove the junction without its target");
    }

    #[test]
    fn missing_root_is_unreadable_and_others_continue() {
        let s = Scratch::new("missing");
        fs::write(s.at("here.txt"), b"x").expect("file");
        let cancel = AtomicBool::new(false);
        let mut hits = Vec::new();
        let mut last = Progress::default();
        let roots = vec![s.at("does-not-exist"), s.path()];
        run(&roots, &Options::default(), &all, &cancel, &mut |b| {
            hits.extend(b.hits);
            last = b.progress;
        });
        assert_eq!(names(&hits), ["here.txt"]);
        assert_eq!(last.unreadable, 1);
    }

    #[test]
    fn unreadable_folder_is_counted_if_one_can_be_made() {
        let s = Scratch::new("denied");
        fs::create_dir_all(s.at("locked")).expect("folder");
        fs::write(s.at("locked/inside.txt"), b"x").expect("file");
        fs::write(s.at("open.txt"), b"x").expect("file");
        let user = std::env::var("USERNAME").unwrap_or_default();
        let denied = Command::new("icacls").arg(s.at("locked")).arg("/deny").arg(format!("{user}:(OI)(CI)(RX)")).output().map(|o| o.status.success()).unwrap_or(false);
        let (hits, pr) = walk(&s.path(), &Options::default(), &all);
        let _ = Command::new("icacls").arg(s.at("locked")).arg("/remove:d").arg(&user).output();
        assert!(names(&hits).contains(&"open.txt".to_string()));
        if denied && !names(&hits).contains(&"inside.txt".to_string()) {
            assert_eq!(pr.unreadable, 1, "the locked folder is counted, the walk goes on");
        } else {
            eprintln!("note: could not make a folder unreadable here, that part is not tested");
            assert_eq!(pr.unreadable, 0);
        }
    }

    #[test]
    fn long_paths_over_260_are_walked() {
        let s = Scratch::new("long");
        let mut deep = s.path();
        for _ in 0..8 {
            deep.push("a rather long folder name 0123456789");
        }
        assert!(deep.as_os_str().len() > 300, "the path is longer than MAX_PATH");
        let verbatim = {
            let mut w = OsString::from(r"\\?\");
            w.push(deep.as_os_str());
            PathBuf::from(w)
        };
        fs::create_dir_all(&verbatim).expect("deep tree");
        fs::write(verbatim.join("deep.txt"), b"x").expect("deep file");
        let (hits, pr) = walk(&s.path(), &Options::default(), &all);
        assert!(hits.iter().any(|e| e.name == "deep.txt"), "the deep file is found");
        assert_eq!(pr.unreadable, 0);
        fs::remove_dir_all(&verbatim).expect("remove the deep tree");
    }

    #[test]
    fn roots_are_normalized() {
        let s = Scratch::new("norm");
        fs::create_dir_all(s.at("sub")).expect("folder");
        fs::write(s.at("sub/x.txt"), b"x").expect("file");
        let odd = s.at("sub").join("..").join("sub").join(".");
        let (hits, _) = walk(&odd, &Options::default(), &all);
        assert_eq!(names(&hits), ["x.txt"]);
        assert_eq!(clean_root(Path::new("")), None);
    }

    #[test]
    fn a_file_root_is_the_one_entry() {
        let s = Scratch::new("fileroot");
        fs::write(s.at("only.txt"), b"abc").expect("file");
        let (hits, pr) = walk(&s.at("only.txt"), &Options::default(), &all);
        assert_eq!(names(&hits), ["only.txt"]);
        assert_eq!(hits[0].size, 3);
        assert_eq!((pr.files_seen, pr.hits), (1, 1));
    }

    #[test]
    fn multi_thread_walk_finds_the_same() {
        let s = Scratch::new("threads");
        for d in 0..6 {
            fs::create_dir_all(s.at(&format!("d{d}/e"))).expect("tree");
            for f in 0..20 {
                fs::write(s.at(&format!("d{d}/e/f{f}.txt")), b"x").expect("file");
            }
        }
        let opts = Options { threads_per_root: 4, ..Options::default() };
        let (hits, pr) = walk(&s.path(), &opts, &all);
        assert_eq!(pr.files_seen, 120);
        assert_eq!(hits.len(), 120 + 6 + 6);
        let paths: HashSet<&PathBuf> = hits.iter().map(|e| &e.path).collect();
        assert_eq!(paths.len(), hits.len(), "no entry twice");
    }

    #[test]
    fn computer_roots_order_profile_then_drives_then_windows() {
        let windows = Path::new(r"C:\Windows");
        let drives = vec![PathBuf::from(r"C:\"), PathBuf::from(r"D:\")];
        // The drive that holds the profile is still walked (run skips the profile inside it): no folder is lost.
        assert_eq!(
            order_roots(Some(Path::new(r"C:\Users\me")), Some(windows), &drives),
            [PathBuf::from(r"C:\Users\me"), PathBuf::from(r"C:\"), PathBuf::from(r"D:\"), PathBuf::from(r"C:\Windows")]
        );
        // Profile on another drive: both drives are kept.
        assert_eq!(
            order_roots(Some(Path::new(r"D:\me")), Some(windows), &drives),
            [PathBuf::from(r"D:\me"), PathBuf::from(r"C:\"), PathBuf::from(r"D:\"), PathBuf::from(r"C:\Windows")]
        );
        assert_eq!(order_roots(None, Some(windows), &drives), [PathBuf::from(r"C:\"), PathBuf::from(r"D:\"), PathBuf::from(r"C:\Windows")]);
        assert!(order_roots(None, None, &[]).is_empty());
    }

    #[test]
    fn drive_key_groups_the_roots_of_one_drive() {
        assert_eq!(drive_key(Path::new(r"C:\x")), "c:");
        assert_eq!(drive_key(Path::new(r"c:\")), "c:");
        assert_eq!(drive_key(Path::new(r"D:\pics")), "d:");
        assert_eq!(drive_key(Path::new(r"\\srv\share\a")), r"\\srv\share");
        assert_ne!(drive_key(Path::new(r"C:\")), drive_key(Path::new(r"D:\")));
    }

    #[test]
    fn a_whole_computer_plan_finds_every_file_once_profile_first() {
        let s = Scratch::new("plan");
        fs::create_dir_all(s.at("profile/deep")).expect("tree");
        fs::create_dir_all(s.at("windows")).expect("tree");
        fs::create_dir_all(s.at("other")).expect("tree");
        fs::write(s.at("root.txt"), b"x").expect("file");
        fs::write(s.at("other/a.txt"), b"x").expect("file");
        fs::write(s.at("profile/p1.txt"), b"x").expect("file");
        fs::write(s.at("profile/deep/p2.txt"), b"x").expect("file");
        fs::write(s.at("windows/w.txt"), b"x").expect("file");
        // The plan computer_roots gives for one drive, profile and Windows on it: profile, the drive, Windows.
        let roots = [s.at("profile"), s.path(), s.at("windows")];
        let (hits, _) = walk_roots(&roots, &Options::default(), &all);
        let names: Vec<&str> = hits.iter().map(|e| e.name.as_str()).collect();
        for n in ["root.txt", "a.txt", "p1.txt", "p2.txt", "w.txt"] {
            assert_eq!(names.iter().filter(|x| **x == n).count(), 1, "{n} exactly once: {names:?}");
        }
        // Each folder that is a root too is listed once (from the drive root), not walked again there.
        for n in ["profile", "windows"] {
            assert_eq!(names.iter().filter(|x| **x == n).count(), 1, "{n} once: {names:?}");
        }
        let at = |n: &str| names.iter().position(|x| *x == n).unwrap_or_else(|| panic!("{n} missing: {names:?}"));
        assert!(at("p1.txt") < at("a.txt") && at("p2.txt") < at("root.txt"), "the profile comes first: {names:?}");
    }

    #[test]
    fn a_root_inside_another_is_not_walked_twice() {
        let s = Scratch::new("overlap");
        fs::create_dir_all(s.at("inner")).expect("tree");
        fs::write(s.at("inner/a.txt"), b"x").expect("file");
        fs::write(s.at("top.txt"), b"x").expect("file");
        // "with subfolders" plus the subfolder itself, and the same folder twice: each file once.
        let roots = [s.path(), s.at("inner"), s.at("inner")];
        let (hits, pr) = walk_roots(&roots, &Options::default(), &all);
        let names = names(&hits);
        assert_eq!(names.iter().filter(|n| *n == "a.txt").count(), 1, "{names:?}");
        assert_eq!(names.iter().filter(|n| *n == "top.txt").count(), 1, "{names:?}");
        assert_eq!(names.iter().filter(|n| *n == "inner").count(), 1, "the folder is listed once: {names:?}");
        assert_eq!(pr.files_seen, 2);
    }

    #[test]
    fn the_two_system_folders_are_recognised() {
        assert!(is_system_folder("$RECYCLE.BIN"));
        assert!(is_system_folder("$recycle.bin"));
        assert!(is_system_folder("System Volume Information"));
        assert!(is_system_folder("SYSTEM VOLUME INFORMATION"));
        assert!(!is_system_folder("System"));
        assert!(!is_system_folder("$Recycle"));
    }

    #[test]
    fn inside_is_case_insensitive_and_by_components() {
        assert!(inside(Path::new(r"c:\users\ME\x"), Path::new(r"C:\Users\me")));
        assert!(!inside(Path::new(r"C:\Users\melissa"), Path::new(r"C:\Users\me")));
        assert!(inside(Path::new(r"C:\"), Path::new(r"C:\")));
        assert!(!inside(Path::new(r"D:\"), Path::new(r"C:\")));
    }

    #[test]
    fn broken_wide_names_do_not_panic() {
        // A lone high surrogate is not valid UTF-16: the path keeps it, the shown name replaces it.
        let name = OsString::from_wide(&[0xD800, b'a' as u16]);
        assert!(!name.to_string_lossy().is_empty());
    }

    /// Times a full walk of an existing tree with 1, 2 and 4 threads. Not part of the normal run:
    /// `cargo test -p nv-core --lib filesearch::tests::measure -- --ignored --nocapture`
    #[test]
    #[ignore = "reads P:\\Project_Code (read only) and takes a while; run by hand to measure threads"]
    fn measure_threads_on_project_code() {
        let root = PathBuf::from(r"P:\Project_Code");
        if !root.is_dir() {
            eprintln!("P:\\Project_Code is not here, nothing to measure");
            return;
        }
        for threads in [1, 2, 4] {
            let opts = Options { threads_per_root: threads, ..Options::default() };
            let cancel = AtomicBool::new(false);
            let started = Instant::now();
            let mut last = Progress::default();
            run(&[root.clone()], &opts, &|_: &Entry| false, &cancel, &mut |b| last = b.progress);
            println!("threads={threads} time={:?} folders={} files={}", started.elapsed(), last.folders_read, last.files_seen);
        }
    }
}
