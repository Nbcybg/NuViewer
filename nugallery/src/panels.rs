//! The two side panels: folders on the left (tree, folder data, folder size), details on the right (preview, name, size,
//! histogram, editable properties, EXIF).

use crate::app::{Active, App, Focus};
use crate::draw::{draw_box, draw_folder, fmt_bytes, fmt_date, px, type_label, TREE_FOOT, TREE_ROW};
use crate::gfx::{contains, line_h, outline, pal, rgb};
use crate::info;
use crate::input::TextInput;
use crate::model::Kind;
use crate::tree::Icon;
use nv_win::props::Field;

const HEAD: f32 = 36.0;

/// Where things are in the right panel (window coordinates, scroll applied).
pub struct RightGeo {
    pub panel: [f32; 4],
    pub preview: [f32; 4],
    pub name_y: f32,
    pub facts_y: f32,
    pub hist: [f32; 4],
    pub meta_head_y: f32,
    /// Property rows: (field, whole row, value box).
    pub fields: Vec<(Field, [f32; 4], [f32; 4])>,
    pub exif_head_y: f32,
    pub exif_y: f32,
    pub row_h: f32,
    pub content_h: f32,
    pub view_h: f32,
}

impl App {
    // ---- left panel ---------------------------------------------------------------------------------------

    pub fn tree_rect(&self) -> Option<[f32; 4]> {
        let l = self.chrome.left?;
        let d = self.dpi;
        Some([l[0], l[1] + HEAD * d, l[2], l[3] - TREE_FOOT * d])
    }

    pub fn draw_left(&mut self) {
        let Some(l) = self.chrome.left else { return };
        let d = self.dpi;
        let tree_rect = self.tree_rect().unwrap_or(l);
        let row_h = TREE_ROW * d;
        let (mx, my) = (self.last_mouse.0 as f32, self.last_mouse.1 as f32);
        // Keep the scroll valid for the current size.
        let view_h = tree_rect[3] - tree_rect[1];
        self.tree.clamp(row_h, view_h);
        let font = px(14.0, d);
        let small = px(12.0, d);
        let current = self.listing.dir.clone();
        let pin = self.panels.pin_left;
        let pin_rect = self.chrome.rect_of(crate::chrome::Btn::PinLeft);
        let stats = self.listing.stats();
        let (shown, all) = (self.listing.len(), self.listing.all.len());
        let fs = self.folder_size.clone();
        let loading = self.loading.is_some();
        // The widest row decides how far the tree scrolls sideways (names that were not drawn yet are estimated).
        {
            let first = (self.tree.scroll / row_h).floor().max(0.0) as usize;
            let last = (first + (view_h / row_h).ceil() as usize + 1).min(self.tree.nodes.len());
            for i in first..last {
                if !self.tree.nodes[i].header && self.tree.nodes[i].text_w == 0.0 {
                    let w = self.text.width(&self.tree.nodes[i].name, font) as f32 / d;
                    self.tree.nodes[i].text_w = w.max(1.0);
                }
            }
            let widest = self.tree.nodes.iter().filter(|n| !n.header).map(|n| 10.0 + n.depth as f32 * 16.0 + 44.0 + if n.text_w > 0.0 { n.text_w } else { n.name.chars().count() as f32 * 7.5 } + 14.0).fold(0.0f32, f32::max);
            self.tree.content_w = widest * d;
            self.tree.clamp_h(tree_rect[2] - tree_rect[0]);
        }
        let hscroll = self.tree.hscroll;
        let (tree_focus, tree_sel) = (self.tree_focus, self.tree_sel.clone());
        let drag_target = self.drag.as_ref().and_then(|dr| dr.target.clone());
        let hsb = self.tree.hscrollbar(tree_rect, d);
        let hsb_hot = self.tree_hsb_drag.is_some() || hsb.map(|(t, _)| contains([t[0], t[1] - 4.0 * d, t[2], t[3] + 3.0 * d], mx, my)).unwrap_or(false);
        let sb = self.tree.scrollbar(tree_rect, row_h, d);
        let sb_hot = self.tree_sb_drag.is_some() || sb.map(|(t, _)| contains([t[0] - 4.0 * d, t[1], t[2] + 3.0 * d, t[3]], mx, my)).unwrap_or(false);
        let Some(r) = self.renderer.as_mut() else { return };
        let _ = r.fill_rect(l, rgb(pal::panel(), 1.0));
        let _ = r.fill_rect([l[2] - 1.0, l[1], l[2], l[3]], rgb(pal::edge(), 1.0));
        self.text.draw_tr(r, "Folders", font, l[0] + 12.0 * d, l[1] + 8.0 * d, rgb(pal::text(), 1.0));
        if let Some(pr) = pin_rect {
            let _ = r.fill_rect(pr, rgb(if pin { pal::accent() } else { pal::tile() }, 1.0));
            self.text.draw_centered_tr(r, "Pin", small, (pr[0] + pr[2]) / 2.0, pr[1] + (pr[3] - pr[1] - line_h(small)) / 2.0, rgb(if pin { nv_text::skin::current().on_accent() } else { pal::text() }, 1.0));
        }
        // Tree rows.
        r.set_clip(Some(tree_rect));
        let first = (self.tree.scroll / row_h).floor().max(0.0) as usize;
        let rows = (view_h / row_h).ceil() as usize + 1;
        for i in first..(first + rows).min(self.tree.nodes.len()) {
            let n = &self.tree.nodes[i];
            let y = tree_rect[1] + i as f32 * row_h - self.tree.scroll;
            let row = [tree_rect[0], y, tree_rect[2], y + row_h];
            if n.header {
                self.text.draw(r, &nv_text::tr(&n.name).to_uppercase(), small, l[0] + 12.0 * d - hscroll, y + (row_h - line_h(small)) / 2.0 + 3.0 * d, rgb(pal::dim(), 1.0));
                continue;
            }
            let is_current = crate::app::same_dir(&n.path, &current);
            let is_target = drag_target.as_ref().map(|t| crate::app::same_dir(&n.path, t)).unwrap_or(false);
            if is_target {
                let _ = r.fill_rect(row, rgb(pal::accent(), 0.5));
                outline(r, row, 1.5 * d, rgb(0x7DB4FF, 1.0));
            } else if is_current {
                let _ = r.fill_rect(row, rgb(pal::accent(), 0.28));
            } else if contains(row, mx, my) {
                let _ = r.fill_rect(row, rgb(pal::hover(), 1.0));
            }
            if tree_focus && !is_target && tree_sel.as_ref().map(|t| crate::app::same_dir(&n.path, t)).unwrap_or(false) {
                outline(r, row, 1.0, rgb(0xB8C4D8, 0.85));
            }
            let ix = l[0] + 10.0 * d + n.depth as f32 * 16.0 * d - hscroll;
            if n.kids {
                self.text.draw(r, if n.expanded { "▾" } else { "▸" }, small, ix + 2.0 * d, y + (row_h - line_h(small)) / 2.0, rgb(pal::dim(), 1.0));
            }
            let icon = [ix + 20.0 * d, y + 5.0 * d, ix + 36.0 * d, y + row_h - 5.0 * d];
            match n.icon {
                Icon::Folder | Icon::Documents | Icon::Pictures | Icon::Downloads | Icon::Desktop => draw_folder(r, [icon[0] - 2.0 * d, icon[1] - 2.0 * d, icon[2] + 2.0 * d, icon[3] + 2.0 * d], 1.0),
                Icon::Drive | Icon::Network => {
                    let _ = r.fill_rect([icon[0], icon[1] + 4.0 * d, icon[2], icon[3] - 2.0 * d], rgb(0x8A9099, 1.0));
                    let _ = r.fill_rect([icon[2] - 5.0 * d, icon[3] - 5.0 * d, icon[2] - 2.0 * d, icon[3] - 3.0 * d], rgb(0x59E08C, 1.0));
                }
                Icon::Removable => {
                    let _ = r.fill_rect([icon[0] + 2.0 * d, icon[1] + 3.0 * d, icon[2] - 2.0 * d, icon[3] - 2.0 * d], rgb(0x6C93C9, 1.0));
                }
            }
            // The whole name: what does not fit is reached with the sideways scroll bar (or Shift + wheel).
            self.text.draw(r, &n.name, font, ix + 42.0 * d, y + (row_h - line_h(font)) / 2.0, rgb(pal::text(), 1.0));
        }
        r.set_clip(None);
        // The tree's scroll bar (the folder list is longer than the panel once a few folders are open).
        if let Some((track, thumb)) = sb {
            let _ = r.fill_rect(track, rgb(0xFFFFFF, 0.05));
            let _ = r.fill_rect(thumb, rgb(0xFFFFFF, if sb_hot { 0.55 } else { 0.28 }));
        }
        if let Some((track, thumb)) = hsb {
            let _ = r.fill_rect(track, rgb(0xFFFFFF, 0.05));
            let _ = r.fill_rect(thumb, rgb(0xFFFFFF, if hsb_hot { 0.55 } else { 0.28 }));
        }
        // Folder data and size.
        let foot_top = l[3] - TREE_FOOT * d;
        let _ = r.fill_rect([l[0], foot_top, l[2], foot_top + 1.0], rgb(pal::edge(), 1.0));
        let mut y = foot_top + 10.0 * d;
        let lh = line_h(small) + 3.0 * d;
        let x = l[0] + 12.0 * d;
        let width = (l[2] - l[0] - 24.0 * d) as i32;
        let collection = self.listing.collection.as_ref().map(|c| c.data.name.clone());
        let name = collection.clone().or_else(|| self.listing.dir.file_name().map(|n| n.to_string_lossy().into_owned())).unwrap_or_else(|| self.listing.dir.display().to_string());
        let name = self.text.fit(&name, font, width);
        self.text.draw(r, &name, font, x, y, rgb(pal::text(), 1.0));
        y += line_h(font) + 4.0 * d;
        let mut rows: Vec<(String, String)> = vec![
            (nv_text::t("Items").into(), if loading { nv_text::t("reading…").into() } else { nv_text::tf("gallery.shown_of", &[&shown, &all]) }),
            (nv_text::t("Folders").into(), stats.folders.to_string()),
            (nv_text::t("Pictures").into(), stats.pictures.to_string()),
            (nv_text::t("Documents").into(), stats.documents.to_string()),
            (nv_text::t("Other files").into(), stats.other.to_string()),
        ];
        if collection.is_some() {
            rows.push(("Missing".into(), self.listing.missing.len().to_string()));
        } else {
            rows.push((nv_text::t("Files here").into(), fmt_bytes(stats.bytes)));
            rows.push((nv_text::t("Folder size").into(), format!("{}{}", fmt_bytes(fs.bytes), if fs.done { String::new() } else { " …".into() })));
        }
        for (k, v) in rows {
            self.text.draw(r, &k, small, x, y, rgb(pal::dim(), 1.0));
            let v = self.text.fit(&v, small, width - 96 * d as i32);
            self.text.draw(r, &v, small, x + 96.0 * d, y, rgb(pal::text(), 1.0));
            y += lh;
        }
        if fs.files + fs.folders > 0 {
            let line = nv_text::tf("gallery.files_folders_inside", &[&fs.files, &fs.folders]);
            self.text.draw(r, &line, small, x, y, rgb(pal::dim(), 1.0));
        }
    }

    /// A click in the left panel (not on its Pin button).
    pub fn left_click(&mut self, x: f32, y: f32, double: bool) {
        let Some(tr) = self.tree_rect() else { return };
        if !contains(tr, x, y) {
            return;
        }
        self.tree_press(x, y, double);
    }

    // ---- right panel ---------------------------------------------------------------------------------------

    /// The right panel's layout for the focused item (None when the panel is hidden).
    pub fn right_geo(&self) -> Option<RightGeo> {
        let p = self.chrome.right?;
        let d = self.dpi;
        let pad = 14.0 * d;
        let w = p[2] - p[0];
        let top = p[1] + HEAD * d - self.right_scroll;
        let mut y = top;
        let preview_h = ((w - 2.0 * pad) * 0.72).min(250.0 * d);
        let preview = [p[0] + pad, y, p[2] - pad, y + preview_h];
        y += preview_h + 10.0 * d;
        let name_y = y;
        y += line_h(px(16.0, d)) * self.title_lines((w - 2.0 * pad) as i32).len() as f32 + 4.0 * d;
        let facts_y = y;
        y += 2.0 * (line_h(px(12.0, d)) + 2.0 * d) + 8.0 * d;
        let hist = [p[0] + pad, y, p[2] - pad, y + 74.0 * d];
        y += 74.0 * d + 14.0 * d;
        let meta_head_y = y;
        y += 26.0 * d;
        let editable = self.sel.cursor.and_then(|c| self.listing.get(c)).map(|e| !e.is_dir()).unwrap_or(false);
        let mut fields = Vec::new();
        if editable {
            for f in Field::ALL {
                let row = [p[0] + pad, y, p[2] - pad, y + 30.0 * d];
                let value = [row[0] + 74.0 * d, row[1], row[2], row[3]];
                fields.push((f, row, value));
                y += 34.0 * d;
            }
        }
        y += 8.0 * d;
        let exif_head_y = y;
        y += 26.0 * d;
        let exif_y = y;
        let row_h = line_h(px(12.0, d)) + 4.0 * d;
        let n_exif = self.info.as_ref().map(|i| i.exif.len()).unwrap_or(0);
        y += n_exif as f32 * row_h + 20.0 * d;
        Some(RightGeo { panel: p, preview, name_y, facts_y, hist, meta_head_y, fields, exif_head_y, exif_y, row_h, content_h: y - top, view_h: p[3] - p[1] - HEAD * d })
    }

    /// What the right panel is titled: the name of the focused item (all of it), or how many are selected.
    fn panel_title(&self) -> String {
        let n = self.sel.count(&self.listing);
        if n > 1 {
            return nv_text::tf("gallery.items_selected", &[&n]);
        }
        self.sel.cursor.and_then(|c| self.listing.get(c)).map(|e| e.name.clone()).unwrap_or_default()
    }

    /// The title broken into lines that fit the panel (remembered, so asking again costs a shared handle, not a copy).
    pub fn title_lines(&self, width: i32) -> std::rc::Rc<[String]> {
        let title = self.panel_title();
        let big = px(16.0, self.dpi);
        let key = {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            (&title, width, big).hash(&mut h);
            h.finish()
        };
        let mut cache = self.title_cache.borrow_mut();
        if cache.0 != key || cache.1.is_empty() {
            let mut lines = crate::gfx::wrap(&title, big, width);
            lines.truncate(4);
            *cache = (key, std::rc::Rc::from(lines));
        }
        cache.1.clone()
    }

    pub fn draw_right(&mut self) {
        let Some(mut geo) = self.right_geo() else { return };
        let d = self.dpi;
        // Clamp the scroll to the content, then recompute with it.
        let max_scroll = (geo.content_h - geo.view_h).max(0.0);
        if self.right_scroll > max_scroll {
            self.right_scroll = max_scroll;
            if let Some(g) = self.right_geo() {
                geo = g;
            }
        }
        let p = geo.panel;
        let (font, small, big) = (px(14.0, d), px(12.0, d), px(16.0, d));
        let pad = 14.0 * d;
        let pin = self.panels.pin_right;
        let pin_rect = self.chrome.rect_of(crate::chrome::Btn::PinRight);
        let picked: Vec<_> = self.sel.entries(&self.listing).into_iter().map(|e| (e.id, e.name.clone(), e.size, e.kind, e.modified, e.ext.clone(), e.path.clone())).collect();
        let n_sel = self.sel.count(&self.listing);
        let focus = self.sel.cursor.and_then(|c| self.listing.get(c)).map(|e| (e.id, e.name.clone(), e.size, e.kind, e.modified, e.ext.clone()));
        let in_collection = self.listing.is_collection();
        let focus_missing = self.sel.cursor.and_then(|c| self.listing.get(c)).map(|e| self.listing.missing_of(&e.path)).unwrap_or(false);
        let info_ready = self.info.as_ref().filter(|i| Some(i.id) == self.info_for);
        let dims = info_ready.and_then(|i| i.dims);
        let exif: Vec<(String, String)> = info_ready.map(|i| i.exif.clone()).unwrap_or_default();
        let props: Vec<(Field, String)> = info_ready.and_then(|i| i.props.clone()).unwrap_or_default();
        let hist = focus.as_ref().and_then(|f| self.hist.get(&f.0)).cloned();
        let preview_ok = focus.as_ref().map(|f| self.preview_id == Some(f.0)).unwrap_or(false);
        let active = self.active.as_ref().map(|a| (a.focus.clone(), a.ti.clone(), a.error.is_some()));
        let (mx, my) = (self.last_mouse.0 as f32, self.last_mouse.1 as f32);
        let title_lines = self.title_lines((p[2] - p[0] - 2.0 * pad) as i32);
        let Some(r) = self.renderer.as_mut() else { return };
        let _ = r.fill_rect(p, rgb(pal::panel(), 1.0));
        let _ = r.fill_rect([p[0], p[1], p[0] + 1.0, p[3]], rgb(pal::edge(), 1.0));
        // The scrolling content, clipped under the fixed header.
        r.set_clip(Some([p[0], p[1] + HEAD * d, p[2], p[3]]));
        let width = (p[2] - p[0] - 2.0 * pad) as i32;
        match &focus {
            None => {
                self.text.draw_tr(r, "Nothing selected", font, p[0] + pad, geo.preview[1], rgb(pal::dim(), 1.0));
            }
            Some((id, name, size, kind, modified, ext)) => {
                // Preview.
                let pv = geo.preview;
                let _ = r.fill_rect(pv, rgb(pal::field(), 1.0));
                let key = if preview_ok { info::preview_key(*id) } else { *id };
                if *kind == Kind::Folder {
                    draw_folder(r, pv, 1.0);
                } else {
                    // Zoom, pan, animation controls, the turning 3D model: see `preview.rs`.
                    let clip = [p[0], p[1] + HEAD * d, p[2], p[3]];
                    crate::preview::draw(r, &mut self.text, &self.pv, pv, clip, *id, key, ext, d);
                }
                // Name and facts.
                // The whole name, over as many lines as it needs.
                for (k, line) in title_lines.iter().enumerate() {
                    self.text.draw(r, line, big, p[0] + pad, geo.name_y + k as f32 * line_h(big), rgb(pal::text(), 1.0));
                }
                let mut l1 = Vec::new();
                let mut l2 = Vec::new();
                if n_sel > 1 {
                    let total: u64 = picked.iter().map(|e| e.2).sum();
                    l1.push(nv_text::tf("gallery.total_size", &[&fmt_bytes(total)]));
                } else if *kind == Kind::Folder {
                    l1.push(nv_text::t("Folder").into());
                    l1.push(nv_text::tf("gallery.changed", &[&fmt_date(*modified)]));
                } else {
                    l1.push(type_label(&crate::model::Entry { id: *id, path: Default::default(), name: name.clone(), ext: ext.clone(), kind: *kind, size: *size, modified: *modified }));
                    if in_collection {
                        // Opening a collection reads only its own file: size and date come from the details read here.
                        l1.push(if focus_missing { nv_text::tr("missing").into_owned() } else { "in a collection".into() });
                    } else {
                        l1.push(fmt_bytes(*size));
                    }
                    if let Some((w, h)) = dims {
                        let mp = format!("{:.1}", w as f64 * h as f64 / 1e6);
                        l2.push(nv_text::tf("gallery.dimensions_mp", &[&w, &h, &mp]));
                    }
                    if !in_collection {
                        l2.push(nv_text::tf("gallery.changed", &[&fmt_date(*modified)]));
                    }
                }
                self.text.draw(r, &l1.join("  ·  "), small, p[0] + pad, geo.facts_y, rgb(pal::dim(), 1.0));
                self.text.draw(r, &l2.join("  ·  "), small, p[0] + pad, geo.facts_y + line_h(small) + 2.0 * d, rgb(pal::dim(), 1.0));
                // Histogram.
                let hb = geo.hist;
                let _ = r.fill_rect(hb, rgb(pal::field(), 1.0));
                if let Some(h) = &hist {
                    let cols = 128usize;
                    let (bw, bh) = ((hb[2] - hb[0]) / cols as f32, hb[3] - hb[1] - 4.0 * d);
                    let peak = h.peak as f32;
                    for c in 0..cols {
                        for (arr, col) in [(&h.r, 0xFF4B4B), (&h.g, 0x3DDC6A), (&h.b, 0x4B8BFF)] {
                            let v = (arr[c * 2] + arr[c * 2 + 1]) as f32 / 2.0;
                            let hh = (v / peak).min(1.0) * bh;
                            if hh >= 1.0 {
                                let x = hb[0] + c as f32 * bw;
                                let _ = r.fill_rect([x, hb[3] - 2.0 * d - hh, x + bw, hb[3] - 2.0 * d], rgb(col, 0.55));
                            }
                        }
                    }
                } else if *kind != Kind::Folder {
                    self.text.draw_centered_tr(r, "Histogram", small, (hb[0] + hb[2]) / 2.0, hb[1] + 26.0 * d, rgb(pal::dim(), 0.6));
                }
                outline(r, hb, 1.0, rgb(pal::edge(), 1.0));
                // Properties.
                if !geo.fields.is_empty() {
                    let head = if n_sel > 1 { nv_text::tf("gallery.properties_all", &[&n_sel]) } else { nv_text::t("Properties (editable)").to_string() };
                    self.text.draw(r, &head, font, p[0] + pad, geo.meta_head_y, rgb(pal::text(), 1.0));
                    for (f, row, value) in &geo.fields {
                        self.text.draw(r, &nv_text::tr(f.label()), small, row[0], row[1] + (row[3] - row[1] - line_h(small)) / 2.0, rgb(pal::dim(), 1.0));
                        let v = props.iter().find(|(k, _)| k == f).map(|(_, v)| v.clone()).unwrap_or_default();
                        let editing = active.as_ref().filter(|(fo, _, _)| *fo == Focus::Meta(*f));
                        if *f == Field::Rating {
                            let stars: u32 = v.parse().unwrap_or(0);
                            let _ = r.fill_rect(*value, rgb(pal::field(), 1.0));
                            outline(r, *value, 1.0, rgb(if contains(*value, mx, my) { pal::accent() } else { pal::edge() }, 1.0));
                            for s in 0..5u32 {
                                let c = if s < stars { rgb(pal::star(), 1.0) } else { rgb(0x555A62, 1.0) };
                                self.text.draw(r, "★", px(17.0, d), value[0] + 8.0 * d + s as f32 * 24.0 * d, value[1] + (value[3] - value[1] - line_h(px(17.0, d))) / 2.0, c);
                            }
                        } else {
                            let (t, ti): (String, Option<&TextInput>) = match &editing {
                                Some((_, ti, _)) => (ti.text(), Some(ti)),
                                None => (v, None),
                            };
                            draw_box(r, &mut self.text, *value, &t, ti, if info_ready.is_some() { "—" } else { "" }, small, d, editing.map(|e| e.2).unwrap_or(false));
                        }
                    }
                }
                // EXIF.
                if !exif.is_empty() {
                    self.text.draw_tr(r, "EXIF", font, p[0] + pad, geo.exif_head_y, rgb(pal::text(), 1.0));
                    let label_w = (84.0 * d) as i32;
                    for (i, (k, v)) in exif.iter().enumerate() {
                        let y = geo.exif_y + i as f32 * geo.row_h;
                        self.text.draw_tr(r, k, small, p[0] + pad, y, rgb(pal::dim(), 1.0));
                        let v = self.text.fit(v, small, width - label_w);
                        self.text.draw(r, &v, small, p[0] + pad + label_w as f32, y, rgb(pal::text(), 1.0));
                    }
                } else if info_ready.is_none() && *kind != Kind::Folder {
                    self.text.draw_tr(r, "reading details…", small, p[0] + pad, geo.exif_head_y, rgb(pal::dim(), 0.7));
                }
            }
        }
        r.set_clip(None);
        // Fixed header.
        let head = [p[0], p[1], p[2], p[1] + HEAD * d];
        let _ = r.fill_rect(head, rgb(pal::panel(), 1.0));
        let _ = r.fill_rect([head[0], head[3] - 1.0, head[2], head[3]], rgb(pal::edge(), 1.0));
        self.text.draw_tr(r, "Details", font, p[0] + pad, p[1] + 8.0 * d, rgb(pal::text(), 1.0));
        if let Some(pr) = pin_rect {
            let _ = r.fill_rect(pr, rgb(if pin { pal::accent() } else { pal::tile() }, 1.0));
            self.text.draw_centered_tr(r, "Pin", small, (pr[0] + pr[2]) / 2.0, pr[1] + (pr[3] - pr[1] - line_h(small)) / 2.0, rgb(if pin { nv_text::skin::current().on_accent() } else { pal::text() }, 1.0));
        }
    }

    /// A click in the right panel: start editing a property, or set the star rating.
    pub fn right_click_panel(&mut self, x: f32, y: f32) {
        let Some(geo) = self.right_geo() else { return };
        if y < geo.panel[1] + HEAD * self.dpi {
            return;
        }
        let d = self.dpi;
        for (f, _row, value) in &geo.fields {
            if !contains(*value, x, y) {
                continue;
            }
            if *f == Field::Rating {
                let current: u32 = self.info.as_ref().and_then(|i| i.props.as_ref()).and_then(|p| p.iter().find(|(k, _)| *k == Field::Rating).map(|(_, v)| v.parse().unwrap_or(0))).unwrap_or(0);
                let star = (((x - value[0] - 4.0 * d) / (24.0 * d)).floor() as i32 + 1).clamp(0, 5) as u32;
                // Clicking the star that is already the rating clears it.
                let stars = if star == current { 0 } else { star };
                self.write_meta(Field::Rating, &stars.to_string());
            } else {
                let current = self.info.as_ref().and_then(|i| i.props.as_ref()).and_then(|p| p.iter().find(|(k, _)| k == f).map(|(_, v)| v.clone())).unwrap_or_default();
                self.active = Some(Active { focus: Focus::Meta(*f), ti: TextInput::selected(&current), error: None });
                nv_win::invalidate(self.hwnd);
            }
            return;
        }
    }

    pub fn finish_meta(&mut self, field: Field, text: &str) {
        self.write_meta(field, text);
    }

    /// Write a property to every selected file (or the focused one). A folded image sequence gets it on every frame, not
    /// just on the one the tile shows.
    pub fn write_meta(&mut self, field: Field, value: &str) {
        let targets: Vec<std::path::PathBuf> = self.picked_pictures();
        if targets.is_empty() {
            return;
        }
        let mut failed: Option<String> = None;
        let mut ok = 0;
        for p in &targets {
            match nv_win::props::write(p, field, value) {
                Ok(()) => ok += 1,
                Err(e) => failed = Some(e),
            }
        }
        let field_name = nv_text::tr(field.label()).into_owned();
        match failed {
            Some(e) if ok == 0 => self.toast(nv_text::tf("toast.cant_save_field", &[&field_name, &e])),
            Some(e) => self.toast(nv_text::tf("toast.saved_some_failed", &[&ok, &targets.len(), &e])),
            None if targets.len() > 1 => self.toast(nv_text::tf("toast.field_saved_n", &[&field_name, &targets.len()])),
            None => self.toast(nv_text::tf("toast.field_saved", &[&field_name])),
        }
        // Read it back (also shows what the file really kept).
        self.info_for = None;
        self.info = None;
        nv_win::set_timer(self.hwnd, crate::app::TIMER_INFO, 60);
    }
}
