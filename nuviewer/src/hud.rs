//! On-screen text: toasts, info panel, help, the rename box and the gallery status line.
//! Text is rasterised with GDI (`nv_win::text`) into overlay textures that are cached per frame.

use super::*;
use nv_win::text;
use std::hash::{Hash, Hasher};

const TOAST_MS: u32 = 3200;

/// The help page: categories, each with "keys | what it does" rows. The text is English in the code and goes through
/// `nv_text::tr` when drawn, like every other phrase (translations: `crates/nv-text/lang`).
const HELP: &[(&str, &[(&str, &str)])] = &[
    (
        "Moving and zooming",
        &[
            ("← → Space Backspace PgUp PgDn Home End", "previous / next / first / last"),
            ("Ctrl+←  Ctrl+→", "previous / next file (a document with pages: the keys and the wheel stay inside it, only Ctrl+← Ctrl+→ leave it)"),
            ("Mouse wheel", "previous / next (pages first)"),
            ("Shift+wheel", "previous / next file"),
            ("Left button held", "zoom 100% (200% if small); drag to pan"),
            ("Ctrl+drag", "zoom into an area"),
            ("Ctrl+wheel", "zoom"),
            ("Click while zoomed", "back to the base view"),
            ("F or A", "fit ⇄ 100% (one toggle; fit also enlarges small pictures unless Settings says not)"),
            ("1 2 3 4 5", "that many times fit or 100%"),
            ("` or Ctrl+0", "reset"),
            ("Ctrl+ / Ctrl−", "zoom in / out"),
        ],
    ),
    (
        "View and compare",
        &[
            ("Ctrl+Shift+L", "view lock: keeps the zoom, pan and base view when you change picture (the info bar says \"view locked\" while it is on)"),
            ("Ctrl+Shift+P", "compare: pin the picture as the reference (again: unpin)"),
            ("Ctrl+Shift+M", "compare: split / blink / onion skin"),
            ("Ctrl+Shift+← / →", "compare: less / more split or opacity"),
            ("Drag the divider, wheel over it", "compare: split position or onion opacity (the reference stays pinned while next / previous change the picture)"),
            ("F11 / Alt+Enter", "fullscreen"),
            ("I", "info / EXIF"),
            ("Shift+D", "dim the screen (how much: Settings > Screen & play)"),
            ("Shift+P", "360 view of a picture twice as wide as high (drag looks, wheel zooms)"),
            ("Double click", "gallery"),
        ],
    ),
    (
        "Menus and window",
        &[
            ("Alt or F10 (or the pointer on the top edge)", "menu bar"),
            ("Alt+F, Alt+E ...", "open a menu"),
            ("Right click", "menu (Open with…, Settings…)"),
            ("Middle click", "close"),
            ("Top edge", "info bar"),
            ("Esc", "close this / stop slideshow / back / quit"),
        ],
    ),
    (
        "Editing",
        &[
            ("[  ]", "rotate −45° / +45°"),
            ("Shift+[  Shift+]", "rotate 90°"),
            ("Ctrl+S", "save the rotation"),
            ("Ctrl+Z", "take it back"),
            ("V", "viewer controls (they also open when the pointer touches the left edge)"),
            ("E", "NuEditor"),
        ],
    ),
    (
        "3D models",
        &[
            ("3D: drag", "turns"),
            ("Shift+drag", "moves"),
            ("Wheel", "zooms"),
            ("F", "resets"),
            ("T / N / W", "texture / normal map / wireframe"),
            ("Shift+S / Shift+T", "shadow / shading"),
            ("O", "ortho"),
            ("X Y Z", "turn the model 90° about that axis (Shift: back)"),
            ("U", "the other axis is up"),
            ("Settings > 3D", "all the model options"),
        ],
    ),
    (
        "Gallery and order",
        &[
            ("G  Tab  Enter", "gallery"),
            ("Arrows, wheel, Ctrl+wheel", "gallery: select, scroll, set the size"),
            ("Q", "fold numbered pictures into image sequences (gallery)"),
            ("J", "sort by name / date / size / type"),
            ("Shift+J", "ascending / descending"),
            ("R", "shuffle (random order, R again restores the sort)"),
            ("Pointer at the right edge (or L)", "film strip"),
            ("Click a thumbnail", "jump to it"),
            ("Wheel over the strip", "scrolls it"),
            ("Its header", "sorts and shuffles"),
            ("P", "play / pause"),
            ("C", "pin the controls"),
            ("D", "disk speed"),
            ("Shift+Q", "RAW + JPG of one shot as one picture / two separate pictures (Settings > Viewer; the JPG stands for both, delete / move / copy / rename act on both)"),
        ],
    ),
    (
        "Rating and labels",
        &[
            ("Shift+1 … Shift+5", "stars (Shift+0 none, the same key again clears)"),
            ("Ctrl+Shift+X", "reject"),
            ("Shift+6 … Shift+9, Shift+`", "colour label red / yellow / green / blue / purple"),
            ("Ctrl+Shift+`", "no label"),
            ("Saved in the .xmp sidecar", "Bridge / Lightroom / darktable / XnView read it; the picture is never touched (the top bar shows it, the gallery can show only some: View > Show rating)"),
        ],
    ),
    (
        "Video and sound",
        &[
            ("Space or P", "play / pause"),
            ("Shift+←  Shift+→", "seek 5 s"),
            ("+ / −", "faster / slower"),
            ("The bar", "1× 2× 4× 0.5× speed, loop (Shift+L), ping-pong (Shift+K: animations and sequences go forward, then backward), sound (Shift+M), volume; point at the track for a picture"),
            (",  .", "one frame back / forward (video, GIF)"),
            ("Ctrl+Shift+S", "save this frame as a picture (Settings > Video snapshot: format, folder, HDR / Rec.709 colours)"),
            ("Shift+R", "RAW files: the camera's own look (its embedded JPEG: picture style, tone, colour as the camera made them) ⇄ the sensor data without camera processing"),
        ],
    ),
    (
        "Read mode (books)",
        &[
            ("B", "two pages side by side, no gap"),
            ("Shift+B", "pairs start at this page"),
            ("Ctrl+B", "Western (left to right) / Japanese (right to left)"),
        ],
    ),
    (
        "Files",
        &[
            ("F2", "rename"),
            ("Del", "Recycle Bin (asks first: Settings > Viewer)"),
            ("Shift+Del", "delete permanently"),
            ("Ctrl+Z", "undo a delete / move / rename / copy"),
            ("F5", "copy to…"),
            ("F6 / M", "move to…"),
            ("Ctrl+C", "copy picture + file"),
            ("Ctrl+Shift+C", "copy path"),
            ("Ctrl+E", "show in Explorer"),
            ("Ctrl+Alt+P / Ctrl+Alt+J", "convert this picture to PNG / JPEG next to it, no questions (also in the right-click menu and Explorer's)"),
        ],
    ),
    (
        "Plug-ins, settings and help",
        &[
            ("Right-click > Plug-ins", "commands and formats added by plug-in folders in %APPDATA%\\NuViewer\\plugins (docs/plugins.md)"),
            ("Ctrl+,  /  F9", "settings"),
            ("S", "slideshow"),
            ("F1 / H", "this help"),
        ],
    ),
];

pub struct Hud {
    pub toast: Option<(String, Instant)>,
    pub show_info: bool,
    pub show_help: bool,
    pub info_rows: Vec<(String, String)>,
    /// Which file `info_rows` describes.
    pub info_for: Option<u64>,
    /// Overlay textures drawn this frame (others are dropped afterwards).
    pub used: HashSet<u64>,
    /// File size text of the current picture (id, text) so the top bar doesn't stat the file every frame.
    pub size_cache: Option<(u64, String)>,
    /// The rating of the picture the info bar was last built for (read once per picture, and after a change).
    pub rating: Option<(u64, nv_core::xmp::Meta)>,
    /// The links of the credit lines on screen (rectangle, address): a click on one opens it.
    pub links: Vec<([f32; 4], String)>,
    /// Where the rename box was drawn: (x of the text start, top, bottom of the text line, left, right of the box).
    pub rename_geom: Option<(f32, f32, f32, f32, f32)>,
    /// Help page: how far down it is scrolled (in lines), what was typed into its search box, and which of its two
    /// pages is up (the keys, or the credits and licences).
    pub help_scroll: usize,
    pub help_search: String,
    pub help_credits: bool,
    /// How many lines the page drawn last time had and how many fit: the scroll keys and the wheel work from this.
    pub help_extent: usize,
    pub help_rows: usize,
}

impl Hud {
    pub fn new() -> Self {
        Hud {
            toast: None,
            show_info: false,
            show_help: false,
            info_rows: Vec::new(),
            info_for: None,
            used: HashSet::new(),
            size_cache: None,
            rating: None,
            links: Vec::new(),
            rename_geom: None,
            help_scroll: 0,
            help_search: String::new(),
            help_credits: false,
            help_extent: 0,
            help_rows: 1,
        }
    }
}

/// The window title when there is nothing to show, in the language in use.
pub fn no_images_title() -> String {
    format!("NuViewer \u{2014} {}", nv_text::tr("no images"))
}

/// A failure message with its error code on the end: "Couldn't delete: access denied  [NV-7002]".
pub fn failure(code: u16, text: String) -> String {
    format!("{text}  [{}]", nv_codecs::errors::label(code))
}

/// Keep long values (paths) readable: "…tail".
pub fn clip(s: &str, max: usize) -> String {
    let n = s.chars().count();
    if n <= max { s.to_string() } else { format!("…{}", s.chars().skip(n - (max - 1)).collect::<String>()) }
}

/// Break one help entry into lines of at most `max` characters (at a space where it can). Empty text stays one empty line.
fn wrap_help(text: &str, max: usize) -> Vec<String> {
    let max = max.max(8);
    let mut out: Vec<String> = Vec::new();
    let mut line = String::new();
    for word in text.split_whitespace() {
        let extra = if line.is_empty() { 0 } else { 1 };
        if !line.is_empty() && line.chars().count() + extra + word.chars().count() > max {
            out.push(std::mem::take(&mut line));
        }
        if !line.is_empty() {
            line.push(' ');
        }
        // A single word longer than a whole line (a long address) is cut so the column can't overflow.
        let mut rest = word;
        while rest.chars().count() > max {
            let cut: String = rest.chars().take(max).collect();
            out.push(cut);
            rest = &rest[rest.char_indices().nth(max).map(|(i, _)| i).unwrap_or(rest.len())..];
        }
        line.push_str(rest);
    }
    if !line.is_empty() || out.is_empty() {
        out.push(line);
    }
    out
}

/// The title of the help page (the version is worth having there: screenshots of it say which build they show).
fn help_title(credits: bool) -> String {
    let page = if credits { nv_text::tr("Credits and licences") } else { nv_text::tr("Help") };
    format!("NuViewer {} \u{2014} {page}", env!("CARGO_PKG_VERSION"))
}

/// The row step of the help page: one line of text, the key cap's pad on both sides, and a small gap under the cap,
/// so a cap can never paint over the row below it at any display scale.
fn help_line_h(px: i32, d: f32) -> f32 {
    let cap_pad = (2.0 * d).round() as i32;
    ((px as f32 * 1.35).round() + 2.0 * cap_pad as f32 + 2.0 * d).max(1.0)
}

/// One row of the help page as it will be drawn: a category heading, an entry (key lines | action lines), or a gap
/// between two categories (both empty).
struct HelpRow {
    header: bool,
    key: Vec<String>,
    action: Vec<String>,
}

impl HelpRow {
    fn height(&self) -> usize {
        self.key.len().max(self.action.len()).max(1)
    }
}

/// The rows of the keys page for `needle` (case-insensitive, matched against the key and the action; empty shows
/// everything), wrapped to the two columns. Categories with no matching entry are left out.
fn help_rows(needle: &str, key_chars: usize, action_chars: usize) -> Vec<HelpRow> {
    let needle = needle.to_lowercase();
    let mut rows: Vec<HelpRow> = Vec::new();
    for (category, entries) in HELP {
        let kept: Vec<(String, String)> = entries
            .iter()
            .map(|(k, a)| (nv_text::tr(k).into_owned(), nv_text::tr(a).into_owned()))
            .filter(|(k, a)| needle.is_empty() || k.to_lowercase().contains(&needle) || a.to_lowercase().contains(&needle))
            .collect();
        if kept.is_empty() {
            continue;
        }
        if !rows.is_empty() {
            rows.push(HelpRow { header: false, key: Vec::new(), action: Vec::new() });
        }
        rows.push(HelpRow { header: true, key: vec![nv_text::tr(category).into_owned()], action: Vec::new() });
        for (k, a) in kept {
            rows.push(HelpRow { header: false, key: wrap_help(&k, key_chars), action: wrap_help(&a, action_chars) });
        }
    }
    rows
}

impl App {
    pub fn toast(&mut self, msg: impl Into<String>) {
        let msg: String = msg.into();
        self.hud.toast = Some((nv_text::tr(&msg).into_owned(), Instant::now()));
        set_timer(self.hwnd, TIMER_TOAST, TOAST_MS);
        invalidate(self.hwnd);
    }

    pub fn on_toast_timer(&mut self) {
        kill_timer(self.hwnd, TIMER_TOAST);
        self.hud.toast = None;
        invalidate(self.hwnd);
    }

    /// Move the help page up or down (in lines); the wheel and the page keys use this.
    pub fn help_scroll(&mut self, lines: f32) {
        let max = self.hud.help_extent.saturating_sub(self.hud.help_rows);
        let at = (self.hud.help_scroll as f32 + lines).round().clamp(0.0, max as f32);
        self.hud.help_scroll = at as usize;
        invalidate(self.hwnd);
    }

    /// A typed character goes into the help page's search box (typing on the credits page goes back to the keys).
    pub fn help_type(&mut self, c: char) {
        if !c.is_control() {
            self.hud.help_credits = false;
            self.hud.help_search.push(c);
            self.hud.help_scroll = 0;
            invalidate(self.hwnd);
        }
    }

    /// The keys the help page takes while it is open: scrolling, Tab (keys <-> credits) and Backspace (which deletes a
    /// search letter first). Every other key is swallowed (true), so no picture shortcut - Delete included - runs behind
    /// the page; only Esc and F1 go back to the normal handling, which closes it.
    pub fn help_key(&mut self, k: u32) -> bool {
        match k {
            0x1B | 0x70 => return false, // Esc / F1: the normal shortcut closes the help
            0x09 => {
                // Tab: the credits and licences page, and back.
                self.hud.help_credits = !self.hud.help_credits;
                self.hud.help_scroll = 0;
                invalidate(self.hwnd);
            }
            0x26 => self.help_scroll(-1.0),                          // Up
            0x28 => self.help_scroll(1.0),                           // Down
            0x25 | 0x21 => self.help_scroll(-(self.hud.help_rows as f32)), // Left / Page up
            0x27 | 0x22 => self.help_scroll(self.hud.help_rows as f32),    // Right / Page down
            0x24 => {
                self.hud.help_scroll = 0; // Home
                invalidate(self.hwnd);
            }
            0x23 => self.help_scroll(f32::MAX), // End
            0x08 => {
                if !self.hud.help_search.is_empty() {
                    self.hud.help_search.pop();
                    self.hud.help_scroll = 0;
                    invalidate(self.hwnd);
                }
            }
            _ => {}
        }
        true
    }

    pub(crate) fn text_px(&self) -> i32 {
        (15.0 * self.gallery.dpi).round() as i32
    }

    /// Upload (once) and mark as used the bitmap for these lines. Returns (key, width, height).
    pub fn overlay(&mut self, lines: &[String]) -> Option<(u64, f32, f32)> {
        let px = self.text_px();
        let pad = (7.0 * self.gallery.dpi).round() as i32;
        self.overlay_px(lines, px, pad)
    }

    /// Smaller text (playback bar, badges).
    pub fn overlay_small(&mut self, lines: &[String]) -> Option<(u64, f32, f32)> {
        let d = self.gallery.dpi;
        self.overlay_px(lines, (13.0 * d).round() as i32, (4.0 * d).round() as i32)
    }

    /// One symbol or short label at `size` logical pixels (the viewer controls and editor palette).
    pub fn overlay_glyph(&mut self, text: &str, size: f32) -> Option<(u64, f32, f32)> {
        let d = self.gallery.dpi;
        self.overlay_px(&[text.to_string()], (size * d).round() as i32, (2.0 * d).round() as i32)
    }

    fn overlay_px(&mut self, lines: &[String], px: i32, pad: i32) -> Option<(u64, f32, f32)> {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (lines, px, pad).hash(&mut h);
        let key = h.finish();
        if !self.renderer.has_overlay(key) {
            let bmp = text::render_lines(lines, px, pad);
            self.renderer.upload_overlay(key, &nv_codecs::Image::new(bmp.width, bmp.height, bmp.rgba)).ok()?;
        }
        self.hud.used.insert(key);
        self.renderer.overlay_size(key).map(|(w, h)| (key, w as f32, h as f32))
    }

    fn refresh_info(&mut self) {
        let Some(i) = self.target() else {
            self.hud.info_rows.clear();
            return;
        };
        let id = self.id_at(i);
        if self.hud.info_for == Some(id) {
            return;
        }
        let path = self.folder.files[i].clone();
        let mut rows = nv_codecs::metadata::describe(&path, nv_win::utc_offset_minutes());
        for (k, _) in &mut rows {
            *k = nv_text::tr(k).into_owned();
        }
        if let Some(m) = self.meta.get(&id) {
            let at = rows.iter().position(|(k, _)| k == nv_text::t("Size")).unwrap_or(rows.len());
            let dims = match m.reduced_from {
                Some((ow, oh)) => nv_text::tf("viewer.shown_reduced", &[&ow, &oh, &m.width, &m.height]),
                None => format!("{} × {}", m.width, m.height),
            };
            rows.insert(at, (nv_text::t("Dimensions").to_string(), dims));
            if let Some(note) = &m.colour_note {
                rows.insert(at + 1, (nv_text::t("Processing").to_string(), nv_text::tr(note).into_owned()));
            }
            if let Some(peak) = m.light_peak.filter(|_| self.renderer.has_light(id)) {
                rows.insert(at + 1, (nv_text::t("Light").to_string(), crate::hdr_ui::light_line(peak, self.renderer.exposure(), self.renderer.output().hdr)));
            }
            if !m.stages.is_empty() {
                let text = m.stages.iter().map(|(name, ms)| format!("{name} {ms:.0} ms")).collect::<Vec<_>>().join(", ");
                rows.push((nv_text::t("Decoded in").to_string(), text));
            }
        }
        if let Some(e) = self.failed.get(&id) {
            rows.insert(0, (nv_text::t("Error").to_string(), nv_codecs::errors::headline(e)));
            rows.insert(1, (nv_text::t("Details").to_string(), nv_codecs::errors::plain(e).to_string()));
        }
        rows.push((nv_text::t("Position").to_string(), nv_text::tf("viewer.position_of", &[&(i + 1), &self.folder.files.len()])));
        self.hud.info_rows = rows;
        self.hud.info_for = Some(id);
    }

    /// A box in the middle of an empty window: no picture to show, and the two ways to get one (drag & drop, Ctrl+O)
    /// plus the gallery. The title says "no images" too, so this is not a black window with no explanation.
    fn draw_empty_state(&mut self, w: f32, h: f32, d: f32) {
        let lines = [
            nv_text::tr("No pictures here").into_owned(),
            nv_text::tr("Drag pictures onto this window, or press Ctrl+O to open one").into_owned(),
            nv_text::tr("G opens NuGallery").into_owned(),
        ];
        let Some((key, tw, th)) = self.overlay(&lines) else { return };
        let pad = 18.0 * d;
        let (x, y) = (((w - tw) / 2.0 - pad).round(), ((h - th) / 2.0 - pad).round());
        let _ = self.renderer.fill_rect([x, y, x + tw + 2.0 * pad, y + th + 2.0 * pad], ui::panel(0.94));
        let _ = self.renderer.draw_overlay(key, x + pad, y + pad, ui::text(1.0));
    }

    /// Draw every HUD element on top of the frame that `begin()` started. Call right before `end()`.
    pub fn draw_hud(&mut self) {
        self.hud.used.clear();
        self.draw_bone_names();
        let (w, h) = self.renderer.size();
        let (w, h) = (w as f32, h as f32);
        let d = self.gallery.dpi;
        let margin = 14.0 * d;
        let (text_c, dim_c, back_c) = (ui::text(1.0), ui::dim(1.0), ui::panel(0.84));

        // Nothing to look at (an empty folder, or a file that is gone with no pictures beside it): say what can be
        // done instead of leaving a black window.
        if self.mode == Mode::Viewer && self.folder.files.is_empty() && !self.hud.show_help {
            self.draw_empty_state(w, h, d);
        }

        // Gallery: a status line with the selected file's name.
        if self.mode == Mode::Gallery && !self.folder.files.is_empty() {
            let sel = self.gallery.selected.min(self.folder.files.len() - 1);
            let name = file_name_of(&self.folder.files[sel]);
            let line = format!("{name}    {}/{}", sel + 1, self.folder.files.len());
            if let Some((key, tw, th)) = self.overlay(&[clip(&line, 90)]) {
                let (x, y) = ((w - tw) / 2.0, h - th - margin * 0.6);
                let _ = self.renderer.fill_rect([x, y, x + tw, y + th], back_c);
                let _ = self.renderer.draw_overlay(key, x, y, text_c);
            }
        }

        // Info / EXIF panel (top-left): labels in grey, values in white, as two aligned columns.
        if self.hud.show_info {
            self.refresh_info();
            let labels: Vec<String> = self.hud.info_rows.iter().map(|(k, _)| k.clone()).collect();
            let values: Vec<String> = self.hud.info_rows.iter().map(|(_, v)| clip(v, 80)).collect();
            if !labels.is_empty() {
                if let (Some((lk, lw, lh)), Some((vk, vw, _))) = (self.overlay(&labels), self.overlay(&values)) {
                    // Right of the controls bar when that is showing (it used to cover the labels column).
                    let bar_edge = if self.sidebar_visible() { self.sidebar_layout().0[2] } else { 0.0 };
                    let (x, y, gap) = (margin.max(bar_edge + 8.0 * d), margin, 6.0 * d);
                    let _ = self.renderer.fill_rect([x, y, x + lw + gap + vw, y + lh], back_c);
                    let _ = self.renderer.draw_overlay(lk, x, y, dim_c);
                    let _ = self.renderer.draw_overlay(vk, x + lw + gap, y, text_c);
                }
            }
        }

        // Help: an opaque page over the picture (nothing shows through the text), the keys as "key | what it does"
        // rows in categories, a search box, and a second page (Tab) for the credits and licences.
        if self.hud.show_help {
            let px = self.text_px();
            // The key caps are text with only a small pad, and a row is a whole cap plus a little gap tall. With the
            // normal 7 px overlay pad a cap was ~14 px taller than its row, so the next cap painted over the lower
            // half of the text above it. The scroll count uses this same step, see `help_rows`.
            let cap_pad = (2.0 * d).round() as i32;
            let line_h = help_line_h(px, d);
            let panel = [w * 0.02, h * 0.02, w * 0.98, h * 0.98];
            let _ = self.renderer.fill_rect(panel, ui::panel(1.0)); // opaque: the picture behind must not shine through
            let pad = margin;
            let content_w = panel[2] - panel[0] - 2.0 * pad;
            let credits = self.hud.help_credits;
            self.hud.links.clear();

            // Title, then (on the keys page) the search box.
            let mut y = panel[1] + 4.0 * d;
            if let Some((k, tw, th)) = self.overlay(&[help_title(credits)]) {
                let _ = self.renderer.draw_overlay(k, (w - tw) / 2.0, y, text_c);
                y += th;
            }
            if !credits {
                let search = if self.hud.help_search.is_empty() {
                    nv_text::tr("Type to search the keys (Backspace deletes, Esc closes)").into_owned()
                } else {
                    format!("{}  {}", nv_text::tr("Search:"), self.hud.help_search)
                };
                let colour = if self.hud.help_search.is_empty() { dim_c } else { text_c };
                if let Some((k, tw, th)) = self.overlay(&[search]) {
                    let _ = self.renderer.draw_overlay(k, (w - tw) / 2.0, y, colour);
                    y += th;
                }
            }
            let top = y + line_h * 0.5;
            let hint = if credits { "Tab: back to the keys  ·  Esc: close" } else { "Tab: credits and licences  ·  Esc: close" };
            let hint_h = self.overlay(&[nv_text::tr(hint).into_owned()]).map(|(_, _, th)| th).unwrap_or(line_h);
            let bottom = (panel[3] - hint_h - 6.0 * d).max(top + line_h);
            let rows_fit = (((bottom - top).max(line_h)) / line_h).floor() as usize;
            self.hud.help_rows = rows_fit.max(1);

            if credits {
                // Every credit line again, with its links clickable where they are drawn: the open-source licence
                // credit stays reachable, it just moved off the keys page.
                let lines = nv_core::about::credit_lines();
                self.hud.help_extent = lines.len();
                let max_scroll = lines.len().saturating_sub(self.hud.help_rows);
                self.hud.help_scroll = self.hud.help_scroll.min(max_scroll);
                let scroll = self.hud.help_scroll;
                for (i, l) in lines.iter().enumerate().skip(scroll).take(self.hud.help_rows) {
                    let shown = if l.is_empty() { " ".to_string() } else { l.clone() };
                    let Some((k, tw, th)) = self.overlay_small(&[shown]) else { continue };
                    let (x, ly) = ((w - tw) / 2.0, top + (i - scroll) as f32 * line_h);
                    let link = nv_core::about::link_of(l);
                    let colour = if link.is_some() { ui::link(1.0) } else { text_c };
                    let _ = self.renderer.draw_overlay(k, x, ly, colour);
                    if let Some(url) = link {
                        let _ = self.renderer.fill_rect([x, ly + th - 4.0 * d, x + tw, ly + th - 3.0 * d], ui::link(0.8));
                        self.hud.links.push(([x, ly, x + tw, ly + th], url));
                    }
                }
            } else {
                // Two columns: the key (on a cap) and what it does, wrapped to their own widths.
                let key_w = (content_w * 0.34).max(120.0 * d);
                let act_w = content_w - key_w - 4.0 * d;
                let max_key = (key_w / (px as f32 * 0.53)).max(10.0) as usize;
                let max_act = (act_w / (px as f32 * 0.53)).max(16.0) as usize;
                let rows = help_rows(&self.hud.help_search, max_key, max_act);
                let extent: usize = rows.iter().map(HelpRow::height).sum();
                self.hud.help_extent = extent;
                let max_scroll = extent.saturating_sub(self.hud.help_rows);
                self.hud.help_scroll = self.hud.help_scroll.min(max_scroll);
                let scroll = self.hud.help_scroll;
                let (x_key, x_act) = (panel[0] + pad, panel[0] + pad + key_w);
                let mut at = 0usize;
                for row in &rows {
                    let hgt = row.height();
                    let start = at;
                    at += hgt;
                    if start < scroll {
                        continue; // above the first line shown: a row cut by the top edge is skipped, not drawn half
                    }
                    let ry = top + (start - scroll) as f32 * line_h;
                    if ry + hgt as f32 * line_h > bottom + 1.0 {
                        break;
                    }
                    if row.header {
                        if let Some((k, tw, th)) = self.overlay_px(&row.key, px, cap_pad) {
                            let _ = self.renderer.draw_overlay(k, x_key, ry, text_c);
                            let _ = self.renderer.fill_rect([x_key, ry + th - 3.0 * d, x_key + tw, ry + th - 2.0 * d], ui::accent(0.8));
                        }
                    } else if !row.key.is_empty() {
                        if let Some((k, kw, kh)) = self.overlay_px(&row.key, px, cap_pad) {
                            let _ = self.renderer.fill_rect([x_key, ry, x_key + kw, ry + kh], ui::tile(1.0));
                            let _ = self.renderer.draw_overlay(k, x_key, ry, text_c);
                        }
                        if let Some((ak, _, _)) = self.overlay_px(&row.action, px, cap_pad) {
                            let _ = self.renderer.draw_overlay(ak, x_act, ry, text_c);
                        }
                    }
                }
                if rows.is_empty() {
                    let none = nv_text::tr("Nothing matches what was typed.").into_owned();
                    if let Some((k, tw, _)) = self.overlay(&[none]) {
                        let _ = self.renderer.draw_overlay(k, (w - tw) / 2.0, top + line_h, text_c);
                    }
                }
                // Where the page is: a thin thumb on the right when there is more than one screenful.
                if max_scroll > 0 {
                    let track = [panel[2] - 7.0 * d, top, panel[2] - 3.0 * d, bottom];
                    let _ = self.renderer.fill_rect(track, ui::dim(0.18));
                    let span = track[3] - track[1];
                    let frac = self.hud.help_rows as f32 / (max_scroll + self.hud.help_rows) as f32;
                    let th = (span * frac).clamp(8.0 * d, span);
                    let ty = track[1] + (span - th) * (scroll as f32 / max_scroll as f32);
                    let _ = self.renderer.fill_rect([track[0], ty, track[2], ty + th], ui::accent(0.75));
                }
            }

            // Footer: the keys this page takes itself (everything else is swallowed while it is open).
            if let Some((k, tw, th)) = self.overlay(&[nv_text::tr(hint).into_owned()]) {
                let _ = self.renderer.draw_overlay(k, (w - tw) / 2.0, panel[3] - th - 4.0 * d, text_c);
            }
        }

        // Rename box.
        if let Some(r) = &self.rename {
            let name: String = r.ti.text();
            let (cursor, sel, error) = (r.ti.cursor, r.ti.selection(), r.error.clone());
            let prefix = |n: usize| -> String { name.chars().take(n).collect() };
            let px = self.text_px();
            let pad = (7.0 * d).round();
            let (sel_x, cur_x) = (sel.map(|(a, b)| (text::measure(&prefix(a), px) as f32, text::measure(&prefix(b), px) as f32)), text::measure(&prefix(cursor), px) as f32);
            if let (Some((tk, tw, th)), Some((hk, _, hh))) = (self.overlay(&[name.clone()]), self.overlay(&[nv_text::tr("Rename — Enter applies, Esc cancels").into_owned()])) {
                let err = error.and_then(|e| self.overlay(&[e]));
                let box_w = (w * 0.5).max(tw + 2.0 * margin).min(w - 2.0 * margin);
                let total_h = hh + th + err.map(|(_, _, eh)| eh).unwrap_or(0.0);
                let (x, y) = ((w - box_w) / 2.0, h * 0.38);
                let _ = self.renderer.fill_rect([x, y, x + box_w, y + total_h], ui::panel(0.94));
                let _ = self.renderer.draw_overlay(hk, x, y, dim_c);
                let ty = y + hh;
                let tx = x + margin;
                self.hud.rename_geom = Some((tx + pad, ty, ty + th, x, x + box_w));
                if let Some((a, b)) = sel_x {
                    let _ = self.renderer.fill_rect([tx + pad + a, ty + pad * 0.6, tx + pad + b, ty + th - pad * 0.6], ui::accent(0.55));
                }
                let _ = self.renderer.draw_overlay(tk, tx, ty, text_c);
                let _ = self.renderer.fill_rect([tx + pad + cur_x, ty + pad * 0.6, tx + pad + cur_x + 2.0 * d, ty + th - pad * 0.6], text_c);
                if let Some((ek, _, _)) = err {
                    let _ = self.renderer.draw_overlay(ek, x, ty + th, ui::error(1.0));
                }
            }
        }

        // Top bar: shown while the pointer is on the top edge (viewer only), like a title bar made of the picture's facts.
        if self.top_bar && self.mode == Mode::Viewer {
            if let Some(text) = self.top_bar_text() {
                if let Some((key, tw, th)) = self.overlay(&[clip(&text, 220)]) {
                    // Under the menu bar when that is showing too.
                    let y0 = if self.menubar.visible() { self.menubar.height(d) } else { 0.0 };
                    self.top_bar_h = th + y0;
                    let _ = self.renderer.fill_rect([0.0, y0, w, y0 + th], ui::panel(0.88));
                    let _ = self.renderer.draw_overlay(key, ((w - tw) / 2.0).max(0.0), y0, text_c);
                }
            }
        }

        self.draw_disk_badge();

        // Playback bar, the viewer controls on the left edge, the film strip.
        self.draw_controls();
        self.draw_sidebar();
        self.draw_strip();

        self.draw_pick();
        self.draw_menubar();
        self.draw_compare_hud();

        // Toast (bottom-left).
        if let Some((msg, _)) = self.hud.toast.clone() {
            if let Some((key, tw, th)) = self.overlay(&[clip(&msg, 110)]) {
                let (x, y) = (margin, h - th - margin);
                let _ = self.renderer.fill_rect([x, y, x + tw, y + th], back_c);
                let _ = self.renderer.draw_overlay(key, x, y, text_c);
            }
        }

        let used = &self.hud.used;
        // (The Spine layer panel's thumbnails are made once per skeleton and kept: see `spine::thumb_id`.)
        // (The seek bar's preview picture stays too: it is only drawn while the pointer is over the bar, and is asked for again
        // only when the pointer moves to another spot.)
        self.renderer.retain_overlays(|id| used.contains(&id) || id == crate::media::SCRUB_ID || id >> 24 == 0x5448_554D_42 || id >> 32 == crate::icons::ICON_ID_HIGH);
    }
}

/// "3.2 MB" style size.
pub fn fmt_bytes(n: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = n as f64;
    let mut u = 0;
    while v >= 1024.0 && u < UNITS.len() - 1 {
        v /= 1024.0;
        u += 1;
    }
    if u == 0 { format!("{n} B") } else { format!("{v:.1} {}", UNITS[u]) }
}

/// Megapixels the way cameras quote them ("12.2 MP"; "0.08 MP" for tiny pictures).
fn fmt_megapixels(w: u32, h: u32) -> String {
    let mp = w as f64 * h as f64 / 1_000_000.0;
    if mp >= 0.095 { format!("{mp:.1} MP") } else { format!("{mp:.2} MP") }
}

impl App {
    /// The one-line summary shown when the pointer touches the top edge: name, size in pixels and megapixels, file size,
    /// position in the folder, how fast it appeared, and the current zoom.
    pub fn top_bar_text(&mut self) -> Option<String> {
        let i = self.folder.index;
        let path = self.folder.files.get(i)?.clone();
        let id = self.id_at(i);
        let disk = match &self.hud.size_cache {
            Some((cid, s)) if *cid == id => s.clone(),
            _ => {
                let s = std::fs::metadata(&path).map(|m| fmt_bytes(m.len())).unwrap_or_default();
                self.hud.size_cache = Some((id, s.clone()));
                s
            }
        };
        let mut parts = vec![file_name_of(&path)];
        match self.meta.get(&id) {
            Some(m) => {
                if m.assumed {
                    parts.push(nv_text::t("CMYK profile assumed").into());
                }
                let (w, h) = m.reduced_from.unwrap_or((m.width, m.height));
                match m.tris {
                    Some(t) if m.textures > 0 => parts.push(nv_text::tf(if m.textures == 1 { "viewer.model_one_texture" } else { "viewer.model_textures" }, &[&t, &m.textures])),
                    Some(t) => parts.push(nv_text::tf("viewer.model", &[&t])),
                    None => parts.push(format!("{w} × {h} ({})", fmt_megapixels(w, h))),
                }
                if let Some((p, n)) = m.page {
                    parts.push(nv_text::tf("viewer.page_of", &[&p, &n]));
                }
            }
            None => parts.push(nv_text::t("loading…").into()),
        }
        if !disk.is_empty() {
            parts.push(disk);
        }
        parts.push(self.position_text());
        let rating = match self.hud.rating {
            Some((rid, m)) if rid == id => m,
            _ => {
                let m = nv_core::xmp::read(&path);
                self.hud.rating = Some((id, m));
                m
            }
        };
        if !rating.is_empty() {
            parts.push(nv_text::tr(&rating.describe()).into_owned());
        }
        if self.folder.order.shuffle.is_some() {
            parts.push(nv_text::t("shuffled").into());
        } else if self.folder.order != Default::default() {
            parts.push(nv_text::tf("viewer.sorted_by", &[&nv_text::tr(&self.order_text())]));
        }
        let mut speed = Vec::new();
        if let Some(m) = self.meta.get(&id) {
            speed.push(nv_text::tf("viewer.decode_ms", &[&format!("{:.0}", m.decode_ms)]));
            if let Some((bytes, secs)) = m.read.filter(|&(b, s)| b >= 256 * 1024 && s > 0.02) {
                speed.push(nv_text::tf("viewer.read_time", &[&fmt_bytes(bytes), &format!("{secs:.2}"), &fmt_bytes((bytes as f64 / secs) as u64)]));
            }
        }
        if let Some(ms) = self.last_nav_ms {
            speed.push(nv_text::tf("viewer.shown_ms", &[&format!("{ms:.0}")]));
        }
        if !speed.is_empty() {
            parts.push(speed.join(", "));
        }
        if self.is_model() {
            parts.push(nv_text::tf("viewer.zoom", &[&format!("{:.1}", self.cam.zoom)]));
        } else if let Some(img) = self.view_size() {
            let scale = self.view.scale(img, self.renderer.size());
            parts.push(format!("{:.0}%", scale * 100.0));
        }
        if self.view_locked {
            parts.push(nv_text::t("viewer.view_locked").into());
        }
        Some(parts.join("  —  "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn help_shows_the_version_number() {
        let title = help_title(false);
        assert!(title.starts_with("NuViewer "), "{title}");
        assert!(title.contains(env!("CARGO_PKG_VERSION")), "{title}");
    }

    #[test]
    fn help_is_grouped_and_the_search_keeps_only_what_matches() {
        // Every entry is a real key | action pair, and the categories are not empty.
        for (category, entries) in HELP {
            assert!(!category.is_empty());
            assert!(!entries.is_empty(), "{category}");
            for (key, action) in *entries {
                assert!(!key.is_empty() && !action.is_empty(), "{category}: {key} / {action}");
            }
        }
        let all = help_rows("", 40, 60);
        // A search on a key finds it (and its category heading), a search on the words finds it too.
        let zoom = help_rows("ctrl+wheel", 40, 60);
        assert!(!zoom.is_empty() && zoom.len() < all.len(), "{}", zoom.len());
        assert!(zoom.iter().any(|r| r.key.iter().any(|l| l.contains("Ctrl+wheel"))));
        let delete = help_rows("recycle bin", 40, 60);
        assert!(delete.iter().any(|r| r.action.iter().any(|l| l.contains("Recycle Bin"))));
        // A needle that matches nothing leaves no rows (and no headings).
        assert!(help_rows("no such key at all", 40, 60).is_empty());
        // Rows never overflow their column.
        assert!(all.iter().all(|r| r.key.iter().all(|l| l.chars().count() <= 40) && r.action.iter().all(|l| l.chars().count() <= 60)));
    }

    #[test]
    fn help_lines_wrap_at_a_space_and_keep_every_word() {
        let wrapped = wrap_help("Ctrl+Z undo a delete / move / rename / copy and a very long description that has to wrap", 30);
        assert!(wrapped.len() > 1, "{wrapped:?}");
        assert!(wrapped.iter().all(|l| l.chars().count() <= 30), "{wrapped:?}");
        assert_eq!(wrapped.join(" ").split_whitespace().collect::<Vec<_>>(), "Ctrl+Z undo a delete / move / rename / copy and a very long description that has to wrap".split_whitespace().collect::<Vec<_>>());
        // A single word longer than the column is cut, so a long address can never overflow.
        assert!(wrap_help("https://discord.com/channels/1572474506872750212/1572474507363491842", 20).iter().all(|l| l.chars().count() <= 20));
        assert_eq!(wrap_help("", 20), [""]);
    }

    #[test]
    fn help_rows_are_at_least_a_key_cap_apart_at_every_scale() {
        // A cap is the overlay bitmap of one text line: the line height plus the small pad on both sides. The row
        // step must leave a real gap under it, or the next cap covers the lower half of the text (scale 1, 1.5, 2).
        for d in [1.0f32, 1.5, 2.0] {
            let px = (15.0 * d).round() as i32;
            let cap_pad = (2.0 * d).round() as i32;
            let cap_h = (px as f32 * 1.35).round() + 2.0 * cap_pad as f32;
            let step = help_line_h(px, d);
            assert!(step - cap_h >= 2.0 * d, "scale {d}: a cap of {cap_h} px in a row of {step} px");
        }
    }

    #[test]
    fn sizes_read_like_a_camera_and_like_explorer() {
        assert_eq!(fmt_bytes(512), "512 B");
        assert_eq!(fmt_bytes(1536), "1.5 KB");
        assert_eq!(fmt_bytes(5 * 1024 * 1024), "5.0 MB");
        assert_eq!(fmt_megapixels(4000, 3000), "12.0 MP");
        assert_eq!(fmt_megapixels(640, 480), "0.3 MP");
        assert_eq!(fmt_megapixels(100, 100), "0.01 MP");
    }
}
