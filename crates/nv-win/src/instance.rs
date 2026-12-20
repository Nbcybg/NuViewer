//! Single instance: when NuViewer is already running, a second launch hands its request (a path, maybe "open in
//! gallery") to the existing window via WM_COPYDATA and exits, so double-clicking images reuses one window.

use std::ffi::OsStr;
use std::path::Path;
use std::sync::OnceLock;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS, HWND, LPARAM, WPARAM};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, FindWindowW, GetWindowThreadProcessId, SendMessageTimeoutW, SMTO_ABORTIFHUNG, SMTO_BLOCK, WM_COPYDATA,
};

/// High half tags our messages so a stray WM_COPYDATA from another program is ignored.
const TAG: usize = 0x4E56_0000;
const FLAG_GALLERY: usize = 1;
const FLAG_HAS_PATH: usize = 2;
const FLAG_FROM_GALLERY: usize = 4;
const FLAG_ENTER: usize = 8;

/// How long a second launch keeps trying to reach a first instance that is still starting up or briefly busy.
const REACH_TIMEOUT_MS: u64 = 3000;

/// The programs that each keep to one window.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Program {
    Viewer,
    Gallery,
    Editor,
    Importer,
}

impl Program {
    fn base_mutex(self) -> &'static str {
        match self {
            Program::Viewer => "Local\\NuViewer.SingleInstance.v1",
            Program::Gallery => "Local\\NuGallery.SingleInstance.v1",
            Program::Editor => "Local\\NuEditor.SingleInstance.v1",
            Program::Importer => "Local\\NuImporter.SingleInstance.v1",
        }
    }

    fn base_class_name(self) -> &'static str {
        match self {
            Program::Viewer => "NuViewerWindow",
            Program::Gallery => "NuGalleryWindow",
            Program::Editor => "NuEditorWindow",
            Program::Importer => "NuImporterWindow",
        }
    }

    fn base_class(self) -> PCWSTR {
        match self {
            Program::Viewer => w!("NuViewerWindow"),
            Program::Gallery => w!("NuGalleryWindow"),
            Program::Editor => w!("NuEditorWindow"),
            Program::Importer => w!("NuImporterWindow"),
        }
    }

    /// The mutex name: the plain one, plus the isolation key when this process runs isolated.
    fn mutex_name(self) -> Vec<u16> {
        wide(&match key() {
            Some(k) => with_key(self.base_mutex(), k),
            None => self.base_mutex().to_string(),
        })
    }

    /// The window class name of this process, keyed when it runs isolated (cached: a PCWSTR must stay valid).
    fn class_for(self) -> Option<&'static ClassName> {
        static VIEWER: OnceLock<ClassName> = OnceLock::new();
        static GALLERY: OnceLock<ClassName> = OnceLock::new();
        static EDITOR: OnceLock<ClassName> = OnceLock::new();
        static IMPORTER: OnceLock<ClassName> = OnceLock::new();
        let key = key()?;
        let slot = match self {
            Program::Viewer => &VIEWER,
            Program::Gallery => &GALLERY,
            Program::Editor => &EDITOR,
            Program::Importer => &IMPORTER,
        };
        Some(slot.get_or_init(|| {
            let text = with_key(self.base_class_name(), key);
            let wide = wide(&text);
            ClassName { text, wide }
        }))
    }

    pub(crate) fn class(self) -> PCWSTR {
        match self.class_for() {
            Some(c) => PCWSTR(c.wide.as_ptr()),
            None => self.base_class(),
        }
    }

    /// The window class name (for `nv_win::run_class`).
    pub fn class_name(self) -> &'static str {
        match self.class_for() {
            Some(c) => &c.text,
            None => self.base_class_name(),
        }
    }
}

/// A keyed window class name: the text and its null-terminated wide form (what Win32 calls take).
struct ClassName {
    text: String,
    wide: Vec<u16>,
}

/// The isolation key of this process: a short stable hash of `NUVIEWER_SETTINGS` / `NUGALLERY_STATE`, or None when
/// neither is set (the ordinary per-user instance). Read once: the variables are set before the program starts and
/// do not change while it runs.
fn key() -> Option<&'static str> {
    static KEY: OnceLock<Option<String>> = OnceLock::new();
    KEY.get_or_init(|| isolation_key(std::env::var_os("NUVIEWER_SETTINGS").as_deref(), std::env::var_os("NUGALLERY_STATE").as_deref())).as_deref()
}

/// The key for a set of isolation variables: None when both are unset (the old names are used then); otherwise a
/// short stable hash of the names and values that are set, so a test run never reaches another run's (or the
/// user's) window through the single-instance hand-over. FNV-1a over the UTF-16 code units: any path hashes exactly.
fn isolation_key(settings: Option<&OsStr>, state: Option<&OsStr>) -> Option<String> {
    if settings.is_none() && state.is_none() {
        return None;
    }
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for (name, value) in [("NUVIEWER_SETTINGS", settings), ("NUGALLERY_STATE", state)] {
        let Some(value) = value else { continue };
        for unit in name.encode_utf16().chain(std::iter::once(0)).chain(units(value)).chain(std::iter::once(0)) {
            hash ^= unit as u64;
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    Some(format!("{hash:016x}"))
}

/// The UTF-16 code units of an OsStr, exactly (Windows paths need not be valid Unicode).
fn units(s: &OsStr) -> Vec<u16> {
    #[cfg(windows)]
    return std::os::windows::ffi::OsStrExt::encode_wide(s).collect();
    #[cfg(not(windows))]
    return s.to_string_lossy().encode_utf16().collect();
}

/// `base` followed by the isolation key: one mutex / window class per key.
fn with_key(base: &str, key: &str) -> String {
    format!("{base}#{key}")
}

/// A string as a null-terminated wide string.
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

pub enum Instance {
    /// This process is the (only) viewer: carry on starting up.
    Primary,
    /// The request was handed to a running viewer: just exit.
    Forwarded,
}

/// What a forwarded launch asks for.
#[derive(Debug, Clone, PartialEq)]
pub struct OpenRequest {
    pub path: Option<String>,
    pub gallery: bool,
    /// The viewer was started by the gallery: when it closes it brings the gallery back (on the last picture seen).
    pub from_gallery: bool,
    /// For the gallery: open the path (an archive, a Unity bundle) as a folder, do not only select it.
    pub enter: bool,
}

pub fn encode(req: &OpenRequest) -> (usize, Vec<u16>) {
    let mut flags = TAG;
    if req.gallery {
        flags |= FLAG_GALLERY;
    }
    if req.from_gallery {
        flags |= FLAG_FROM_GALLERY;
    }
    if req.enter {
        flags |= FLAG_ENTER;
    }
    match &req.path {
        Some(p) => {
            flags |= FLAG_HAS_PATH;
            (flags, p.encode_utf16().chain(std::iter::once(0)).collect())
        }
        None => (flags, Vec::new()),
    }
}

/// None if `tag` isn't one of ours.
pub fn decode(tag: usize, payload: &[u16]) -> Option<OpenRequest> {
    if tag & 0xFFFF_0000 != TAG {
        return None;
    }
    let path = (tag & FLAG_HAS_PATH != 0).then(|| {
        let end = payload.iter().position(|&c| c == 0).unwrap_or(payload.len());
        String::from_utf16_lossy(&payload[..end])
    });
    Some(OpenRequest { path, gallery: tag & FLAG_GALLERY != 0, from_gallery: tag & FLAG_FROM_GALLERY != 0, enter: tag & FLAG_ENTER != 0 })
}

/// Try to hand `req` to the window `hwnd`. True only if that window actually processed it.
fn deliver(hwnd: HWND, req: &OpenRequest) -> bool {
    let (tag, payload) = encode(req);
    let cds = COPYDATASTRUCT { dwData: tag, cbData: (payload.len() * 2) as u32, lpData: payload.as_ptr() as *mut _ };
    unsafe {
        // Let the existing window take the foreground (we hold the right to: the user just launched us).
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let _ = AllowSetForegroundWindow(pid);
        let mut result = 0usize;
        let sent = SendMessageTimeoutW(hwnd, WM_COPYDATA, WPARAM(0), LPARAM(&cds as *const _ as isize), SMTO_ABORTIFHUNG | SMTO_BLOCK, 3000, Some(&mut result));
        sent.0 != 0 && result == 1
    }
}

/// Become the primary instance, or forward `req` to the running one.
/// If a running instance can't be reached (hung, or it opened without a window), we just carry on as a new window.
pub fn claim_or_forward(req: &OpenRequest) -> Instance {
    claim_or_forward_as(Program::Viewer, req)
}

/// Hand `req` to the running window of `program` once, without waiting for it or claiming anything. True if it was
/// handled. (The viewer uses this to bring the gallery back; the gallery to reach the viewer.)
pub fn send_to(program: Program, req: &OpenRequest) -> bool {
    unsafe {
        match FindWindowW(program.class(), PCWSTR::null()) {
            Ok(hwnd) => deliver(hwnd, req),
            Err(_) => false,
        }
    }
}

/// `claim_or_forward` for either program.
pub fn claim_or_forward_as(program: Program, req: &OpenRequest) -> Instance {
    unsafe {
        let mutex_name = program.mutex_name();
        let mutex = CreateMutexW(None, false, PCWSTR(mutex_name.as_ptr()));
        let already_running = GetLastError() == ERROR_ALREADY_EXISTS;
        match (mutex, already_running) {
            (Ok(handle), false) => {
                let _ = handle; // HANDLE has no Drop: the mutex stays held until this process exits, which is what releases it
                Instance::Primary
            }
            (Err(_), _) => Instance::Primary, // couldn't even create the mutex: don't get in the way
            (Ok(_), true) => {
                let deadline = std::time::Instant::now() + std::time::Duration::from_millis(REACH_TIMEOUT_MS);
                while std::time::Instant::now() < deadline {
                    if let Ok(hwnd) = FindWindowW(program.class(), PCWSTR::null()) {
                        if deliver(hwnd, req) {
                            return Instance::Forwarded;
                        }
                    }
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                Instance::Primary
            }
        }
    }
}

/// Is a window of `program` open right now?
pub fn is_running(program: Program) -> bool {
    unsafe { FindWindowW(program.class(), PCWSTR::null()).map(|h| !h.is_invalid()).unwrap_or(false) }
}

/// Ask the window of `program` to close (as if its close box was pressed). False if there is none.
pub fn close_window(program: Program) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE};
    unsafe {
        match FindWindowW(program.class(), PCWSTR::null()) {
            Ok(h) if !h.is_invalid() => PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0)).is_ok(),
            _ => false,
        }
    }
}

/// Let the process `pid` take the foreground (a program we just started, so its window comes up in front).
pub fn allow_foreground(pid: u32) {
    unsafe {
        let _ = AllowSetForegroundWindow(pid);
    }
}

/// The window of `program` that is on screen right now. `FindWindowW` also finds one that is still hidden while it
/// starts (`defer_show`): handing the front to that one would give it to nothing.
pub fn visible_window(program: Program) -> Option<HWND> {
    use windows::Win32::UI::WindowsAndMessaging::IsWindowVisible;
    unsafe {
        let h = FindWindowW(program.class(), PCWSTR::null()).ok()?;
        (!h.is_invalid() && IsWindowVisible(h).as_bool()).then_some(h)
    }
}

/// Is `hwnd` marked topmost (above every ordinary window)?
fn is_topmost(hwnd: HWND) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{GetWindowLongPtrW, GWL_EXSTYLE, WS_EX_TOPMOST};
    unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) & WS_EX_TOPMOST.0 as isize != 0 }
}

/// The z-order from the front down to (and including) the later of `a` and `b`, as `place_for` wants it.
fn z_order(a: HWND, b: HWND) -> Vec<(usize, bool, bool)> {
    use windows::Win32::UI::WindowsAndMessaging::{GetTopWindow, GetWindow, IsWindowVisible, GW_HWNDNEXT};
    let mut list = Vec::new();
    unsafe {
        let mut w = GetTopWindow(None).unwrap_or_default();
        let (mut seen_a, mut seen_b) = (false, false);
        while !w.is_invalid() {
            seen_a |= w == a;
            seen_b |= w == b;
            list.push((w.0 as usize, IsWindowVisible(w).as_bool(), is_topmost(w)));
            if seen_a && seen_b {
                break;
            }
            w = GetWindow(w, GW_HWNDNEXT).unwrap_or_default();
        }
    }
    list
}

/// Where `to` goes to take `from`'s place in the z-order, decided on a plain list (front first, each entry
/// (id, visible, topmost)) so it can be tested without windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Placement {
    /// `to` is already in front of `from`.
    Leave,
    /// Insert `to` directly after (below) this window; None = at the top of the z-order (HWND_TOP).
    After(Option<usize>),
}

fn place_for(order: &[(usize, bool, bool)], from: usize, to: usize) -> Placement {
    let pos = |want: usize| order.iter().position(|e| e.0 == want);
    let (Some(f), Some(t)) = (pos(from), pos(to)) else { return Placement::Leave };
    if t < f {
        return Placement::Leave; // already in front
    }
    // The nearest window above `from` that `to` can be put under: a topmost one would make `to` topmost as well, and a
    // hidden one could come up over it later. None above: the top.
    match order[..f].iter().rev().find(|e| e.1 && !e.2) {
        Some(e) => Placement::After(Some(e.0)),
        None => Placement::After(None),
    }
}

/// Is the window cloaked (on another virtual desktop, a suspended store app, ...)? Such a window is not really seen.
fn is_cloaked(hwnd: HWND) -> bool {
    use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
    let mut cloaked = 0u32;
    let ok = unsafe { DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, &mut cloaked as *mut u32 as *mut _, std::mem::size_of::<u32>() as u32) };
    ok.is_ok() && cloaked != 0
}

/// Is a seen window of another process above `hwnd`? (Then a raise is needed.)
fn covered(hwnd: HWND) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{GetWindow, IsWindowVisible, GW_HWNDPREV};
    unsafe {
        let mut own_pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut own_pid));
        let mut w = GetWindow(hwnd, GW_HWNDPREV).unwrap_or_default();
        while !w.is_invalid() {
            let mut pid = 0u32;
            GetWindowThreadProcessId(w, Some(&mut pid));
            // Our own windows (an open dialog, a popup) are not something to be raised above, and a topmost one stays
            // above anyway; a cloaked one is not seen at all.
            if pid != own_pid && IsWindowVisible(w).as_bool() && !is_topmost(w) && !is_cloaked(w) {
                return true;
            }
            w = GetWindow(w, GW_HWNDPREV).unwrap_or_default();
        }
    }
    false
}

/// Make `hwnd` visible and focused (restoring it if minimised), or, when Windows refuses it the foreground (a process
/// started by another one, a second launch), at least put it in front of the other windows.
pub fn bring_to_front(hwnd: HWND) {
    use windows::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, IsIconic, IsWindowVisible, SetForegroundWindow, SetWindowPos, ShowWindow, HWND_NOTOPMOST, HWND_TOP, HWND_TOPMOST,
        SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SW_RESTORE,
    };
    unsafe {
        if !IsWindowVisible(hwnd).as_bool() {
            return; // not shown yet (defer_show): nothing to bring to the front until `reveal`
        }
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        let _ = SetForegroundWindow(hwnd);
        // Having the foreground is not enough: another program's window can still lie above (it kept a
        // foreground right of its own). Then raise ours too.
        if GetForegroundWindow() == hwnd && !covered(hwnd) {
            return;
        }
        // Raise the window without activating it (the user keeps their focus).
        let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
        let _ = SetWindowPos(hwnd, Some(HWND_TOP), 0, 0, 0, 0, flags);
        if covered(hwnd) && !is_topmost(hwnd) {
            // Windows can ignore the plain raise too: the topmost pair is the last resort. The second call takes the
            // topmost mark away again, so the window never stays above everything.
            let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, flags);
            let _ = SetWindowPos(hwnd, Some(HWND_NOTOPMOST), 0, 0, 0, 0, flags);
        }
    }
}

/// Give the front to `to` on behalf of `from`: `to` takes `from`'s place in the z-order, so it is in front even when
/// Windows refuses the foreground change (another program's window is between), and it gets the foreground when
/// `from`'s process has it. A hidden `to` is left alone: its own `reveal` raises it when it is ready.
pub fn hand_over(from: HWND, to: HWND) {
    use windows::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, IsIconic, IsWindow, IsWindowVisible, SetForegroundWindow, SetWindowPos, ShowWindow, HWND_TOP, SWP_ASYNCWINDOWPOS,
        SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SW_RESTORE,
    };
    if from == to || from.is_invalid() || to.is_invalid() {
        return;
    }
    unsafe {
        if !IsWindow(Some(from)).as_bool() || !IsWindowVisible(to).as_bool() {
            return;
        }
        if IsIconic(to).as_bool() {
            let _ = ShowWindow(to, SW_RESTORE);
        }
        let placement = place_for(&z_order(from, to), from.0 as usize, to.0 as usize);
        let target = match placement {
            Placement::Leave => None,
            Placement::After(Some(id)) => Some(HWND(id as *mut std::ffi::c_void)),
            Placement::After(None) => Some(HWND_TOP),
        };
        if let Some(target) = target {
            // `to` belongs to another process: SWP_ASYNCWINDOWPOS so a hung one cannot block this one.
            let _ = SetWindowPos(to, Some(target), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS);
        }
        let (mut foreground_pid, mut from_pid) = (0u32, 0u32);
        GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut foreground_pid));
        GetWindowThreadProcessId(from, Some(&mut from_pid));
        if foreground_pid != 0 && foreground_pid == from_pid {
            let _ = SetForegroundWindow(to);
        }
    }
}

/// Decode a WM_COPYDATA lParam into a request (None if it isn't ours or is malformed).
///
/// # Safety
/// `lparam` must be the lParam of a WM_COPYDATA message.
pub(crate) unsafe fn request_from_message(lparam: LPARAM) -> Option<OpenRequest> {
    let cds = (lparam.0 as *const COPYDATASTRUCT).as_ref()?;
    let units = if cds.lpData.is_null() { &[][..] } else { std::slice::from_raw_parts(cds.lpData as *const u16, cds.cbData as usize / 2) };
    decode(cds.dwData, units)
}

/// Absolute form of a path given on the command line (relative paths mean nothing to another process).
pub fn absolute(p: &Path) -> std::path::PathBuf {
    std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_round_trip() {
        for req in [
            OpenRequest { path: Some("C:\\Pics\\รูป 1.jpg".into()), gallery: false, from_gallery: false, enter: false },
            OpenRequest { path: Some("D:\\x".into()), gallery: true, from_gallery: false, enter: true },
            OpenRequest { path: None, gallery: false, from_gallery: true, enter: false },
            OpenRequest { path: Some("E:\\y.png".into()), gallery: false, from_gallery: true, enter: false },
        ] {
            let (tag, payload) = encode(&req);
            assert_eq!(decode(tag, &payload), Some(req));
        }
    }

    #[test]
    fn foreign_messages_are_ignored() {
        assert_eq!(decode(0x1234_0003, &[65, 0]), None);
        assert_eq!(decode(0, &[]), None);
    }

    #[test]
    fn missing_terminator_is_tolerated() {
        let (tag, _) = encode(&OpenRequest { path: Some("ab".into()), gallery: false, from_gallery: false, enter: false });
        assert_eq!(decode(tag, &[97, 98]).unwrap().path.as_deref(), Some("ab"));
    }

    #[test]
    fn the_isolation_key_separates_runs() {
        let a = OsStr::new("C:\\temp\\run-a\\settings.ini");
        let b = OsStr::new("C:\\temp\\run-b\\settings.ini");
        assert_eq!(isolation_key(Some(a), None), isolation_key(Some(a), None), "the same values give the same key");
        assert_eq!(isolation_key(Some(a), Some(b)), isolation_key(Some(a), Some(b)));
        assert_ne!(isolation_key(Some(a), None), isolation_key(Some(b), None), "another settings file is another run");
        assert_ne!(isolation_key(None, Some(a)), isolation_key(None, Some(b)), "another state file too");
        assert_ne!(isolation_key(Some(a), None), isolation_key(None, Some(a)), "which variable holds a value matters");
        assert_ne!(isolation_key(Some(a), Some(b)), isolation_key(Some(a), None), "a second variable changes the key");
    }

    #[test]
    fn without_isolation_the_old_names_are_used() {
        assert_eq!(isolation_key(None, None), None, "no key: the ordinary per-user instance");
        assert_eq!(Program::Viewer.base_mutex(), "Local\\NuViewer.SingleInstance.v1");
        assert_eq!(Program::Gallery.base_mutex(), "Local\\NuGallery.SingleInstance.v1");
        assert_eq!(Program::Viewer.base_class_name(), "NuViewerWindow");
        assert_eq!(Program::Gallery.base_class_name(), "NuGalleryWindow");
        assert_eq!(with_key(Program::Gallery.base_class_name(), "abc"), "NuGalleryWindow#abc");
        assert_eq!(with_key(Program::Gallery.base_mutex(), "abc"), "Local\\NuGallery.SingleInstance.v1#abc");
        assert_eq!(wide("ab"), vec![97, 98, 0], "wide strings are null terminated");
    }

    // A plain z-order, front first: (id, visible, topmost).
    fn order(entries: &[(usize, bool, bool)]) -> Vec<(usize, bool, bool)> {
        entries.to_vec()
    }

    #[test]
    fn a_target_behind_the_sender_is_moved_right_in_front_of_it() {
        // The case that matters: the sender (1) is in front, the target (4) is behind, two others in between.
        // 4 goes directly under 9, the window above 1 - not left where it was.
        let z = order(&[(9, true, false), (1, true, false), (2, true, false), (3, true, false), (4, true, false)]);
        assert_eq!(place_for(&z, 1, 4), Placement::After(Some(9)));
    }

    #[test]
    fn a_target_directly_behind_the_sender_goes_to_the_top_when_the_sender_is() {
        let z = order(&[(1, true, false), (2, true, false)]);
        assert_eq!(place_for(&z, 1, 2), Placement::After(None));
        // With something above the sender, the target goes under that one.
        let z = order(&[(7, true, false), (1, true, false), (2, true, false)]);
        assert_eq!(place_for(&z, 1, 2), Placement::After(Some(7)));
    }

    #[test]
    fn a_target_already_in_front_is_left_alone() {
        let z = order(&[(2, true, false), (5, true, false), (1, true, false)]);
        assert_eq!(place_for(&z, 1, 2), Placement::Leave);
        // Also right in front of it, with nothing in between.
        let z = order(&[(2, true, false), (1, true, false)]);
        assert_eq!(place_for(&z, 1, 2), Placement::Leave);
    }

    #[test]
    fn topmost_windows_above_the_sender_are_skipped() {
        // Inserting after a topmost window would make the target topmost too.
        let z = order(&[(8, true, true), (7, true, true), (1, true, false), (2, true, false)]);
        assert_eq!(place_for(&z, 1, 2), Placement::After(None));
        // A topmost sender is already as high as it can be: the target goes to the top of the ordinary band.
        let z = order(&[(1, true, true), (2, true, false)]);
        assert_eq!(place_for(&z, 1, 2), Placement::After(None));
        // Mixed: the nearest ordinary window above it wins.
        let z = order(&[(8, true, true), (6, true, false), (7, true, true), (1, true, false), (2, true, false)]);
        assert_eq!(place_for(&z, 1, 2), Placement::After(Some(6)));
    }

    #[test]
    fn hidden_windows_above_the_sender_are_skipped() {
        // A hidden window may come up later, over the target.
        let z = order(&[(5, true, false), (6, false, false), (1, true, false), (2, true, false)]);
        assert_eq!(place_for(&z, 1, 2), Placement::After(Some(5)));
        // Only hidden ones above: the top.
        let z = order(&[(6, false, false), (1, true, false), (2, true, false)]);
        assert_eq!(place_for(&z, 1, 2), Placement::After(None));
    }

    #[test]
    fn an_unknown_window_leaves_the_order_alone() {
        let z = order(&[(1, true, false), (2, true, false)]);
        assert_eq!(place_for(&z, 1, 99), Placement::Leave);
        assert_eq!(place_for(&z, 99, 2), Placement::Leave);
    }
}
