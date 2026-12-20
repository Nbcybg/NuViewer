//! Hover hints: rest the pointer on a button, a name, a folder of the tree or the address bar and a small box says what it is
//! (a file's full name with its type, size and date; the whole path of a folder; a button's name and its key). The hint comes
//! after the pointer has been still for a moment and goes away when it moves to something else, on a click, the wheel or a key.

use crate::app::App;
use crate::chrome::Btn;
use crate::draw::{fmt_bytes, fmt_date, px, type_label};
use crate::gfx::{line_h, outline, pal, rgb, wrap, Text};
use nv_render::Renderer;
use nv_win::{kill_timer, set_timer};

pub const TIMER_TIP: u32 = 7;
/// How long the pointer rests before the hint shows.
const TIP_DELAY_MS: u32 = 450;

/// What is hovered and what the hint says.
#[derive(Clone, Debug)]
pub struct Tip {
    pub key: u64,
    /// The lines broken to fit the window (done once, when the hint appears).
    pub shown: Vec<String>,
    /// Where the pointer was.
    pub at: (f32, f32),
}

fn key_of(parts: &[&str]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    parts.hash(&mut h);
    h.finish() | 1
}

fn button_hint(b: Btn) -> &'static str {
    match b {
        Btn::Prev => "Previous item (←)",
        Btn::Next => "Next item (→)",
        Btn::Back => "Back to the last folder (Alt+←)",
        Btn::Forward => "Forward (Alt+→)",
        Btn::Up => "Up one folder (Backspace, Alt+↑)",
        Btn::Sort => "Sort by… (Ctrl+J)",
        Btn::Show => "Show only… (pictures, RAW, documents, all files)",
        Btn::Scope => "Where to search: this folder, its subfolders, or the whole computer (fixed and removable drives, never a network drive)",
        Btn::ViewThumbs => "Thumbnails (Ctrl+1)",
        Btn::ViewDetails => "Details: name, type, size, date (Ctrl+2)",
        Btn::ViewList => "List (Ctrl+3)",
        Btn::Tools => "Tools: batch rename / convert, compress, PDF, settings",
        Btn::PinTop => "Keep the toolbar open (Ctrl+T)",
        Btn::PinLeft => "Keep the folders panel open (Ctrl+B)",
        Btn::PinRight => "Keep the details panel open (Ctrl+I)",
    }
}

impl App {
    /// What the pointer is on, if it has a hint: a key that is the same while the pointer stays on the same thing, and the lines.
    fn tip_at(&self, x: i32, y: i32) -> Option<(u64, Vec<String>)> {
        let (fx, fy) = (x as f32, y as f32);
        if self.menubar.visible() && fy < self.menubar.height(self.dpi) {
            return None;
        }
        if let Some(b) = self.chrome.button_at(fx, fy) {
            let text = nv_text::tr(button_hint(b)).into_owned();
            return Some((key_of(&["btn", text.as_str()]), vec![text]));
        }
        if self.chrome.top.is_some() {
            if crate::gfx::contains(self.chrome.path_box, fx, fy) {
                return Some((key_of(&["path"]), vec![nv_text::tr("Address bar (Ctrl+L)").into_owned(), nv_text::tr("Type or paste a folder or file path and press Enter").into_owned(), self.display_dir().display().to_string()]));
            }
            if crate::gfx::contains(self.chrome.search_box, fx, fy) {
                let scope = nv_text::tr(self.search.scope.placeholder()).into_owned();
                let how = if self.search.scope == crate::search::Scope::Folder {
                    nv_text::tr("Shows only the names that contain the words").into_owned()
                } else {
                    nv_text::tr("Enter starts the search; the scope button at the left chooses where to look").into_owned()
                };
                return Some((key_of(&["search"]), vec![format!("{scope} (Ctrl+F)"), how]));
            }
        }
        if let Some(i) = self.tree_row_at(fx, fy) {
            let n = &self.tree.nodes[i];
            return Some((key_of(&["tree", &n.path.to_string_lossy()]), vec![n.name.clone(), n.path.display().to_string()]));
        }
        if self.chrome.over_panel(fx, fy) {
            return None;
        }
        let e = self.listing.get(self.item_at(x, y)?)?;
        let mut lines = vec![e.name.clone()];
        // A hit of a search comes from another folder: thumbnails have no room for it, so it is here - the whole
        // path, however the column cuts it.
        if self.listing.is_search() {
            lines.push(crate::model::folder_text_under(e, None));
        }
        let mut facts = vec![if e.is_dir() { nv_text::t("Folder").to_string() } else { type_label(e) }];
        if !e.is_dir() {
            facts.push(fmt_bytes(e.size));
        }
        facts.push(fmt_date(e.modified));
        lines.push(facts.join("  ·  "));
        // What the file is, once it has been read (the details view reads it; elsewhere it may not be known yet).
        if !e.is_dir() {
            if let Some(f) = self.listing.facts.get(&e.id) {
                let mut parts: Vec<String> = Vec::new();
                if let (Some(w), Some(h)) = (f.width, f.height) {
                    parts.push(format!("{w} × {h}"));
                }
                if let Some(ms) = f.duration_ms {
                    parts.push(nv_core::facts::fmt_duration(ms));
                }
                if let Some(t) = f.fps.map(nv_core::facts::fmt_fps).filter(|t| !t.is_empty()) {
                    parts.push(nv_text::tf("{0} fps", &[&t]));
                }
                if let Some(n) = f.frames {
                    parts.push(nv_text::tf("{0} frames", &[&n]));
                }
                if let Some(c) = &f.codec {
                    parts.push(c.clone());
                }
                if !parts.is_empty() {
                    lines.push(parts.join("  ·  "));
                }
                if !f.tags.is_empty() {
                    lines.push(f.tags.join(", "));
                }
            }
        }
        // A thumbnail that could not be made: the tile carries a warning sign, the hint says why (with its NV code).
        // (A folder without pictures has no cover to make, which is not an error to report.)
        if !e.is_dir() {
            if let Some(err) = self.thumb_failed.get(&e.id) {
                lines.push(nv_codecs::errors::headline(err));
                if let Some(info) = nv_codecs::errors::code_of(err).and_then(nv_codecs::errors::info) {
                    lines.push(info.advice.to_string());
                }
            }
        }
        if e.path.extension().and_then(|x| x.to_str()).is_some_and(|x| x.eq_ignore_ascii_case("cbz")) {
            lines.push(nv_text::t("Comic archive: double-click reads it page by page in NuViewer").into());
        } else if nv_core::archive_tools::is_archive(&e.path) {
            lines.push(nv_text::t("Archive: double-click opens it like a folder").into());
        }
        Some((key_of(&["item", &e.path.to_string_lossy()]), lines))
    }

    /// The pointer moved: forget a hint that no longer fits, and wait for the pointer to rest on whatever is under it now.
    pub fn tip_move(&mut self, x: i32, y: i32, busy: bool) {
        if busy {
            self.tip_hide();
            return;
        }
        let key = self.tip_at(x, y).map(|t| t.0).unwrap_or(0);
        if key != 0 && self.tip.as_ref().map(|t| t.key) == Some(key) {
            return;
        }
        self.tip_hide();
        self.tip_wait = key;
        if key != 0 {
            set_timer(self.hwnd, TIMER_TIP, TIP_DELAY_MS);
        }
    }

    pub fn tip_hide(&mut self) {
        kill_timer(self.hwnd, TIMER_TIP);
        self.tip_wait = 0;
        if self.tip.take().is_some() {
            if self.test_mode {
                self.update_title();
            }
            nv_win::invalidate(self.hwnd);
        }
    }

    /// The pointer has rested: show the hint of what is under it.
    pub fn tip_tick(&mut self) {
        kill_timer(self.hwnd, TIMER_TIP);
        let (x, y) = self.last_mouse;
        if self.drag.is_some() || self.rubber.is_some() || self.active.is_some() && self.tip_wait == 0 {
            return;
        }
        if let Some((key, lines)) = self.tip_at(x, y) {
            if key == self.tip_wait {
                let d = self.dpi;
                let font = px(13.0, d);
                let max_w = (self.size.0 as f32 * 0.5).clamp(260.0 * d, 560.0 * d) as i32;
                let mut shown: Vec<String> = Vec::new();
                for (i, l) in lines.iter().enumerate() {
                    shown.extend(wrap(l, font, max_w).into_iter().take(if i == 0 { 4 } else { 2 }));
                }
                self.tip = Some(Tip { key, shown, at: (x as f32, y as f32) });
                if self.test_mode {
                    self.update_title();
                }
                nv_win::invalidate(self.hwnd);
            }
        }
    }

    /// Draw the hint (the last thing in the frame).
    pub fn draw_tip(&mut self, w: f32, h: f32, d: f32) {
        let Some(tip) = self.tip.clone() else { return };
        let font = px(13.0, d);
        let lines = tip.shown.clone();
        let Some(r) = self.renderer.as_mut() else { return };
        let text: &mut Text = &mut self.text;
        let lh = line_h(font);
        let tw = lines.iter().map(|l| text.width(l, font)).max().unwrap_or(0) as f32 + 20.0 * d;
        let th = lines.len() as f32 * lh + 12.0 * d;
        let (mut x, mut y) = (tip.at.0 + 14.0 * d, tip.at.1 + 20.0 * d);
        if x + tw > w - 4.0 * d {
            x = (w - tw - 4.0 * d).max(4.0 * d);
        }
        if y + th > h - 4.0 * d {
            y = (tip.at.1 - th - 8.0 * d).max(4.0 * d);
        }
        draw_box(r, text, [x, y, x + tw, y + th], &lines, font, lh, d);
    }

    /// Draw the "Move to … / Copy to …" label that follows a drag of files.
    pub fn draw_drag_label(&mut self, w: f32, h: f32, d: f32) {
        let Some(dr) = self.drag.as_ref() else { return };
        let n = dr.paths.len();
        let what = if n == 1 { nv_text::tf("gallery.one_item", &[&n]) } else { nv_text::tf("gallery.n_items", &[&n]) };
        let line = match &dr.target {
            Some(t) => {
                let to = t.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_else(|| t.display().to_string());
                let copy = match dr.op {
                    Some(nv_win::files::Op::Copy) => true,
                    Some(_) => false,
                    None => t.to_string_lossy().chars().next().map(|c| c.to_ascii_lowercase()) != dr.paths[0].to_string_lossy().chars().next().map(|c| c.to_ascii_lowercase()),
                };
                if copy { nv_text::tf("gallery.drag_copy_to", &[&what, &to]) } else { nv_text::tf("gallery.drag_move_to", &[&what, &to]) }
            }
            None => nv_text::tf("gallery.drag_drop_hint", &[&what]),
        };
        let font = px(13.0, d);
        let (x, y) = (self.last_mouse.0 as f32 + 16.0 * d, self.last_mouse.1 as f32 + 18.0 * d);
        let Some(r) = self.renderer.as_mut() else { return };
        let text: &mut Text = &mut self.text;
        let lh = line_h(font);
        let tw = text.width(&line, font) as f32 + 20.0 * d;
        let th = lh + 10.0 * d;
        let x = x.min(w - tw - 4.0 * d).max(4.0 * d);
        let y = y.min(h - th - 4.0 * d).max(4.0 * d);
        draw_box(r, text, [x, y, x + tw, y + th], &[line], font, lh, d);
    }
}

fn draw_box(r: &mut Renderer, text: &mut Text, rect: [f32; 4], lines: &[String], font: i32, lh: f32, d: f32) {
    let _ = r.fill_rect([rect[0] + 2.0 * d, rect[1] + 3.0 * d, rect[2] + 2.0 * d, rect[3] + 3.0 * d], rgb(0x000000, 0.35));
    let _ = r.fill_rect(rect, rgb(pal::overlay(), 0.97));
    outline(r, rect, 1.0, rgb(pal::edge(), 1.0));
    for (i, l) in lines.iter().enumerate() {
        let c = if i == 0 { rgb(pal::text(), 1.0) } else { rgb(pal::dim(), 1.0) };
        text.draw(r, l, font, rect[0] + 10.0 * d, rect[1] + 6.0 * d + i as f32 * lh, c);
    }
}
