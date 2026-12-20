//! The layer panel (`Ctrl+L`): every layer of a PSD / XCF / OpenRaster file with an eye, a name and an opacity slider.
//!
//!  * click the eye or the name: layer on / off (a group switches as one); the arrow folds a group;
//!  * drag the slider: opacity 0..1 (double click: as the file has it, triple click: 0); right click on a row: only this layer;
//!  * the filter box narrows the list by name; the pointer resting on a row **highlights** that layer on the picture (the rest is
//!    dimmed, an outline marks its box), even when it is switched off;
//!  * *Save* writes what is on screen as a picture with the video-snapshot settings (transparency is kept when the format can carry it,
//!    otherwise the picture is put on the viewer's canvas colour).
//!
//! The pixels are put together on a worker thread (`nv_codecs::layerdoc::compose`); one job runs at a time and a change made while
//! it runs starts the next one when it ends, so dragging a slider never queues up work. The picture on screen is replaced by uploading
//! the flattened result under the same id; leaving the file (or closing the panel) drops that texture so the file's own picture
//! is read again.

use super::*;
use nv_codecs::layerdoc::{self, LayerDoc};
use crate::spine::thumb_id;
use nv_core::layers::LayerSet;

#[derive(Clone, PartialEq, Debug)]
pub enum State {
    /// The picture in front has no layers (or the panel is off).
    Idle,
    Loading,
    Failed(String),
    Ready,
}

pub struct Layers {
    pub open: bool,
    pub state: State,
    /// The file the state below belongs to.
    pub path: Option<PathBuf>,
    pub doc: Option<Arc<LayerDoc>>,
    pub set: LayerSet,
    /// First row shown.
    pub scroll: usize,
    pub filter_focus: bool,
    /// Spine: the opacity number being typed: (row, digits, nothing typed yet so the first digit replaces the number).
    pub edit: Option<(usize, String, bool)>,
    pub hot: Option<Hit>,
    /// The row whose slider is being dragged.
    pub drag: Option<usize>,
    /// The rows are the slots of the Spine skeleton on screen, not the layers of a file.
    pub rig_mode: bool,
    doc_rx: Option<mpsc::Receiver<(PathBuf, Result<LayerDoc, String>)>>,
    img_rx: Option<mpsc::Receiver<(u64, nv_codecs::Image)>>,
    gen: u64,
    busy: bool,
    dirty: bool,
    /// The texture on the GPU is one this panel made (not the file's own picture).
    applied: bool,
    /// Set by a test (`NUVIEWER_TEST=1`): the title says what the panel shows.
    test: bool,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Hit {
    Eye(usize),
    Fold(usize),
    Name(usize),
    Slider(usize),
    Filter,
    ClearFilter,
    Close,
    AllOn,
    AllOff,
    Reset,
    Save,
    AnimPrev,
    AnimNext,
    SkinNext,
    Play,
    Speed,
    Loop,
    PingPong,
    Frames,
    Webm,
    /// The scroll bar's track (a click goes to that place in the list).
    Scroll,
    /// Spine: the Animation and Skin boxes (each opens a list), and a row's opacity number.
    AnimPick,
    SkinPick,
    Num(usize),
}

impl Layers {
    pub fn new() -> Layers {
        Layers { open: false, state: State::Idle, path: None, doc: None, set: LayerSet::default(), scroll: 0, filter_focus: false, edit: None, hot: None, drag: None, rig_mode: false, doc_rx: None, img_rx: None, gen: 0, busy: false, dirty: false, applied: false, test: std::env::var_os("NUVIEWER_TEST").is_some() }
    }
}

fn inside(r: &[f32; 4], x: f32, y: f32) -> bool {
    x >= r[0] && x < r[2] && y >= r[1] && y < r[3]
}

/// Everything clickable, from the window size.
pub struct Lay {
    pub panel: [f32; 4],
    close: [f32; 4],
    filter: [f32; 4],
    clear: [f32; 4],
    buttons: [[f32; 4]; 4],
    /// Spine: more buttons, and the line above the list.
    extras: Vec<([f32; 4], Hit, &'static str)>,
    info: [f32; 4],
    pub list: [f32; 4],
    pub row_h: f32,
    footer: [f32; 4],
    d: f32,
}

/// The parts of one row.
struct RowGeo {
    row: [f32; 4],
    fold: [f32; 4],
    eye: [f32; 4],
    name: [f32; 4],
    slider: [f32; 4],
    /// A Spine slot's thumbnail (empty otherwise), and where the name's text starts (after it).
    thumb: [f32; 4],
    text_x: f32,
    /// Spine: the opacity number box (empty otherwise).
    num: [f32; 4],
}

/// Slot thumbnails in the Spine panel (made by `spine::slot_thumb`, 1 ms for a whole skeleton): off, the rows are plainer and the
/// names get the room. Flip to compare.
const SPINE_THUMBS: bool = false;

impl App {
    pub fn layers_visible(&self) -> bool {
        self.layers.open && self.mode == Mode::Viewer && !self.folder.files.is_empty() && self.layers.state != State::Idle
    }

    /// The panel has its see-through, square look for every kind of content (layers of a picture, Spine, Live2D).
    pub fn panel_ui(&self) -> bool {
        true
    }

    /// Header, the two boxes of a skeleton / model (animation and skin, motion and expression), filter, three icon buttons, the list,
    /// a note if the reader has one, and the buttons at the foot (Export for a skeleton or model, Save for a layered picture).
    fn layers_layout_new(&self, w: f32, h: f32, d: f32) -> Lay {
        let width = (340.0 * d).min(w * 0.6);
        let panel = [w - width - 12.0 * d, 12.0 * d, w - 12.0 * d, (h - 12.0 * d).max(160.0 * d)];
        let pad = 12.0 * d;
        let (l, r) = (panel[0] + pad, panel[2] - pad);
        let close = [panel[2] - 8.0 * d - 32.0 * d, panel[1] + 8.0 * d, panel[2] - 8.0 * d, panel[1] + 40.0 * d];
        let half = (r - l - 8.0 * d) / 2.0;
        let mut y = panel[1] + 48.0 * d;
        let mut extras = Vec::new();
        if self.layers.rig_mode {
            extras.push(([l, y, l + half, y + 32.0 * d], Hit::AnimPick, if self.spine_active() { "Anim" } else { "Motion" }));
            extras.push(([l + half + 8.0 * d, y, r, y + 32.0 * d], Hit::SkinPick, if self.spine_active() { "Skin" } else { "Expr" }));
            y += 40.0 * d;
        }
        let filter = [l, y, r, y + 28.0 * d];
        let clear = [filter[2] - 24.0 * d, filter[1], filter[2], filter[3]];
        let by = filter[3] + 8.0 * d;
        let sq = |x: f32| [x, by, x + 32.0 * d, by + 32.0 * d];
        let buttons = [sq(l), sq(l + 38.0 * d), [0.0; 4], sq(r - 32.0 * d)];
        let ey = panel[3] - pad - 32.0 * d;
        if self.layers.rig_mode {
            extras.push(([l, ey, l + half, ey + 32.0 * d], Hit::Frames, "PNG frames"));
            extras.push(([l + half + 8.0 * d, ey, r, ey + 32.0 * d], Hit::Webm, "WebM alpha"));
        } else {
            extras.push(([l, ey, r, ey + 32.0 * d], Hit::Save, "Save picture"));
        }
        // What the reader does not do, in two lines above the buttons.
        let has_note = match (&self.layers.doc, self.layers.rig_mode) {
            (Some(doc), _) => !doc.note.is_empty(),
            (None, true) => self.anim_note().starts_with("Not applied"),
            _ => false,
        };
        let note_h = if has_note { 36.0 * d } else { 0.0 };
        let footer = [l, ey - 8.0 * d - note_h, r, ey - 8.0 * d];
        // The list leaves a strip on its right for the scroll bar.
        let list = [l, by + 40.0 * d, r - 12.0 * d, footer[1] - 4.0 * d];
        Lay { panel, close, filter, clear, buttons, extras, info: [0.0; 4], list, row_h: 30.0 * d, footer, d }
    }
    pub fn layers_layout(&self) -> Lay {
        let (w, h) = self.renderer.size();
        let (w, h, d) = (w as f32, h as f32, self.gallery.dpi);
        if self.panel_ui() {
            return self.layers_layout_new(w, h, d);
        }
        let width = (340.0 * d).min(w * 0.6);
        let panel = [w - width - 8.0 * d, 8.0 * d, w - 8.0 * d, (h - 8.0 * d).max(120.0 * d)];
        let pad = 10.0 * d;
        let (l, r) = (panel[0] + pad, panel[2] - pad);
        let close = [r - 24.0 * d, panel[1] + 8.0 * d, r, panel[1] + 32.0 * d];
        let filter = [l, panel[1] + 40.0 * d, r, panel[1] + 68.0 * d];
        let clear = [filter[2] - 24.0 * d, filter[1], filter[2], filter[3]];
        let bw = (r - l - 3.0 * 6.0 * d) / 4.0;
        let by = filter[3] + 8.0 * d;
        let buttons = std::array::from_fn(|i| [l + i as f32 * (bw + 6.0 * d), by, l + i as f32 * (bw + 6.0 * d) + bw, by + 26.0 * d]);
        let footer_h = 76.0 * d;
        let mut extras = Vec::new();
        let mut top = by + 34.0 * d;
        let mut info = [0.0; 4];
        if self.layers.rig_mode {
            // A Spine skeleton plays from the bar at the bottom (play, track, speed, loop, ping-pong), so the panel keeps only what
            // chooses and exports; Live2D has no bar yet and keeps its play buttons here.
            let rows: Vec<&[(Hit, &'static str)]> = if self.spine_active() {
                vec![&[(Hit::AnimPrev, "\u{25C2} Anim"), (Hit::AnimNext, "Anim \u{25B8}"), (Hit::SkinNext, "Skin \u{25B8}")], &[(Hit::Frames, "PNG frames"), (Hit::Webm, "WebM alpha")]]
            } else {
                vec![&[(Hit::AnimPrev, "\u{25C2} Anim"), (Hit::AnimNext, "Anim \u{25B8}"), (Hit::SkinNext, "Skin \u{25B8}"), (Hit::Play, "Play / Pause")], &[(Hit::Speed, "Speed"), (Hit::Loop, "Loop"), (Hit::PingPong, "Ping-pong")], &[(Hit::Frames, "PNG frames"), (Hit::Webm, "WebM alpha")]]
            };
            for row in rows {
                for (i, (hit, label)) in row.iter().enumerate() {
                    extras.push(([l + i as f32 * (bw + 6.0 * d), top, l + i as f32 * (bw + 6.0 * d) + bw, top + 26.0 * d], *hit, *label));
                }
                top += 32.0 * d;
            }
            info = [l, top, r, top + 22.0 * d];
            top += 26.0 * d;
        }
        let list = [l, top, r, panel[3] - footer_h - 6.0 * d];
        let footer = [l, panel[3] - footer_h, r, panel[3] - 6.0 * d];
        Lay { panel, close, filter, clear, buttons, extras, info, list, row_h: 26.0 * d, footer, d }
    }

    fn layers_row_geo(&self, lay: &Lay, slot: usize, depth: u32) -> RowGeo {
        let d = lay.d;
        let top = lay.list[1] + slot as f32 * lay.row_h;
        let row = [lay.list[0], top, lay.list[2], top + lay.row_h];
        let x0 = row[0] + depth as f32 * 12.0 * d;
        let fold = [x0, top, x0 + 16.0 * d, top + lay.row_h];
        let eye = [fold[2], top, fold[2] + 24.0 * d, top + lay.row_h];
        // Spine: the opacity has a number box after the slider.
        let spine = self.panel_ui();
        let num = if spine { [row[2] - 52.0 * d, top + 3.0 * d, row[2] - 4.0 * d, top + lay.row_h - 3.0 * d] } else { [row[2], top, row[2], top] };
        let slider = if spine { [num[0] - 80.0 * d, top + 4.0 * d, num[0] - 8.0 * d, top + lay.row_h - 4.0 * d] } else { [row[2] - 92.0 * d, top + 4.0 * d, row[2] - 4.0 * d, top + lay.row_h - 4.0 * d] };
        let name = [eye[2] + 2.0 * d, top, slider[0] - 8.0 * d, top + lay.row_h];
        let has_thumb = SPINE_THUMBS && spine;
        let thumb = if has_thumb { [name[0], top + 3.0 * d, name[0] + 20.0 * d, top + lay.row_h - 3.0 * d] } else { [name[0], top, name[0], top] };
        let text_x = if has_thumb { thumb[2] + 6.0 * d } else { name[0] };
        RowGeo { row, fold, eye, name, slider, thumb, text_x, num }
    }

    fn layers_slots(&self, lay: &Lay) -> usize {
        ((lay.list[3] - lay.list[1]) / lay.row_h).floor().max(1.0) as usize
    }

    /// The rows now in the list, and the first one shown (kept inside what exists).
    fn layers_rows(&mut self, lay: &Lay) -> Vec<nv_core::layers::Row> {
        let rows = self.layers.set.rows();
        let slots = self.layers_slots(lay);
        self.layers.scroll = self.layers.scroll.min(rows.len().saturating_sub(slots));
        rows
    }

    // ---- opening, closing, following the picture ---------------------------------------------------------------------------

    pub fn toggle_layers(&mut self) {
        if self.layers.open {
            self.layers_close();
            return;
        }
        let Some(path) = self.folder.files.get(self.folder.index).cloned() else { return };
        let ext = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
        if !layerdoc::is_layered_ext(&ext) && !self.anim_active() {
            self.toast("This picture has no layers we can show (PSD, XCF and OpenRaster files do)");
            return;
        }
        self.layers.open = true;
        self.layers_sync();
        invalidate(self.hwnd);
    }

    pub fn layers_close(&mut self) {
        self.layers.open = false;
        self.layers.filter_focus = false;
        self.layers.edit = None;
        self.layers.set.hover = None;
        self.spine_set_highlight(None);
        self.layers_leave_file();
        self.layers.state = State::Idle;
        self.layers.path = None;
        invalidate(self.hwnd);
    }

    /// Stop what belongs to the file we were on; its edited texture must not stay on the GPU as if it were the file's picture.
    fn layers_leave_file(&mut self) {
        self.layers.gen += 1;
        self.layers.doc_rx = None;
        self.layers.img_rx = None;
        self.layers.busy = false;
        self.layers.dirty = false;
        self.layers.drag = None;
        if self.layers.applied {
            self.layers.applied = false;
            if let Some(p) = self.layers.path.clone() {
                let id = path_id(&p);
                self.renderer.forget(id);
                self.sizes.remove(&id);
                self.refresh();
            }
        }
        self.layers.doc = None;
        self.layers.set = LayerSet::default();
        self.layers.scroll = 0;
    }

    /// The graphics device was lost: a flattened picture that was on the card is made again from the same
    /// layer set (the user's choices are untouched).
    pub fn layers_after_loss(&mut self) {
        if !self.layers.applied {
            return;
        }
        self.layers.applied = false;
        self.layers.dirty = true;
        self.layers_kick();
    }

    /// Called often (every redraw and wake-up): follow the picture in front, collect finished work.
    pub fn layers_sync(&mut self) {
        if !self.layers.open {
            return;
        }
        let cur = self.folder.files.get(self.folder.index).cloned();
        let rig_here = cur.is_some() && self.anim_path() == cur;
        if self.layers.path != cur || rig_here != self.layers.rig_mode {
            self.layers_leave_file();
            self.layers.path = cur.clone();
            self.layers.rig_mode = rig_here;
            if rig_here {
                // The slots of the skeleton, top of the draw order first.
                let names: Vec<(String, String)> = self.anim_nodes();
                let nodes: Vec<nv_core::layers::Node> = names.into_iter().map(|(name, mode)| nv_core::layers::Node { name, parent: None, group: false, on0: true, opacity0: 1.0, on: true, opacity: 1.0, bounds: None, mode }).collect();
                let n = nodes.len();
                self.layers.set = LayerSet { nodes, hover: None, solo: None, filter: String::new(), collapsed: vec![false; n] };
                self.layers.state = State::Ready;
                invalidate(self.hwnd);
                return;
            }
            let layered = cur.as_ref().and_then(|p| p.extension()).map(|e| layerdoc::is_layered_ext(&e.to_string_lossy())).unwrap_or(false);
            match (cur, layered) {
                (Some(p), true) => {
                    self.layers.state = State::Loading;
                    let (tx, rx) = mpsc::channel();
                    let wake = self.wake.clone();
                    self.layers.doc_rx = Some(rx);
                    std::thread::spawn(move || {
                        let r = layerdoc::read(&p);
                        let _ = tx.send((p, r));
                        wake();
                    });
                }
                _ => self.layers.state = State::Idle,
            }
            invalidate(self.hwnd);
        }
        if let Some(rx) = &self.layers.doc_rx {
            if let Ok((p, r)) = rx.try_recv() {
                self.layers.doc_rx = None;
                if self.layers.path.as_ref() == Some(&p) {
                    match r {
                        Ok(doc) => {
                            self.layers.set = LayerSet::from_doc(&doc);
                            self.layers.doc = Some(Arc::new(doc));
                            self.layers.state = State::Ready;
                        }
                        Err(e) => self.layers.state = State::Failed(e),
                    }
                    invalidate(self.hwnd);
                }
            }
        }
        let mut done = None;
        if let Some(rx) = &self.layers.img_rx {
            if let Ok(r) = rx.try_recv() {
                done = Some(r);
            }
        }
        if let Some((gen, img)) = done {
            self.layers.img_rx = None;
            self.layers.busy = false;
            if gen == self.layers.gen {
                if let Some(p) = self.layers.path.clone() {
                    let id = path_id(&p);
                    match self.renderer.upload(id, &img) {
                        Ok(()) => {
                            self.layers.applied = true;
                            self.renderer.show(id);
                            invalidate(self.hwnd);
                        }
                        Err(e) => {
                            if self.renderer.is_lost() {
                                // The card went away, not the picture: make it again after the recovery.
                                self.layers.dirty = true;
                            } else {
                                self.layers.state = State::Failed(format!("the flattened picture does not fit the graphics card: {e}"));
                                self.layers.dirty = false;
                            }
                        }
                    }
                }
            }
            if self.layers.dirty {
                self.layers_kick();
            }
        }
    }

    /// The choice changed (or the highlight moved): put the picture together again, once the previous job is done.
    pub fn layers_changed(&mut self) {
        if self.layers.rig_mode {
            let hover = self.layers.set.hover;
            self.spine_set_highlight(hover);
            let eff: Vec<_> = self.layers.set.eff(true).into_iter().rev().collect();
            self.anim_apply(&eff);
            invalidate(self.hwnd);
            return;
        }
        self.layers.dirty = true;
        self.layers_kick();
        invalidate(self.hwnd);
    }

    fn layers_kick(&mut self) {
        if self.layers.busy || !self.layers.dirty {
            return;
        }
        let Some(doc) = self.layers.doc.clone() else { return };
        self.layers.dirty = false;
        self.layers.busy = true;
        let eff = self.layers.set.eff(true);
        let (tx, rx) = mpsc::channel();
        let wake = self.wake.clone();
        let gen = self.layers.gen;
        self.layers.img_rx = Some(rx);
        std::thread::spawn(move || {
            let mut img = layerdoc::flatten(&doc, &eff);
            img.apply_display_colour();
            let _ = tx.send((gen, img));
            wake();
        });
    }

    // ---- mouse and keys --------------------------------------------------------------------------------------------------------

    /// Is (x, y) on the panel?
    pub fn layers_blocks(&self, x: i32, y: i32) -> bool {
        self.layers_visible() && inside(&self.layers_layout().panel, x as f32, y as f32)
    }

    fn layers_hit(&mut self, x: i32, y: i32) -> Option<Hit> {
        let lay = self.layers_layout();
        let (fx, fy) = (x as f32, y as f32);
        if !inside(&lay.panel, fx, fy) {
            return None;
        }
        if inside(&lay.close, fx, fy) {
            return Some(Hit::Close);
        }
        if self.panel_ui() && fx >= lay.list[2] && fx < lay.list[2] + 12.0 * lay.d && fy >= lay.list[1] && fy < lay.list[3] {
            return Some(Hit::Scroll);
        }
        if !self.layers.set.filter.is_empty() && inside(&lay.clear, fx, fy) {
            return Some(Hit::ClearFilter);
        }
        if inside(&lay.filter, fx, fy) {
            return Some(Hit::Filter);
        }
        for (r, hit, _) in &lay.extras {
            if inside(r, fx, fy) {
                return Some(*hit);
            }
        }
        let which = if self.panel_ui() { [Hit::AllOn, Hit::AllOff, Hit::Reset, Hit::Reset] } else { [Hit::AllOn, Hit::AllOff, Hit::Reset, Hit::Save] };
        for (i, b) in lay.buttons.iter().enumerate() {
            if inside(b, fx, fy) {
                return Some(which[i]);
            }
        }
        if inside(&lay.list, fx, fy) && self.layers.state == State::Ready {
            let rows = self.layers_rows(&lay);
            let slot = ((fy - lay.list[1]) / lay.row_h) as usize;
            if let Some(r) = rows.get(self.layers.scroll + slot) {
                let g = self.layers_row_geo(&lay, slot, r.depth);
                let i = r.index;
                if inside(&g.slider, fx - 6.0 * lay.d, fy) || inside(&g.slider, fx + 6.0 * lay.d, fy) {
                    return Some(Hit::Slider(i));
                }
                if self.layers.set.nodes[i].group && inside(&g.fold, fx, fy) {
                    return Some(Hit::Fold(i));
                }
                if inside(&g.eye, fx, fy) {
                    return Some(Hit::Eye(i));
                }
                if g.num[2] > g.num[0] && inside(&g.num, fx, fy) {
                    return Some(Hit::Num(i));
                }
                return Some(Hit::Name(i));
            }
        }
        None
    }

    /// The row a hit belongs to (what gets highlighted).
    fn layers_row_of(h: Hit) -> Option<usize> {
        match h {
            Hit::Eye(i) | Hit::Fold(i) | Hit::Name(i) | Hit::Slider(i) | Hit::Num(i) => Some(i),
            _ => None,
        }
    }

    /// Pointer moved over the window.
    pub fn layers_hover(&mut self, x: i32, y: i32, left_down: bool) {
        if !self.layers_visible() {
            return;
        }
        let hit = if self.layers.drag.is_some() { self.layers.hot } else { self.layers_hit(x, y) };
        let hover = hit.and_then(Self::layers_row_of);
        let changed = hit != self.layers.hot || hover != self.layers.set.hover;
        self.layers.hot = hit;
        if hover != self.layers.set.hover {
            self.layers.set.hover = hover;
            if self.layers.state == State::Ready {
                self.layers_changed();
            }
        }
        let _ = left_down;
        if changed {
            invalidate(self.hwnd);
        }
    }

    fn layers_set_slider(&mut self, i: usize, x: i32) {
        let lay = self.layers_layout();
        let rows = self.layers.set.rows();
        let Some(slot) = rows.iter().skip(self.layers.scroll).position(|r| r.index == i) else { return };
        let g = self.layers_row_geo(&lay, slot, rows[self.layers.scroll + slot].depth);
        let v = ((x as f32 - g.slider[0]) / (g.slider[2] - g.slider[0])).clamp(0.0, 1.0);
        let v = if v > 0.985 { 1.0 } else if v < 0.015 { 0.0 } else { v };
        self.layers.set.set_opacity(i, v);
        self.layers_changed();
    }

    /// Left press. True when the panel took it.
    pub fn layers_press(&mut self, x: i32, y: i32, ctrl: bool) -> bool {
        if !self.layers_visible() {
            return false;
        }
        let Some(hit) = self.layers_hit(x, y) else {
            let inside_panel = self.layers_blocks(x, y);
            if inside_panel {
                self.layers.filter_focus = false;
                self.layers_commit_edit();
            }
            return inside_panel;
        };
        if !matches!(hit, Hit::Num(_)) {
            self.layers_commit_edit();
        }
        self.layers.filter_focus = hit == Hit::Filter;
        match hit {
            Hit::Close => self.layers_close(),
            Hit::Filter => {}
            Hit::ClearFilter => {
                self.layers.set.filter.clear();
                self.layers.scroll = 0;
            }
            Hit::AllOn => {
                self.layers.set.set_all(true);
                self.layers_changed();
            }
            Hit::AllOff => {
                self.layers.set.set_all(false);
                self.layers_changed();
            }
            Hit::Reset => {
                self.layers.set.reset_all();
                self.layers_changed();
            }
            Hit::Save => {
                self.layers_save();
            }
            Hit::AnimPrev => self.anim_step(-1),
            Hit::AnimNext => self.anim_step(1),
            Hit::SkinNext => self.anim_skin(),
            Hit::Play => self.anim_play(),
            Hit::Speed => self.cycle_speed(),
            Hit::Loop => self.toggle_loop(),
            Hit::PingPong => self.toggle_pingpong(),
            Hit::Frames => self.anim_frames(),
            Hit::Webm => self.anim_webm(),
            Hit::Scroll => {
                let lay = self.layers_layout();
                let total = self.layers.set.rows().len();
                let slots = self.layers_slots(&lay);
                if total > slots {
                    let frac = ((y as f32 - lay.list[1]) / (lay.list[3] - lay.list[1]).max(1.0)).clamp(0.0, 1.0);
                    self.layers.scroll = ((frac * total as f32) as usize).saturating_sub(slots / 2).min(total - slots);
                }
            }
            Hit::AnimPick | Hit::SkinPick => {
                let lay = self.layers_layout();
                if let Some((r, _, _)) = lay.extras.iter().find(|(_, h, _)| *h == hit) {
                    if self.spine_active() {
                        self.spine_pick(hit == Hit::SkinPick, r[0] as i32, r[2] as i32, r[3] as i32);
                    } else {
                        self.l2d_pick(hit == Hit::SkinPick, r[0] as i32, r[2] as i32, r[3] as i32);
                    }
                }
            }
            // The number box: type a value (0 to 100), Enter or a click elsewhere takes it, Esc leaves it.
            Hit::Num(i) => {
                if self.layers.edit.as_ref().map(|e| e.0) != Some(i) {
                    self.layers_commit_edit();
                    let pct = format!("{:.0}", self.layers.set.nodes[i].opacity * 100.0);
                    self.layers.edit = Some((i, pct, true));
                }
            }
            Hit::Fold(i) => self.layers.set.toggle_fold(i),
            Hit::Eye(i) => {
                self.layers.set.toggle(i);
                self.layers_changed();
            }
            Hit::Name(i) => {
                if ctrl {
                    self.layers.set.toggle_solo(i);
                } else {
                    self.layers.set.toggle(i);
                }
                self.layers_changed();
            }
            Hit::Slider(i) => {
                self.layers.drag = Some(i);
                self.layers.hot = Some(hit);
                self.layers_set_slider(i, x);
            }
        }
        invalidate(self.hwnd);
        true
    }

    /// Second quick press on a slider: back to what the file says. Third: nothing.
    pub fn layers_double(&mut self, x: i32, y: i32) -> bool {
        if !self.layers_visible() {
            return false;
        }
        if let Some(Hit::Slider(i)) = self.layers_hit(x, y) {
            self.layers.drag = None;
            self.layers.set.reset_one(i);
            self.layers_changed();
            return true;
        }
        self.layers_press(x, y, false)
    }

    pub fn layers_triple(&mut self, x: i32, y: i32) -> bool {
        if !self.layers_visible() {
            return false;
        }
        if let Some(Hit::Slider(i)) = self.layers_hit(x, y) {
            self.layers.drag = None;
            self.layers.set.clear_one(i);
            self.layers_changed();
            return true;
        }
        self.layers_blocks(x, y)
    }

    /// Mouse moved with a button down. True when a slider drag took it.
    pub fn layers_drag(&mut self, x: i32, left_down: bool) -> bool {
        let Some(i) = self.layers.drag else { return false };
        if !left_down {
            self.layers.drag = None;
            return true;
        }
        self.layers_set_slider(i, x);
        true
    }

    pub fn layers_release(&mut self) -> bool {
        self.layers.drag.take().is_some()
    }

    pub fn layers_right_click(&mut self, x: i32, y: i32) -> bool {
        if !self.layers_visible() {
            return false;
        }
        if let Some(h) = self.layers_hit(x, y) {
            if let Some(i) = Self::layers_row_of(h) {
                self.layers.set.toggle_solo(i);
                self.layers_changed();
            }
        }
        self.layers_blocks(x, y)
    }

    pub fn layers_wheel(&mut self, delta: i32) {
        let notches = (delta as f32 / 120.0 * 3.0).round() as isize;
        let lay = self.layers_layout();
        let rows = self.layers.set.rows().len();
        let max = rows.saturating_sub(self.layers_slots(&lay));
        self.layers.scroll = (self.layers.scroll as isize - notches).clamp(0, max as isize) as usize;
        invalidate(self.hwnd);
    }

    /// The panel has the keyboard (the filter box, or an opacity number being typed).
    pub fn layers_typing(&self) -> bool {
        self.layers.filter_focus || self.layers.edit.is_some()
    }

    /// The typed opacity is taken (0 to 100 per cent) and the number box is closed.
    fn layers_commit_edit(&mut self) {
        if let Some((i, digits, fresh)) = self.layers.edit.take() {
            if !fresh {
                if let Ok(n) = digits.parse::<u32>() {
                    self.layers.set.set_opacity(i, (n.min(100) as f32) / 100.0);
                    self.layers_changed();
                }
            }
            invalidate(self.hwnd);
        }
    }

    pub fn layers_char(&mut self, c: char) -> bool {
        if let Some((_, digits, fresh)) = self.layers.edit.as_mut() {
            if c.is_ascii_digit() {
                if *fresh {
                    digits.clear();
                    *fresh = false;
                }
                if digits.len() < 3 {
                    digits.push(c);
                }
                invalidate(self.hwnd);
            }
            return true;
        }
        if !self.layers.filter_focus || !self.layers_visible() {
            return false;
        }
        if !c.is_control() && self.layers.set.filter.chars().count() < 60 {
            self.layers.set.filter.push(c);
            self.layers.scroll = 0;
            invalidate(self.hwnd);
        }
        true
    }

    /// A key while the filter box has the keyboard. True when it was used.
    pub fn layers_key(&mut self, k: u32) -> bool {
        if self.layers.edit.is_some() {
            match k {
                VK_RETURN => self.layers_commit_edit(),
                VK_ESCAPE => self.layers.edit = None,
                VK_BACK => {
                    if let Some((_, digits, fresh)) = self.layers.edit.as_mut() {
                        digits.pop();
                        *fresh = false;
                    }
                }
                _ => return false,
            }
            invalidate(self.hwnd);
            return true;
        }
        if !self.layers.filter_focus || !self.layers_visible() {
            return false;
        }
        match k {
            VK_BACK => {
                self.layers.set.filter.pop();
                self.layers.scroll = 0;
            }
            VK_ESCAPE => {
                if self.layers.set.filter.is_empty() {
                    self.layers.filter_focus = false;
                } else {
                    self.layers.set.filter.clear();
                    self.layers.scroll = 0;
                }
            }
            VK_RETURN => self.layers.filter_focus = false,
            _ => return false,
        }
        invalidate(self.hwnd);
        true
    }

    // ---- saving ------------------------------------------------------------------------------------------------------------------

    /// The picture as the panel has it now (no highlight), saved the way the video snapshot is. A format without transparency gets the
    /// viewer's canvas colour behind the picture.
    pub fn layers_save(&mut self) -> bool {
        if self.layers.rig_mode {
            return self.anim_snapshot();
        }
        if self.layers.state != State::Ready {
            return false;
        }
        let (Some(doc), Some(path)) = (self.layers.doc.clone(), self.layers.path.clone()) else { return false };
        let eff = self.layers.set.eff(false);
        let mut img = layerdoc::flatten(&doc, &eff);
        img.apply_display_colour();
        let prefs = self.settings.more.clone();
        if !nv_core::frames::format_keeps_alpha(&prefs.snapshot_format) {
            let c = canvas_rgb();
            let bg = [(c >> 16) as u8, (c >> 8) as u8, c as u8];
            for p in img.rgba.chunks_exact_mut(4) {
                let a = p[3] as u32;
                for k in 0..3 {
                    p[k] = ((p[k] as u32 * a + bg[k] as u32 * (255 - a) + 127) / 255) as u8;
                }
                p[3] = 255;
            }
        }
        let shown = nv_core::snapshot::Shown { width: img.width, height: img.height, rgba: img.rgba };
        match nv_core::snapshot::take_shown_labeled(&path, "layers", &prefs, shown) {
            Ok(s) => {
                let name = s.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                self.toast(if s.note.is_empty() { nv_text::tf("toast.saved", &[&name]) } else { nv_text::tf("toast.saved_note", &[&name, &s.note]) });
            }
            Err(e) => self.toast(nv_text::tf("toast.save_failed", &[&e])),
        }
        true
    }

    // ---- drawing -----------------------------------------------------------------------------------------------------------------

    /// The hint card of what the pointer rests on (Spine panel): a button's name, or the full name of a row whose name had to be shortened.
    fn draw_layers_tip(&mut self, lay: &Lay) {
        let d = lay.d;
        let Some(hot) = self.layers.hot else { return };
        if self.layers.drag.is_some() {
            return;
        }
        let (text_s, rect, below): (String, [f32; 4], bool) = match hot {
            Hit::Close => ("Close (Ctrl+L)".into(), lay.close, true),
            Hit::AllOn => ("Show all".into(), lay.buttons[0], true),
            Hit::AllOff => ("Hide all".into(), lay.buttons[1], true),
            Hit::Reset => ("Reset to what the file has".into(), lay.buttons[3], true),
            Hit::Frames | Hit::Webm => {
                let (r, _, _) = lay.extras.iter().find(|(_, h, _)| *h == hot).copied().unwrap();
                (if hot == Hit::Frames { "Every frame as a numbered PNG with transparency" } else { "WebM with transparency (needs ffmpeg)" }.into(), r, false)
            }
            Hit::Num(i) | Hit::Name(i) | Hit::Eye(i) | Hit::Slider(i) => {
                let rows = self.layers.set.rows();
                let Some(slot) = rows.iter().skip(self.layers.scroll).position(|r| r.index == i) else { return };
                let g = self.layers_row_geo(lay, slot, rows[self.layers.scroll + slot].depth);
                let name = self.layers.set.nodes[i].name.clone();
                if let Hit::Slider(_) = hot {
                    ("Double click: as the file has it   Triple click: 0".into(), g.slider, true)
                } else if let Hit::Num(_) = hot {
                    ("Click, type 0 to 100, Enter".into(), g.num, true)
                } else if self.fit_middle(&name, g.name[2] - g.text_x) != name {
                    (name, g.row, false)
                } else {
                    return;
                }
            }
            _ => return,
        };
        let px = (13.0 * d).round() as i32;
        let w = nv_win::text::measure(&text_s, px) as f32 + 16.0 * d;
        let h = 28.0 * d;
        let (x, y) = if below {
            ((rect[0]).min(lay.panel[2] - w - 4.0 * d).max(lay.panel[0] + 4.0 * d), rect[3] + 4.0 * d)
        } else if matches!(hot, Hit::Frames | Hit::Webm) {
            ((rect[0]).min(lay.panel[2] - w - 4.0 * d).max(lay.panel[0] + 4.0 * d), rect[1] - h - 4.0 * d)
        } else {
            // A long name: the card sits left of the panel, level with the row.
            (lay.panel[0] - w - 8.0 * d, rect[1] + (lay.row_h - h) / 2.0)
        };
        let card = [x, y, x + w, y + h];
        let _ = self.renderer.fill_rect(card, ui::panel(0.97));
        let t = d.round().max(1.0);
        for e in [[card[0], card[1], card[2], card[1] + t], [card[0], card[3] - t, card[2], card[3]], [card[0], card[1], card[0] + t, card[3]], [card[2] - t, card[1], card[2], card[3]]] {
            let _ = self.renderer.fill_rect(e, ui::text(0.22));
        }
        self.ltext_in(&text_s, card, x + 4.0 * d, false, ui::text(1.0));
    }

    /// `s` shortened in the middle (the end stays: `arm_front_sle...lay_02`) so that it fits `max_w` pixels of the panel's text.
    fn fit_middle(&self, s: &str, max_w: f32) -> String {
        let px = (13.0 * self.gallery.dpi).round() as i32;
        let avail = (max_w - 8.0 * self.gallery.dpi).max(10.0) as i32;
        if nv_win::text::measure(s, px) <= avail {
            return s.to_string();
        }
        let chars: Vec<char> = s.chars().collect();
        let tail_n = 7.min(chars.len() / 2);
        let tail: String = chars[chars.len() - tail_n..].iter().collect();
        let mut head = chars.len() - tail_n;
        while head > 1 {
            head -= 1;
            let cand = format!("{}\u{2026}{}", chars[..head].iter().collect::<String>(), tail);
            if nv_win::text::measure(&cand, px) <= avail {
                return cand;
            }
        }
        format!("\u{2026}{tail}")
    }

    /// `s` centred up and down in the rectangle `r` by the height of its own picture (the text bitmap has room above and below the
    /// letters), starting at `x`; or, with `centre_x`, centred left to right too.
    fn ltext_in(&mut self, s: &str, r: [f32; 4], x: f32, centre_x: bool, c: [f32; 4]) {
        if s.is_empty() {
            return;
        }
        if let Some((key, tw, th)) = self.overlay_small(&[s.to_string()]) {
            let x = if centre_x { r[0] + (r[2] - r[0] - tw) / 2.0 } else { x };
            // (Measured on a screenshot: the letters of the bitmap sit about 1.5 px below its middle, the room under them being for tails.)
            let lift = (1.2 * self.gallery.dpi).round();
            let _ = self.renderer.draw_overlay(key, x, (r[1] + (r[3] - r[1] - th) / 2.0).round() - lift, c);
        }
    }

    fn ltext(&mut self, s: &str, x: f32, y: f32, c: [f32; 4]) {
        if s.is_empty() {
            return;
        }
        if let Some((key, _, _)) = self.overlay_small(&[s.to_string()]) {
            let _ = self.renderer.draw_overlay(key, x, y, c);
        }
    }

    /// The outline of the highlighted layer on the picture. `dst` is where the picture is drawn.
    pub fn layers_draw_outline(&mut self, dst: [f32; 4]) {
        if !self.layers_visible() || self.layers.state != State::Ready {
            return;
        }
        let (Some(h), Some(doc)) = (self.layers.set.hover, self.layers.doc.clone()) else { return };
        let (sx, sy) = ((dst[2] - dst[0]) / doc.width.max(1) as f32, (dst[3] - dst[1]) / doc.height.max(1) as f32);
        let d = self.gallery.dpi;
        let t = (2.0 * d).max(1.0);
        let col = srgb(0x35D0FF, 0.95);
        for i in self.layers.set.subtree(h) {
            let Some(b) = self.layers.set.nodes[i].bounds else { continue };
            let r = [dst[0] + b[0] as f32 * sx, dst[1] + b[1] as f32 * sy, dst[0] + b[2] as f32 * sx, dst[1] + b[3] as f32 * sy];
            if r[2] - r[0] < 1.0 || r[3] - r[1] < 1.0 {
                continue;
            }
            for e in [[r[0], r[1], r[2], r[1] + t], [r[0], r[3] - t, r[2], r[3]], [r[0], r[1], r[0] + t, r[3]], [r[2] - t, r[1], r[2], r[3]]] {
                let _ = self.renderer.fill_rect(e, col);
            }
        }
    }

    pub fn draw_layers(&mut self) {
        if !self.layers_visible() {
            return;
        }
        let lay = self.layers_layout();
        let d = lay.d;
        let (text, dim, accent) = (ui::text(1.0), ui::dim(1.0), ui::accent(0.95));
        let spine = self.panel_ui();
        // The Spine panel lets the picture show through; it has a hairline to stand on.
        let _ = self.renderer.fill_rect(lay.panel, ui::panel(if spine { 0.70 } else { 0.90 }));
        if spine {
            let (p, t, line) = (lay.panel, d.round().max(1.0), ui::text(0.14));
            for e in [[p[0], p[1], p[2], p[1] + t], [p[0], p[3] - t, p[2], p[3]], [p[0], p[1], p[0] + t, p[3]], [p[2] - t, p[1], p[2], p[3]]] {
                let _ = self.renderer.fill_rect(e, line);
            }
        }
        // Title and close.
        let ready = self.layers.state == State::Ready;
        let title = match (&self.layers.state, &self.layers.doc) {
            (State::Ready, None) if spine => format!("Layers    {} of {} shown", self.layers.set.shown_count(), self.layers.set.nodes.len()),
            (State::Ready, None) if self.layers.rig_mode => self.anim_title(),
            (State::Ready, Some(doc)) => format!("Layers - {} - {} of {} shown", doc.format, self.layers.set.shown_count(), self.layers.set.nodes.iter().filter(|n| !n.group).count()),
            (State::Loading, _) => "Layers - reading...".to_string(),
            _ => "Layers".to_string(),
        };
        self.ltext(&title, lay.panel[0] + if spine { 12.0 } else { 10.0 } * d, lay.panel[1] + if spine { 14.0 } else { 9.0 } * d, text);
        if spine {
            self.button_box(lay.close, self.layers.hot == Some(Hit::Close), false);
            self.icon_draw(crate::icons::CLOSE, lay.close, text);
        } else {
            if self.layers.hot == Some(Hit::Close) {
                let _ = self.renderer.fill_rect(lay.close, ui::hover(0.95));
            }
            if let Some((key, tw, th)) = self.overlay_glyph("\u{2715}", 14.0) {
                let _ = self.renderer.draw_overlay(key, lay.close[0] + (lay.close[2] - lay.close[0] - tw) / 2.0, lay.close[1] + (lay.close[3] - lay.close[1] - th) / 2.0, text);
            }
        }
        // Filter box.
        let _ = self.renderer.fill_rect(lay.filter, srgb(if self.layers.filter_focus { 0x23303F } else { 0x1B1D22 }, 0.95));
        let ftxt = if self.layers.set.filter.is_empty() && !self.layers.filter_focus { "Filter by name".to_string() } else { format!("{}{}", self.layers.set.filter, if self.layers.filter_focus { "|" } else { "" }) };
        self.ltext(&ftxt, lay.filter[0] + 4.0 * d, lay.filter[1] + 3.0 * d, if self.layers.set.filter.is_empty() && !self.layers.filter_focus { dim } else { text });
        if !self.layers.set.filter.is_empty() {
            if let Some((key, tw, th)) = self.overlay_glyph("\u{2715}", 12.0) {
                let _ = self.renderer.draw_overlay(key, lay.clear[0] + (lay.clear[2] - lay.clear[0] - tw) / 2.0, lay.clear[1] + (lay.clear[3] - lay.clear[1] - th) / 2.0, dim);
            }
        }
        // Buttons.
        if spine {
            let icons = [Some(crate::icons::EYE), Some(crate::icons::EYE_OFF), None, Some(crate::icons::RESET)];
            let hits = [Hit::AllOn, Hit::AllOff, Hit::Reset, Hit::Reset];
            for ((b, icon), hit) in lay.buttons.iter().zip(icons).zip(hits) {
                let Some(icon) = icon else { continue };
                self.button_box(*b, self.layers.hot == Some(hit) && ready, false);
                self.icon_draw(icon, *b, if ready { text } else { dim });
            }
        }
        let labels = [("All on", Hit::AllOn), ("All off", Hit::AllOff), ("Reset", Hit::Reset), ("Save", Hit::Save)];
        for (b, (label, hit)) in lay.buttons.iter().zip(labels) {
            if spine {
                break;
            }
            let hot = self.layers.hot == Some(hit) && ready;
            let _ = self.renderer.fill_rect(*b, srgb(if hot { 0x3A3F4A } else { 0x1B1D22 }, 0.95));
            if let Some((key, tw, th)) = self.overlay_small(&[label.to_string()]) {
                let c = if ready { text } else { dim };
                let _ = self.renderer.draw_overlay(key, b[0] + (b[2] - b[0] - tw) / 2.0, b[1] + (b[3] - b[1] - th) / 2.0, c);
            }
        }
        if spine {
            // The Animation / Skin boxes (each opens a list) and the two Export buttons.
            let (anim_name, skin_name) = if let Some(p) = self.spine.player.as_ref().filter(|_| self.spine_active()) {
                (p.anim_name(), p.rig.skins.get(p.skin).map(|s| s.name.clone()).unwrap_or_default())
            } else if let Some(p) = self.l2d.player.as_ref() {
                (
                    p.cur.map(|c| format!("{} / {}", p.motions[c].0, p.motions[c].1.trim_end_matches(".motion3.json"))).unwrap_or_else(|| "Default pose".into()),
                    p.expr_cur.map(|e| p.expr[e].0.clone()).unwrap_or_else(|| "None".into()),
                )
            } else {
                Default::default()
            };
            let extras = lay.extras.clone();
            for (b, hit, label) in extras {
                let hot = self.layers.hot == Some(hit);
                self.button_box(b, hot, false);
                if matches!(hit, Hit::AnimPick | Hit::SkinPick) {
                    self.renderer.set_clip(Some(b));
                    self.ltext_in(label, b, b[0] + 8.0 * d, false, dim);
                    let vx = b[0] + 8.0 * d + nv_win::text::measure(label, (13.0 * d).round() as i32) as f32 + 12.0 * d;
                    self.ltext_in(if hit == Hit::AnimPick { &anim_name } else { &skin_name }, b, vx, false, text);
                    self.renderer.set_clip(None);
                    self.icon_draw(crate::icons::CHEVRON_DOWN, [b[2] - 28.0 * d, b[1], b[2] - 4.0 * d, b[3]], dim);
                } else if let Some((key, tw, th)) = self.overlay_small(&[label.to_string()]) {
                    let _ = self.renderer.draw_overlay(key, b[0] + (b[2] - b[0] - tw) / 2.0, b[1] + (b[3] - b[1] - th) / 2.0, text);
                }
            }
        }
        if self.layers.rig_mode && !spine {
            let extras = lay.extras.clone();
            for (b, hit, label) in extras {
                let on = match hit {
                    Hit::Play => self.anim_playing(),
                    Hit::Loop => self.settings.more.play_loop,
                    Hit::PingPong => self.settings.more.play_pingpong,
                    _ => false,
                };
                let hot = self.layers.hot == Some(hit);
                let _ = self.renderer.fill_rect(b, srgb(if on { 0x2F5FA8 } else if hot { 0x3A3F4A } else { 0x1B1D22 }, 0.95));
                if let Some((key, tw, th)) = self.overlay_small(&[label.to_string()]) {
                    let _ = self.renderer.draw_overlay(key, b[0] + (b[2] - b[0] - tw) / 2.0, b[1] + (b[3] - b[1] - th) / 2.0, text);
                }
            }
            let info = self.anim_info();
            self.renderer.set_clip(Some(lay.info));
            self.ltext(&info, lay.info[0], lay.info[1], dim);
            self.renderer.set_clip(None);
        }
        // The list.
        match self.layers.state.clone() {
            State::Ready => {
                let rows = self.layers_rows(&lay);
                let slots = self.layers_slots(&lay);
                if SPINE_THUMBS && self.panel_ui() {
                    self.spine_thumbs_sync((20.0 * d).round().max(8.0) as u32);
                }
                self.renderer.set_clip(Some(lay.list));
                for slot in 0..slots {
                    let Some(r) = rows.get(self.layers.scroll + slot).copied() else { break };
                    let g = self.layers_row_geo(&lay, slot, r.depth);
                    let node = self.layers.set.nodes[r.index].clone();
                    let hot_row = self.layers.set.hover == Some(r.index);
                    if hot_row {
                        let _ = self.renderer.fill_rect(g.row, ui::select(0.9));
                    }
                    if self.layers.set.solo == Some(r.index) {
                        let _ = self.renderer.fill_rect([g.row[0], g.row[1], g.row[0] + 3.0 * d, g.row[3]], accent);
                    }
                    if node.group {
                        let glyph = if self.layers.set.collapsed.get(r.index).copied().unwrap_or(false) { "\u{25B8}" } else { "\u{25BE}" };
                        if let Some((key, tw, th)) = self.overlay_glyph(glyph, 13.0) {
                            let _ = self.renderer.draw_overlay(key, g.fold[0] + (g.fold[2] - g.fold[0] - tw) / 2.0, g.fold[1] + (g.fold[3] - g.fold[1] - th) / 2.0, dim);
                        }
                    }
                    if spine {
                        self.icon_draw(if node.on { crate::icons::EYE } else { crate::icons::EYE_OFF }, g.eye, if node.on { text } else { dim });
                    } else {
                        let eye = if node.on { "\u{25CF}" } else { "\u{25CB}" };
                        if let Some((key, tw, th)) = self.overlay_glyph(eye, 14.0) {
                            let _ = self.renderer.draw_overlay(key, g.eye[0] + (g.eye[2] - g.eye[0] - tw) / 2.0, g.eye[1] + (g.eye[3] - g.eye[1] - th) / 2.0, if node.on { accent } else { dim });
                        }
                    }
                    // A Spine slot's thumbnail on a chequerboard (so a see-through or dark piece can be seen).
                    if g.thumb[2] > g.thumb[0] {
                        let n = self.spine.thumbs.len();
                        if r.index < n && self.spine.thumbs[n - 1 - r.index] {
                            let t = g.thumb;
                            let c = (t[2] - t[0]) / 3.0;
                            let _ = self.renderer.fill_rect(t, srgb(0x6B6B71, 1.0));
                            for (cx, cy) in [(1, 0), (0, 1), (2, 1), (1, 2)] {
                                let _ = self.renderer.fill_rect([t[0] + cx as f32 * c, t[1] + cy as f32 * c, t[0] + (cx + 1) as f32 * c, t[1] + (cy + 1) as f32 * c], srgb(0x58585D, 1.0));
                            }
                            let _ = self.renderer.draw_overlay(thumb_id(n - 1 - r.index), t[0], t[1], [1.0, 1.0, 1.0, if node.on { 1.0 } else { 0.45 }]);
                        }
                    }
                    // The name, cut at the slider.
                    self.renderer.set_clip(Some([g.name[0], g.name[1], g.name[2], g.name[3]]));
                    let label = if node.group { format!("[ {} ]", node.name) } else { node.name.clone() };
                    let label = if spine { self.fit_middle(&label, g.name[2] - g.text_x) } else { label };
                    if spine {
                        self.ltext_in(&label, g.row, g.text_x, false, if node.on { text } else { dim });
                    } else {
                        self.ltext(&label, g.text_x, g.name[1] + (lay.row_h - 21.0 * d) / 2.0, if node.on { text } else { dim });
                    }
                    self.renderer.set_clip(Some(lay.list));
                    // Opacity slider.
                    let (s, mid) = (g.slider, (g.slider[1] + g.slider[3]) / 2.0);
                    let _ = self.renderer.fill_rect([s[0], mid - 2.0 * d, s[2], mid + 2.0 * d], ui::tile(1.0));
                    let fill = s[0] + (s[2] - s[0]) * node.opacity;
                    let _ = self.renderer.fill_rect([s[0], mid - 2.0 * d, fill, mid + 2.0 * d], if node.on { accent } else { ui::knob(1.0) });
                    let _ = self.renderer.fill_rect([fill - 3.0 * d, s[1] + 2.0 * d, fill + 3.0 * d, s[3] - 2.0 * d], ui::text(1.0));
                    if spine {
                        // The number box: always there, the value in mono-ish dim text, a hairline round it.
                        let nb = g.num;
                        let _ = self.renderer.fill_rect(nb, srgb(0x0A0A0B, 0.45));
                        let t = d.round().max(1.0);
                        let editing = self.layers.edit.as_ref().filter(|e| e.0 == r.index).map(|e| e.1.clone());
                        for e in [[nb[0], nb[1], nb[2], nb[1] + t], [nb[0], nb[3] - t, nb[2], nb[3]], [nb[0], nb[1], nb[0] + t, nb[3]], [nb[2] - t, nb[1], nb[2], nb[3]]] {
                            let _ = self.renderer.fill_rect(e, if editing.is_some() { accent } else { ui::text(if self.layers.hot == Some(Hit::Num(r.index)) { 0.35 } else { 0.14 }) });
                        }
                        let pct = match &editing {
                            Some(digits) => format!("{digits}|"),
                            None => format!("{:.0}%", node.opacity * 100.0),
                        };
                        self.renderer.set_clip(Some(nb));
                        self.ltext_in(&pct, nb, 0.0, true, if node.on { text } else { dim });
                        self.renderer.set_clip(Some(lay.list));
                    } else if hot_row || self.layers.drag == Some(r.index) {
                        let pct = format!("{:.0}%", node.opacity * 100.0);
                        self.renderer.set_clip(Some([g.slider[0] - 40.0 * d, g.row[1], g.slider[0] - 2.0 * d, g.row[3]]));
                        self.ltext(&pct, g.slider[0] - 38.0 * d, g.name[1] + (lay.row_h - 21.0 * d) / 2.0, dim);
                        self.renderer.set_clip(Some(lay.list));
                    }
                }
                self.renderer.set_clip(None);
                if rows.is_empty() {
                    self.ltext("No layer has that name", lay.list[0] + 4.0 * d, lay.list[1] + 6.0 * d, dim);
                }
                // Scroll bar.
                if rows.len() > slots && spine {
                    // A track with a square thumb, 8 px wide, in the strip right of the list.
                    let track = [lay.list[2] + 4.0 * d, lay.list[1], lay.list[2] + 12.0 * d, lay.list[3]];
                    let h = track[3] - track[1];
                    let (th, top) = (h * slots as f32 / rows.len() as f32, h * self.layers.scroll as f32 / rows.len() as f32);
                    let _ = self.renderer.fill_rect(track, ui::text(0.06));
                    let _ = self.renderer.fill_rect([track[0], track[1] + top, track[2], track[1] + top + th.max(16.0 * d)], if self.layers.hot == Some(Hit::Scroll) { srgb(0x8A8A90, 0.95) } else { srgb(0x6B6B71, 0.95) });
                } else if rows.len() > slots {
                    let track = [lay.list[2] - 3.0 * d, lay.list[1], lay.list[2], lay.list[3]];
                    let (th, top) = ((track[3] - track[1]) * slots as f32 / rows.len() as f32, (track[3] - track[1]) * self.layers.scroll as f32 / rows.len() as f32);
                    let _ = self.renderer.fill_rect([track[0], track[1] + top, track[2], track[1] + top + th.max(12.0 * d)], ui::knob(0.9));
                }
            }
            State::Loading => self.ltext("Reading the layers...", lay.list[0] + 4.0 * d, lay.list[1] + 6.0 * d, dim),
            State::Failed(e) => {
                for (k, line) in wrap(&e, 44).into_iter().take(4).enumerate() {
                    self.ltext(&line, lay.list[0] + 4.0 * d, lay.list[1] + (6.0 + k as f32 * 20.0) * d, ui::star(1.0));
                }
            }
            State::Idle => {}
        }
        // Footer: what this reader does not do, and the mouse.
        let mut lines: Vec<String> = Vec::new();
        if let Some(doc) = &self.layers.doc {
            for chunk in wrap(&doc.note, 46).into_iter().take(2) {
                lines.push(chunk);
            }
        }
        if self.layers.rig_mode {
            // (Only what a skeleton uses that this reader leaves out; the usual line about easing animations is not needed.)
            let note = self.anim_note();
            if note.starts_with("Not applied") {
                for chunk in wrap(&note, 46).into_iter().take(2) {
                    lines.push(chunk);
                }
            }
        }        for (k, l) in lines.iter().enumerate() {
            self.ltext(l, lay.footer[0], lay.footer[1] + k as f32 * 15.0 * d, dim);
        }
        if spine {
            self.draw_layers_tip(&lay);
        }
        if self.layers.test {
            let rows = self.layers.set.rows().len();
            let title = format!("LAYERS panel={:.0},{:.0},{:.0},{:.0} list={:.0},{:.0},{:.0},{:.0} row_h={:.1} rows={rows} shown={} state={:?} hover={:?} applied={}", lay.panel[0], lay.panel[1], lay.panel[2], lay.panel[3], lay.list[0], lay.list[1], lay.list[2], lay.list[3], lay.row_h, self.layers.set.shown_count(), self.layers.state, self.layers.set.hover, self.layers.applied);
            set_title(self.hwnd, &title);
        }
    }
}

/// Words onto lines of at most `n` characters.
fn wrap(s: &str, n: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut line = String::new();
    for word in s.split_whitespace() {
        if !line.is_empty() && line.chars().count() + 1 + word.chars().count() > n {
            out.push(std::mem::take(&mut line));
        }
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(word);
    }
    if !line.is_empty() {
        out.push(line);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::wrap;

    #[test]
    fn wrap_breaks_between_words() {
        let l = wrap("one two three four five", 9);
        assert_eq!(l, vec!["one two", "three", "four five"]);
        assert!(wrap("", 10).is_empty());
    }
}
