//! Drawing the items (thumbnails, details, list), the toolbar and the overlays. Panels are in `panels.rs`.
//!
//! Rule of thumb for borrowing: anything that needs `&self` methods (the grid, the chrome) is worked out first, then
//! the renderer is borrowed and only fields are touched.

use crate::app::{App, Focus};
use crate::chrome::Btn;
use crate::gfx::{contains, line_h, outline, pal, rgb, wrap, Text};
use crate::input::TextInput;
use crate::model::{Entry, Kind};
use crate::state::ViewMode;
use nv_render::Renderer;

pub const TREE_ROW: f32 = 26.0;
pub const TREE_FOOT: f32 = 196.0;

pub fn px(base: f32, d: f32) -> i32 {
    (base * d).round() as i32
}

pub fn toggle_fullscreen(app: &mut App) {
    let fs = nv_win::toggle_fullscreen(app.hwnd);
    app.fullscreen_timers(fs);
    // The WM_SIZE caused by the style change arrives while we are busy: resize by hand.
    let (w, h) = nv_win::client_size(app.hwnd);
    app.size = (w, h);
    if let Some(r) = app.renderer.as_mut() {
        let _ = r.resize(w, h);
    }
    app.relayout();
    app.clamp_scroll();
    app.request_thumbs();
    // A frame of the new size right away, not at the next paint (see the viewer's toggle).
    app.draw();
    nv_win::invalidate(app.hwnd);
}

pub fn toggle_borderless(app: &mut App) {
    nv_win::toggle_borderless(app.hwnd);
    let (w, h) = nv_win::client_size(app.hwnd);
    app.size = (w, h);
    if let Some(r) = app.renderer.as_mut() {
        let _ = r.resize(w, h);
    }
    app.relayout();
    app.clamp_scroll();
    app.request_thumbs();
    app.draw();
    nv_win::invalidate(app.hwnd);
}

/// "3.2 MB" like Explorer.
pub fn fmt_bytes(n: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = n as f64;
    let mut u = 0;
    while v >= 1024.0 && u < UNITS.len() - 1 {
        v /= 1024.0;
        u += 1;
    }
    if u == 0 { format!("{n} B") } else if v >= 100.0 { format!("{v:.0} {}", UNITS[u]) } else { format!("{v:.1} {}", UNITS[u]) }
}

/// "2025-06-01 14:30" in local time.
pub fn fmt_date(secs: i64) -> String {
    let t = nv_core::batch::format_local(secs, nv_win::utc_offset_minutes());
    t[..16.min(t.len())].to_string()
}

/// Cut a path in the MIDDLE so its end stays readable: a row in a whole-computer search is a folder that matters
/// at its end, not "C:\Users\me\AppD...". Keeps the drive (or UNC share) and the last part(s):
/// "C:\…\holiday\day 2"; when even that does not fit: "…\day 2"; then the end of the last part: "…ay 2".
/// `measure` is the drawn width of a text in the caller's font. Pure (a closure instead of a font) so it is testable.
pub fn fit_path(text: &str, width: i32, measure: &mut dyn FnMut(&str) -> i32) -> String {
    if width <= 0 {
        return String::new();
    }
    if measure(text) <= width {
        return text.to_string();
    }
    // The head worth keeping: the drive ("C:\") or a UNC share ("\\server\share\"), nothing for a relative path.
    let head_len = if text.len() >= 3 && text.as_bytes()[1] == b':' && matches!(text.as_bytes()[2], b'\\' | b'/') {
        3
    } else if text.starts_with("\\\\") || text.starts_with("//") {
        let mut seen = 0;
        let mut end = 2;
        for (i, c) in text.char_indices().skip(2) {
            if c == '\\' || c == '/' {
                seen += 1;
                if seen == 2 {
                    end = i + 1;
                    break;
                }
            }
        }
        end
    } else {
        0
    };
    let head = &text[..head_len];
    let parts: Vec<&str> = text[head_len..].split(['\\', '/']).filter(|p| !p.is_empty()).collect();
    let Some(last) = parts.last().copied() else { return "…".to_string() };
    // With the head: as many of the last parts as fit.
    let mut tail = String::new();
    for p in parts.iter().rev() {
        let candidate = if tail.is_empty() { (*p).to_string() } else { format!("{p}\\{tail}") };
        if measure(&format!("{head}…\\{candidate}")) <= width {
            tail = candidate;
        } else {
            break;
        }
    }
    if !tail.is_empty() {
        return format!("{head}…\\{tail}");
    }
    // The head itself takes too much: leave it out.
    for p in parts.iter().rev() {
        let candidate = if tail.is_empty() { (*p).to_string() } else { format!("{p}\\{tail}") };
        if measure(&format!("…\\{candidate}")) <= width {
            tail = candidate;
        } else {
            break;
        }
    }
    if !tail.is_empty() {
        return format!("…\\{tail}");
    }
    // Not even the last part: its end, character by character (Thai and every other script too).
    let mut cut = String::new();
    for c in last.chars().rev() {
        let candidate: String = std::iter::once(c).chain(cut.chars()).collect();
        if measure(&format!("…{candidate}")) > width {
            break;
        }
        cut = candidate;
    }
    format!("…{cut}")
}

pub fn type_label(e: &Entry) -> String {
    match e.kind {
        Kind::Folder => nv_text::tr("Folder").into_owned(),
        _ if e.ext.is_empty() => nv_text::tr("File").into_owned(),
        _ => e.ext.to_uppercase(),
    }
}

// ---- details columns -------------------------------------------------------------------------------------------

/// Which column a click at window x on the details header means (the same layout the rows are drawn with).
pub fn header_hit(app: &App, x: f32) -> Option<crate::columns::Col> {
    crate::columns::hit(&app.columns_layout(), x)
}

// ---- a text box -------------------------------------------------------------------------------------------------

/// A single-line box: background, border, the text (or a dim placeholder), the selection and the caret.
#[allow(clippy::too_many_arguments)]
pub fn draw_box(r: &mut Renderer, text: &mut Text, rect: [f32; 4], s: &str, ti: Option<&TextInput>, placeholder: &str, font: i32, d: f32, error: bool) {
    let focused = ti.is_some();
    let edge = if error { pal::error() } else if focused { pal::accent() } else { pal::edge() };
    let _ = r.fill_rect(rect, rgb(pal::field(), 1.0));
    outline(r, rect, if focused { 2.0 * d.min(1.5) } else { 1.0 }, rgb(edge, 1.0));
    let pad = 8.0 * d;
    let inner = [rect[0] + 2.0, rect[1] + 2.0, rect[2] - 2.0, rect[3] - 2.0];
    let ty = rect[1] + (rect[3] - rect[1] - line_h(font)) / 2.0 + 1.0;
    let view_w = (rect[2] - rect[0]) - 2.0 * pad;
    r.set_clip(Some(inner));
    match ti {
        Some(ti) => {
            let prefix = |n: usize| -> String { ti.chars.iter().take(n).collect() };
            let caret_x = text.width(&prefix(ti.cursor), font) as f32;
            let shift = (caret_x - view_w + 2.0).max(0.0);
            let x0 = rect[0] + pad - shift;
            if let Some((a, b)) = ti.selection() {
                let (xa, xb) = (text.width(&prefix(a), font) as f32, text.width(&prefix(b), font) as f32);
                let _ = r.fill_rect([x0 + xa, ty, x0 + xb, ty + line_h(font)], rgb(pal::accent(), 0.55));
            }
            text.draw(r, s, font, x0, ty, rgb(pal::text(), 1.0));
            let _ = r.fill_rect([x0 + caret_x, ty + 1.0, x0 + caret_x + (1.5 * d).max(1.0), ty + line_h(font) - 1.0], rgb(pal::text(), 1.0));
        }
        None => {
            if s.is_empty() {
                // A narrow box cuts the placeholder with an ellipsis instead of running over the border.
                let fitted = text.fit(placeholder, font, view_w as i32);
                text.draw(r, &fitted, font, rect[0] + pad, ty, rgb(pal::dim(), 1.0));
            } else {
                let fitted = text.fit(s, font, view_w as i32);
                text.draw(r, &fitted, font, rect[0] + pad, ty, rgb(pal::text(), 1.0));
            }
        }
    }
    r.set_clip(None);
}

/// Folder glyph: a tab and a body, drawn in a box.
pub fn draw_folder(r: &mut Renderer, b: [f32; 4], alpha: f32) {
    let (w, h) = (b[2] - b[0], b[3] - b[1]);
    let s = w.min(h) * 0.62;
    let (cx, cy) = ((b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0);
    let (x0, y0) = (cx - s / 2.0, cy - s * 0.36);
    let c = rgb(pal::folder(), alpha);
    let _ = r.fill_rect([x0, y0, x0 + s * 0.42, y0 + s * 0.14], rgb(0xC99A33, alpha));
    let _ = r.fill_rect([x0, y0 + s * 0.1, x0 + s, y0 + s * 0.72], c);
    let _ = r.fill_rect([x0, y0 + s * 0.22, x0 + s, y0 + s * 0.72], rgb(0xF2C75E, alpha));
}

/// A folder with the first picture inside it peeking out of the front, like Explorer's folder previews.
pub fn draw_folder_cover(r: &mut Renderer, b: [f32; 4], id: u64, tw: u32, th: u32) {
    let (w, h) = (b[2] - b[0], b[3] - b[1]);
    let s = w.min(h) * 0.86;
    let (cx, cy) = ((b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0);
    let (x0, y0) = (cx - s / 2.0, cy - s * 0.42);
    let _ = r.fill_rect([x0, y0, x0 + s * 0.4, y0 + s * 0.12], rgb(0xC99A33, 1.0));
    let _ = r.fill_rect([x0, y0 + s * 0.08, x0 + s, y0 + s * 0.8], rgb(0xC99A33, 1.0));
    // The picture, fitted into the back of the folder.
    let area = [x0 + s * 0.09, y0 + s * 0.15, x0 + s * 0.91, y0 + s * 0.66];
    let (aw, ah) = (area[2] - area[0], area[3] - area[1]);
    let k = (aw / tw as f32).min(ah / th as f32);
    let (pw, ph) = ((tw as f32 * k).round(), (th as f32 * k).round());
    let (px, py) = ((area[0] + (aw - pw) / 2.0).round(), (area[1] + (ah - ph) / 2.0).round());
    let _ = r.fill_rect([px - 2.0, py - 2.0, px + pw + 2.0, py + ph + 2.0], rgb(0xFFFFFF, 0.9));
    let _ = r.draw_thumb(id, [px, py, px + pw, py + ph]);
    // The front of the folder over the lower part of the picture.
    let _ = r.fill_rect([x0, y0 + s * 0.36, x0 + s, y0 + s * 0.8], rgb(0xF2C75E, 0.97));
}

/// A picture-less file: a card with its extension. A file whose thumbnail could not be made gets the error colours
/// (the warning sign is drawn over it by `draw_warning_badge`).
pub fn draw_card(r: &mut Renderer, text: &mut Text, b: [f32; 4], ext: &str, failed: bool, d: f32) {
    let (w, h) = (b[2] - b[0], b[3] - b[1]);
    let (cw, ch) = (w.min(h) * 0.56, w.min(h) * 0.7);
    let (cx, cy) = ((b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0);
    let card = [cx - cw / 2.0, cy - ch / 2.0, cx + cw / 2.0, cy + ch / 2.0];
    let _ = r.fill_rect(card, rgb(if failed { pal::panel() } else { pal::tile() }, 1.0));
    outline(r, card, 1.0, rgb(if failed { pal::error() } else { pal::edge() }, 1.0));
    let label = if ext.is_empty() { "?".to_string() } else { ext.to_uppercase() };
    let size = (cw * 0.28).clamp(9.0 * d, 20.0 * d) as i32;
    let label = text.fit(&label, size, (cw - 6.0) as i32);
    text.draw_centered(r, &label, size, cx, cy - line_h(size) / 2.0, rgb(if failed { pal::error() } else { pal::dim() }, 1.0));
}

/// A warning sign in the corner of a tile whose thumbnail could not be made (a broken or empty file).
fn draw_warning_badge(r: &mut Renderer, text: &mut Text, b: [f32; 4], d: f32) {
    let big = (b[2] - b[0]) >= 48.0 * d;
    let size = px(if big { 13.0 } else { 9.0 }, d);
    let label = "\u{26A0}";
    let w = text.width(label, size) as f32 + if big { 8.0 } else { 5.0 } * d;
    let h = line_h(size) + if big { 2.0 } else { 0.0 } * d;
    let (x, y) = (b[2] - w - 3.0 * d, b[1] + 3.0 * d);
    let _ = r.fill_rect([x, y, x + w, y + h], rgb(pal::error(), 0.95));
    text.draw(r, label, size, x + if big { 4.0 } else { 2.5 } * d, y + if big { 1.0 } else { 0.0 } * d, rgb(0xFFFFFF, 1.0));
}

impl App {
    pub fn draw(&mut self) {
        self.recover_device(); // a loss noticed since the last frame gets its new device here
        if self.renderer.is_none() {
            return;
        }
        self.upload_staged();
        self.sync_menubar_inset();
        let g = self.grid();
        let scroll = g.clamp(self.scroll);
        let hover = {
            let (x, y) = self.last_mouse;
            if self.chrome.over_panel(x as f32, y as f32) { None } else { g.hit(x as f32, y as f32, scroll) }
        };
        let d = self.dpi;
        let (w, h) = (self.size.0 as f32, self.size.1 as f32);
        {
            let Some(r) = self.renderer.as_mut() else { return };
            if !r.begin(rgb(pal::bg(), 1.0)) {
                return;
            }
        }
        self.text.begin_frame();
        self.draw_items(&g, scroll, hover);
        self.draw_rubber();
        self.draw_scrollbar();
        self.draw_status(&g);
        self.draw_left();
        self.draw_right();
        self.draw_toolbar();
        self.draw_overlays(w, h, d);
        self.draw_pick(w, h, d);
        self.draw_drag_label(w, h, d);
        self.draw_tip(w, h, d);
        if let Some(r) = self.renderer.as_mut() {
            crate::gfx::draw_menubar(r, &mut self.text, &mut self.menubar, w, d);
            self.text.end_frame(r);
            let _ = r.end();
        }
        if self.timing.first_frame_ms.is_none() {
            self.timing.first_frame_ms = Some(self.ms_since_start());
            // Tell the idle loop: the benchmark report may be due.
            (self.wake)();
        }
        if self.test_mode {
            // The scripts read what is on the screen from the title.
            self.update_title();
        }
    }

    fn draw_items(&mut self, g: &crate::grid::Grid, scroll: f32, hover: Option<usize>) {
        let d = self.dpi;
        let mode = self.mode;
        let label_h = self.label_h();
        let cell = self.cell_px();
        let area = self.chrome.area;
        let lay = self.columns_layout();
        let cursor = self.sel.cursor;
        let drag_target = self.drag.as_ref().and_then(|dr| dr.target.clone());
        let Some(r) = self.renderer.as_mut() else { return };
        // Items never draw into the details header strip or under docked panels.
        let top = area[1] + if mode == ViewMode::Details { 28.0 * d } else { 0.0 };
        r.set_clip(Some([area[0], top, area[2], area[3]]));
        let name_px = px(13.0, d);
        // Group view: a header strip above every group (name, how many, a line).
        if g.has_groups() {
            let head_px = px(14.0, d);
            for b in g.visible_bands(scroll) {
                let hr = g.header_rect(b, scroll);
                if hr[3] < top || hr[1] > area[3] {
                    continue;
                }
                let Some(span) = self.listing.groups.get(b) else { continue };
                let hovered = hover.is_none() && {
                    let (mx, my) = self.last_mouse;
                    contains(hr, mx as f32, my as f32)
                };
                if hovered {
                    let _ = r.fill_rect(hr, rgb(pal::hover(), 0.6));
                }
                let ty = hr[1] + (hr[3] - hr[1] - line_h(head_px)) / 2.0 - 1.0 * d;
                self.text.draw_tr(r, &span.label, head_px, hr[0] + 6.0 * d, ty, rgb(pal::text(), 1.0));
                let lw = self.text.width(&nv_text::tr(&span.label), head_px) as f32;
                self.text.draw(r, &span.count.to_string(), name_px, hr[0] + 6.0 * d + lw + 10.0 * d, ty + 1.0 * d, rgb(pal::dim(), 1.0));
                let _ = r.fill_rect([hr[0], hr[3] - 2.0 * d, hr[2], hr[3] - 1.0 * d], rgb(pal::accent(), 0.55));
            }
        }
        for i in g.visible(scroll) {
            let e = &self.listing.all[self.listing.view[i]];
            let rc = g.rect(i, scroll);
            if rc[3] < top || rc[1] > area[3] {
                continue;
            }
            let selected = self.sel.ids.contains(&e.id);
            let failed = self.thumb_failed.contains_key(&e.id);
            let missing = self.listing.missing_of(&e.path);
            let hovered = hover == Some(i);
            let is_drop = e.is_dir() && drag_target.as_ref().map(|t| crate::app::same_dir(t, &e.path)).unwrap_or(false);
            let bg = if is_drop {
                rgb(pal::accent(), 0.55)
            } else if selected {
                rgb(pal::accent(), 0.30)
            } else if hovered {
                rgb(pal::hover(), 1.0)
            } else if mode == ViewMode::Details && i % 2 == 1 {
                rgb(nv_text::skin::mix(pal::bg(), pal::hover(), 0.5), 1.0)
            } else if mode == ViewMode::Thumbs {
                rgb(pal::tile(), 1.0)
            } else {
                rgb(pal::bg(), 0.0)
            };
            let _ = r.fill_rect(rc, bg);
            match mode {
                ViewMode::Thumbs => {
                    let b = [rc[0], rc[1], rc[2], rc[1] + cell];
                    draw_visual(r, &mut self.text, e, b, 8.0 * d, failed, d);
                    if let Some(m) = self.listing.ratings.get(&e.id).filter(|m| !m.is_empty()) {
                        crate::rating::draw_badge(r, &mut self.text, b, *m, d);
                    }
                    if missing {
                        draw_missing_badge(r, &mut self.text, b, d);
                    }
                    if let Some(n) = self.listing.sequence_len(e.id) {
                        let badge = format!("▶ {n}");
                        let bw = self.text.width(&badge, px(12.0, d)) as f32 + 12.0 * d;
                        let bx = [b[2] - bw - 6.0 * d, b[1] + 6.0 * d, b[2] - 6.0 * d, b[1] + 6.0 * d + line_h(px(12.0, d)) + 4.0 * d];
                        let _ = r.fill_rect(bx, rgb(0x000000, 0.72));
                        self.text.draw(r, &badge, px(12.0, d), bx[0] + 6.0 * d, bx[1] + 2.0 * d, rgb(0xFFFFFF, 1.0));
                    }
                    if label_h > 0.0 {
                        let name = self.text.fit(&e.name, name_px, (rc[2] - rc[0] - 12.0 * d) as i32);
                        let c = if missing { pal::error() } else if selected { 0xFFFFFF } else { pal::text() };
                        self.text.draw(r, &name, name_px, rc[0] + 6.0 * d, rc[1] + cell + 3.0 * d, rgb(c, 1.0));
                        // Where the hit is, dim under the name (the details view has a Folder column for it).
                        if self.listing.is_search() {
                            let small = px(11.0, d);
                            let folder = self.listing.folder_text(e);
                            let mut measure = |s: &str| self.text.width(s, small) as i32;
                            let shown = fit_path(&folder, (rc[2] - rc[0] - 12.0 * d) as i32, &mut measure);
                            self.text.draw(r, &shown, small, rc[0] + 6.0 * d, rc[1] + cell + 3.0 * d + line_h(name_px) + 2.0 * d, rgb(pal::dim(), 0.9));
                        }
                    }
                }
                ViewMode::Details => {
                    use crate::columns::{Col, TEXT_PAD};
                    // The icon, the name and every cell sit on one centre line of the row.
                    let mid = rc[1] + (rc[3] - rc[1]) / 2.0;
                    let icon = [rc[0] + 10.0 * d, mid - 12.0 * d, rc[0] + 34.0 * d, mid + 12.0 * d];
                    draw_visual(r, &mut self.text, e, icon, 0.0, failed, d);
                    let ty = mid - line_h(name_px) / 2.0;
                    // Every column the layout kept, cut to its width (a long Thai or German text too).
                    for &(col, x0, x1) in &lay {
                        let text = crate::facts_ui::column_text(&self.listing, e, col);
                        // Not read yet while the reader is on this folder: a faint "…" says so (never a guess);
                        // once it was read and nothing is known the cell stays empty.
                        let waiting = text.is_empty() && col.needs_facts() && !e.is_dir() && self.facts.running() && !self.listing.facts.contains_key(&e.id);
                        if text.is_empty() && !waiting {
                            continue;
                        }
                        let (text, colour) = if waiting {
                            ("…".to_string(), rgb(pal::dim(), 0.45))
                        } else {
                            let colour = if col == Col::Name {
                                rgb(if missing { pal::error() } else { pal::text() }, 1.0)
                            } else if missing && col == Col::Modified {
                                // A collection entry's date is not read on open: a missing one says so where the date would be.
                                rgb(pal::error(), 1.0)
                            } else {
                                rgb(pal::dim(), 1.0)
                            };
                            (text, colour)
                        };
                        let limit = (x1 - x0 - 2.0 * TEXT_PAD * d) as i32;
                        // A folder path is cut in the middle (its end is what tells one folder from another).
                        let shown = if col == Col::Folder {
                            let mut measure = |s: &str| self.text.width(s, name_px) as i32;
                            fit_path(&text, limit, &mut measure)
                        } else {
                            self.text.fit(&text, name_px, limit)
                        };
                        // The waiting "…" goes through the same placement as the value, so it stands where it will.
                        draw_cell(r, &mut self.text, col, &shown, name_px, x0, x1, ty, colour, d);
                    }
                }
                ViewMode::List => {
                    // The same left indent as the details view: the icon at 10, the name where its Name column starts.
                    let mid = rc[1] + (rc[3] - rc[1]) / 2.0;
                    let icon = [rc[0] + 10.0 * d, mid - 12.0 * d, rc[0] + 34.0 * d, mid + 12.0 * d];
                    draw_visual(r, &mut self.text, e, icon, 0.0, failed, d);
                    let ty = mid - line_h(name_px) / 2.0;
                    let name = self.text.fit(&e.name, name_px, (rc[2] - rc[0] - 60.0 * d) as i32);
                    self.text.draw(r, &name, name_px, rc[0] + 52.0 * d, ty, rgb(if missing { pal::error() } else { pal::text() }, 1.0));
                }
            }
            if is_drop {
                outline(r, rc, (2.0 * d).max(1.0), rgb(0x7DB4FF, 1.0));
            } else if selected {
                outline(r, rc, (2.0 * d).max(1.0), rgb(pal::accent(), 1.0));
            } else if cursor == Some(i) {
                outline(r, rc, 1.0, rgb(0xB8C4D8, 0.8));
            }
        }
        r.set_clip(None);
        // The details header stays on top.
        if mode == ViewMode::Details {
            let hb = [area[0], area[1], area[2], area[1] + 28.0 * d];
            let _ = r.fill_rect(hb, rgb(pal::panel(), 1.0));
            let _ = r.fill_rect([hb[0], hb[3] - 1.0, hb[2], hb[3]], rgb(pal::edge(), 1.0));
            let ty = hb[1] + (hb[3] - hb[1] - line_h(name_px)) / 2.0;
            let dim = rgb(pal::text(), 0.85);
            // Translated before the draw calls, so the column headers follow the language like every other label; a
            // header wider than its column (German, Thai) is cut with an ellipsis like every other text.
            for &(col, x0, x1) in &lay {
                let arrow = if self.listing.sort_arrow_on(col) {
                    if self.listing.order.descending { " ▼" } else { " ▲" }
                } else {
                    ""
                };
                let label = format!("{}{}", nv_text::tr(col.label()), arrow);
                let shown = self.text.fit(&label, name_px, (x1 - x0 - 2.0 * crate::columns::TEXT_PAD * d) as i32);
                if col.right() {
                    self.text.draw_right(r, &shown, name_px, x1 - crate::columns::TEXT_PAD * d, ty, dim);
                } else {
                    self.text.draw(r, &shown, name_px, x0 + crate::columns::TEXT_PAD * d, ty, dim);
                }
            }
        }
        if self.listing.len() == 0 && self.loading.is_none() {
            let msg = if self.search.running {
                "Searching…"
            } else if self.listing.is_search() && self.search.stopped {
                // Esc before anything was found: not the same as "nothing matches".
                "Stopped before anything was found"
            } else if !self.listing.search.is_empty() || self.listing.is_search() || !self.search.criteria.is_empty() {
                "Nothing matches the search"
            } else {
                "This folder has nothing to show"
            };
            let cx = (area[0] + area[2]) / 2.0;
            self.text.draw_centered_tr(r, msg, px(16.0, d), cx, area[1] + 80.0 * d, rgb(pal::dim(), 1.0));
        }
    }

    fn draw_scrollbar(&mut self) {
        let Some((track, thumb)) = self.scrollbar() else { return };
        let (mx, my) = (self.last_mouse.0 as f32, self.last_mouse.1 as f32);
        let hot = self.sb_drag.is_some() || contains(thumb, mx, my);
        let Some(r) = self.renderer.as_mut() else { return };
        let _ = r.fill_rect(track, rgb(0xFFFFFF, 0.05));
        let _ = r.fill_rect(thumb, rgb(0xFFFFFF, if hot { 0.55 } else { 0.28 }));
    }

    fn draw_rubber(&mut self) {
        let Some(rb) = &self.rubber else { return };
        let (sx, sy, nx, ny) = (rb.start.0, rb.start.1 - (self.scroll - rb.scroll0), rb.now.0, rb.now.1);
        let rect = [sx.min(nx), sy.min(ny), sx.max(nx), sy.max(ny)];
        let d = self.dpi;
        let Some(r) = self.renderer.as_mut() else { return };
        let _ = r.fill_rect(rect, rgb(pal::accent(), 0.15));
        outline(r, rect, (1.5 * d).max(1.0), rgb(0x7DB4FF, 0.95));
    }

    /// A status line at the bottom edge of the items: counts, the selection, the size of what is selected.
    fn draw_status(&mut self, g: &crate::grid::Grid) {
        let d = self.dpi;
        let n = self.listing.len();
        let sel: Vec<&Entry> = self.sel.entries(&self.listing);
        let picked = self.sel.count(&self.listing);
        // A search says where it is first (it may still be walking), then the usual counts.
        let mut s = String::new();
        if let Some(line) = self.search.status() {
            s.push_str(&line);
            s.push_str("  ·  ");
        }
        // One item is said as one ("1 item", not "1 items"); Thai has no plural, its line is the same for both.
        s.push_str(&nv_text::tf(if n == 1 { "gallery.one_item" } else { "gallery.items" }, &[&n]));
        // The details are read in the background: say how far it is, and nothing once it is done.
        if self.facts.running() {
            s = format!("{}  ·  {s}", nv_text::tf("Reading details… {0} / {1}", &[&self.facts.read, &self.facts.total]));
        }
        if picked > 0 {
            let bytes: u64 = sel.iter().map(|e| e.size).sum();
            s += &format!("  ·  {}", nv_text::tf("gallery.selected", &[&picked, &fmt_bytes(bytes)]));
        }
        // How long the visible thumbnails took is a developer read-out: only the tests ask for it, and a search
        // listing has no folder of its own to time.
        if let Some(ms) = self.timing.visible_ready_ms.filter(|_| !self.listing.is_search() && std::env::var_os("NUGALLERY_TEST").is_some()) {
            s += &format!("  ·  {}", nv_text::tf("gallery.thumbs_ms", &[&self.timing.visible_count, &format!("{ms:.0}")]));
        }
        if self.listing.order.shuffle.is_some() {
            s += &format!("  ·  {}", nv_text::t("gallery.shuffled"));
        } else {
            let dir = if self.listing.order.descending { "↓" } else { "↑" };
            let by = nv_text::tr(self.listing.sort_label()).to_lowercase();
            s += &format!("  ·  {}", nv_text::tf("gallery.sorted_by", &[&by, &dir]));
        }
        if self.listing.show != crate::model::Show::Media {
            s += &format!("  ·  {}", nv_text::tr(self.listing.show.label()));
        }
        if self.listing.rating_filter != nv_core::xmp::Filter::All {
            s += &format!("  ·  {}", nv_text::tr(&self.listing.rating_filter.label()));
        }
        if !self.listing.missing.is_empty() {
            s += &format!("  ·  {} missing", self.listing.missing.len());
        }
        if let Some(m) = self.sel.cursor.and_then(|c| self.listing.get(c)).and_then(|e| self.listing.ratings.get(&e.id)).filter(|m| !m.is_empty()) {
            s += &format!("  ·  {}", nv_text::tr(&m.describe()));
        }
        // The criteria in force, with an ✕ at the end to clear them.
        let has_criteria = !self.search.criteria.is_empty();
        if has_criteria {
            s += &format!("  ·  {}", self.search.criteria.describe_at(nv_win::utc_offset_minutes()));
        }
        let font = px(12.0, d);
        let area = g.area;
        let mark = " ✕";
        let w = self.text.width(&s, font) as f32 + if has_criteria { self.text.width(mark, font) as f32 } else { 0.0 } + 16.0 * d;
        let h = line_h(font) + 6.0 * d;
        let x = area[0] + 10.0 * d;
        let y = area[3] - h - 8.0 * d;
        self.criteria_chip = has_criteria.then(|| {
            let left = x + 8.0 * d + self.text.width(&s, font) as f32;
            [left, y, left + self.text.width(mark, font) as f32, y + h]
        });
        let Some(r) = self.renderer.as_mut() else { return };
        let _ = r.fill_rect([x, y, x + w, y + h], rgb(pal::overlay(), 0.95));
        self.text.draw(r, &s, font, x + 8.0 * d, y + 3.0 * d, rgb(pal::text(), 0.95));
        if has_criteria {
            let left = x + 8.0 * d + self.text.width(&s, font) as f32;
            self.text.draw(r, mark, font, left, y + 3.0 * d, rgb(pal::accent(), 1.0));
        }
    }

    fn draw_toolbar(&mut self) {
        let Some(top) = self.chrome.top else { return };
        let d = self.dpi;
        let (mx, my) = (self.last_mouse.0 as f32, self.last_mouse.1 as f32);
        let font = px(15.0, d);
        let small = px(13.0, d);
        let buttons = self.chrome.buttons.clone();
        let (path_box, search_box) = (self.chrome.path_box, self.chrome.search_box);
        let mode = self.mode;
        let can_back = !self.back.is_empty();
        let can_fwd = !self.forward.is_empty();
        let pin = self.panels.pin_top;
        let key_label = nv_text::tr(self.listing.sort_label()).into_owned();
        let show_label = if self.listing.show == crate::model::Show::Media && self.search.criteria.is_empty() { nv_text::tr("Show").into_owned() } else { format!("{} •", nv_text::tr("Show")) };
        let path_text = self.display_dir().display().to_string();
        let search_text = self.listing.search.clone();
        let search_placeholder = nv_text::tr(self.search.scope.placeholder()).into_owned();
        let scope_label = format!("{} ▾", nv_text::tr(self.search.scope.short()));
        let scope_on = self.search.scope != crate::search::Scope::Folder || !self.search.criteria.is_empty();
        let Some(r) = self.renderer.as_mut() else { return };
        let _ = r.fill_rect(top, rgb(pal::panel(), 1.0));
        let _ = r.fill_rect([top[0], top[3] - 1.0, top[2], top[3]], rgb(pal::edge(), 1.0));
        for (b, rc) in &buttons {
            if matches!(b, Btn::PinLeft | Btn::PinRight) {
                continue;
            }
            let hot = contains(*rc, mx, my);
            let on = match b {
                Btn::ViewThumbs => mode == ViewMode::Thumbs,
                Btn::ViewDetails => mode == ViewMode::Details,
                Btn::ViewList => mode == ViewMode::List,
                Btn::PinTop => pin,
                Btn::Scope => scope_on,
                _ => false,
            };
            let dead = (*b == Btn::Back && !can_back) || (*b == Btn::Forward && !can_fwd);
            let bg = if on { rgb(pal::accent(), 1.0) } else if hot && !dead { rgb(pal::hover(), 1.0) } else { rgb(pal::tile(), 1.0) };
            let _ = r.fill_rect(*rc, bg);
            let label = match b {
                Btn::Prev => "◀".to_string(),
                Btn::Next => "▶".to_string(),
                Btn::Back => "←".to_string(),
                Btn::Forward => "→".to_string(),
                Btn::Up => "↑".to_string(),
                Btn::Sort => format!("{key_label} ▾"),
                Btn::Show => format!("{show_label} ▾"),
                Btn::Scope => scope_label.clone(),
                // The three view buttons are drawn from rectangles: the font has no ▦ / ☰ / ≣.
                Btn::ViewThumbs | Btn::ViewDetails | Btn::ViewList => String::new(),
                Btn::Tools => format!("{} ▾", nv_text::tr("Tools")),
                Btn::PinTop => nv_text::tr("Pin").into_owned(),
                _ => String::new(),
            };
            let f = if matches!(b, Btn::Sort | Btn::Show | Btn::Tools | Btn::Scope | Btn::PinTop) { small } else { font };
            let c = if dead { rgb(pal::dim(), 0.5) } else if on { rgb(nv_text::skin::current().on_accent(), 1.0) } else { rgb(pal::text(), 1.0) };
            if matches!(b, Btn::ViewThumbs | Btn::ViewDetails | Btn::ViewList) {
                draw_view_icon(r, *b, *rc, c, d);
            } else {
                self.text.draw_centered(r, &label, f, (rc[0] + rc[2]) / 2.0, rc[1] + (rc[3] - rc[1] - line_h(f)) / 2.0, c);
            }
        }
        let path_focus = self.active.as_ref().filter(|a| a.focus == Focus::Path);
        let search_focus = self.active.as_ref().filter(|a| a.focus == Focus::Search);
        let p_text = path_focus.map(|a| a.ti.text()).unwrap_or(path_text);
        draw_box(r, &mut self.text, path_box, &p_text, path_focus.map(|a| &a.ti), "", font, d, path_focus.map(|a| a.error.is_some()).unwrap_or(false));
        let s_text = search_focus.map(|a| a.ti.text()).unwrap_or(search_text);
        draw_box(r, &mut self.text, search_box, &s_text, search_focus.map(|a| &a.ti), &search_placeholder, font, d, false);
    }

    /// Rename box, toasts, progress, help.
    fn draw_overlays(&mut self, w: f32, h: f32, d: f32) {
        if self.help {
            return self.draw_help(w, h, d);
        }
        let font = px(15.0, d);
        let small = px(13.0, d);
        let rename = self.active.as_ref().filter(|a| matches!(a.focus, Focus::Rename(_) | Focus::NewFolder(_) | Focus::Collection(_))).map(|a| {
            let title = match &a.focus {
                Focus::NewFolder(_) => "New folder — Enter creates it, Esc cancels",
                Focus::Collection(Some(_)) => "Rename collection — Enter applies, Esc cancels",
                Focus::Collection(None) => "Collection name — Enter adds the selection (a new name makes a new collection), Esc cancels",
                _ => "Rename — Enter applies, Esc cancels",
            };
            (a.ti.clone(), a.error.clone(), title)
        });
        let toast = self.toast.as_ref().map(|(t, _)| t.clone());
        let job = self.job.as_ref().map(|j| nv_text::tf("gallery.job", &[&j.label, &self.job_text]));
        let Some(r) = self.renderer.as_mut() else { return };
        if let Some((ti, err, title)) = rename {
            let bw = (w * 0.42).clamp(320.0 * d, 760.0 * d);
            let bh = 38.0 * d;
            let x = (w - bw) / 2.0;
            let y = h * 0.36;
            let _ = r.fill_rect([x - 12.0 * d, y - 36.0 * d, x + bw + 12.0 * d, y + bh + 14.0 * d + if err.is_some() { 24.0 * d } else { 0.0 }], rgb(pal::overlay(), 0.97));
            outline(r, [x - 12.0 * d, y - 36.0 * d, x + bw + 12.0 * d, y + bh + 14.0 * d + if err.is_some() { 24.0 * d } else { 0.0 }], 1.0, rgb(pal::edge(), 1.0));
            self.text.draw_tr(r, title, small, x, y - 28.0 * d, rgb(pal::dim(), 1.0));
            draw_box(r, &mut self.text, [x, y, x + bw, y + bh], &ti.text(), Some(&ti), "", font, d, err.is_some());
            if let Some(e) = err {
                self.text.draw(r, &e, small, x, y + bh + 8.0 * d, rgb(pal::error(), 1.0));
            }
        }
        if let Some(j) = job {
            let tw = self.text.width(&j, small) as f32 + 24.0 * d;
            let bh = line_h(small) + 12.0 * d;
            let x = (w - tw) / 2.0;
            let y = h - bh - 56.0 * d;
            let _ = r.fill_rect([x, y, x + tw, y + bh], rgb(pal::overlay(), 0.97));
            outline(r, [x, y, x + tw, y + bh], 1.0, rgb(pal::accent(), 0.9));
            self.text.draw(r, &j, small, x + 12.0 * d, y + 6.0 * d, rgb(pal::text(), 1.0));
        }
        if let Some(t) = toast {
            let t = self.text.fit(&t, small, (w * 0.7) as i32);
            let tw = self.text.width(&t, small) as f32 + 24.0 * d;
            let bh = line_h(small) + 12.0 * d;
            let (x, y) = (14.0 * d + self.chrome.area[0], h - bh - 44.0 * d);
            let _ = r.fill_rect([x, y, x + tw, y + bh], rgb(pal::overlay(), 0.97));
            outline(r, [x, y, x + tw, y + bh], 1.0, rgb(pal::edge(), 1.0));
            self.text.draw(r, &t, small, x + 12.0 * d, y + 6.0 * d, rgb(pal::text(), 1.0));
        }
    }

    /// The help page (F1): an opaque page with the keys in a table by topic; C shows the credits and their links.
    fn draw_help(&mut self, w: f32, h: f32, d: f32) {
        let font = px(14.0, d);
        let small = px(13.0, d);
        let lh = line_h(font);
        let slh = line_h(small);
        let pad = 26.0 * d;
        let title = format!("NuGallery {} — {}", env!("CARGO_PKG_VERSION"), nv_text::tr("keys and mouse"));
        self.help_links.clear();
        // Everything is measured before the renderer is borrowed.
        let groups: Vec<(String, Vec<(String, String)>)> = HELP_GROUPS
            .iter()
            .map(|g| (nv_text::tr(g.0).into_owned(), g.1.iter().map(|row| (row.0.to_string(), nv_text::tr(row.1).into_owned())).collect()))
            .collect();
        let key_w = groups.iter().flat_map(|(_, rows)| rows.iter()).map(|(k, _)| self.text.width(k, small)).max().unwrap_or(0) as f32;
        let credits: Option<(Vec<String>, Vec<Option<String>>)> = self.help_credits.then(|| {
            let lines = nv_core::about::credit_lines();
            let links = lines.iter().map(|l| nv_core::about::link_of(l)).collect();
            (lines, links)
        });
        let footer = if self.help_credits {
            nv_text::tr("C: back to the keys").into_owned()
        } else {
            format!("{}  ·  {}", nv_text::tf("about.made_by", &[&nv_core::about::STUDIO]), nv_text::tr("C: credits, licences and links"))
        };
        let Some(r) = self.renderer.as_mut() else { return };
        // Opaque: the tiles behind never show through the text.
        let _ = r.fill_rect([0.0, 0.0, w, h], rgb(pal::overlay(), 1.0));
        let mut y = pad;
        self.text.draw(r, &title, font, pad, y, rgb(pal::text(), 1.0));
        y += lh + 10.0 * d;
        match credits {
            Some((lines, links)) => {
                for (line, link) in lines.iter().zip(links) {
                    if line.is_empty() {
                        y += slh * 0.5;
                        continue;
                    }
                    let lw = self.text.width(line, small) as f32;
                    let x = ((w - lw) / 2.0).max(pad);
                    let c = if link.is_some() { rgb(pal::accent(), 1.0) } else { rgb(pal::text(), 1.0) };
                    self.text.draw(r, line, small, x, y, c);
                    if let Some(u) = link {
                        let _ = r.fill_rect([x, y + slh - 3.0 * d, x + lw, y + slh - 2.0 * d], rgb(pal::accent(), 0.8));
                        self.help_links.push(([x, y, x + lw, y + slh], u));
                    }
                    y += slh;
                }
            }
            None => {
                let desc_x = pad + key_w + 24.0 * d;
                let desc_w = (w - pad - desc_x).max(120.0 * d) as i32;
                for (head, rows) in &groups {
                    self.text.draw(r, head, small, pad, y, rgb(pal::accent(), 1.0));
                    y += slh;
                    for (k, what) in rows {
                        self.text.draw(r, k, small, pad + 6.0 * d, y, rgb(pal::text(), 1.0));
                        // A long line (Thai is often wider than English) folds under itself instead of running off the page.
                        for (n, line) in wrap(what, small, desc_w).into_iter().enumerate() {
                            self.text.draw(r, &line, small, if n == 0 { desc_x } else { desc_x + 12.0 * d }, y, rgb(pal::dim(), 1.0));
                            if n > 0 {
                                y += slh;
                            }
                        }
                        y += slh;
                    }
                    y += 4.0 * d;
                }
            }
        }
        let fy = (h - pad - slh).max(y + 8.0 * d);
        self.text.draw(r, &footer, small, pad, fy, rgb(pal::dim(), 1.0));
    }
}

/// One cell of a details row (or of its header): a name from the left, a number against the right edge, and a
/// value with an alignment point (a dimension's "×", the dot of an fps or a length) whose point sits at the same x
/// in every row. The point is `Col::point_at` logical pixels into the column's text room.
fn draw_cell(r: &mut Renderer, text: &mut Text, col: crate::columns::Col, s: &str, font: i32, x0: f32, x1: f32, y: f32, color: [f32; 4], d: f32) {
    use crate::columns::{Align, TEXT_PAD};
    let pad = TEXT_PAD * d;
    match col.align() {
        Align::Left => {
            text.draw(r, s, font, x0 + pad, y, color);
        }
        Align::Right => text.draw_right(r, s, font, x1 - pad, y, color),
        Align::Point => {
            let at = x0 + pad + col.point_at() * d;
            let (before, point, after) = col.at_point(s);
            text.draw_right(r, before, font, at, y, color);
            let point_w = text.draw(r, point, font, at, y, color);
            text.draw(r, after, font, at + point_w, y, color);
        }
    }
}

/// The icon of a view button, drawn from rectangles (the font has no ▦ and no tidy ☰ / ≣): four tiles for
/// thumbnails, rows with a square for details, whole plain rows for a list. All three live in the same 12 x 12
/// square at the centre of their button, on whole pixels (a half-pixel edge is a blurred one at 125 % and 150 %).
fn draw_view_icon(r: &mut Renderer, b: Btn, rc: [f32; 4], color: [f32; 4], d: f32) {
    let (cx, cy) = ((rc[0] + rc[2]) / 2.0, (rc[1] + rc[3]) / 2.0);
    let s = (12.0 * d).round() as i32;
    let (x0, y0) = ((cx - s as f32 / 2.0).round() as i32, (cy - s as f32 / 2.0).round() as i32);
    let mut cell = |x: i32, y: i32, w: i32, h: i32| {
        let _ = r.fill_rect([(x0 + x) as f32, (y0 + y) as f32, (x0 + x + w) as f32, (y0 + y + h) as f32], color);
    };
    let lh = (s as f32 / 6.0).round() as i32;
    match b {
        Btn::ViewThumbs => {
            let t = (s * 5 + 6) / 12; // a tile is 5 of the 12, rounded to a whole pixel
            let gap = s - 2 * t;
            for (i, j) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                cell(i * (t + gap), j * (t + gap), t, t);
            }
        }
        _ => {
            for k in 0..3 {
                let y = ((s - lh) as f32 * k as f32 / 2.0).round() as i32;
                if b == Btn::ViewDetails {
                    // A small square (the item's icon) and its line.
                    let sq = (s / 4).max(2);
                    cell(0, y, sq, lh);
                    cell(sq + 2, y, s - sq - 2, lh);
                } else {
                    // A list is three whole lines.
                    cell(0, y, s, lh);
                }
            }
        }
    }
}

/// A folder, a picture (from its thumbnail), or a card with the extension, fitted into `b` (with `pad` around it).
fn draw_visual(r: &mut Renderer, text: &mut Text, e: &Entry, b: [f32; 4], pad: f32, failed: bool, d: f32) {
    draw_visual_inner(r, text, e, b, pad, failed, d);
    // An archive is told by a tag, whatever picture its thumbnail shows (the first picture inside it, or a card).
    if !e.is_dir() && nv_core::archive_tools::ARCHIVE_EXTS.contains(&e.ext.as_str()) {
        draw_archive_badge(r, text, b, &e.ext, d);
    }
}

/// A red tag on a collection entry whose file the last check (or a delete) found gone. The entry stays in the
/// collection until the user removes it.
fn draw_missing_badge(r: &mut Renderer, text: &mut Text, b: [f32; 4], d: f32) {
    let size = px(if (b[2] - b[0]) >= 70.0 * d { 11.0 } else { 8.0 }, d);
    let label = nv_text::tr("missing");
    let w = text.width(&label, size) as f32 + 10.0 * d;
    let h = line_h(size) + 3.0 * d;
    let x = [b[2] - w - 4.0 * d, b[1] + 4.0 * d, b[2] - 4.0 * d, b[1] + 4.0 * d + h];
    let _ = r.fill_rect(x, rgb(0x7A1F1F, 0.94));
    text.draw(r, &label, size, x[0] + 5.0 * d, x[1] + 1.0 * d, rgb(0xFFFFFF, 1.0));
}

/// A small tag in the lower left corner of a picture: "ZIP", "RAR", "7Z" ...
fn draw_archive_badge(r: &mut Renderer, text: &mut Text, b: [f32; 4], ext: &str, d: f32) {
    let big = (b[2] - b[0]) >= 56.0 * d;
    let size = px(if big { 11.0 } else { 8.0 }, d);
    let label = ext.to_uppercase();
    let w = text.width(&label, size) as f32 + if big { 10.0 } else { 4.0 } * d;
    let h = line_h(size) + if big { 3.0 } else { 1.0 } * d;
    let (x, y) = (b[0] + if big { 5.0 } else { 0.0 } * d, b[3] - h - if big { 5.0 } else { 0.0 } * d);
    let _ = r.fill_rect([x, y, x + w, y + h], rgb(0xD9A400, 0.97));
    // A zipper: a column of teeth along the tag's left edge.
    if big {
        let mut ty = y + 2.0 * d;
        while ty + 2.0 * d < y + h - 1.0 {
            let _ = r.fill_rect([x + 2.0 * d, ty, x + 4.0 * d, ty + 1.5 * d], rgb(0x1A1A1A, 0.75));
            ty += 3.5 * d;
        }
    }
    text.draw(r, &label, size, x + if big { 7.0 } else { 2.0 } * d, y + if big { 1.5 } else { 0.5 } * d, rgb(0x1A1A1A, 1.0));
}

fn draw_visual_inner(r: &mut Renderer, text: &mut Text, e: &Entry, b: [f32; 4], pad: f32, failed: bool, d: f32) {
    let inner = [b[0] + pad, b[1] + pad, b[2] - pad, b[3] - pad];
    if e.is_dir() {
        match r.thumb_size(e.id) {
            Some((tw, th)) if inner[2] - inner[0] > 60.0 * d => draw_folder_cover(r, inner, e.id, tw, th),
            _ => draw_folder(r, inner, 1.0),
        }
        return;
    }
    if let Some((tw, th)) = r.thumb_size(e.id) {
        let (cw, ch) = (inner[2] - inner[0], inner[3] - inner[1]);
        let s = (cw / tw as f32).min(ch / th as f32).min(1.0);
        let (w, h) = ((tw as f32 * s).round(), (th as f32 * s).round());
        let (l, t) = ((inner[0] + (cw - w) / 2.0).round(), (inner[1] + (ch - h) / 2.0).round());
        let _ = r.draw_thumb(e.id, [l, t, l + w, t + h]);
    } else if !e.has_thumb() || failed {
        draw_card(r, text, inner, &e.ext, failed && e.has_thumb(), d);
        if failed && e.has_thumb() {
            draw_warning_badge(r, text, b, d);
        }
    }
}

/// One line of the help table: the keys on the left, what they do on the right.
struct HelpRow(&'static str, &'static str);
/// A titled group of help lines.
struct HelpGroup(&'static str, &'static [HelpRow]);

/// The help page, grouped like the viewer's: keys are shown as they are on the keyboard; the text beside them is
/// translated by `nv_text::tr`. `F1` opens it, `C` switches to the credits and back.
const HELP_GROUPS: &[HelpGroup] = &[
    HelpGroup(
        "Mouse",
        &[
            HelpRow("Wheel", "Scroll · Ctrl+wheel or Ctrl + / Ctrl −: thumbnail size · Ctrl+0: default size"),
            HelpRow("Click", "Select · Ctrl+click: add or remove · Shift+click: a range · drag on empty space: select a box"),
            HelpRow("Double / middle click", "View in NuViewer · right click: the menu"),
            HelpRow("Window edges", "Left: folders · right: details · top: toolbar · bottom: taskbar · pin with Ctrl+B / Ctrl+I / Ctrl+T"),
        ],
    ),
    HelpGroup(
        "Selecting",
        &[
            HelpRow("Arrows / PgUp / PgDn / Home / End", "Move · Shift+arrows: extend · Ctrl+A: select all · Esc: clear"),
            HelpRow("A letter", "Jump to the first name that starts with it (again: the next one)"),
        ],
    ),
    HelpGroup(
        "Files",
        &[
            HelpRow("Space / Enter / F8", "View in NuViewer / next file / slideshow"),
            HelpRow("Backspace / Alt+← → / Alt+↑", "Up one folder / back and forward / up one folder"),
            HelpRow("F2 · Del · Shift+Del · Ctrl+Z", "Rename · Recycle Bin (asks first) · delete for good · undo a delete, move or rename"),
            HelpRow("Ctrl+C / X / V · Ctrl+Shift+C", "Copy · cut · paste · copy the path"),
            HelpRow("F6 / F7 · Ctrl+N · F5", "Move to / copy to a folder · new folder · refresh"),
            HelpRow("Ctrl+P / Ctrl+Shift+P / Ctrl+Shift+E", "Print · make a PDF · unpack an archive"),
            HelpRow("Right click > Batch", "Rename, convert, time stamp, remove metadata (many files) · Compress"),
        ],
    ),
    HelpGroup(
        "View",
        &[
            HelpRow("1 … 5 / `", "Thumbnail size · reset it"),
            HelpRow("Ctrl+1 / 2 / 3", "Thumbnails · details · list"),
            HelpRow("Ctrl+J / Ctrl+Shift+J / Ctrl+R", "Sort · group · shuffle"),
            HelpRow("Ctrl+G / Ctrl+Shift+G", "Group image sequences / RAW + JPG pairs"),
            HelpRow("Ctrl+F / Ctrl+L", "Search · address bar"),
            HelpRow("Ctrl+Shift+F", "Advanced search: name, type, size, date, dimensions, rating, tags, video"),
            HelpRow("F11 / F1 / Alt+F4", "Fullscreen · this help · exit"),
        ],
    ),
    HelpGroup(
        "Culling",
        &[
            HelpRow("Shift+1 … 5  (Shift+0)", "Stars, saved in the .xmp sidecar next to the picture"),
            HelpRow("Shift+6 7 8 9 `", "Red, yellow, green, blue and purple labels"),
            HelpRow("Ctrl+Shift+X", "Reject · Show rating filters by them"),
        ],
    ),
    HelpGroup(
        "Other",
        &[
            HelpRow("Alt or F10", "Menu bar (or point at the top edge) · Alt+F E V T H open a menu"),
            HelpRow("Ctrl+, / F9", "Settings (shared with NuViewer)"),
        ],
    ),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_read_like_explorer() {
        assert_eq!(fmt_bytes(0), "0 B");
        assert_eq!(fmt_bytes(1536), "1.5 KB");
        assert_eq!(fmt_bytes(150 * 1024 * 1024), "150 MB");
        assert_eq!(fmt_bytes(5 * 1024 * 1024 * 1024), "5.0 GB");
    }

    /// fit_path with every character 7 px wide (Thai too: one char is one char).
    fn fit_of(text: &str, width: i32) -> String {
        fit_path(text, width, &mut |s: &str| s.chars().count() as i32 * 7)
    }

    #[test]
    fn a_path_is_cut_in_the_middle_so_its_end_shows() {
        let long = r"C:\Users\me\AppData\Local\Pictures\holiday\day 2";
        assert_eq!(fit_of(long, 10_000), long, "what fits is left alone");
        assert_eq!(fit_of(long, 140), r"C:\…\holiday\day 2", "the drive and the last parts");
        assert_eq!(fit_of(long, 60), r"…\day 2", "the last part when the drive does not fit too");
        assert_eq!(fit_of(long, 30), "…y 2", "the end of the last part");
        // A root path, and the drive kept as long as it fits.
        assert_eq!(fit_of(r"D:\", 100), r"D:\");
        assert_eq!(fit_of(r"D:\", 5), "…");
        // A UNC path keeps its share.
        let unc = r"\\server\share\photos\2025\beach";
        let cut = fit_of(unc, 160);
        assert!(cut.starts_with(r"\\server\share\…\") && cut.ends_with("beach"), "{cut}");
        // A relative path has no head to keep.
        assert_eq!(fit_of(r"pics\a", 100), r"pics\a");
        assert_eq!(fit_of(r"pics\a", 30), r"…\a");
        // Thai names are cut by characters, never inside one.
        let thai = "\u{0E23}\u{0E39}\u{0E1B}\u{0E20}\u{0E32}\u{0E1E}";
        let path = format!(r"C:\pics\{thai}");
        assert_eq!(fit_of(&path, 70), format!("…\\{thai}"), "the whole Thai name after the ellipsis");
        let cut = fit_of(&path, 40);
        let kept = cut.trim_start_matches('…');
        assert!(!kept.is_empty() && thai.ends_with(kept), "whole Thai characters from the end: {cut}");
    }

    #[test]
    fn the_help_table_is_grouped_and_complete() {
        assert!(HELP_GROUPS.len() >= 6, "the page is grouped by topic");
        let mut seen = std::collections::HashSet::new();
        for g in HELP_GROUPS {
            assert!(!g.0.is_empty() && !g.1.is_empty(), "a group without a title or lines");
            for HelpRow(keys, what) in g.1 {
                assert!(!keys.is_empty() && !what.is_empty(), "an empty help line");
                assert!(seen.insert(*keys), "{keys} is listed twice");
            }
        }
    }

    #[test]
    fn the_help_table_fits_a_1280x800_window() {
        let font = 13;
        let key_w = HELP_GROUPS.iter().flat_map(|g| g.1.iter()).map(|row| nv_win::text::measure(row.0, font)).max().unwrap_or(0);
        let widest = HELP_GROUPS.iter().flat_map(|g| g.1.iter()).map(|row| key_w + 24 + nv_win::text::measure(row.1, font)).max().unwrap_or(0) + 26 + 26;
        assert!(widest <= 1280, "the help table is {widest} px wide");
        let lines: i32 = 1 + HELP_GROUPS.iter().map(|g| 1 + g.1.len() as i32).sum::<i32>();
        let height = 26 + 19 + 10 + lines * 18 + HELP_GROUPS.len() as i32 * 4 + 18 + 26;
        assert!(height <= 800, "the help page is {height} px tall before any line wraps");
    }
}
