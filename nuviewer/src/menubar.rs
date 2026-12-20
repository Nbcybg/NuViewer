//! The viewer's menu bar (File, Edit, View, Go, Tools, Help): the strip along the top edge that appears when the pointer
//! touches that edge or Alt / F10 is tapped (`nv_win::menubar`). The entries are the right-click menu's own builders in
//! `mouse.rs`, so every item runs the same action as its key.

use super::*;
use nv_win::{menu, menubar::{MenuBar, Nav, Outcome, Press}, text};

pub const LABELS: [&str; 6] = ["&File", "&Edit", "&View", "&Go", "&Tools", "&Help"];

pub fn new_bar() -> MenuBar {
    MenuBar::new(&LABELS)
}

impl App {
    /// The pointer moved: the bar shows on the top edge and goes the moment the pointer leaves it.
    pub fn menubar_hover(&mut self, x: i32, y: i32) {
        if self.rename.is_some() || self.mode != Mode::Viewer {
            return;
        }
        if self.menubar.pointer(x, y, self.gallery.dpi) {
            invalidate(self.hwnd);
        }
    }

    /// Alt (or F10) was tapped.
    pub fn menubar_alt(&mut self) {
        if self.rename.is_some() {
            return;
        }
        self.menubar.alt_tap();
        invalidate(self.hwnd);
    }

    /// A left press: on a label it opens that menu; anywhere else it just lets go of a keyboard-opened bar. True if the press was the bar's.
    pub fn menubar_press(&mut self, x: i32, y: i32) -> bool {
        match self.menubar.press(x, y, self.gallery.dpi) {
            Press::Nav(n) => {
                match n {
                    // "<": back to where we came from, or into the gallery.
                    Nav::Back => self.perform(nv_core::keys::Action::Gallery),
                    // "x": close for good, without bringing the gallery back.
                    Nav::Close => {
                        FROM_GALLERY.store(false, Ordering::Relaxed);
                        self.perform(nv_core::keys::Action::Quit);
                    }
                }
                true
            }
            Press::Title(i) => {
                self.open_menubar_menu(i);
                true
            }
            Press::Strip => {
                invalidate(self.hwnd);
                true
            }
            Press::LetGo => {
                invalidate(self.hwnd);
                false
            }
            Press::Off => false,
        }
    }

    /// A key: Alt+letter opens a menu; while the bar has the keyboard its arrows / Enter / Esc are its own. True if used.
    pub fn menubar_key(&mut self, k: u32) -> bool {
        let m = nv_win::modifiers();
        if m.alt && !m.ctrl {
            if let Some(i) = self.menubar.key(k, true) {
                self.open_menubar_menu(i);
                return true;
            }
            return false; // Alt+Enter and friends stay with the key map
        }
        if self.menubar.keyboard() {
            if let Some(i) = self.menubar.key(k, false) {
                self.open_menubar_menu(i);
            }
            invalidate(self.hwnd);
            return true;
        }
        false
    }

    pub fn open_menubar_menu(&mut self, mut i: usize) {
        nv_win::set_cursor_hidden(false);
        loop {
            let entries = self.menu_entries(i);
            self.menubar.mark_open(i);
            // An invalidate is not served while this handler is busy: draw the frame with the open title now.
            self.draw();
            match self.menubar.run(self.hwnd, i, &entries) {
                // The pointer moved onto another title: show that menu at once.
                Outcome::Switch(j) => i = j,
                Outcome::Picked(id) => {
                    self.menu_pick(id);
                    break;
                }
                Outcome::Closed => break,
            }
        }
        invalidate(self.hwnd);
    }

    /// Draw the bar if it is showing. Called last among the overlays (above the info bar, below the toast).
    pub fn draw_menubar(&mut self) {
        let (w, _) = self.renderer.size();
        let d = self.gallery.dpi;
        let px = (13.0 * d).round() as i32;
        self.menubar.layout(w as f32, d, |s| text::measure(s, px) as f32);
        if !self.menubar.visible() {
            return;
        }
        let strip = self.menubar.strip(w as f32, d);
        let _ = self.renderer.fill_rect(strip, ui::panel(0.97));
        let _ = self.renderer.fill_rect([0.0, strip[3] - 1.0, w as f32, strip[3]], ui::edge(1.0));
        let (back_n, back_r, close_n, close_r) = self.menubar.nav_rects(w as f32, d);
        for (n, r, glyph) in [(back_n, back_r, "\u{2039}"), (close_n, close_r, "\u{2715}")] {
            if self.menubar.nav_hot() == Some(n) {
                let _ = self.renderer.fill_rect([r[0], r[1] + 2.0 * d, r[2], r[3] - 1.0], srgb(if n == Nav::Close { 0xC0392B } else { 0x34373C }, 1.0));
            }
            if let Some((key, tw, th)) = self.overlay_glyph(glyph, if n == Nav::Back { 22.0 } else { 14.0 }) {
                let _ = self.renderer.draw_overlay(key, (r[0] + r[2] - tw) / 2.0, (r[1] + r[3] - th) / 2.0, ui::text(1.0));
            }
        }
        let labels = self.menubar.labels();
        let rects: Vec<[f32; 4]> = self.menubar.rects().to_vec();
        let (hot, keyboard) = (self.menubar.hot(), self.menubar.keyboard());
        for (i, (rect, label)) in rects.iter().zip(labels.iter()).enumerate() {
            if hot == Some(i) {
                let _ = self.renderer.fill_rect([rect[0], rect[1] + 2.0 * d, rect[2], rect[3] - 1.0], srgb(if keyboard { 0x3D8BFF } else { 0x34373C }, 1.0));
            }
            if let Some((key, tw, th)) = self.overlay_small(&[label.clone()]) {
                let (x, y) = ((rect[0] + rect[2] - tw) / 2.0, (rect[1] + rect[3] - th) / 2.0);
                // On the accent colour (the keyboard highlight) the text takes the colour that reads on it in every skin.
                let ink = if hot == Some(i) && keyboard { ui::on_accent(1.0) } else { ui::text(1.0) };
                let _ = self.renderer.draw_overlay(key, x, y, ink);
                if keyboard {
                    if let Some(k) = self.menubar.mnemonic_of(i) {
                        let pad = 4.0 * d;
                        let before: String = label.chars().take(k).collect();
                        let ch: String = label.chars().skip(k).take(1).collect();
                        let ux = x + pad + text::measure(&before, px) as f32;
                        let uw = text::measure(&ch, px) as f32;
                        let _ = self.renderer.fill_rect([ux, y + th - pad - 1.0 * d, ux + uw, y + th - pad], ink);
                    }
                }
            }
        }
    }
}

#[allow(dead_code)]
fn _keep(_: menu::Entry) {}
