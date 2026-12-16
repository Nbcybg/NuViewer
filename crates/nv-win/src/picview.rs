//! A picture control for a `ui::Form`, plain GDI. Two uses:
//!
//! * **compare**: two pictures of the same size on top of each other, the left one shown left of a dividing line and the
//!   right one right of it; dragging moves the line;
//! * **overview**: one picture fitted into the control, with a frame around a part of it; a click or a drag asks for the
//!   frame to be there. The form's handler gets the control's id when the button is let go; `point` says where.

use std::ffi::c_void;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows::Win32::UI::WindowsAndMessaging::*;

pub const CLASS: PCWSTR = w!("NuViewerPicView");

/// Pixels as GDI wants them: BGRA, top row first, transparency already laid over a checked ground.
pub struct Bitmap {
    pub w: u32,
    pub h: u32,
    bgra: Vec<u8>,
}

impl Bitmap {
    /// From straight-alpha RGBA (`w * h * 4` bytes).
    pub fn from_rgba(w: u32, h: u32, rgba: &[u8]) -> Bitmap {
        let mut bgra = Vec::with_capacity(rgba.len());
        for (i, p) in rgba.chunks_exact(4).enumerate() {
            let (x, y) = ((i as u32) % w.max(1), (i as u32) / w.max(1));
            let ground = if ((x / 8) + (y / 8)) % 2 == 0 { 204u32 } else { 255 };
            let a = p[3] as u32;
            let over = |c: u8| ((c as u32 * a + ground * (255 - a) + 127) / 255) as u8;
            bgra.extend_from_slice(&[over(p[2]), over(p[1]), over(p[0]), 255]);
        }
        Bitmap { w, h, bgra }
    }
}

enum Content {
    /// A line of text in the middle.
    Words(String),
    Compare { before: Bitmap, after: Bitmap, left: String, right: String, zoom: u32 },
    /// `frame` is (x, y, w, h) as fractions of the picture.
    Overview { picture: Bitmap, frame: [f32; 4] },
}

struct State {
    content: Content,
    /// Where the dividing line is, as a fraction of the control's width.
    split: f32,
    dragging: bool,
    /// The last place pressed on an overview, as fractions of the picture.
    point: (f32, f32),
}

unsafe fn state<'a>(hwnd: HWND) -> Option<&'a mut State> {
    (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut State).as_mut()
}

/// Register the class (more than once is harmless).
pub fn register() {
    unsafe {
        let Ok(module) = GetModuleHandleW(None) else { return };
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(proc),
            hInstance: module.into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassExW(&wc);
    }
}

fn set(hwnd: HWND, content: Content) {
    unsafe {
        if let Some(s) = state(hwnd) {
            s.content = content;
            let _ = InvalidateRect(Some(hwnd), None, false);
        }
    }
}

pub fn show_words(hwnd: HWND, text: &str) {
    set(hwnd, Content::Words(text.to_string()));
}

/// `zoom`: how many pixels of the control one pixel of the pictures covers (1 or more).
pub fn show_compare(hwnd: HWND, before: Bitmap, after: Bitmap, left: &str, right: &str, zoom: u32) {
    set(hwnd, Content::Compare { before, after, left: left.to_string(), right: right.to_string(), zoom: zoom.max(1) });
}

pub fn show_overview(hwnd: HWND, picture: Bitmap, frame: [f32; 4]) {
    set(hwnd, Content::Overview { picture, frame });
}

/// Move the frame of the overview that is shown.
pub fn set_frame(hwnd: HWND, new: [f32; 4]) {
    unsafe {
        if let Some(s) = state(hwnd) {
            if let Content::Overview { frame, .. } = &mut s.content {
                if *frame != new {
                    *frame = new;
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
            }
        }
    }
}

/// Where an overview was last pressed: fractions (0..=1) of the picture.
pub fn point(hwnd: HWND) -> (f32, f32) {
    unsafe { state(hwnd).map(|s| s.point).unwrap_or((0.5, 0.5)) }
}

/// The size of the control in pixels.
pub fn size(hwnd: HWND) -> (u32, u32) {
    let mut r = RECT::default();
    unsafe {
        let _ = GetClientRect(hwnd, &mut r);
    }
    ((r.right - r.left).max(1) as u32, (r.bottom - r.top).max(1) as u32)
}

/// Where a `pw` x `ph` picture sits when it is fitted into `cw` x `ch` (never enlarged): (x, y, w, h).
pub fn fitted(pw: u32, ph: u32, cw: u32, ch: u32) -> (i32, i32, i32, i32) {
    let k = (cw as f64 / pw.max(1) as f64).min(ch as f64 / ph.max(1) as f64).min(1.0);
    let (w, h) = (((pw as f64 * k).round() as i32).max(1), ((ph as f64 * k).round() as i32).max(1));
    ((cw as i32 - w) / 2, (ch as i32 - h) / 2, w, h)
}

unsafe fn blit(dc: HDC, b: &Bitmap, x: i32, y: i32, w: i32, h: i32, smooth: bool) {
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: b.w as i32, biHeight: -(b.h as i32), biPlanes: 1, biBitCount: 32, biCompression: 0, ..Default::default() },
        ..Default::default()
    };
    SetStretchBltMode(dc, if smooth { HALFTONE } else { COLORONCOLOR });
    let _ = SetBrushOrgEx(dc, 0, 0, None);
    StretchDIBits(dc, x, y, w, h, 0, 0, b.w as i32, b.h as i32, Some(b.bgra.as_ptr() as *const c_void), &info, DIB_RGB_COLORS, SRCCOPY);
}

unsafe fn fill(dc: HDC, r: RECT, colour: u32) {
    let brush = CreateSolidBrush(COLORREF(colour));
    FillRect(dc, &r, brush);
    let _ = DeleteObject(brush.into());
}

/// A word on a dark plate; `right` = its right edge is at `x`.
unsafe fn tag(dc: HDC, x: i32, y: i32, text: &str, right: bool) {
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    let mut r = RECT::default();
    DrawTextW(dc, &mut wide, &mut r, DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX);
    let (tw, th) = (r.right - r.left + 12, r.bottom - r.top + 6);
    let left = if right { x - tw } else { x };
    let mut plate = RECT { left, top: y, right: left + tw, bottom: y + th };
    fill(dc, plate, 0x0020_2020);
    SetTextColor(dc, COLORREF(0x00FF_FFFF));
    DrawTextW(dc, &mut wide, &mut plate, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
}

unsafe fn draw(dc: HDC, s: &State, cw: i32, ch: i32, dpi: u32) {
    fill(dc, RECT { left: 0, top: 0, right: cw, bottom: ch }, 0x002A_2A2A);
    SetBkMode(dc, TRANSPARENT);
    // The same font as the form's controls (Segoe UI at 9 pt, grown by the window's DPI): DEFAULT_GUI_FONT does not
    // follow the DPI, which made the text in the "Upscale by model" preview tiny on a scaled screen.
    let font = CreateFontW(
        -(9 * dpi as i32 / 72),
        0,
        0,
        0,
        400,
        0,
        0,
        0,
        FONT_CHARSET(1), // DEFAULT_CHARSET
        FONT_OUTPUT_PRECISION(0),
        FONT_CLIP_PRECISION(0),
        FONT_QUALITY(5), // CLEARTYPE_QUALITY
        0,
        w!("Segoe UI"),
    );
    let old_font = SelectObject(dc, font.into());
    match &s.content {
        Content::Words(text) => {
            SetTextColor(dc, COLORREF(0x00D0_D0D0));
            let mut wide: Vec<u16> = text.encode_utf16().collect();
            let mut r = RECT { left: 24, top: 0, right: cw - 24, bottom: ch };
            let mut measure = r;
            let tall = DrawTextW(dc, &mut wide, &mut measure, DT_CENTER | DT_WORDBREAK | DT_CALCRECT | DT_NOPREFIX);
            r.top = (ch - tall) / 2;
            DrawTextW(dc, &mut wide, &mut r, DT_CENTER | DT_WORDBREAK | DT_NOPREFIX);
        }
        Content::Compare { before, after, left, right, zoom } => {
            let (w, h) = (after.w as i32 * *zoom as i32, after.h as i32 * *zoom as i32);
            let (x, y) = ((cw - w) / 2, (ch - h) / 2);
            let line = (s.split * cw as f32).round() as i32;
            for (picture, from, to) in [(before, 0, line), (after, line, cw)] {
                let saved = SaveDC(dc);
                IntersectClipRect(dc, from, 0, to, ch);
                blit(dc, picture, x, y, w, h, false);
                let _ = RestoreDC(dc, saved);
            }
            fill(dc, RECT { left: line - 2, top: 0, right: line + 2, bottom: ch }, 0x0010_1010);
            fill(dc, RECT { left: line - 1, top: 0, right: line + 1, bottom: ch }, 0x00FF_FFFF);
            tag(dc, 8, 8, left, false);
            tag(dc, cw - 8, 8, right, true);
        }
        Content::Overview { picture, frame } => {
            let (x, y, w, h) = fitted(picture.w, picture.h, cw as u32, ch as u32);
            blit(dc, picture, x, y, w, h, true);
            let at = |fx: f32, fy: f32| (x + (fx * w as f32).round() as i32, y + (fy * h as f32).round() as i32);
            let (l, t) = at(frame[0], frame[1]);
            let (r, b) = at(frame[0] + frame[2], frame[1] + frame[3]);
            // White inside black, so it shows on any picture.
            for (grow, colour) in [(1, 0u32), (0, 0x00FF_FFFF)] {
                let brush = CreateSolidBrush(COLORREF(colour));
                FrameRect(dc, &RECT { left: l - grow, top: t - grow, right: r.max(l + 4) + grow, bottom: b.max(t + 4) + grow }, brush);
                let _ = DeleteObject(brush.into());
            }
        }
    }
    SelectObject(dc, old_font);
    let _ = DeleteObject(font.into());
}

unsafe fn mouse(hwnd: HWND, lp: LPARAM) {
    let (mx, my) = ((lp.0 & 0xFFFF) as u16 as i16 as i32, ((lp.0 >> 16) & 0xFFFF) as u16 as i16 as i32);
    let (cw, ch) = size(hwnd);
    let Some(s) = state(hwnd) else { return };
    match &mut s.content {
        Content::Compare { .. } => s.split = (mx as f32 / cw as f32).clamp(0.0, 1.0),
        Content::Overview { picture, frame } => {
            let (x, y, w, h) = fitted(picture.w, picture.h, cw, ch);
            s.point = (((mx - x) as f32 / w as f32).clamp(0.0, 1.0), ((my - y) as f32 / h as f32).clamp(0.0, 1.0));
            // The frame follows the pointer at once; the owner puts it exactly where the part will be.
            frame[0] = (s.point.0 - frame[2] / 2.0).clamp(0.0, (1.0 - frame[2]).max(0.0));
            frame[1] = (s.point.1 - frame[3] / 2.0).clamp(0.0, (1.0 - frame[3]).max(0.0));
        }
        Content::Words(_) => return,
    }
    let _ = InvalidateRect(Some(hwnd), None, false);
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_NCCREATE => {
            let s = Box::new(State { content: Content::Words(String::new()), split: 0.5, dragging: false, point: (0.5, 0.5) });
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(s) as isize);
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        WM_NCDESTROY => {
            let p = SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) as *mut State;
            if !p.is_null() {
                drop(Box::from_raw(p));
            }
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut ps);
            let (cw, ch) = size(hwnd);
            if let Some(s) = state(hwnd) {
                // Drawn off screen first, so a dragged line does not flicker.
                let mem = CreateCompatibleDC(Some(dc));
                let bmp = CreateCompatibleBitmap(dc, cw as i32, ch as i32);
                let old = SelectObject(mem, bmp.into());
                draw(mem, s, cw as i32, ch as i32, windows::Win32::UI::HiDpi::GetDpiForWindow(hwnd).max(96));
                let _ = BitBlt(dc, 0, 0, cw as i32, ch as i32, Some(mem), 0, 0, SRCCOPY);
                SelectObject(mem, old);
                let _ = DeleteObject(bmp.into());
                let _ = DeleteDC(mem);
            }
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        // PrintWindow (the tests' screenshots) asks this way.
        WM_PRINTCLIENT => {
            let (cw, ch) = size(hwnd);
            if let Some(s) = state(hwnd) {
                draw(HDC(wp.0 as *mut c_void), s, cw as i32, ch as i32, windows::Win32::UI::HiDpi::GetDpiForWindow(hwnd).max(96));
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            SetCapture(hwnd);
            if let Some(s) = state(hwnd) {
                s.dragging = true;
            }
            mouse(hwnd, lp);
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            if state(hwnd).is_some_and(|s| s.dragging) {
                mouse(hwnd, lp);
            }
            LRESULT(0)
        }
        WM_LBUTTONUP | WM_CAPTURECHANGED => {
            let chose = state(hwnd).is_some_and(|s| std::mem::take(&mut s.dragging) && matches!(s.content, Content::Overview { .. }));
            if msg == WM_LBUTTONUP {
                let _ = ReleaseCapture();
            }
            if chose {
                if let Ok(parent) = GetParent(hwnd) {
                    let id = GetDlgCtrlID(hwnd) as usize;
                    let _ = PostMessageW(Some(parent), WM_COMMAND, WPARAM(id & 0xFFFF), LPARAM(hwnd.0 as isize));
                }
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_is_fitted_but_never_enlarged() {
        assert_eq!(fitted(1000, 500, 300, 200), (0, 25, 300, 150));
        assert_eq!(fitted(100, 50, 300, 200), (100, 75, 100, 50));
        assert_eq!(fitted(500, 1000, 300, 200), (100, 0, 100, 200));
    }

    #[test]
    fn transparency_is_laid_over_a_checked_ground_and_red_and_blue_change_places() {
        let b = Bitmap::from_rgba(2, 1, &[255, 0, 0, 255, 9, 9, 9, 0]);
        assert_eq!(&b.bgra[..4], &[0, 0, 255, 255]);
        assert_eq!(&b.bgra[4..], &[204, 204, 204, 255]);
    }
}
