//! Thin Win32 layer: DPI-aware window + message loop delivering `Event`s.

pub mod assoc;
pub mod capture;
pub mod crash;
pub mod diskstat;
pub mod explorer_menu;
pub mod files;
pub mod instance;
pub mod menu;
pub mod menubar;
pub mod openwith;
pub mod package;
pub mod picview;
pub mod portable;
pub mod progress;
pub mod props;
pub mod regionpick;
pub mod quick;
pub mod registry;
pub mod share;
pub mod shell;
pub mod text;
pub mod transfer;
pub mod ui;
pub mod watch;
pub mod winpos;
pub mod winstate;

use std::ffi::c_void;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateSolidBrush, DeleteObject, FillRect, GetDC, InvalidateRect, ReleaseDC, SetDIBitsToDevice, UpdateWindow, ValidateRect, BITMAPINFO,
    BITMAPINFOHEADER, DIB_RGB_COLORS,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows::Win32::UI::WindowsAndMessaging::*;

pub use windows::Win32::Foundation::HWND as WindowHandle;

#[derive(Debug, Clone)]
pub enum Event {
    Resize { width: u32, height: u32 },
    Paint,
    /// Windows virtual-key code.
    Key(u32),
    Wheel { delta: i32, x: i32, y: i32, ctrl: bool },
    MouseDown { x: i32, y: i32, ctrl: bool },
    MouseMove { x: i32, y: i32, left_down: bool },
    MouseUp,
    DoubleClick { x: i32, y: i32, ctrl: bool },
    /// A third quick press in a row at (about) the same place. It follows the `MouseDown` of that press, so a program that
    /// ignores it sees an ordinary click.
    TripleClick { x: i32, y: i32, ctrl: bool },
    /// Right mouse button released over the client area (x, y in client pixels): the app shows its context menu.
    RightClick { x: i32, y: i32 },
    /// Middle mouse button released (sent on release so the matching "up" can't land on a window behind ours).
    MiddleClick,
    Close,
    /// Posted by a `waker()` from any thread (e.g. a background decode finished).
    User,
    /// A timer armed with `set_timer(hwnd, id, ..)` fired.
    Timer(u32),
    /// The window moved to a monitor with a different DPI; the value is the new UI scale (1.0 = 96 DPI).
    /// The window has already been resized to the size Windows suggested.
    Dpi(f32),
    /// Another launch of NuViewer asked this window to open something (see `instance`).
    Open { path: Option<String>, gallery: bool, from_gallery: bool, enter: bool },
    /// A typed character (control characters are filtered out; use `Key` for those).
    Char(char),
    /// Files were dropped on the window (from Explorer or another program); x, y in client pixels.
    Drop { paths: Vec<String>, x: i32, y: i32 },
    /// Alt (or F10) was pressed and let go without another key: the menu bar takes the keyboard (see `menubar`).
    AltTap,
}

/// Modifier keys at the time of the event being handled.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Mods {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

thread_local! {
    /// Set while handling an injected key (see `WM_NV_INJECT_KEY`), so tests can send Ctrl+Z etc.
    static FORCED_MODS: std::cell::Cell<Option<Mods>> = const { std::cell::Cell::new(None) };
}

/// Posted from outside (tests/automation): wParam = virtual key | modifier bits << 16 (1 ctrl, 2 shift, 4 alt).
/// Real keyboards can't be simulated reliably with `PostMessage` because it doesn't change `GetKeyState`.
pub const WM_NV_INJECT_KEY: u32 = WM_APP + 1;
/// A drop taken by the OLE drop target (see `transfer`) is waiting.
pub(crate) const WM_NV_DROP: u32 = WM_APP + 2;

pub fn modifiers() -> Mods {
    if let Some(m) = FORCED_MODS.with(|f| f.get()) {
        return m;
    }
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL, VK_MENU, VK_SHIFT};
    let down = |vk: u16| unsafe { GetKeyState(vk as i32) < 0 };
    Mods { ctrl: down(VK_CONTROL.0), shift: down(VK_SHIFT.0), alt: down(VK_MENU.0) }
}

static HIDE_CURSOR: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Hide (or restore) the mouse pointer while it's over our client area, e.g. in fullscreen after a pause.
pub fn set_cursor_hidden(hidden: bool) {
    HIDE_CURSOR.store(hidden, std::sync::atomic::Ordering::Relaxed);
    unsafe {
        if hidden {
            SetCursor(None);
        } else if let Ok(arrow) = LoadCursorW(None, IDC_ARROW) {
            SetCursor(Some(arrow));
        }
    }
}

/// Client-area size in pixels.
pub fn client_size(hwnd: HWND) -> (u32, u32) {
    let mut rc = windows::Win32::Foundation::RECT::default();
    unsafe {
        let _ = GetClientRect(hwnd, &mut rc);
    }
    ((rc.right - rc.left).max(1) as u32, (rc.bottom - rc.top).max(1) as u32)
}

/// Minutes to add to UTC to get local time (includes daylight saving if active).
pub fn utc_offset_minutes() -> i32 {
    use windows::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};
    let mut tz = TIME_ZONE_INFORMATION::default();
    let id = unsafe { GetTimeZoneInformation(&mut tz) };
    let extra = if id == 2 { tz.DaylightBias } else { tz.StandardBias }; // 2 = TIME_ZONE_ID_DAYLIGHT
    -(tz.Bias + extra)
}

thread_local! {
    static FULLSCREEN_SAVED: std::cell::RefCell<Option<(isize, windows::Win32::Foundation::RECT, bool)>> = const { std::cell::RefCell::new(None) };
}

pub fn is_fullscreen() -> bool {
    FULLSCREEN_SAVED.with(|s| s.borrow().is_some())
}

thread_local! {
    static TASKBAR_LIST: std::cell::RefCell<Option<windows::Win32::UI::Shell::ITaskbarList2>> = const { std::cell::RefCell::new(None) };
}

/// Tell the shell whether `hwnd` counts as a fullscreen window: `true` hides the Windows taskbar while it is in front,
/// `false` shows the taskbar over it. This is the documented way (ITaskbarList2::MarkFullscreenWindow); fighting the
/// taskbar's z-order by hand is unreliable on Windows 11.
pub fn set_taskbar_hidden(hwnd: HWND, hidden: bool) {
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
    use windows::Win32::UI::Shell::{ITaskbarList2, TaskbarList};
    TASKBAR_LIST.with(|cell| {
        let mut slot = cell.borrow_mut();
        if slot.is_none() {
            unsafe {
                if let Ok(list) = CoCreateInstance::<_, ITaskbarList2>(&TaskbarList, None, CLSCTX_INPROC_SERVER) {
                    let _ = list.HrInit();
                    *slot = Some(list);
                }
            }
        }
        if let Some(list) = slot.as_ref() {
            unsafe {
                let _ = list.MarkFullscreenWindow(hwnd, hidden);
            }
        }
    });
}

/// Mouse position in screen pixels.
pub fn cursor_pos() -> (i32, i32) {
    let mut pt = windows::Win32::Foundation::POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut pt);
    }
    (pt.x, pt.y)
}

/// Bounds (left, top, right, bottom) of the monitor the window is mostly on, in screen pixels.
pub fn monitor_rect(hwnd: HWND) -> (i32, i32, i32, i32) {
    use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST};
    unsafe {
        let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if GetMonitorInfoW(mon, &mut mi).as_bool() {
            let r = mi.rcMonitor;
            (r.left, r.top, r.right, r.bottom)
        } else {
            (0, 0, GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN))
        }
    }
}

/// The program's own icon (resource 1 of the exe, embedded by `tools/winicon.rs`) at the system's large and small icon sizes: (large, small).
/// Both are null when the exe has no icon resource.
pub fn app_icons() -> (HICON, HICON) {
    use windows::Win32::UI::WindowsAndMessaging::{LoadImageW, IMAGE_ICON, LR_DEFAULTCOLOR};
    unsafe {
        let Ok(hinst) = GetModuleHandleW(None) else { return (HICON::default(), HICON::default()) };
        let load = |w: i32, h: i32| LoadImageW(Some(hinst.into()), PCWSTR(1usize as *const u16), IMAGE_ICON, w, h, LR_DEFAULTCOLOR).map(|h| HICON(h.0)).unwrap_or_default();
        (load(GetSystemMetrics(SM_CXICON), GetSystemMetrics(SM_CYICON)), load(GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON)))
    }
}

/// The size of the primary screen in pixels.
pub fn primary_screen_size() -> (u32, u32) {
    unsafe { (GetSystemMetrics(SM_CXSCREEN).max(1) as u32, GetSystemMetrics(SM_CYSCREEN).max(1) as u32) }
}

/// Resolution of the monitor the window is on.
pub fn monitor_size(hwnd: HWND) -> (u32, u32) {
    let (l, t, r, b) = monitor_rect(hwnd);
    (((r - l).max(1)) as u32, ((b - t).max(1)) as u32)
}

/// Height of the Windows taskbar in pixels (a sensible default if it can't be found).
pub fn taskbar_height() -> i32 {
    unsafe {
        if let Ok(tray) = FindWindowW(w!("Shell_TrayWnd"), None) {
            let mut rc = windows::Win32::Foundation::RECT::default();
            if GetWindowRect(tray, &mut rc).is_ok() && rc.bottom - rc.top > 0 {
                return rc.bottom - rc.top;
            }
        }
    }
    60
}

/// True if our window is the foreground window.
pub fn is_foreground(hwnd: HWND) -> bool {
    unsafe { GetForegroundWindow() == hwnd }
}

/// Run `f` as if the given modifier keys were held (menu items reuse the keyboard shortcuts' code paths).
pub fn call_with_mods<R>(mods: Mods, f: impl FnOnce() -> R) -> R {
    let old = FORCED_MODS.with(|m| m.replace(Some(mods)));
    let r = f();
    FORCED_MODS.with(|m| m.set(old));
    r
}

/// Toggle borderless fullscreen on the window's current monitor. Returns whether it is fullscreen now.
/// The caller must resize its swapchain afterwards: the resulting WM_SIZE arrives while the handler is busy.
pub fn toggle_fullscreen(hwnd: HWND) -> bool {
    let now = toggle_fullscreen_now(hwnd);
    remember_window(hwnd); // the other program follows
    now
}

static BORDERLESS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Is the window borderless (no title bar, no frame) while still a window (not fullscreen)?
pub fn is_borderless() -> bool {
    BORDERLESS.load(std::sync::atomic::Ordering::Relaxed)
}

/// A window without its title bar and frame, at the same place with the same client area. Its edges still resize it and Alt + drag
/// moves it (`WM_NCHITTEST` below). Does nothing while fullscreen. Returns whether it is borderless now.
/// The caller must resize its swapchain afterwards: the resulting WM_SIZE arrives while the handler is busy.
pub fn toggle_borderless(hwnd: HWND) -> bool {
    use windows::Win32::Foundation::{POINT, RECT};
    use windows::Win32::Graphics::Gdi::ClientToScreen;
    if is_fullscreen() {
        return is_borderless();
    }
    unsafe {
        if IsZoomed(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
        let mut client = RECT::default();
        let _ = GetClientRect(hwnd, &mut client);
        let mut origin = POINT { x: 0, y: 0 };
        let _ = ClientToScreen(hwnd, &mut origin);
        let (cw, ch) = (client.right - client.left, client.bottom - client.top);
        if !is_borderless() {
            let bare = style & !((WS_CAPTION.0 | WS_THICKFRAME.0) as isize);
            SetWindowLongPtrW(hwnd, GWL_STYLE, bare);
            let _ = SetWindowPos(hwnd, None, origin.x, origin.y, cw, ch, SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED);
            BORDERLESS.store(true, std::sync::atomic::Ordering::Relaxed);
        } else {
            let framed = style | (WS_CAPTION.0 | WS_THICKFRAME.0) as isize;
            SetWindowLongPtrW(hwnd, GWL_STYLE, framed);
            let mut r = RECT { left: origin.x, top: origin.y, right: origin.x + cw, bottom: origin.y + ch };
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            let _ = AdjustWindowRectEx(&mut r, WINDOW_STYLE(framed as u32), false, WINDOW_EX_STYLE(ex as u32));
            let _ = SetWindowPos(hwnd, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED);
            BORDERLESS.store(false, std::sync::atomic::Ordering::Relaxed);
        }
    }
    remember_window(hwnd);
    is_borderless()
}

/// Where a point (screen pixels) is on a borderless window: a resize edge or corner, the caption (Alt held: drag to move), or None.
fn borderless_hit(hwnd: HWND, x: i32, y: i32) -> Option<u32> {
    let mut r = windows::Win32::Foundation::RECT::default();
    unsafe {
        let _ = GetWindowRect(hwnd, &mut r);
    }
    let dpi = unsafe { windows::Win32::UI::HiDpi::GetDpiForWindow(hwnd) }.max(96) as i32;
    let b = (6 * dpi / 96).max(4);
    let (l, t, rt, bt) = (x - r.left < b, y - r.top < b, r.right - x <= b, r.bottom - y <= b);
    Some(match (l, t, rt, bt) {
        (true, true, _, _) => HTTOPLEFT,
        (_, true, true, _) => HTTOPRIGHT,
        (true, _, _, true) => HTBOTTOMLEFT,
        (_, _, true, true) => HTBOTTOMRIGHT,
        (true, ..) => HTLEFT,
        (_, _, true, _) => HTRIGHT,
        (_, true, ..) => HTTOP,
        (.., true) => HTBOTTOM,
        _ if modifiers().alt => HTCAPTION,
        _ => return None,
    })
}

fn toggle_fullscreen_now(hwnd: HWND) -> bool {
    use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST};
    unsafe {
        FULLSCREEN_SAVED.with(|saved| {
            let mut saved = saved.borrow_mut();
            if let Some((style, rect, maximized)) = saved.take() {
                // Back to the window it was: its style, and the rectangle it had (a plain rectangle: GetWindowPlacement /
                // SetWindowPlacement lost the size on the second trip and left a captioned window as big as the screen).
                // The saved style may be from before the window was first shown (started fullscreen): it must be visible now.
                SetWindowLongPtrW(hwnd, GWL_STYLE, style | WS_VISIBLE.0 as isize);
                let _ = SetWindowPos(hwnd, Some(HWND_NOTOPMOST), rect.left, rect.top, rect.right - rect.left, rect.bottom - rect.top, SWP_NOOWNERZORDER | SWP_FRAMECHANGED | SWP_NOACTIVATE | SWP_SHOWWINDOW);
                if maximized {
                    let _ = ShowWindow(hwnd, SW_MAXIMIZE);
                }
                set_taskbar_hidden(hwnd, false);
                false
            } else {
                let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
                let maximized = IsZoomed(hwnd).as_bool();
                // The rectangle to come back to: where the window is now (its restored rectangle when it is maximized).
                let mut placement = WINDOWPLACEMENT { length: std::mem::size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
                let _ = GetWindowPlacement(hwnd, &mut placement);
                let mut rect = windows::Win32::Foundation::RECT::default();
                let _ = GetWindowRect(hwnd, &mut rect);
                if maximized {
                    rect = placement.rcNormalPosition;
                }
                let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
                let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
                if !GetMonitorInfoW(mon, &mut mi).as_bool() {
                    return false;
                }
                if maximized {
                    let _ = ShowWindow(hwnd, SW_RESTORE);
                }
                SetWindowLongPtrW(hwnd, GWL_STYLE, style & !(WS_OVERLAPPEDWINDOW.0 as isize));
                let r = mi.rcMonitor;
                let _ = SetWindowPos(hwnd, Some(HWND_TOP), r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOOWNERZORDER | SWP_FRAMECHANGED);
                *saved = Some((style, rect, maximized));
                set_taskbar_hidden(hwnd, true);
                true
            }
        })
    }
}

/// The first time Windows runs (or reads) an executable it has not seen, Defender scans it: about 0.3 s for the read plus 0.4 s
/// more before the process runs, measured here for these 15 MB programs (a program that has been scanned starts in 25 ms). So a
/// few seconds after this program is up, read the *other* programs of the family once in the background at low priority: by the
/// time the user presses G, E or F4 their scan is done and the window comes up about 45% sooner on the first start after an
/// update. Costs nothing noticeable (a background thread, 30 MB read once; later reads come from the file cache).
/// `NUVIEWER_NO_PREWARM=1` turns it off (tests).
pub fn prewarm_siblings() {
    if std::env::var_os("NUVIEWER_NO_PREWARM").is_some() {
        return;
    }
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_millis(2500));
        let Ok(me) = std::env::current_exe() else { return };
        unsafe {
            use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN};
            let _ = SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN); // low CPU and low I/O priority
        }
        let mut buf = vec![0u8; 1 << 20];
        for name in ["nuviewer.exe", "nugallery.exe", "nueditor.exe", "nuimporter.exe"] {
            let path = me.with_file_name(name);
            if path == me || !path.is_file() {
                continue;
            }
            if let Ok(mut f) = std::fs::File::open(&path) {
                use std::io::Read;
                while matches!(f.read(&mut buf), Ok(n) if n > 0) {}
            }
        }
    });
}

/// Wake the UI thread (Event::User) given a raw window handle value; safe to call from any thread.
pub fn post_user_raw(hwnd: isize) {
    unsafe {
        let _ = PostMessageW(Some(HWND(hwnd as *mut c_void)), WM_APP, WPARAM(0), LPARAM(0));
    }
}

/// Returns a thread-safe closure that wakes the UI thread with `Event::User`.
pub fn waker(hwnd: HWND) -> impl Fn() + Send + Sync + 'static {
    let h = hwnd.0 as isize;
    move || unsafe {
        let _ = PostMessageW(Some(HWND(h as *mut c_void)), WM_APP, WPARAM(0), LPARAM(0));
    }
}

type Handler = Box<dyn FnMut(Event)>;

struct State {
    handler: Handler,
    busy: bool,
    /// The handler panicked; ignore everything from here on while the window closes.
    dead: bool,
    missed: Missed,
}

/// What arrived while the handler was busy and must not be lost. A menu or a dialog opened by the handler runs a message loop
/// of its own, so a worker's wake-up or a repaint can come in then. Dropped for good, the pictures that finished meanwhile
/// would sit in their channel with nobody to take them and the window would keep its old frame (NuGallery: right click while
/// the thumbnails were still coming left the rest of them blank).
#[derive(Default, Clone, Copy, PartialEq, Eq, Debug)]
struct Missed {
    wake: bool,
    paint: bool,
    /// A close that came while a modal form had the handler busy: done when the form is gone.
    close: bool,
    /// The window changed size while the handler was busy: `reveal` maximizing the window from inside the first paint does
    /// that, and a dialog can be open while the user drags an edge. Without it the frames keep the old size (a maximized
    /// viewer drew its picture in the top left corner of a 1125x740 render target). Only the latest size matters: it is
    /// read from the window when replayed.
    resize: bool,
    /// The window moved to a monitor with another DPI while the handler was busy.
    dpi: bool,
    /// The left button was let go (or the mouse capture was lost) while the handler was busy: a press that opened a menu
    /// or a dialog would otherwise leave the program believing the button is still down.
    mouse_up: bool,
}

impl Missed {
    fn note(&mut self, ev: &Event) {
        match ev {
            Event::User => self.wake = true,
            Event::Paint => self.paint = true,
            Event::Close => self.close = true,
            Event::Resize { .. } => self.resize = true,
            Event::Dpi(_) => self.dpi = true,
            Event::MouseUp => self.mouse_up = true,
            _ => {}
        }
    }
}

/// What WM_CLOSE does after the handler had (or did not get) its say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CloseAction {
    /// The handler was free and did not veto: the window can go.
    Destroy,
    /// The handler was free and asked to stay (unsaved work, a question on the way).
    Keep,
    /// The handler was busy (a modal form has its own message loop): do not destroy under it, replay later.
    Later,
}

fn close_action(ran: bool, veto: bool) -> CloseAction {
    if !ran {
        CloseAction::Later
    } else if veto {
        CloseAction::Keep
    } else {
        CloseAction::Destroy
    }
}

pub fn invalidate(hwnd: HWND) {
    unsafe {
        let _ = InvalidateRect(Some(hwnd), None, false);
    }
}

pub fn set_title(hwnd: HWND, title: &str) {
    let wide: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let _ = SetWindowTextW(hwnd, PCWSTR(wide.as_ptr()));
    }
}

/// Paint a top-down 32-bit BGRA image centred in the client area with plain GDI (no GPU needed), filling
/// the rest with `bg` (0xRRGGBB). Used for the very first frame while the GPU device is still starting up.
pub fn paint_bgra(hwnd: HWND, x: i32, y: i32, img_w: i32, img_h: i32, bgra: &[u8], bg: u32) {
    if bgra.len() < img_w as usize * img_h as usize * 4 || img_w <= 0 || img_h <= 0 {
        return;
    }
    unsafe {
        let hdc = GetDC(Some(hwnd));
        if hdc.is_invalid() {
            return;
        }
        let mut rc = windows::Win32::Foundation::RECT::default();
        let _ = GetClientRect(hwnd, &mut rc);
        let (cw, ch) = (rc.right, rc.bottom);
        // 0xRRGGBB -> COLORREF (0x00BBGGRR)
        let colorref = ((bg & 0xFF) << 16) | (bg & 0xFF00) | ((bg >> 16) & 0xFF);
        let brush = CreateSolidBrush(windows::Win32::Foundation::COLORREF(colorref));
        let mk = |l: i32, t: i32, r: i32, b: i32| windows::Win32::Foundation::RECT { left: l, top: t, right: r, bottom: b };
        // Margins only, so the image area isn't cleared and re-filled (no flicker).
        for r in [mk(0, 0, cw, y.max(0)), mk(0, (y + img_h).max(0), cw, ch), mk(0, y, x.max(0), y + img_h), mk((x + img_w).max(0), y, cw, y + img_h)] {
            if r.right > r.left && r.bottom > r.top {
                FillRect(hdc, &r, brush);
            }
        }
        let _ = DeleteObject(brush.into());
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: img_w,
                biHeight: -img_h, // negative = top-down
                biPlanes: 1,
                biBitCount: 32,
                biCompression: 0, // BI_RGB
                ..Default::default()
            },
            ..Default::default()
        };
        SetDIBitsToDevice(hdc, x, y, img_w as u32, img_h as u32, 0, 0, 0, img_h as u32, bgra.as_ptr() as *const c_void, &bmi, DIB_RGB_COLORS);
        ReleaseDC(Some(hwnd), hdc);
    }
}

/// Paint a top-down 32-bit BGRA block at (x, y) of the client area with plain GDI and touch nothing else (no GPU needed).
/// The gallery's first frames while Direct3D is still starting use this, tile by tile.
pub fn paint_bgra_at(hwnd: HWND, x: i32, y: i32, w: i32, h: i32, bgra: &[u8]) {
    if w <= 0 || h <= 0 || bgra.len() < w as usize * h as usize * 4 {
        return;
    }
    unsafe {
        let hdc = GetDC(Some(hwnd));
        if hdc.is_invalid() {
            return;
        }
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, biCompression: 0, ..Default::default() },
            ..Default::default()
        };
        SetDIBitsToDevice(hdc, x, y, w as u32, h as u32, 0, 0, 0, h as u32, bgra.as_ptr() as *const c_void, &bmi, DIB_RGB_COLORS);
        ReleaseDC(Some(hwnd), hdc);
    }
}

/// Let go of the mouse capture (before starting a drag-and-drop, which takes the mouse itself).
pub fn release_capture() {
    unsafe {
        let _ = ReleaseCapture();
    }
}

/// UI scale of the monitor the window is on (1.0 = 96 DPI).
pub fn dpi_scale(hwnd: HWND) -> f32 {
    let dpi = unsafe { windows::Win32::UI::HiDpi::GetDpiForWindow(hwnd) };
    if dpi == 0 { 1.0 } else { dpi as f32 / 96.0 }
}

/// (Re)arm timer `id`; arming an id that's already running restarts it.
pub fn set_timer(hwnd: HWND, id: u32, ms: u32) {
    unsafe {
        SetTimer(Some(hwnd), id as usize, ms.max(10), None);
    }
}

/// Pump this thread's messages until `done` says so, for at most `limit`: a short wait inside an event handler that keeps
/// the window alive (and lets another program it just started come up). Returns whether `done` became true. A WM_QUIT
/// (the user closed the window meanwhile) ends the wait and is put back for the main loop.
pub fn wait_pumping(limit: std::time::Duration, mut done: impl FnMut() -> bool) -> bool {
    let started = std::time::Instant::now();
    loop {
        if done() {
            return true;
        }
        if started.elapsed() >= limit {
            return false;
        }
        unsafe {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT {
                    PostQuitMessage(msg.wParam.0 as i32);
                    return false;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(15));
    }
}

static DEFER_SHOW: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static SHOW_PENDING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static SHOW_MAXIMIZED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Timer that shows a deferred window anyway if nothing was ready to show.
const REVEAL_TIMER: usize = 0xDEF1;
const REVEAL_FALLBACK_MS: u32 = 1500;

/// Call before `run`: the window is created but kept hidden until `reveal` (or 1.5 s). For a program started from another window
/// (the gallery) that stays on screen meanwhile, so the switch goes straight from one picture to the next instead of through an
/// empty dark window.
pub fn defer_show() {
    DEFER_SHOW.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// Show the window if it was kept hidden by `defer_show` (once; later calls do nothing). Call when the first picture has been drawn.
pub fn reveal(hwnd: HWND) {
    if !SHOW_PENDING.swap(false, std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    unsafe {
        let _ = KillTimer(Some(hwnd), REVEAL_TIMER);
        let _ = ShowWindow(hwnd, if SHOW_MAXIMIZED.load(std::sync::atomic::Ordering::Relaxed) { SW_SHOWMAXIMIZED } else { SW_SHOW });
        // Showing alone does not always bring it to the front (the gallery that started us may still own the
        // foreground): take the front, or at least the top of the z-order. Its size change is replayed afterwards.
        instance::bring_to_front(hwnd);
        let _ = UpdateWindow(hwnd);
    }
    if is_fullscreen() {
        set_taskbar_hidden(hwnd, true);
    }
    invalidate(hwnd); // what was drawn while it was hidden may not have been kept
}

/// Ask Windows for 1 ms timer precision (`on`) or give it back; calls must be paired. Without it `WM_TIMER` only fires every ~15.6 ms,
/// which makes a 60 fps animation judder.
pub fn timer_resolution(on: bool) {
    unsafe {
        if on {
            windows::Win32::Media::timeBeginPeriod(1);
        } else {
            windows::Win32::Media::timeEndPeriod(1);
        }
    }
}

pub fn kill_timer(hwnd: HWND, id: u32) {
    unsafe {
        let _ = KillTimer(Some(hwnd), id as usize);
    }
}

/// Initialise COM (single-threaded apartment) on this thread; the shell dialogs need it. True on success.
pub fn com_init() -> bool {
    unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED).is_ok() }
}

/// A program with its own window (not made by `run`) names it, so the dialogs (`ui::Form`) it opens belong to it.
pub fn set_main_window(hwnd: HWND) {
    MAIN_WINDOW.store(hwnd.0 as isize, std::sync::atomic::Ordering::Relaxed);
}

pub fn quit() {
    if let Some(h) = main_window() {
        remember_window(h);
    }
    unsafe { PostQuitMessage(0) }
}

/// The work area (the screen minus the taskbar) of the monitor window `hwnd` is on: left, top, right, bottom.
pub(crate) fn monitor_work_rect(hwnd: HWND) -> (i32, i32, i32, i32) {
    use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST};
    unsafe {
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut mi).as_bool() {
            return (mi.rcWork.left, mi.rcWork.top, mi.rcWork.right, mi.rcWork.bottom);
        }
    }
    primary_work_rect()
}

/// The work area of the main screen.
pub(crate) fn primary_work_rect() -> (i32, i32, i32, i32) {
    let (works, primary) = winpos::work_areas();
    works.get(primary).copied().unwrap_or((0, 0, 1280, 720))
}

/// Is this the importer window? It keeps its own window place (`window-nuimporter.ini`) instead of the shared
/// one the viewer and gallery follow each other with (see `winstate`).
fn is_importer_window(hwnd: HWND) -> bool {
    let mut buf = [0u16; 32];
    let n = unsafe { GetClassNameW(hwnd, &mut buf) };
    n > 0 && String::from_utf16_lossy(&buf[..n as usize]) == "NuImporterWindow"
}

/// Write down whether this program is fullscreen and where its window is (`winstate`), so the other program can follow.
pub fn remember_window(hwnd: HWND) {
    unsafe {
        if !IsWindow(Some(hwnd)).as_bool() {
            return;
        }
        let fullscreen = is_fullscreen();
        let saved = FULLSCREEN_SAVED.with(|s| s.borrow().as_ref().map(|(_, r, _)| *r));
        let mut rect = windows::Win32::Foundation::RECT::default();
        let have = if let Some(r) = saved {
            rect = r;
            true
        } else if IsIconic(hwnd).as_bool() {
            false
        } else if IsZoomed(hwnd).as_bool() {
            let mut placement = WINDOWPLACEMENT { length: std::mem::size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
            let ok = GetWindowPlacement(hwnd, &mut placement).is_ok();
            rect = placement.rcNormalPosition;
            ok
        } else {
            GetWindowRect(hwnd, &mut rect).is_ok()
        };
        let importer = is_importer_window(hwnd);
        let prior = if importer { winstate::load_for("nuimporter") } else { winstate::load() };
        let rect = if have { Some((rect.left, rect.top, rect.right - rect.left, rect.bottom - rect.top)) } else { prior.and_then(|p| p.rect) };
        // Maximised: asked of the window itself; in fullscreen (or minimised) the answer from before stays.
        let maximized = if fullscreen || IsIconic(hwnd).as_bool() { prior.map(|p| p.maximized).unwrap_or(false) } else { IsZoomed(hwnd).as_bool() };
        let state = winstate::WinState { fullscreen, rect, maximized };
        if importer {
            winstate::save_for("nuimporter", &state);
        } else {
            winstate::save(&state);
        }
    }
}

static MAIN_WINDOW: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);
/// The form (Settings, the file-type chooser) that is open right now, innermost last (0 = none).
pub(crate) static TOP_FORM: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

/// The window a new dialog should belong to: the form that is open (so a message box raised from Settings is modal to
/// Settings), else the viewer's main window, else none.
pub fn dialog_parent() -> Option<HWND> {
    let h = TOP_FORM.load(std::sync::atomic::Ordering::Relaxed);
    let form = HWND(h as *mut c_void);
    if h != 0 && unsafe { IsWindow(Some(form)).as_bool() } {
        return Some(form);
    }
    main_window()
}

/// The viewer's main window, once it exists. Dialogs and forms use it as their owner, so Windows keeps them above it,
/// Alt+Tab shows one entry for the whole program and switching back lands on the dialog instead of on a window that
/// is waiting for it and looks frozen.
pub fn main_window() -> Option<HWND> {
    let h = MAIN_WINDOW.load(std::sync::atomic::Ordering::Relaxed);
    let hwnd = HWND(h as *mut c_void);
    (h != 0 && unsafe { IsWindow(Some(hwnd)).as_bool() }).then_some(hwnd)
}

/// Alt went down and nothing else has happened since.
static ALT_CLEAN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

static CLOSE_VETO: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Call while handling `Event::Close` to keep the window open (e.g. the user answered Cancel to "save changes?").
pub fn veto_close() {
    CLOSE_VETO.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// Creates the window, calls `init(hwnd, client_w, client_h)` to build the event handler,
/// then runs the message loop until the window closes. With `fullscreen` the window is made borderless-fullscreen
/// before it is first shown, so there is no windowed frame at all.
pub fn run<F>(title: &str, width: i32, height: i32, fullscreen: bool, init: F) -> Result<(), String>
where
    F: FnOnce(HWND, u32, u32) -> Result<Handler, String>,
{
    run_as(instance::Program::Viewer, title, width, height, fullscreen, init)
}

/// `run` for either program: the window class decides which single-instance lookup finds the window.
pub fn run_as<F>(program: instance::Program, title: &str, width: i32, height: i32, fullscreen: bool, init: F) -> Result<(), String>
where
    F: FnOnce(HWND, u32, u32) -> Result<Handler, String>,
{
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
        let hinst = GetModuleHandleW(None).map_err(|e| e.to_string())?;
        let class = program.class();
        let (icon, icon_small) = app_icons();
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            hIcon: icon,
            hIconSm: icon_small,
            style: CS_DBLCLKS,
            lpfnWndProc: Some(wndproc),
            hInstance: hinst.into(),
            hCursor: LoadCursorW(None, IDC_ARROW).map_err(|e| e.to_string())?,
            lpszClassName: class,
            // Shown until the first real frame: matches the renderer's clear colour.
            hbrBackground: CreateSolidBrush(windows::Win32::Foundation::COLORREF(0x001A_1A1A)),
            ..Default::default()
        };
        if RegisterClassExW(&wc) == 0 {
            return Err("RegisterClassExW failed".into());
        }
        let wide: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
        // A predictable place: centred on the work area of the primary monitor (not Windows' cascading default, which
        // also becomes the place the window returns to when it leaves fullscreen).
        let mut work = windows::Win32::Foundation::RECT::default();
        let have_work = SystemParametersInfoW(SPI_GETWORKAREA, 0, Some(&mut work as *mut _ as *mut c_void), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)).is_ok();
        let (width, height) = if have_work { (width.min(work.right - work.left), height.min(work.bottom - work.top)) } else { (width, height) };
        let (x, y) = if have_work { (work.left + (work.right - work.left - width) / 2, work.top + (work.bottom - work.top - height) / 2) } else { (CW_USEDEFAULT, CW_USEDEFAULT) };
        // Where the window was last time (shared with the other programs; the importer keeps its own): never half off a screen, never on one that is gone, never
        // bigger than the work area; maximised if it was; centred when nothing usable was remembered (see `winpos`).
        let saved = if program == instance::Program::Importer { winstate::load_for("nuimporter") } else { winstate::load() };
        let (works, primary) = winpos::work_areas();
        let placement = winpos::fit(saved.and_then(|s| s.rect), saved.map(|s| s.maximized).unwrap_or(false), &works, primary, (width, height));
        let _ = (x, y);
        let (x, y, width, height) = placement.rect;
        let start_maximized = placement.maximized && !fullscreen;
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class,
            PCWSTR(wide.as_ptr()),
            WS_OVERLAPPEDWINDOW,
            x,
            y,
            width,
            height,
            None,
            None,
            Some(hinst.into()),
            None,
        )
        .map_err(|e| e.to_string())?;
        MAIN_WINDOW.store(hwnd.0 as isize, std::sync::atomic::Ordering::Relaxed);
        // OLE drops take files, virtual files and pictures; plain file drops are the fallback.
        if !transfer::register_drop_target(hwnd) {
            windows::Win32::UI::Shell::DragAcceptFiles(hwnd, true);
        }

        if fullscreen {
            toggle_fullscreen(hwnd);
        }
        // Show the (dark) window first so slow GPU init doesn't look like a hang.
        if DEFER_SHOW.load(std::sync::atomic::Ordering::Relaxed) {
            // No fade-in / fade-out of the window either: the gallery under it would dissolve into the picture over a third of a
            // second, which looks like the whole window flickering.
            let off: i32 = 1;
            let _ = windows::Win32::Graphics::Dwm::DwmSetWindowAttribute(hwnd, windows::Win32::Graphics::Dwm::DWMWA_TRANSITIONS_FORCEDISABLED, &off as *const i32 as *const c_void, 4);
            SHOW_MAXIMIZED.store(start_maximized, std::sync::atomic::Ordering::Relaxed);
            SHOW_PENDING.store(true, std::sync::atomic::Ordering::Relaxed);
            SetTimer(Some(hwnd), REVEAL_TIMER, REVEAL_FALLBACK_MS, None);
        } else {
            let _ = ShowWindow(hwnd, if start_maximized { SW_SHOWMAXIMIZED } else { SW_SHOW });
            let _ = UpdateWindow(hwnd);
            if fullscreen {
                set_taskbar_hidden(hwnd, true); // once more now that the window is visible: the shell ignores it before that
            }
        }

        let mut rc = windows::Win32::Foundation::RECT::default();
        GetClientRect(hwnd, &mut rc).map_err(|e| e.to_string())?;
        let handler = init(hwnd, (rc.right - rc.left) as u32, (rc.bottom - rc.top) as u32)?;
        let state = Box::into_raw(Box::new(State { handler, busy: false, dead: false, missed: Missed::default() }));
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, state as isize);
        invalidate(hwnd);
        remember_window(hwnd);
        // Background work that finished while `init` ran posted its wake-up before we could receive it.
        let _ = PostMessageW(Some(hwnd), WM_APP, WPARAM(0), LPARAM(0));

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        drop(Box::from_raw(state));
    }
    Ok(())
}

/// When and where the last double click happened (message time in ms, client x, y): a press right after it is the third.
static LAST_DOUBLE: std::sync::Mutex<Option<(u32, i32, i32)>> = std::sync::Mutex::new(None);

fn note_double_click(time: u32, x: i32, y: i32) {
    *LAST_DOUBLE.lock().unwrap() = Some((time, x, y));
}

/// Is a press at (x, y) at message time `time` the third quick click of a row? (Consumes the double click it follows.)
fn is_third_click(time: u32, x: i32, y: i32) -> bool {
    let Some((t0, x0, y0)) = LAST_DOUBLE.lock().unwrap().take() else { return false };
    let limit = unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime() };
    let slop = unsafe { GetSystemMetrics(SM_CXDOUBLECLK) }.max(4);
    triple_within(t0, x0, y0, time, x, y, limit, slop)
}

/// The arithmetic of `is_third_click`: inside the double-click time (the clock may wrap) and the double-click rectangle.
#[allow(clippy::too_many_arguments)]
fn triple_within(t0: u32, x0: i32, y0: i32, t1: u32, x1: i32, y1: i32, limit_ms: u32, slop: i32) -> bool {
    t1.wrapping_sub(t0) <= limit_ms && (x1 - x0).abs() <= slop / 2 && (y1 - y0).abs() <= slop / 2
}

/// The modifier keys a mouse message reports in its wParam (MK_CONTROL, MK_SHIFT); Alt is not part of it. Handlers read
/// them through `modifiers()`, so a posted message (a test) and a real click behave alike.
fn mouse_mods(wp: WPARAM) -> Mods {
    Mods { ctrl: wp.0 & 0x0008 != 0, shift: wp.0 & 0x0004 != 0, alt: modifiers().alt }
}

fn lo_i16(l: isize) -> i32 {
    (l & 0xFFFF) as u16 as i16 as i32
}
fn hi_i16(l: isize) -> i32 {
    ((l >> 16) & 0xFFFF) as u16 as i16 as i32
}

/// Run one event in the handler. A panic must not unwind through the extern "system" frame: it is caught, reported
/// and the window is marked dead (everything after it is ignored while it closes).
fn run_handler(hwnd: HWND, st: &mut State, ev: Event) {
    st.busy = true;
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| (st.handler)(ev)));
    st.busy = false;
    if outcome.is_err() {
        st.dead = true;
        crash::fatal(hwnd);
    }
}

/// Handle what came in while the handler was busy, now that it is free, in the order that matters: the latest size
/// first (a paint would otherwise draw at the old one), then the end of a drag that was not seen, then the rest as
/// before. A replay runs the handler like any event; what comes in during it is noted again and taken up by the next
/// round of this loop (never by recursion).
fn replay_missed(hwnd: HWND, st: &mut State) {
    loop {
        let missed = std::mem::take(&mut st.missed);
        if st.dead || missed == Missed::default() {
            return;
        }
        if missed.resize || missed.dpi {
            // The size the window has now, not the one a dropped message carried: only the latest matters. Minimised,
            // GetClientRect says nothing useful and there is nothing to lay out; the restore sends its own WM_SIZE.
            let minimized = unsafe { IsIconic(hwnd).as_bool() };
            if missed.resize && !minimized {
                let (width, height) = client_size(hwnd);
                run_handler(hwnd, st, Event::Resize { width, height });
            }
            if missed.dpi && !st.dead {
                run_handler(hwnd, st, Event::Dpi(dpi_scale(hwnd)));
            }
            if st.dead {
                return;
            }
        }
        if missed.mouse_up {
            run_handler(hwnd, st, Event::MouseUp);
            if st.dead {
                return;
            }
        }
        if missed.wake {
            unsafe {
                let _ = PostMessageW(Some(hwnd), WM_APP, WPARAM(0), LPARAM(0));
            }
        }
        if missed.paint {
            invalidate(hwnd);
        }
        if missed.close {
            unsafe {
                let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        }
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let state_ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut State;
    // Returns whether the handler actually ran (false while it is busy, e.g. inside a modal dialog, or before it exists).
    let dispatch = |ev: Event| -> bool {
        if let Some(st) = state_ptr.as_mut() {
            if !st.busy && !st.dead {
                run_handler(hwnd, st, ev);
                replay_missed(hwnd, st);
                return true;
            }
            if !st.dead {
                st.missed.note(&ev);
            }
        }
        false
    };
    // Alt pressed and released with nothing in between is a "tap" (it opens the menu bar). Any other key, or a mouse button,
    // while Alt is down makes it a modifier instead. AltGr (Ctrl+Alt) never counts.
    match msg {
        WM_SYSKEYDOWN | WM_KEYDOWN if wp.0 as u32 == 0x12 => {
            let ctrl = windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(0x11) < 0;
            if lp.0 & (1 << 30) == 0 && !ctrl {
                ALT_CLEAN.store(true, std::sync::atomic::Ordering::Relaxed);
            }
        }
        // Alt+Tab and friends: the Alt that went down here must not turn into a "tap" when its release arrives after we got the focus back.
        WM_SYSKEYDOWN | WM_KEYDOWN | WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_MOUSEWHEEL | WM_KILLFOCUS | WM_ACTIVATE => ALT_CLEAN.store(false, std::sync::atomic::Ordering::Relaxed),
        _ => {}
    }
    match msg {
        WM_SIZE => {
            let (w, h) = ((lp.0 & 0xFFFF) as u32, ((lp.0 >> 16) & 0xFFFF) as u32);
            if w > 0 && h > 0 {
                dispatch(Event::Resize { width: w, height: h });
            }
            LRESULT(0)
        }
        WM_ERASEBKGND if state_ptr.is_null() => DefWindowProcW(hwnd, msg, wp, lp),
        WM_PAINT if state_ptr.is_null() => DefWindowProcW(hwnd, msg, wp, lp),
        WM_ERASEBKGND => LRESULT(1),
        WM_NCHITTEST if is_borderless() && !is_fullscreen() => {
            let (x, y) = ((lp.0 & 0xFFFF) as i16 as i32, ((lp.0 >> 16) & 0xFFFF) as i16 as i32);
            match borderless_hit(hwnd, x, y) {
                Some(code) => LRESULT(code as isize),
                None => DefWindowProcW(hwnd, msg, wp, lp),
            }
        }
        WM_APP => {
            dispatch(Event::User);
            LRESULT(0)
        }
        WM_SETCURSOR if HIDE_CURSOR.load(std::sync::atomic::Ordering::Relaxed) && (lp.0 & 0xFFFF) == 1 /* HTCLIENT */ => {
            SetCursor(None);
            LRESULT(1)
        }
        WM_DPICHANGED => {
            // wParam: new DPI (x in the low word). lParam: the rectangle Windows suggests so the window keeps its physical size.
            let r = *(lp.0 as *const windows::Win32::Foundation::RECT);
            let _ = SetWindowPos(hwnd, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
            dispatch(Event::Dpi((wp.0 & 0xFFFF) as f32 / 96.0));
            LRESULT(0)
        }
        WM_TIMER if wp.0 == REVEAL_TIMER => {
            reveal(hwnd);
            LRESULT(0)
        }
        WM_TIMER => {
            dispatch(Event::Timer(wp.0 as u32));
            LRESULT(0)
        }
        WM_NV_DROP => {
            if let Some(d) = transfer::take_drop() {
                // The keys held at the moment of the drop (they may be up again by now, and the focus is elsewhere).
                call_with_mods(d.mods, || dispatch(Event::Drop { paths: d.paths, x: d.x, y: d.y }));
            }
            LRESULT(0)
        }
        WM_DROPFILES => {
            use windows::Win32::UI::Shell::{DragFinish, DragQueryFileW, DragQueryPoint, HDROP};
            let drop = HDROP(wp.0 as *mut c_void);
            let n = DragQueryFileW(drop, u32::MAX, None);
            let mut paths = Vec::new();
            for i in 0..n {
                let len = DragQueryFileW(drop, i, None) as usize;
                let mut buf = vec![0u16; len + 1];
                let got = DragQueryFileW(drop, i, Some(&mut buf)) as usize;
                paths.push(String::from_utf16_lossy(&buf[..got.min(len)]));
            }
            let mut pt = windows::Win32::Foundation::POINT::default();
            let _ = DragQueryPoint(drop, &mut pt);
            DragFinish(drop);
            dispatch(Event::Drop { paths, x: pt.x, y: pt.y });
            LRESULT(0)
        }
        WM_CHAR => {
            if let Some(c) = char::from_u32(wp.0 as u32).filter(|c| !c.is_control()) {
                dispatch(Event::Char(c));
            }
            LRESULT(0)
        }
        WM_COPYDATA => {
            // Answer 1 only if the request was really handled, so the sender retries while we're still starting up.
            match instance::request_from_message(lp) {
                Some(req) => LRESULT(dispatch(Event::Open { path: req.path, gallery: req.gallery, from_gallery: req.from_gallery, enter: req.enter }) as isize),
                None => LRESULT(0),
            }
        }
        WM_NV_INJECT_KEY => {
            let (vk, bits) = ((wp.0 & 0xFFFF) as u32, (wp.0 >> 16) as u32);
            FORCED_MODS.with(|f| f.set(Some(Mods { ctrl: bits & 1 != 0, shift: bits & 2 != 0, alt: bits & 4 != 0 })));
            dispatch(Event::Key(vk));
            FORCED_MODS.with(|f| f.set(None));
            LRESULT(0)
        }
        WM_PAINT => {
            dispatch(Event::Paint);
            let _ = ValidateRect(Some(hwnd), None);
            LRESULT(0)
        }
        WM_KEYDOWN => {
            dispatch(Event::Key(wp.0 as u32));
            LRESULT(0)
        }
        // Keys pressed with Alt held arrive as WM_SYSKEYDOWN. Alt+Enter is the usual "toggle fullscreen"; everything
        // else (Alt+F4, F10, the system menu) must keep its normal behaviour, so it goes to DefWindowProc.
        WM_SYSKEYDOWN if wp.0 as u32 == 0x0D => {
            // WM_SYSKEYDOWN means Alt is down by definition; say so explicitly rather than trusting GetKeyState alone.
            let mut m = modifiers();
            m.alt = true;
            call_with_mods(m, || dispatch(Event::Key(0x0D)));
            LRESULT(0)
        }
        // Alt+letter / Alt+digit are the menu bar's mnemonics (File = Alt+F ...): the app gets them as keys with Alt held.
        WM_SYSKEYDOWN if matches!(wp.0 as u32, 0x30..=0x39 | 0x41..=0x5A) => {
            let mut m = modifiers();
            m.alt = true;
            call_with_mods(m, || dispatch(Event::Key(wp.0 as u32)));
            LRESULT(0)
        }
        // F10 opens the menu bar like a tap on Alt.
        WM_SYSKEYDOWN if wp.0 as u32 == 0x79 => {
            dispatch(Event::AltTap);
            LRESULT(0)
        }
        WM_SYSCHAR if wp.0 as u32 == 0x0D || matches!(wp.0 as u32, 0x30..=0x39 | 0x41..=0x5A | 0x61..=0x7A) => LRESULT(0), // swallow the character so Windows doesn't beep
        // Letting go of Alt on its own (no other key was pressed meanwhile) takes the menu bar. After Alt+Enter and the like it
        // must do nothing: Windows' own "menu mode" would swallow the next key. Alt+Space (the system menu) is a WM_SYSKEYDOWN
        // and is not affected.
        WM_SYSKEYUP if wp.0 as u32 == 0x12 => {
            if ALT_CLEAN.swap(false, std::sync::atomic::Ordering::Relaxed) {
                dispatch(Event::AltTap);
            }
            LRESULT(0)
        }
        WM_SYSKEYUP if wp.0 as u32 == 0x79 => LRESULT(0),
        // Alt+Left / Right / Up are "back", "forward", "up" in the gallery; nothing in Windows needs them.
        WM_SYSKEYDOWN if matches!(wp.0 as u32, 0x25..=0x27) => {
            let mut m = modifiers();
            m.alt = true;
            call_with_mods(m, || dispatch(Event::Key(wp.0 as u32)));
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            // Wheel coords are in screen space.
            let mut pt = windows::Win32::Foundation::POINT { x: lo_i16(lp.0), y: hi_i16(lp.0) };
            let _ = windows::Win32::Graphics::Gdi::ScreenToClient(hwnd, &mut pt);
            let ctrl = (wp.0 & 0x0008) != 0; // MK_CONTROL
            call_with_mods(mouse_mods(wp), || dispatch(Event::Wheel { delta: hi_i16(wp.0 as isize), x: pt.x, y: pt.y, ctrl }));
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            SetCapture(hwnd);
            let (x, y, ctrl) = (lo_i16(lp.0), hi_i16(lp.0), (wp.0 & 0x0008) != 0);
            call_with_mods(mouse_mods(wp), || dispatch(Event::MouseDown { x, y, ctrl }));
            if is_third_click(GetMessageTime() as u32, x, y) {
                call_with_mods(mouse_mods(wp), || dispatch(Event::TripleClick { x, y, ctrl }));
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let _ = ReleaseCapture();
            dispatch(Event::MouseUp);
            LRESULT(0)
        }
        WM_MBUTTONUP => {
            call_with_mods(mouse_mods(wp), || dispatch(Event::MiddleClick));
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            call_with_mods(mouse_mods(wp), || dispatch(Event::RightClick { x: lo_i16(lp.0), y: hi_i16(lp.0) }));
            LRESULT(0)
        }
        WM_LBUTTONDBLCLK => {
            // The second press of a quick double click arrives as this instead of WM_LBUTTONDOWN: capture the mouse
            // like a normal press so a held-button gesture (zoom, drag) works on it too, and its release is seen.
            SetCapture(hwnd);
            note_double_click(GetMessageTime() as u32, lo_i16(lp.0), hi_i16(lp.0));
            call_with_mods(mouse_mods(wp), || dispatch(Event::DoubleClick { x: lo_i16(lp.0), y: hi_i16(lp.0), ctrl: (wp.0 & 0x0008) != 0 }));
            LRESULT(0)
        }
        WM_CAPTURECHANGED => {
            // Capture was taken away mid-gesture (Alt+Tab, a dialog): treat it as releasing the button. Harmless when
            // it follows our own ReleaseCapture, because MouseUp is idempotent.
            dispatch(Event::MouseUp);
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let left_down = (wp.0 & 0x0001) != 0; // MK_LBUTTON
            call_with_mods(mouse_mods(wp), || dispatch(Event::MouseMove { x: lo_i16(lp.0), y: hi_i16(lp.0), left_down }));
            LRESULT(0)
        }
        // A screen was added or changed (HDR switched on or off, for one): draw again, so the program looks at it.
        WM_DISPLAYCHANGE => {
            invalidate(hwnd);
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        WM_EXITSIZEMOVE => {
            // The user let go of the title bar or an edge: this is where the window is now (written at once, not only on exit).
            remember_window(hwnd);
            invalidate(hwnd); // it may be on another screen
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        // Windows is shutting down or signing off: give the program the same chance to keep unsaved work that the
        // close box gets. Returning FALSE makes Windows wait (and name the program that is holding it up) instead of
        // killing the text. Do not destroy the window here: the session end does that.
        WM_QUERYENDSESSION => {
            CLOSE_VETO.store(false, std::sync::atomic::Ordering::Relaxed);
            dispatch(Event::Close);
            let ok = !CLOSE_VETO.swap(false, std::sync::atomic::Ordering::Relaxed);
            LRESULT(if ok { 1 } else { 0 })
        }
        WM_CLOSE => {
            CLOSE_VETO.store(false, std::sync::atomic::Ordering::Relaxed);
            let ran = dispatch(Event::Close);
            let veto = CLOSE_VETO.swap(false, std::sync::atomic::Ordering::Relaxed);
            match close_action(ran, veto) {
                CloseAction::Destroy => {
                    remember_window(hwnd);
                    let _ = DestroyWindow(hwnd);
                }
                // A modal form is running its own loop: destroying the window now would post WM_QUIT into that loop,
                // and the main loop would then wait forever for messages of a window that is gone.
                CloseAction::Later if state_ptr.is_null() => {
                    // No handler yet: nothing would replay the close.
                    remember_window(hwnd);
                    let _ = DestroyWindow(hwnd);
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            let _ = windows::Win32::System::Ole::RevokeDragDrop(hwnd);
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

#[allow(dead_code)]
fn _assert_send_ptr(_: *mut c_void) {}

/// The ICC profile Windows has assigned to the display the window is on (the primary display without a window):
/// the file from Settings > Display > Colour profiles / Colour Management. None if there is none or Windows won't say.
pub fn display_profile_path(hwnd: Option<HWND>) -> Option<std::path::PathBuf> {
    use windows::Win32::Graphics::Gdi::{CreateDCW, DeleteDC, GetMonitorInfoW, MonitorFromWindow, MONITORINFOEXW, MONITOR_DEFAULTTOPRIMARY};
    // GetICMProfileW lives in gdi32 (the `windows` crate files it under another feature we don't otherwise need).
    #[link(name = "gdi32")]
    extern "system" {
        fn GetICMProfileW(hdc: isize, size: *mut u32, name: *mut u16) -> i32;
    }
    unsafe {
        let mon = MonitorFromWindow(hwnd.unwrap_or_default(), MONITOR_DEFAULTTOPRIMARY);
        let mut mi = MONITORINFOEXW::default();
        mi.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        if !GetMonitorInfoW(mon, &mut mi as *mut MONITORINFOEXW as *mut _).as_bool() {
            return None;
        }
        // A device context for this one monitor, so the answer is for it and not for the whole desktop.
        let dc = CreateDCW(w!("DISPLAY"), PCWSTR(mi.szDevice.as_ptr()), PCWSTR::null(), None);
        if dc.is_invalid() {
            return None;
        }
        let mut buf = vec![0u16; 520];
        let mut size = buf.len() as u32;
        let ok = GetICMProfileW(dc.0 as isize, &mut size, buf.as_mut_ptr());
        let _ = DeleteDC(dc);
        if ok == 0 {
            return None;
        }
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        (len > 0).then(|| std::path::PathBuf::from(String::from_utf16_lossy(&buf[..len])))
    }
}

#[cfg(test)]
mod click_tests {
    use super::{close_action, triple_within, CloseAction, Event, Missed};

    #[test]
    fn only_what_must_not_be_lost_is_remembered_while_busy() {
        let mut m = Missed::default();
        m.note(&Event::Timer(1));
        m.note(&Event::Key(65));
        m.note(&Event::MouseDown { x: 1, y: 2, ctrl: false });
        assert_eq!(m, Missed::default(), "timers and ordinary input are not replayed");
        m.note(&Event::User);
        m.note(&Event::User);
        assert_eq!(m, Missed { wake: true, ..Missed::default() }, "asked once however often it came");
        m.note(&Event::Paint);
        assert_eq!(m, Missed { wake: true, paint: true, ..Missed::default() });
    }

    #[test]
    fn a_resize_while_busy_is_remembered_once() {
        let mut m = Missed::default();
        m.note(&Event::Resize { width: 100, height: 50 });
        m.note(&Event::Resize { width: 2000, height: 1075 });
        // The size itself is not kept: the replay reads the window's client size, so only the latest can be delivered.
        assert_eq!(m, Missed { resize: true, ..Missed::default() });
        m.note(&Event::Dpi(1.5));
        assert_eq!(m, Missed { resize: true, dpi: true, ..Missed::default() });
    }

    #[test]
    fn a_mouse_up_while_busy_is_remembered_once() {
        // A press whose handler opens a menu: the release (and the capture change) come while the menu runs.
        let mut m = Missed::default();
        m.note(&Event::MouseUp);
        m.note(&Event::MouseUp);
        assert_eq!(m, Missed { mouse_up: true, ..Missed::default() }, "one replay is enough, the handler's MouseUp is idempotent");
    }

    #[test]
    fn a_close_while_a_modal_form_is_up_is_replayed_instead_of_destroying_the_window() {
        // The handler could not run (a form's nested message loop has it): do not destroy, remember the close.
        assert_eq!(close_action(false, false), CloseAction::Later);
        let mut m = Missed::default();
        m.note(&Event::Close);
        assert_eq!(m, Missed { close: true, ..Missed::default() });
        // A close the handler saw keeps the old meanings: it can veto it, or let it go.
        assert_eq!(close_action(true, true), CloseAction::Keep);
        assert_eq!(close_action(true, false), CloseAction::Destroy);
    }

    #[test]
    fn a_third_click_must_be_quick_and_close() {
        assert!(triple_within(1000, 50, 50, 1300, 51, 50, 500, 4));
        assert!(!triple_within(1000, 50, 50, 1600, 50, 50, 500, 4), "too slow");
        assert!(!triple_within(1000, 50, 50, 1200, 80, 50, 500, 4), "too far");
        // The message clock wraps after 49 days: a click 100 ms later is still quick.
        assert!(triple_within(u32::MAX - 20, 5, 5, 80, 5, 5, 500, 4));
    }
}

#[cfg(test)]
mod display_profile_tests {
    #[test]
    fn display_profile_is_a_real_file_when_windows_names_one() {
        // Windows names some profile for every display (at worst its sRGB one); a headless machine may name none.
        if let Some(p) = super::display_profile_path(None) {
            assert!(p.is_file(), "{} should exist", p.display());
            println!("display profile: {}", p.display());
        }
    }
}

#[cfg(test)]
mod ui_language_tests {
    #[test]
    fn ui_language_is_the_first_preferred_ui_language() {
        let tag = super::ui_language();
        // A language tag: "xx" or "xx-YY" ("zh-Hans-CN" too): parts of letters and digits, none empty.
        assert!(!tag.is_empty());
        assert!(tag.split('-').all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_alphanumeric())), "not a language tag: {tag}");
        // The display language, not the regional format: the first entry of the user's preferred UI languages.
        use windows::Win32::Globalization::{GetUserPreferredUILanguages, MUI_LANGUAGE_NAME};
        let (mut count, mut len) = (0u32, 0u32);
        let mut buf = [0u16; 85 * 8];
        let ok = unsafe {
            GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut count, None, &mut len).is_ok()
                && len as usize <= buf.len()
                && GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut count, Some(windows::core::PWSTR(buf.as_mut_ptr())), &mut len).is_ok()
        };
        if ok {
            let n = buf.iter().position(|&c| c == 0).unwrap_or(0);
            assert_eq!(tag, String::from_utf16_lossy(&buf[..n]));
        }
        // Else Windows has no preferred UI language list on this machine and the function falls back to
        // GetUserDefaultUILanguage: there is no tag to compare it with, and the shape check above is all a test can pin.
    }
}

/// The Windows display language as a tag ("en-US", "th-TH"): what `language = auto` follows.
pub fn ui_language() -> String {
    use windows::Win32::Globalization::{GetUserDefaultUILanguage, GetUserPreferredUILanguages, LCIDToLocaleName, MUI_LANGUAGE_NAME};
    // The user's display language, not the regional format (dates, numbers, currency) that GetUserDefaultLocaleName gives:
    // on a PC with an English Windows and a Thai format the programs must open in English.
    let mut count = 0u32;
    let mut len = 0u32;
    let first = unsafe {
        GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut count, None, &mut len).ok().and_then(|_| {
            // The buffer holds NUL-ended names one after another: the first one is the language in use.
            let mut buf = vec![0u16; len as usize];
            GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut count, Some(windows::core::PWSTR(buf.as_mut_ptr())), &mut len)
                .ok()
                .and_then(|_| {
                    let n = buf.iter().position(|&c| c == 0).unwrap_or(0);
                    (n > 0).then(|| String::from_utf16_lossy(&buf[..n]))
                })
        })
    };
    if let Some(tag) = first {
        return tag;
    }
    // A Windows without a preferred UI language list: the default UI language id, then its name.
    let mut buf = [0u16; 85]; // LOCALE_NAME_MAX_LENGTH
    let n = unsafe { LCIDToLocaleName(GetUserDefaultUILanguage() as u32, Some(&mut buf), 0) };
    if n > 1 { String::from_utf16_lossy(&buf[..n as usize - 1]) } else { "en".to_string() }
}

/// Show or hide a window without destroying it (NuImporter hides itself while it takes a screenshot).
pub fn set_visible(hwnd: windows::Win32::Foundation::HWND, on: bool) {
    use windows::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_HIDE, SW_SHOW};
    unsafe {
        let _ = ShowWindow(hwnd, if on { SW_SHOW } else { SW_HIDE });
    }
}

/// Post a "command" to a form from another thread (a timer tick of a background watcher): the form's handler sees `id`.
pub fn post_command(hwnd_value: isize, id: u16) -> bool {
    use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{IsWindow, PostMessageW, WM_COMMAND};
    unsafe {
        let h = HWND(hwnd_value as *mut _);
        IsWindow(Some(h)).as_bool() && PostMessageW(Some(h), WM_COMMAND, WPARAM(id as usize), LPARAM(0)).is_ok()
    }
}
