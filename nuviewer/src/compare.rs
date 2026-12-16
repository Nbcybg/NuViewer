//! Compare mode: one picture is pinned as the reference and the picture on screen is looked at
//! against it. The reference is a file index of the folder, so it stays pinned while next /
//! previous walk the list.
//!
//! Split shows the reference on one side of a draggable divider, onion skin lays it over the
//! picture with an adjustable opacity, blink alternates the two on a timer. Phase 1 compares
//! still pictures only, and only ones of the same displayed size after EXIF orientation: the
//! reference is drawn into exactly the rectangle of the picture on screen.

use super::*;
use crate::hud::clip;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CompareMode {
    Split,
    Blink,
    Onion,
}

impl CompareMode {
    pub const ALL: [CompareMode; 3] = [CompareMode::Split, CompareMode::Blink, CompareMode::Onion];

    pub fn next(self) -> CompareMode {
        match self {
            CompareMode::Split => CompareMode::Blink,
            CompareMode::Blink => CompareMode::Onion,
            CompareMode::Onion => CompareMode::Split,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            CompareMode::Split => "split",
            CompareMode::Blink => "blink",
            CompareMode::Onion => "onion skin",
        }
    }

    pub fn from_index(i: usize) -> CompareMode {
        Self::ALL[i % Self::ALL.len()]
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Compare {
    pub reference: Option<usize>,
    pub mode: CompareMode,
    /// Where the divider is, as a share of the window width (0..1).
    pub split: f32,
    /// How strongly the reference shows over the picture in onion mode (0..1).
    pub opacity: f32,
    /// Blink: the frame on screen is the reference (the timer swaps it).
    pub blink_on_reference: bool,
}

impl Compare {
    /// How long each picture of a blink stays up.
    pub const BLINK_MS: u32 = 500;

    pub fn new() -> Compare {
        Compare { reference: None, mode: CompareMode::Split, split: 0.5, opacity: 0.4, blink_on_reference: false }
    }

    pub fn is_open(&self) -> bool {
        self.reference.is_some()
    }

    /// Forget the reference (the texture is the caller's business).
    pub fn close(&mut self) {
        self.reference = None;
        self.blink_on_reference = false;
    }

    pub fn cycle_mode(&mut self) {
        self.mode = self.mode.next();
        self.blink_on_reference = false;
    }

    /// Keep the divider on screen with a little room at either edge.
    pub fn set_split(&mut self, v: f32) {
        self.split = v.clamp(0.02, 0.98);
    }

    pub fn set_opacity(&mut self, v: f32) {
        self.opacity = v.clamp(0.0, 1.0);
    }

    /// Where the divider is in client pixels for a window `width` wide.
    pub fn divider_x(&self, width: f32) -> f32 {
        (self.split * width).round()
    }

    /// Is `x` on the divider (a few pixels either side)?
    pub fn on_divider(&self, x: i32, width: u32) -> bool {
        (x as f32 - self.divider_x(width as f32)).abs() <= 6.0
    }
}

impl Default for Compare {
    fn default() -> Self {
        Compare::new()
    }
}

/// The longest edge a downscaled reference may have in `free` bytes of GPU room (RGBA with mips:
/// w * h * 4 * 4/3).
pub fn reduced_max_edge(free: usize) -> u32 {
    ((free as f64 * 3.0 / 16.0).sqrt() as u32).max(64)
}

/// Why a reference of displayed size `b` can't be drawn against a picture of size `a`. They must
/// match exactly, except for a reduced copy: it is drawn into the picture's rectangle, so only its
/// shape has to match or it would be stretched.
fn reference_size_reason(a: (u32, u32), b: (u32, u32), reduced: bool) -> Option<String> {
    if reduced {
        let aspect = |s: (u32, u32)| s.0 as f32 / s.1.max(1) as f32;
        if (aspect(a) - aspect(b)).abs() > 0.02 * aspect(a) {
            return Some(nv_text::tr("Both pictures must have the same shape for compare").into_owned());
        }
        return None;
    }
    (a != b).then(|| nv_text::tf("compare.same_size", &[&a.0, &a.1, &b.0, &b.1]))
}

/// The downscaled stand-in for a reference too big for compare's GPU ceiling. It lives under its
/// own texture id (`display::COMPARE_PROXY_ID`), never the picture's, so the picture keeps its
/// texture and Meta (its size) for when compare closes.
#[derive(Default)]
pub struct Reduced {
    /// The reference picture this copy belongs to (None: no reduced copy).
    pub for_id: Option<u64>,
    /// The copy was made but is not on the GPU yet: kept so a retry needs no decode.
    pub small: Option<nv_codecs::Image>,
}

/// The texture cache operations the reduced reference needs: the renderer in the app, a plain set
/// of ids in tests (so the reduced path is checked without a GPU).
pub trait ProxyCache {
    fn has_proxy(&self) -> bool;
    fn upload_proxy(&mut self, img: &nv_codecs::Image) -> Result<(), String>;
    fn drop_proxy(&mut self);
}

impl ProxyCache for Renderer {
    fn has_proxy(&self) -> bool {
        self.has(display::COMPARE_PROXY_ID)
    }
    fn upload_proxy(&mut self, img: &nv_codecs::Image) -> Result<(), String> {
        self.upload(display::COMPARE_PROXY_ID, img)
    }
    fn drop_proxy(&mut self) {
        self.remove(display::COMPARE_PROXY_ID);
    }
}

impl Reduced {
    pub fn active_for(&self, id: u64) -> bool {
        self.for_id == Some(id)
    }

    /// The texture compare draws for reference `id`: the reduced copy while it is the one in use,
    /// otherwise the picture itself.
    pub fn texture(&self, id: u64) -> u64 {
        if self.active_for(id) {
            display::COMPARE_PROXY_ID
        } else {
            id
        }
    }

    /// Forget the copy and drop its texture.
    pub fn clear(&mut self, cache: &mut impl ProxyCache) {
        self.for_id = None;
        self.small = None;
        cache.drop_proxy();
    }

    /// Put the made copy on the GPU under the proxy id. On failure it stays in `small` for a retry
    /// without decoding. Returns whether it is on the GPU now.
    pub fn install(&mut self, cache: &mut impl ProxyCache, img: nv_codecs::Image) -> bool {
        match cache.upload_proxy(&img) {
            Ok(()) => {
                self.small = None;
                true
            }
            Err(_) => {
                self.small = Some(img);
                false
            }
        }
    }
}

impl App {
    /// The texture id the pinned reference is cached under.
    pub fn reference_id(&self) -> Option<u64> {
        self.compare.reference.filter(|&i| i < self.folder.files.len()).map(|i| self.wanted_id(i))
    }

    /// The texture compare draws the reference from: its downscaled copy while that is in use.
    pub fn reference_texture_id(&self) -> Option<u64> {
        let id = self.reference_id()?;
        Some(self.compare_reduced.texture(id))
    }

    /// Why compare can't be used on the picture on screen right now (None: it can).
    pub fn compare_block_reason(&self) -> Option<String> {
        if self.mode != Mode::Viewer {
            return Some(nv_text::tr("Compare works in the viewer").into_owned());
        }
        if self.folder.files.is_empty() {
            return Some(nv_text::tr("No picture to compare").into_owned());
        }
        if self.read.on {
            return Some(nv_text::tr("Compare is off in read mode (B)").into_owned());
        }
        if self.doc_pages().is_some() && (self.doc_page > 1 || self.doc_detail.is_some()) {
            return Some(nv_text::tr("Compare a document on its first page only").into_owned());
        }
        if self.is_model() {
            return Some(nv_text::tr("Compare is for pictures, not 3D models").into_owned());
        }
        if self.pano_active() {
            return Some(nv_text::tr("Compare is off in the 360 view").into_owned());
        }
        if self.media_current() {
            return Some(nv_text::tr("Compare is for still pictures, not video or sound").into_owned());
        }
        if self.spine.player.is_some() || self.l2d.player.is_some() {
            return Some(nv_text::tr("Compare is for still pictures").into_owned());
        }
        if self.current_loading() {
            return Some(nv_text::tr("Wait until the picture has finished loading").into_owned());
        }
        if self.rotation_pending() {
            return Some(nv_text::tr("Save or undo the rotation first").into_owned());
        }
        let id = self.id_at(self.folder.index);
        if self.renderer.frame_count(id) > 1 {
            return Some(nv_text::tr("Compare is for still pictures (this one is animated)").into_owned());
        }
        None
    }

    /// Why the pinned reference and the picture on screen can't be shown together (None: they can,
    /// or the reference is still on its way).
    fn compare_pair_reason(&self) -> Option<String> {
        let rid = self.reference_id()?;
        let cid = self.id_at(self.folder.index);
        if rid == cid {
            return Some(nv_text::tr("The reference is this picture").into_owned());
        }
        if self.compare_reduced.active_for(rid) {
            if !self.renderer.has_proxy() {
                return None;
            }
            let (Some(a), Some(b)) = (self.renderer.image_size_of(cid), self.renderer.image_size_of(display::COMPARE_PROXY_ID)) else {
                return None;
            };
            return reference_size_reason(a, b, true);
        }
        if !self.renderer.has(rid) {
            return None;
        }
        if self.renderer.frame_count(rid) > 1 {
            return Some(nv_text::tr("The reference is animated; compare needs still pictures").into_owned());
        }
        let (Some(a), Some(b)) = (self.renderer.image_size_of(cid), self.renderer.image_size_of(rid)) else {
            return None;
        };
        reference_size_reason(a, b, false)
    }

    /// Is there something to draw for compare right now?
    pub fn compare_drawable(&self) -> bool {
        if self.mode != Mode::Viewer || !self.compare.is_open() {
            return false;
        }
        if self.compare_block_reason().is_some() || self.compare_pair_reason().is_some() {
            return false;
        }
        let Some(id) = self.reference_id() else { return false };
        if self.compare_reduced.active_for(id) { self.renderer.has_proxy() } else { self.renderer.has(id) }
    }

    /// The pin key: pin the picture on screen as the reference, or unpin it.
    pub fn pin_compare(&mut self) {
        if self.compare.is_open() {
            self.close_compare();
            return;
        }
        if let Some(why) = self.compare_block_reason() {
            self.toast(nv_text::tf("compare.toast", &[&why]));
            return;
        }
        let name = self.folder.files.get(self.folder.index).map(|p| file_name_of(p)).unwrap_or_default();
        self.compare.reference = Some(self.folder.index);
        self.compare.blink_on_reference = false;
        self.reset_compare_reduction();
        self.toast(nv_text::tf("compare.pinned_toast", &[&name, &nv_text::tr(self.compare.mode.label())]));
        self.refresh();
        self.sync_compare_timer();
    }

    /// The mode key: split -> blink -> onion skin -> split.
    pub fn cycle_compare_mode(&mut self) {
        if !self.compare.is_open() {
            self.toast("Pin a reference picture first (Ctrl+Shift+P)");
            return;
        }
        self.compare.cycle_mode();
        self.toast(nv_text::tf("compare.toast", &[&nv_text::tr(self.compare.mode.label())]));
        self.sync_compare_timer();
        invalidate(self.hwnd);
    }

    /// The wheel or the less / more keys: the divider in split, the opacity in onion skin.
    pub fn adjust_compare(&mut self, delta: f32) {
        if !self.compare.is_open() || self.mode != Mode::Viewer {
            return;
        }
        match self.compare.mode {
            CompareMode::Split => self.compare.set_split(self.compare.split + delta),
            CompareMode::Onion => self.compare.set_opacity(self.compare.opacity + delta),
            CompareMode::Blink => return,
        }
        invalidate(self.hwnd);
    }

    /// Wheel over the divider: the split position, or the onion opacity. True when it was used.
    pub fn compare_wheel(&mut self, x: i32, delta: i32) -> bool {
        if !self.compare.is_open() || self.mode != Mode::Viewer {
            return false;
        }
        if !self.compare.on_divider(x, self.renderer.size().0) {
            return false;
        }
        let step = delta as f32 / 1200.0;
        match self.compare.mode {
            CompareMode::Split => self.compare.set_split(self.compare.split + step),
            CompareMode::Onion => self.compare.set_opacity(self.compare.opacity + step * 2.0),
            CompareMode::Blink => return true,
        }
        invalidate(self.hwnd);
        true
    }

    /// The divider is being dragged to client x.
    pub fn compare_drag_to(&mut self, x: i32) {
        let w = self.renderer.size().0.max(1);
        self.compare.set_split(x as f32 / w as f32);
        invalidate(self.hwnd);
    }

    /// Unpin: the reduced copy is compare's alone, so it always goes. The caller removes the real
    /// reference texture if it is no longer needed.
    pub(crate) fn unpin_compare(&mut self) {
        self.compare.close();
        self.compare_drag = false;
        self.compare_hover = false;
        self.reset_compare_reduction();
        kill_timer(self.hwnd, TIMER_COMPARE);
    }

    /// Forget everything about a downscaled reference and drop its texture: another reference
    /// (or none) starts clean.
    pub(crate) fn reset_compare_reduction(&mut self) {
        self.compare_reduced.clear(&mut self.renderer);
        self.compare_waiting = false;
        self.compare_rx = None;
        self.sizes.remove(&display::COMPARE_PROXY_ID);
    }

    /// Close compare and give its texture back when neither the picture on screen nor a neighbour
    /// needs it any more (history is not a reason to keep it).
    pub fn close_compare(&mut self) {
        if !self.compare.is_open() {
            return;
        }
        self.release_reference();
        self.toast("Compare closed");
        self.refresh();
        self.trim_gpu_budget();
    }

    /// Unpin and drop the reference texture unless the picture on screen or a neighbour still needs it.
    pub(crate) fn release_reference(&mut self) {
        if !self.compare.is_open() {
            return;
        }
        let id = self.reference_id();
        self.unpin_compare();
        if let Some(id) = id {
            let needed = self.wanted().iter().any(|&i| self.wanted_id(i) == id);
            if !needed && self.renderer.current() != Some(id) {
                self.renderer.remove(id);
            }
        }
    }

    /// A file was removed from the list: the reference follows its number, or closes with it.
    pub fn compare_file_removed(&mut self, i: usize) {
        match self.compare.reference {
            Some(r) if r == i => {
                self.unpin_compare();
                self.toast("The reference picture is gone: compare closed");
            }
            Some(r) if r > i => self.compare.reference = Some(r - 1),
            _ => {}
        }
    }

    /// Try the kept downscaled reference again (a navigation freed some room): no decode is needed.
    pub(crate) fn retry_compare_small(&mut self) {
        let Some(id) = self.reference_id() else { return };
        if !self.compare_reduced.active_for(id) {
            return;
        }
        if self.renderer.has_proxy() {
            self.compare_reduced.small = None;
            return;
        }
        let Some(img) = self.compare_reduced.small.take() else { return };
        let bytes = gpu_bytes(&img);
        if self.renderer.texture_bytes() + self.staged_bytes() + bytes > self.gpu_compare_ceiling {
            self.compare_reduced.small = Some(img); // no room yet: keep it for the next try
            self.compare_waiting = true;
            return;
        }
        if self.compare_reduced.install(&mut self.renderer, img) {
            self.sizes.insert(display::COMPARE_PROXY_ID, bytes);
            self.compare_waiting = false;
            self.sync_compare_timer();
            invalidate(self.hwnd);
        } else {
            self.compare_waiting = true;
        }
    }

    /// Blink runs only while there is something to blink between.
    pub fn sync_compare_timer(&mut self) {
        let on = self.compare.is_open() && self.compare.mode == CompareMode::Blink && self.compare_drawable();
        if on {
            set_timer(self.hwnd, TIMER_COMPARE, Compare::BLINK_MS);
        } else {
            kill_timer(self.hwnd, TIMER_COMPARE);
            self.compare.blink_on_reference = false;
        }
    }

    pub fn on_compare_timer(&mut self) {
        if !self.compare.is_open() || self.compare.mode != CompareMode::Blink || !self.compare_drawable() {
            kill_timer(self.hwnd, TIMER_COMPARE);
            return;
        }
        self.compare.blink_on_reference = !self.compare.blink_on_reference;
        invalidate(self.hwnd);
    }

    /// Draw the reference the way the current compare mode shows it. `dst` is the rectangle of the
    /// picture on screen (the reference is drawn into exactly the same one).
    pub fn draw_compare(&mut self, dst: Option<[f32; 4]>, nearest: bool) {
        let t0 = Instant::now();
        self.draw_compare_inner(dst, nearest);
        self.compare_ms = t0.elapsed().as_secs_f64() * 1000.0;
    }

    fn draw_compare_inner(&mut self, dst: Option<[f32; 4]>, nearest: bool) {
        if !self.compare.is_open() || self.mode != Mode::Viewer {
            return;
        }
        let (Some(dst), Some(id)) = (dst, self.reference_texture_id()) else { return };
        if !self.renderer.has(id) {
            return;
        }
        if self.compare_block_reason().is_some() || self.compare_pair_reason().is_some() {
            return;
        }
        let (w, h) = self.renderer.size();
        match self.compare.mode {
            CompareMode::Split => {
                let x = self.compare.divider_x(w as f32);
                self.renderer.set_clip(Some([x, 0.0, w as f32, h as f32]));
                let _ = self.renderer.draw_image(id, dst, nearest);
                self.renderer.set_clip(None);
                // The divider is only drawn while it can be grabbed: a compare frame is then one
                // picture draw, plus this one line.
                if self.compare_drag || self.compare_hover {
                    let edge = (1.5 * self.gallery.dpi).max(1.0);
                    let colour = if self.compare_drag { ui::accent(1.0) } else { ui::accent(0.75) };
                    let _ = self.renderer.fill_rect([x - edge, 0.0, x + edge, h as f32], colour);
                }
            }
            CompareMode::Onion => {
                let _ = self.renderer.draw_image_tinted(id, dst, nearest, [1.0, 1.0, 1.0, self.compare.opacity]);
                // The wheel changes the opacity while it is over the divider; show a small grip when it is.
                if self.compare_hover {
                    let x = self.compare.divider_x(w as f32);
                    let d = self.gallery.dpi;
                    let gh = (48.0 * d).min(h as f32 * 0.4);
                    let gy = (h as f32 - gh) / 2.0;
                    let _ = self.renderer.fill_rect([x - 2.0 * d, gy, x + 2.0 * d, gy + gh], ui::accent(0.75));
                }
            }
            CompareMode::Blink => {
                if self.compare.blink_on_reference {
                    let _ = self.renderer.draw_image(id, dst, nearest);
                }
            }
        }
    }

    /// The compare line at the bottom right: reference name, mode, value and what is missing.
    pub fn draw_compare_hud(&mut self) {
        if !self.compare.is_open() || self.mode != Mode::Viewer {
            return;
        }
        let Some(ri) = self.compare.reference else { return };
        let name = self.folder.files.get(ri).map(|p| file_name_of(p)).unwrap_or_default();
        let value = match self.compare.mode {
            CompareMode::Split => nv_text::tf("compare.hud_split", &[&(self.compare.split * 100.0).round()]),
            CompareMode::Onion => nv_text::tf("compare.hud_onion", &[&(self.compare.opacity * 100.0).round()]),
            CompareMode::Blink => nv_text::tf("compare.hud_blink", &[&((Compare::BLINK_MS as f32 / 1000.0 * 10.0).round() / 10.0)]),
        };
        let state = if let Some(why) = self.compare_block_reason().or_else(|| self.compare_pair_reason()) {
            nv_text::tf("compare.hud_blocked", &[&why])
        } else if self.reference_texture_id().is_some_and(|id| self.renderer.has(id)) {
            String::new()
        } else if self.compare_waiting {
            nv_text::t("compare.hud_waiting").to_string()
        } else {
            nv_text::t("compare.hud_loading").to_string()
        };
        let line = nv_text::tf("compare.hud", &[&nv_text::tr(self.compare.mode.label()), &name, &value, &state]);
        let blocked = self.compare_block_reason().is_some() || self.compare_pair_reason().is_some();
        if let Some((key, tw, th)) = self.overlay_small(&[clip(&line, 150)]) {
            let (w, h) = self.renderer.size();
            let d = self.gallery.dpi;
            let margin = 12.0 * d;
            let (x, y) = ((w as f32 - tw - margin).max(0.0), h as f32 - th - margin);
            let _ = self.renderer.fill_rect([x, y, x + tw, y + th], ui::panel(0.88));
            let colour = if blocked { ui::error(1.0) } else { ui::text(1.0) };
            let _ = self.renderer.draw_overlay(key, x, y, colour);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_is_clamped_and_lands_on_a_pixel() {
        let mut c = Compare::new();
        assert_eq!(c.divider_x(1000.0), 500.0);
        c.set_split(0.0);
        assert_eq!(c.split, 0.02, "the divider keeps a little room at the edge");
        c.set_split(1.0);
        assert_eq!(c.split, 0.98);
        c.set_split(0.333);
        assert_eq!(c.divider_x(1000.0), 333.0);
        assert!(c.on_divider(335, 1000));
        assert!(!c.on_divider(345, 1000));
    }

    #[test]
    fn modes_cycle_split_blink_onion_and_blink_starts_over() {
        let mut c = Compare::new();
        assert_eq!(c.mode, CompareMode::Split);
        c.blink_on_reference = true;
        c.cycle_mode();
        assert_eq!(c.mode, CompareMode::Blink);
        assert!(!c.blink_on_reference, "a new mode starts from the main picture");
        c.cycle_mode();
        assert_eq!(c.mode, CompareMode::Onion);
        c.cycle_mode();
        assert_eq!(c.mode, CompareMode::Split);
        assert_eq!(CompareMode::from_index(4), CompareMode::Blink);
    }

    #[test]
    fn closing_forgets_the_reference_and_the_blink_phase() {
        let mut c = Compare::new();
        c.reference = Some(3);
        c.blink_on_reference = true;
        assert!(c.is_open());
        c.close();
        assert!(!c.is_open());
        assert!(!c.blink_on_reference);
        assert_eq!(c.split, 0.5, "the split and opacity are kept for the next compare");
    }

    #[test]
    fn opacity_stays_between_none_and_full() {
        let mut c = Compare::new();
        c.set_opacity(-1.0);
        assert_eq!(c.opacity, 0.0);
        c.set_opacity(2.0);
        assert_eq!(c.opacity, 1.0);
    }

    /// A texture cache with ids only: the reduced path does not need a GPU to be checked.
    #[derive(Default)]
    struct FakeCache {
        ids: std::collections::HashSet<u64>,
    }

    impl ProxyCache for FakeCache {
        fn has_proxy(&self) -> bool {
            self.ids.contains(&display::COMPARE_PROXY_ID)
        }
        fn upload_proxy(&mut self, _img: &nv_codecs::Image) -> Result<(), String> {
            self.ids.insert(display::COMPARE_PROXY_ID);
            Ok(())
        }
        fn drop_proxy(&mut self) {
            self.ids.remove(&display::COMPARE_PROXY_ID);
        }
    }

    #[test]
    fn a_reference_too_big_for_the_ceiling_is_drawn_from_its_own_texture_and_leaves_nothing_behind() {
        let real = 0x1234_5678_9abc_def0;
        let mut cache = FakeCache::default();
        let meta = std::collections::HashMap::from([(real, (4000u32, 3000u32))]);
        let img = nv_codecs::Image::new(800, 600, vec![0; 800 * 600 * 4]);
        // 1 MB of compare room: the 800 x 600 reference cannot fit as it is.
        let free = 1024 * 1024;
        let edge = reduced_max_edge(free);
        assert!(edge < img.width.max(img.height), "the tiny ceiling forces a reduction");
        let small = nv_codecs::downscale(&img, edge);
        assert!(small.width as usize * small.height as usize * 16 / 3 <= free, "the copy fits the room");
        let (a, b) = ((img.width, img.height), (small.width, small.height));
        assert_eq!(reference_size_reason(a, b, true), None, "the reduced copy may differ in pixel size");
        assert!(reference_size_reason(a, b, false).is_some(), "the exact check still refuses it without a copy");
        let mut reduced = Reduced { for_id: Some(real), ..Reduced::default() };
        assert!(reduced.install(&mut cache, small));
        assert_eq!(reduced.texture(real), display::COMPARE_PROXY_ID, "the reduced copy is what compare draws");
        assert!(cache.has_proxy());
        assert!(!cache.ids.contains(&real), "the real picture's texture id is never taken");
        assert_eq!(meta[&real], (4000, 3000), "the real picture's Meta is left untouched");
        reduced.clear(&mut cache);
        assert!(!cache.has_proxy(), "closing compare leaves no reduced texture behind");
        assert_eq!(reduced.texture(real), real);
    }
}
