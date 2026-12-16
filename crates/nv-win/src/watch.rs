//! A folder watcher: `ReadDirectoryChangesW` on a thread of its own, the changes into a channel.
//!
//! NuGallery starts one for the folder it shows ([`FolderWatch::start`]) and reads the folder again once
//! the changes have stopped for a moment, so files another program adds, renames or deletes appear by
//! themselves instead of waiting for F5. Nothing polls: the thread sleeps in the kernel until the file
//! system reports something (idle CPU is zero), and stopping it is a signal plus a cancel of the read
//! that is waiting.
//!
//! The queue is bounded ([`QUEUE`] events). A burst bigger than that (unpacking ten thousand files)
//! sets the overflow flag instead of growing without end: the caller drains what is there, sees
//! [`FolderWatch::take_overflow`] and refreshes once, which is all it would do with every event kept.

use std::ffi::c_void;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};

use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0, WAIT_EVENT};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, ReadDirectoryChangesW, FILE_ACTION_ADDED, FILE_ACTION_MODIFIED, FILE_ACTION_REMOVED, FILE_ACTION_RENAMED_NEW_NAME, FILE_ACTION_RENAMED_OLD_NAME,
    FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OVERLAPPED, FILE_LIST_DIRECTORY, FILE_NOTIFY_CHANGE_DIR_NAME, FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE,
    FILE_NOTIFY_CHANGE_SIZE, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::Threading::{CreateEventW, SetEvent, WaitForMultipleObjects, INFINITE};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};

/// How many events are kept. Beyond this the overflow flag is set and events are dropped.
pub const QUEUE: usize = 1024;
/// One read from the file system; several changes fit in it.
const BUFFER: usize = 32 * 1024;

/// What happened to a file or folder.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum WatchAction {
    Added,
    Removed,
    Modified,
    /// The path is the new name; `old` is the name it had.
    Renamed,
}

/// One change in the watched folder (its top level only: the gallery lists one folder at a time).
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct WatchEvent {
    pub action: WatchAction,
    pub path: PathBuf,
    /// For a rename, the name before it.
    pub old: Option<PathBuf>,
}

/// Why a watcher ended.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum WatchStop {
    /// [`FolderWatch::stop`] was called (another folder was opened, the window closed).
    Cancelled,
    /// The folder could not be opened or read any more (a network share that does not report changes, a drive
    /// that was unplugged, a folder that was deleted).
    Failed(String),
}

#[derive(Default)]
struct Shared {
    stop: AtomicBool,
    overflow: AtomicBool,
    finished: AtomicBool,
    /// The first read is waiting: changes made from now on are reported (anything before is not seen).
    ready: AtomicBool,
    /// The folder itself is gone (checked on the watcher thread, where a dead network path may block).
    dir_gone: AtomicBool,
    stop_reason: Mutex<Option<WatchStop>>,
}

impl Shared {
    fn finish(&self, reason: WatchStop) {
        *self.stop_reason.lock().unwrap() = Some(reason);
        self.finished.store(true, Ordering::Release);
    }
}

/// A Win32 handle that is closed when the last holder goes. `HANDLE` is a raw pointer, which Rust does
/// not send between threads by itself; handing it to Win32 calls from either thread is what is safe.
struct OwnedHandle(HANDLE);
unsafe impl Send for OwnedHandle {}
unsafe impl Sync for OwnedHandle {}

impl OwnedHandle {
    fn event(manual_reset: bool) -> windows::core::Result<OwnedHandle> {
        unsafe { CreateEventW(None, manual_reset, false, PCWSTR::null()).map(OwnedHandle) }
    }
}

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

/// A running watcher. Dropping it (or [`stop`](Self::stop)) asks the thread to end; events already
/// reported stay readable from the channel.
pub struct FolderWatch {
    rx: Receiver<WatchEvent>,
    shared: Arc<Shared>,
    stop_event: Option<Arc<OwnedHandle>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl FolderWatch {
    /// Watch the top level of `dir`. `wake` is called from the watcher thread whenever there is
    /// something to read (the same wake-up the other background work of the program uses).
    ///
    /// Returns at once: the folder is opened on the watcher thread, so a network path that does not
    /// answer can never freeze the window. A folder that can't be watched ends the watcher with
    /// [`WatchStop::Failed`] (see [`stop_reason`](Self::stop_reason)).
    pub fn start<F>(dir: impl AsRef<Path>, wake: F) -> FolderWatch
    where
        F: Fn() + Send + 'static,
    {
        let dir = dir.as_ref().to_path_buf();
        let (tx, rx) = mpsc::sync_channel(QUEUE);
        let shared = Arc::new(Shared::default());
        let stop_event = match OwnedHandle::event(true) {
            Ok(h) => Some(Arc::new(h)),
            Err(e) => {
                shared.finish(WatchStop::Failed(e.to_string()));
                None
            }
        };
        let thread = match &stop_event {
            Some(stop) => {
                let (shared, stop) = (shared.clone(), stop.clone());
                std::thread::Builder::new()
                    .name("folder-watch".into())
                    .spawn(move || run(dir, tx, shared, stop, wake))
                    .ok()
            }
            None => None,
        };
        FolderWatch { rx, shared, stop_event, thread }
    }

    /// The next change waiting, without blocking.
    pub fn try_recv(&self) -> Option<WatchEvent> {
        self.rx.try_recv().ok()
    }

    /// Was the queue full since the last check? (Then a refresh is due even though events were dropped.)
    pub fn take_overflow(&self) -> bool {
        self.shared.overflow.swap(false, Ordering::Relaxed)
    }

    /// Why the watcher ended, once it has.
    pub fn stop_reason(&self) -> Option<WatchStop> {
        self.shared.stop_reason.lock().unwrap().clone()
    }

    /// Is the watched folder itself gone (deleted, or its drive unplugged)?
    pub fn dir_gone(&self) -> bool {
        self.shared.dir_gone.load(Ordering::Relaxed)
    }

    /// Has the watcher thread ended?
    pub fn finished(&self) -> bool {
        self.shared.finished.load(Ordering::Acquire)
    }

    /// Is the first read waiting? Changes made before this are not reported (the watcher was not there yet).
    pub fn is_ready(&self) -> bool {
        self.shared.ready.load(Ordering::Acquire)
    }

    /// Ask the thread to end. Returns at once: the thread wakes from its wait, cancels the read that
    /// is pending and closes the folder itself.
    pub fn stop(&self) {
        if self.shared.stop.swap(true, Ordering::AcqRel) {
            return;
        }
        if let Some(ev) = &self.stop_event {
            unsafe {
                let _ = SetEvent(ev.0);
            }
        }
    }
}

impl Drop for FolderWatch {
    fn drop(&mut self) {
        self.stop();
        // Join only a thread that has already ended: one still opening a dead network path must not
        // freeze the window. It holds its own handles and ends by itself.
        if self.finished() {
            if let Some(t) = self.thread.take() {
                let _ = t.join();
            }
        }
    }
}

fn run<F: Fn()>(dir: PathBuf, tx: SyncSender<WatchEvent>, shared: Arc<Shared>, stop_event: Arc<OwnedHandle>, wake: F) {
    let handle = match open_dir(&dir) {
        Ok(h) => h,
        Err(e) => {
            shared.dir_gone.store(!dir.is_dir(), Ordering::Relaxed);
            shared.finish(WatchStop::Failed(e));
            wake();
            return;
        }
    };
    let folder = OwnedHandle(handle);
    let io = match OwnedHandle::event(false) {
        Ok(h) => h,
        Err(e) => {
            shared.finish(WatchStop::Failed(e.to_string()));
            wake();
            return;
        }
    };
    let mut buf = vec![0u32; BUFFER / 4]; // 32-bit words: FILE_NOTIFY_INFORMATION needs that alignment
    let mut old: Option<PathBuf> = None;
    loop {
        if shared.stop.load(Ordering::Acquire) {
            shared.finish(WatchStop::Cancelled);
            break;
        }
        let mut ov = OVERLAPPED::default();
        ov.hEvent = io.0;
        let read = unsafe {
            ReadDirectoryChangesW(
                folder.0,
                buf.as_mut_ptr() as *mut c_void,
                BUFFER as u32,
                false, // this folder only: the gallery lists one folder at a time
                FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_DIR_NAME | FILE_NOTIFY_CHANGE_LAST_WRITE | FILE_NOTIFY_CHANGE_SIZE,
                None,
                Some(&mut ov),
                None,
            )
        };
        if let Err(e) = read {
            shared.dir_gone.store(!dir.is_dir(), Ordering::Relaxed);
            shared.finish(WatchStop::Failed(e.to_string()));
            break;
        }
        shared.ready.store(true, Ordering::Release);
        match unsafe { WaitForMultipleObjects(&[stop_event.0, io.0], false, INFINITE) } {
            WAIT_OBJECT_0 => {
                // The read may still be pending: cancel it and wait for it to come back before the
                // buffer or the overlapped go away.
                unsafe {
                    let _ = CancelIoEx(folder.0, Some(&ov));
                    let mut n = 0u32;
                    let _ = GetOverlappedResult(folder.0, &ov, &mut n, true);
                }
                shared.finish(WatchStop::Cancelled);
                break;
            }
            w if w == WAIT_EVENT(WAIT_OBJECT_0.0 + 1) => {
                let mut n = 0u32;
                match unsafe { GetOverlappedResult(folder.0, &ov, &mut n, false) } {
                    Ok(()) => {
                        if n == 0 {
                            // The buffer overflowed and Windows threw its contents away.
                            shared.overflow.store(true, Ordering::Relaxed);
                        } else {
                            let bytes = unsafe { std::slice::from_raw_parts(buf.as_ptr() as *const u8, n as usize) };
                            for ev in events(&records(bytes), &dir, &mut old) {
                                push(&tx, &shared.overflow, ev);
                            }
                        }
                        wake();
                    }
                    // More changes happened than could be reported: the caller refreshes, as with a full queue.
                    Err(e) if win32_code(&e) == windows::Win32::Foundation::ERROR_NOTIFY_ENUM_DIR.0 => {
                        shared.overflow.store(true, Ordering::Relaxed);
                        wake();
                    }
                    Err(e) => {
                        shared.dir_gone.store(!dir.is_dir(), Ordering::Relaxed);
                        shared.finish(WatchStop::Failed(e.to_string()));
                        break;
                    }
                }
            }
            _ => {
                // Never leave the read pending over a buffer that is about to go away.
                unsafe {
                    let _ = CancelIoEx(folder.0, Some(&ov));
                    let mut n = 0u32;
                    let _ = GetOverlappedResult(folder.0, &ov, &mut n, true);
                }
                shared.finish(WatchStop::Failed("waiting for the folder failed".into()));
                break;
            }
        }
    }
    wake(); // the stop or the failure is news too
}

/// The folder in the form Win32 wants for names longer than MAX_PATH (`\\?\C:\...`, `\\?\UNC\server\...`). The events keep
/// the normal path (`dir.join(name)`), so nothing else in the program sees the prefix.
fn open_path(dir: &Path) -> std::ffi::OsString {
    use std::ffi::OsString;
    let text = dir.as_os_str().to_string_lossy();
    if !dir.is_absolute() || text.starts_with(r"\\?\") || text.starts_with(r"\\.\") {
        return dir.as_os_str().to_os_string();
    }
    match text.strip_prefix(r"\\") {
        Some(unc) => OsString::from(format!(r"\\?\UNC\{unc}")),
        None => {
            let mut p = OsString::from(r"\\?\");
            p.push(dir);
            p
        }
    }
}

fn open_dir(dir: &Path) -> Result<HANDLE, String> {
    let wide: Vec<u16> = open_path(dir).encode_wide().chain(std::iter::once(0)).collect();
    unsafe {
        CreateFileW(
            PCWSTR(wide.as_ptr()),
            FILE_LIST_DIRECTORY.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED,
            None,
        )
        .map_err(|e| e.to_string())
    }
}

/// The plain Win32 code inside an error (HRESULT_FROM_WIN32 keeps it in the low 16 bits).
fn win32_code(e: &windows::core::Error) -> u32 {
    (e.code().0 as u32) & 0xFFFF
}

/// Put an event in the queue, or remember that it did not fit.
fn push(tx: &SyncSender<WatchEvent>, overflow: &AtomicBool, ev: WatchEvent) {
    match tx.try_send(ev) {
        Ok(()) | Err(TrySendError::Disconnected(_)) => {}
        Err(TrySendError::Full(_)) => overflow.store(true, Ordering::Relaxed),
    }
}

/// One `FILE_NOTIFY_INFORMATION` record, kept apart from the raw bytes so the parsing can be tested.
#[derive(Clone, PartialEq, Eq, Debug)]
struct Record {
    action: u32,
    name: String,
}

/// The records in one read's buffer (each is DWORD aligned; the last one has NextEntryOffset 0).
fn records(bytes: &[u8]) -> Vec<Record> {
    let mut out = Vec::new();
    let mut off = 0usize;
    loop {
        if off + 12 > bytes.len() {
            break;
        }
        let word = |at: usize| u32::from_ne_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]);
        let next = word(off) as usize;
        let action = word(off + 4);
        let len = word(off + 8) as usize;
        let end = (off + 12 + len).min(bytes.len());
        let name: Vec<u16> = bytes[off + 12..end].chunks_exact(2).map(|c| u16::from_ne_bytes([c[0], c[1]])).collect();
        out.push(Record { action, name: String::from_utf16_lossy(&name) });
        if next == 0 {
            break;
        }
        off = off.saturating_add(next);
    }
    out
}

/// What the records mean as path events. A rename comes as its old name followed by its new one; `old`
/// carries a rename whose two halves were split across two reads.
fn events(records: &[Record], root: &Path, old: &mut Option<PathBuf>) -> Vec<WatchEvent> {
    let mut out = Vec::new();
    for r in records {
        let path = root.join(&r.name);
        let action = if r.action == FILE_ACTION_ADDED.0 {
            WatchAction::Added
        } else if r.action == FILE_ACTION_REMOVED.0 {
            WatchAction::Removed
        } else if r.action == FILE_ACTION_MODIFIED.0 {
            WatchAction::Modified
        } else if r.action == FILE_ACTION_RENAMED_OLD_NAME.0 {
            *old = Some(path);
            continue;
        } else if r.action == FILE_ACTION_RENAMED_NEW_NAME.0 {
            out.push(WatchEvent { action: WatchAction::Renamed, path, old: old.take() });
            continue;
        } else {
            continue;
        };
        out.push(WatchEvent { action, path, old: None });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;
    use std::time::{Duration, Instant};

    fn temp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("nv_watch_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn wait_until(mut what: impl FnMut() -> bool, ms: u64) -> bool {
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(ms) {
            if what() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        what()
    }

    /// One FILE_NOTIFY_INFORMATION record, padded to a DWORD (the last one not padded).
    fn record(action: u32, name: &str, last: bool) -> Vec<u8> {
        let name: Vec<u16> = name.encode_utf16().collect();
        let len = 12 + name.len() * 2;
        let pad = if last { 0 } else { (4 - len % 4) % 4 };
        let mut v = Vec::new();
        v.extend((if last { 0u32 } else { (len + pad) as u32 }).to_ne_bytes());
        v.extend(action.to_ne_bytes());
        v.extend(((name.len() * 2) as u32).to_ne_bytes());
        for c in name {
            v.extend(c.to_ne_bytes());
        }
        v.extend(std::iter::repeat(0u8).take(pad));
        v
    }

    #[test]
    fn records_and_renames_are_read_out() {
        let mut bytes = record(FILE_ACTION_ADDED.0, "a.png", false);
        bytes.extend(record(FILE_ACTION_RENAMED_OLD_NAME.0, "old name.png", false));
        bytes.extend(record(FILE_ACTION_RENAMED_NEW_NAME.0, "new name.png", false));
        bytes.extend(record(FILE_ACTION_MODIFIED.0, "b.jpg", false));
        bytes.extend(record(FILE_ACTION_ADDED.0, "รูป.png", true)); // names are UTF-16: any language
        let recs = records(&bytes);
        assert_eq!(recs.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["a.png", "old name.png", "new name.png", "b.jpg", "รูป.png"]);
        let root = Path::new(r"D:\Pics");
        let mut old = None;
        let evs = events(&recs, root, &mut old);
        assert_eq!(evs.len(), 4);
        assert_eq!((evs[0].action, evs[0].path.as_path()), (WatchAction::Added, Path::new(r"D:\Pics\a.png")));
        assert_eq!((evs[1].action, evs[1].old.as_deref()), (WatchAction::Renamed, Some(Path::new(r"D:\Pics\old name.png"))));
        assert_eq!(evs[1].path, root.join("new name.png"));
        assert_eq!(evs[2].action, WatchAction::Modified);
        assert_eq!(evs[3].path, root.join("รูป.png"));
        assert_eq!(old, None);
    }

    #[test]
    fn a_rename_split_across_reads_keeps_its_old_name() {
        let root = Path::new(r"C:\x");
        let mut old = None;
        assert!(events(&records(&record(FILE_ACTION_RENAMED_OLD_NAME.0, "a", true)), root, &mut old).is_empty());
        let evs = events(&records(&record(FILE_ACTION_RENAMED_NEW_NAME.0, "b", true)), root, &mut old);
        assert_eq!(evs[0].old.as_deref(), Some(Path::new(r"C:\x\a")));
        assert_eq!(evs[0].path, root.join("b"));
    }

    #[test]
    fn long_paths_are_opened_with_the_verbatim_prefix() {
        assert_eq!(open_path(Path::new(r"C:\Pics")).to_string_lossy(), r"\\?\C:\Pics");
        assert_eq!(open_path(Path::new(r"\\server\share\Pics")).to_string_lossy(), r"\\?\UNC\server\share\Pics");
        assert_eq!(open_path(Path::new(r"\\?\C:\already")).to_string_lossy(), r"\\?\C:\already");
        assert_eq!(open_path(Path::new(r"relative\dir")).to_string_lossy(), r"relative\dir");
    }

    #[test]
    fn a_full_queue_sets_the_overflow_flag_instead_of_growing() {
        let (tx, rx) = mpsc::sync_channel(1);
        let overflow = AtomicBool::new(false);
        let ev = |n: &str| WatchEvent { action: WatchAction::Added, path: PathBuf::from(n), old: None };
        push(&tx, &overflow, ev("a"));
        push(&tx, &overflow, ev("b"));
        assert!(overflow.load(Ordering::Relaxed));
        assert_eq!(rx.try_recv().unwrap().path, PathBuf::from("a"));
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn a_change_in_the_folder_arrives_and_stop_ends_the_thread() {
        let dir = temp("events");
        let woke = Arc::new(AtomicBool::new(false));
        let w = {
            let woke = woke.clone();
            FolderWatch::start(&dir, move || woke.store(true, Ordering::Relaxed))
        };
        assert!(wait_until(|| w.is_ready(), 5000), "the watcher never started reading");
        std::fs::write(dir.join("hello.png"), b"x").unwrap();
        let mut got = false;
        assert!(wait_until(
            || {
                while w.try_recv().is_some() {
                    got = true;
                }
                got
            },
            5000
        ));
        assert!(woke.load(Ordering::Relaxed), "the thread woke the UI");
        w.stop();
        assert!(wait_until(|| w.finished(), 5000));
        assert_eq!(w.stop_reason(), Some(WatchStop::Cancelled));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_burst_bigger_than_the_queue_sets_overflow() {
        let dir = temp("burst");
        let w = FolderWatch::start(&dir, || {});
        assert!(wait_until(|| w.is_ready(), 5000));
        // Nothing drains the channel: it holds QUEUE events and the rest must become the overflow flag.
        for i in 0..(QUEUE + 200) {
            std::fs::write(dir.join(format!("f{i:04}.png")), b"x").unwrap();
        }
        assert!(wait_until(|| w.take_overflow(), 15000), "no overflow after {} files", QUEUE + 200);
        w.stop();
        assert!(wait_until(|| w.finished(), 5000));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_folder_that_is_not_there_stops_with_a_reason() {
        let dir = temp("gone");
        std::fs::remove_dir_all(&dir).unwrap();
        let w = FolderWatch::start(&dir, || {});
        assert!(wait_until(|| w.finished(), 5000));
        assert!(matches!(w.stop_reason(), Some(WatchStop::Failed(_))));
        assert!(w.dir_gone());
    }
}
