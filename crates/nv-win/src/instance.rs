//! Single instance: when NuViewer is already running, a second launch hands its request (a path, maybe "open in
//! gallery") to the existing window via WM_COPYDATA and exits, so double-clicking images reuses one window.

use std::path::Path;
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
    fn mutex(self) -> PCWSTR {
        match self {
            Program::Viewer => w!("Local\\NuViewer.SingleInstance.v1"),
            Program::Gallery => w!("Local\\NuGallery.SingleInstance.v1"),
            Program::Editor => w!("Local\\NuEditor.SingleInstance.v1"),
            Program::Importer => w!("Local\\NuImporter.SingleInstance.v1"),
        }
    }

    pub(crate) fn class(self) -> PCWSTR {
        match self {
            Program::Viewer => w!("NuViewerWindow"),
            Program::Gallery => w!("NuGalleryWindow"),
            Program::Editor => w!("NuEditorWindow"),
            Program::Importer => w!("NuImporterWindow"),
        }
    }

    /// The window class name (for `nv_win::run_class`).
    pub fn class_name(self) -> &'static str {
        match self {
            Program::Viewer => "NuViewerWindow",
            Program::Gallery => "NuGalleryWindow",
            Program::Editor => "NuEditorWindow",
            Program::Importer => "NuImporterWindow",
        }
    }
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
        let mutex = CreateMutexW(None, false, program.mutex());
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

/// Make `hwnd` visible and focused (restoring it if minimised).
pub fn bring_to_front(hwnd: HWND) {
    use windows::Win32::UI::WindowsAndMessaging::{IsIconic, SetForegroundWindow, ShowWindow, SW_RESTORE};
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        let _ = SetForegroundWindow(hwnd);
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
}
