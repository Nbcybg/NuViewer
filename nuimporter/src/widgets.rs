//! Small drawn widgets for the importer window: rounded boxes (the renderer only has rectangles, so a rounded
//! box is a stack of horizontal strips), buttons, fields, switches, radio dots and the line icons of the sources.
//! All rectangles are client pixels; sizes passed in are already scaled by the caller.

use crate::gfx::{line_h, rgb, Text};
use nv_core::textinput::TextInput;
use nv_render::Renderer;

pub const BG: u32 = 0x0F0F10;
pub const PANEL: u32 = 0x141415;
pub const CARD: u32 = 0x19191B;
pub const RAISED: u32 = 0x232325;
pub const RAISED_HOT: u32 = 0x2B2B2E;
pub const FIELD: u32 = 0x19191B;
pub const TEXT_MAIN: u32 = 0xEDEDED;
pub const TEXT_DIM: u32 = 0xA1A1A6;
pub const TEXT_FAINT: u32 = 0x85858B;
pub const ACCENT: u32 = 0x5B8CFF;
pub const GREEN: u32 = 0x3ECF7A;
pub const WHITE_BTN: u32 = 0xEDEDED;
pub const WHITE_BTN_HOT: u32 = 0xFFFFFF;
pub const DARK_ON_WHITE: u32 = 0x111114;

pub fn col(hex: u32) -> [f32; 4] {
    rgb(hex, 1.0)
}

pub fn fill(r: &mut Renderer, rect: [f32; 4], hex: u32) {
    let _ = r.fill_rect(rect, col(hex));
}

/// A rounded rectangle built from horizontal strips (the corner inset follows the circle).
pub fn fill_rounded(r: &mut Renderer, rect: [f32; 4], radius: f32, color: [f32; 4]) {
    let [x, y, x2, y2] = rect;
    if x2 <= x || y2 <= y {
        return;
    }
    let rad = radius.min((x2 - x) / 2.0).min((y2 - y) / 2.0);
    if rad <= 0.5 {
        let _ = r.fill_rect(rect, color);
        return;
    }
    let step = (rad / 6.0).clamp(0.75, 2.0);
    let mut sy = y;
    while sy < y2 {
        let ey = (sy + step).min(y2);
        let cy = (sy + ey) / 2.0;
        let inset = if cy < y + rad {
            let dy = y + rad - cy;
            rad - (rad * rad - dy * dy).max(0.0).sqrt()
        } else if cy > y2 - rad {
            let dy = cy - (y2 - rad);
            rad - (rad * rad - dy * dy).max(0.0).sqrt()
        } else {
            0.0
        };
        let _ = r.fill_rect([x + inset, sy, x2 - inset, ey], color);
        sy = ey;
    }
}

pub fn box_rounded(r: &mut Renderer, rect: [f32; 4], radius: f32, hex: u32) {
    fill_rounded(r, rect, radius, col(hex));
}

/// `inner` filled inside an outline of `color` (the way to border a rounded box).
pub fn outline_rounded(r: &mut Renderer, rect: [f32; 4], radius: f32, thickness: f32, color: [f32; 4], inner: [f32; 4]) {
    fill_rounded(r, rect, radius, color);
    let inner_rect = [rect[0] + thickness, rect[1] + thickness, rect[2] - thickness, rect[3] - thickness];
    fill_rounded(r, inner_rect, (radius - thickness).max(0.0), inner);
}

pub fn outline_rect(r: &mut Renderer, rect: [f32; 4], t: f32, color: [f32; 4]) {
    let _ = r.fill_rect([rect[0], rect[1], rect[2], rect[1] + t], color);
    let _ = r.fill_rect([rect[0], rect[3] - t, rect[2], rect[3]], color);
    let _ = r.fill_rect([rect[0], rect[1] + t, rect[0] + t, rect[3] - t], color);
    let _ = r.fill_rect([rect[2] - t, rect[1] + t, rect[2], rect[3] - t], color);
}

pub fn h_line(r: &mut Renderer, x1: f32, x2: f32, y: f32, t: f32, color: [f32; 4]) {
    let _ = r.fill_rect([x1, y, x2, y + t], color);
}

pub fn v_line(r: &mut Renderer, y1: f32, y2: f32, x: f32, t: f32, color: [f32; 4]) {
    let _ = r.fill_rect([x, y1, x + t, y2], color);
}

/// Centred small-caps style heading: the translated text, upper-cased where the script has case.
pub fn heading(text: &str, px: i32, x: f32, y: f32, r: &mut Renderer, t: &mut Text) {
    let label = text.to_uppercase();
    t.draw(r, &label, px, x, y, col(TEXT_FAINT));
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum BtnKind {
    Primary,
    Secondary,
    Quiet,
    Disabled,
}

/// A button: white primary, raised secondary, quiet (fills only on hover) or dimmed disabled.
pub fn draw_button(r: &mut Renderer, t: &mut Text, rect: [f32; 4], label: &str, kind: BtnKind, hot: bool, d: f32) {
    let radius = 8.0 * d;
    let (fill_c, text_c) = match kind {
        BtnKind::Primary => (col(if hot { WHITE_BTN_HOT } else { WHITE_BTN }), col(DARK_ON_WHITE)),
        BtnKind::Secondary => (col(if hot { RAISED_HOT } else { RAISED }), col(TEXT_MAIN)),
        BtnKind::Quiet => {
            if hot {
                fill_rounded(r, rect, radius, col(CARD));
            }
            return draw_button_text(r, t, rect, label, col(TEXT_MAIN), d, true);
        }
        BtnKind::Disabled => (col(CARD), col(TEXT_FAINT)),
    };
    fill_rounded(r, rect, radius, fill_c);
    draw_button_text(r, t, rect, label, text_c, d, true);
}

fn draw_button_text(r: &mut Renderer, t: &mut Text, rect: [f32; 4], label: &str, color: [f32; 4], d: f32, centered: bool) {
    let px = (13.0 * d).round() as i32;
    let fitted = t.fit(label, px, ((rect[2] - rect[0]) - 16.0 * d).max(8.0) as i32);
    let y = rect[1] + ((rect[3] - rect[1]) - line_h(px)) / 2.0;
    if centered {
        t.draw_centered(r, &fitted, px, (rect[0] + rect[2]) / 2.0, y, color);
    } else {
        t.draw(r, &fitted, px, rect[0] + 12.0 * d, y, color);
    }
}

/// A single-line text box (the rules are `nv_core::textinput`, the drawing is here): filled field, an accent
/// border while focused, the selection, and the caret. Unfocused it shows the fitted value, like a label.
pub fn draw_textbox(r: &mut Renderer, t: &mut Text, rect: [f32; 4], ti: &TextInput, focused: bool, hot: bool, d: f32) {
    let edge = if focused { ACCENT } else if hot { 0x3A3A40 } else { 0x2A2A2E };
    outline_rounded(r, rect, 8.0 * d, if focused { 1.5 * d } else { 1.0 * d }, col(edge), col(FIELD));
    let px = (12.0 * d).round() as i32;
    let pad = 10.0 * d;
    let inner = [rect[0] + 2.0, rect[1] + 2.0, rect[2] - 2.0, rect[3] - 2.0];
    let ty = rect[1] + ((rect[3] - rect[1]) - line_h(px)) / 2.0;
    let view_w = (rect[2] - rect[0]) - 2.0 * pad;
    r.set_clip(Some(inner));
    if focused {
        let prefix = |n: usize| -> String { ti.chars.iter().take(n).collect() };
        let caret_x = t.width(&prefix(ti.cursor), px) as f32;
        let shift = (caret_x - view_w + 2.0).max(0.0);
        let x0 = rect[0] + pad - shift;
        if let Some((a, b)) = ti.selection() {
            let (xa, xb) = (t.width(&prefix(a), px) as f32, t.width(&prefix(b), px) as f32);
            let _ = r.fill_rect([x0 + xa, ty, x0 + xb, ty + line_h(px)], rgb(ACCENT, 0.55));
        }
        t.draw(r, &ti.text(), px, x0, ty, col(TEXT_MAIN));
        let _ = r.fill_rect([x0 + caret_x, ty + 1.0, x0 + caret_x + (1.5 * d).max(1.0), ty + line_h(px) - 1.0], col(TEXT_MAIN));
    } else {
        let fitted = t.fit(&ti.text(), px, view_w.max(8.0) as i32);
        t.draw(r, &fitted, px, rect[0] + pad, ty, col(TEXT_MAIN));
    }
    r.set_clip(None);
}

/// A switch: accent track when on, knob at the on side.
pub fn draw_switch(r: &mut Renderer, rect: [f32; 4], on: bool) {
    let track = col(if on { ACCENT } else { 0x333338 });
    fill_rounded(r, rect, (rect[3] - rect[1]) / 2.0, track);
    let kh = (rect[3] - rect[1]) * 0.72;
    let inset = ((rect[3] - rect[1]) - kh) / 2.0;
    let kx = if on { rect[2] - inset - kh } else { rect[0] + inset };
    fill_rounded(r, [kx, rect[1] + inset, kx + kh, rect[1] + inset + kh], kh / 2.0, col(TEXT_MAIN));
}

/// A radio dot for the big choice rows.
pub fn draw_radio(r: &mut Renderer, cx: f32, cy: f32, size: f32, selected: bool) {
    let rect = [cx - size / 2.0, cy - size / 2.0, cx + size / 2.0, cy + size / 2.0];
    if selected {
        box_rounded(r, rect, size / 2.0, ACCENT);
        let inner = size * 0.38;
        fill_rounded(r, [cx - inner / 2.0, cy - inner / 2.0, cx + inner / 2.0, cy + inner / 2.0], inner / 2.0, col(BG));
    } else {
        outline_rounded(r, rect, size / 2.0, 1.5, col(0x4A4A50), col(BG));
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Icon {
    Scanner,
    Full,
    Clipboard,
    Camera,
    Watch,
    File,
    Folder,
    Picture,
    Video,
    Drive,
}

/// The source icons, drawn from rectangles in a box centred on (`cx`, `cy`), about `size` across.
pub fn draw_icon(r: &mut Renderer, icon: Icon, cx: f32, cy: f32, size: f32, color: [f32; 4]) {
    let t = (size * 0.09).max(1.0);
    let h = size / 2.0;
    match icon {
        Icon::Scanner => {
            let b = [cx - h, cy - h * 0.8, cx + h, cy + h * 0.8];
            outline_rect(r, b, t, color);
            h_line(r, b[0], b[2], cy - h * 0.15, t, color);
            let _ = r.fill_rect([cx - h * 0.45, cy + h * 0.22, cx + h * 0.45, cy + h * 0.5], color);
        }
        Icon::Full => {
            let b = [cx - h, cy - h * 0.75, cx + h, cy + h * 0.45];
            outline_rect(r, b, t, color);
            let _ = r.fill_rect([cx - t * 0.6, b[3], cx + t * 0.6, b[3] + h * 0.3], color);
            h_line(r, cx - h * 0.5, cx + h * 0.5, b[3] + h * 0.3, t, color);
        }
        Icon::Clipboard => {
            let b = [cx - h * 0.7, cy - h * 0.85, cx + h * 0.7, cy + h * 0.9];
            outline_rect(r, b, t, color);
            let _ = r.fill_rect([cx - h * 0.3, b[1] - t * 0.6, cx + h * 0.3, b[1] + t * 1.4], color);
            h_line(r, b[0] + h * 0.25, b[2] - h * 0.25, cy - h * 0.2, t, color);
            h_line(r, b[0] + h * 0.25, b[2] - h * 0.25, cy + h * 0.15, t, color);
        }
        Icon::Camera => {
            let b = [cx - h, cy - h * 0.55, cx + h, cy + h * 0.75];
            outline_rect(r, b, t, color);
            let _ = r.fill_rect([cx - h * 0.3, b[1] - t * 1.2, cx + h * 0.1, b[1]], color);
            let lens = size * 0.34;
            fill_rounded(r, [cx - lens / 2.0, cy - lens / 2.0 + h * 0.1, cx + lens / 2.0, cy + lens / 2.0 + h * 0.1], lens / 2.0, color);
        }
        Icon::Watch => {
            draw_icon(r, Icon::Folder, cx, cy, size, color);
            let dot = size * 0.22;
            fill_rounded(r, [cx + h * 0.35, cy + h * 0.3, cx + h * 0.35 + dot, cy + h * 0.3 + dot], dot / 2.0, col(GREEN));
        }
        Icon::File => {
            let b = [cx - h * 0.65, cy - h * 0.95, cx + h * 0.65, cy + h * 0.95];
            outline_rect(r, b, t, color);
            let f = h * 0.4;
            let _ = r.fill_rect([b[2] - f, b[1], b[2], b[1] + t], color);
            let _ = r.fill_rect([b[2] - t, b[1], b[2], b[1] + f], color);
            h_line(r, b[0] + h * 0.25, b[2] - h * 0.25, cy - h * 0.1, t, color);
            h_line(r, b[0] + h * 0.25, b[2] - h * 0.25, cy + h * 0.25, t, color);
        }
        Icon::Folder => {
            let b = [cx - h, cy - h * 0.55, cx + h, cy + h * 0.8];
            outline_rect(r, b, t, color);
            let _ = r.fill_rect([b[0], b[1] - h * 0.3, b[0] + h * 0.8, b[1]], color);
            h_line(r, b[0], b[0] + h * 0.8, b[1] - h * 0.3, t, color);
            let _ = r.fill_rect([b[0] + h * 0.8, b[1] - h * 0.3, b[0] + h * 0.8 + t, b[1]], color);
        }
        Icon::Video => {
            // A camcorder body with its cone to the right (the cone as shrinking strips).
            let b = [cx - h, cy - h * 0.55, cx + h * 0.25, cy + h * 0.55];
            outline_rect(r, b, t, color);
            let steps = 5;
            for i in 0..steps {
                let f = i as f32 / steps as f32;
                let inset = (h * 0.45 * f).max(t);
                let x1 = b[2] + (h * 0.65) * f;
                let _ = r.fill_rect([x1, b[1] + inset, x1 + h * 0.18, b[3] - inset], color);
            }
        }
        Icon::Drive => {
            // An SD card: a tall body with the clipped corner at the top and the contact strips.
            let b = [cx - h * 0.62, cy - h * 0.95, cx + h * 0.62, cy + h * 0.95];
            outline_rect(r, b, t, color);
            let cut = h * 0.45;
            for i in 0..4 {
                let x = b[0] + cut * (i as f32 + 0.5) / 4.0;
                let _ = r.fill_rect([x, b[1] + t * 1.5, x + t, b[1] + h * 0.42], color);
            }
            h_line(r, b[0] + t, b[0] + cut, b[1] + h * 0.42, t, color);
        }
        Icon::Picture => {
            let b = [cx - h, cy - h * 0.7, cx + h, cy + h * 0.7];
            outline_rect(r, b, t, color);
            let sun = size * 0.16;
            fill_rounded(r, [b[0] + h * 0.3, b[1] + h * 0.25, b[0] + h * 0.3 + sun, b[1] + h * 0.25 + sun], sun / 2.0, color);
            h_line(r, b[0] + h * 0.2, cx, cy + h * 0.4, t, color);
            h_line(r, cx, b[2] - h * 0.2, cy + h * 0.1, t, color);
        }
    }
}
