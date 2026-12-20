//! Read mode, for books and comics: two pages side by side with no gap, as one picture.
//!
//! Pages are the folder's files in their order. Which pages pair up is decided by `nv_core::spread`: from the *anchor*
//! page on they go two at a time (1+2, 3+4 ...), a page that is already a wide double-page scan stands alone, and the
//! pages before the anchor (the cover) stand alone. The anchor starts at the Settings value (page 2: the cover alone, then
//! 2+3, 4+5 ...) and `Shift+B` sets it to the page on screen, which is the fix when a book's pairs come out wrong.
//! `Ctrl+B` swaps the sides for right-to-left books (manga).
//!
//! The two pages are drawn as one wide virtual picture (both at the height of the taller one), so zoom, hold-to-zoom,
//! panning and fit all work on the pair exactly as on a single picture.

use super::*;
use nv_core::spread;
use std::cell::RefCell;

pub struct Read {
    pub on: bool,
    /// Where the pairs start (0-based page = file index).
    pub anchor: usize,
    /// The folder the anchor belongs to.
    anchor_dir: PathBuf,
    /// Anchors the user set, per folder, for this run.
    anchors: HashMap<PathBuf, usize>,
    /// Stored size of each page by path id, (0, 0) when it can't be read from the header. Filled on demand.
    dims: RefCell<HashMap<u64, (u32, u32)>>,
    /// A page known to start a spread (for this anchor and page count): the walk from the anchor can resume there, so
    /// asking about pages near the one on screen does not mean walking the whole book every time.
    checkpoint: RefCell<Option<(u64, usize, usize, usize)>>,
}

impl Read {
    pub fn new() -> Read {
        Read { on: false, anchor: 1, anchor_dir: PathBuf::new(), anchors: HashMap::new(), dims: RefCell::new(HashMap::new()), checkpoint: RefCell::new(None) }
    }

    /// The list, the order or the pairing changed: spreads must be walked from the anchor again.
    pub fn invalidate(&self) {
        *self.checkpoint.borrow_mut() = None;
    }

    /// Forget what was measured (the files changed, or it is a different folder).
    pub fn forget_sizes(&self) {
        self.dims.borrow_mut().clear();
        self.invalidate();
    }
}

/// Two pages laid out as one picture.
pub struct SpreadView {
    pub left: u64,
    pub right: u64,
    /// Pixel sizes of the left and right page (None = not loaded yet).
    pub left_size: Option<(u32, u32)>,
    pub right_size: Option<(u32, u32)>,
    /// The pair as one picture: both pages scaled to the taller one's height, side by side.
    pub virt: (u32, u32),
    /// The common height the pages are scaled to.
    pub height: f32,
}

impl App {
    pub(super) fn current_is_cbz_path(&self) -> bool {
        self.folder.current().and_then(|p| p.extension()).and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("cbz"))
    }

    pub(super) fn is_cbz_document(&self) -> bool {
        self.mode == Mode::Viewer && self.current_is_cbz_path() && self.doc_pages().is_some()
    }

    fn read_document_key(&self) -> PathBuf {
        if self.is_cbz_document() { self.folder.current().cloned().unwrap_or_else(|| self.folder.dir.clone()) } else { self.folder.dir.clone() }
    }

    pub(super) fn read_len(&self) -> usize {
        if self.is_cbz_document() { self.doc_pages().map(|(_, n)| n as usize).unwrap_or(1) } else { self.folder.files.len() }
    }

    pub(super) fn read_pos(&self) -> usize {
        if self.is_cbz_document() { self.doc_page.saturating_sub(1) as usize } else { self.folder.index }
    }

    pub(super) fn read_path(&self, i: usize) -> Option<PathBuf> {
        if self.is_cbz_document() {
            let file = self.folder.current()?;
            (i < self.read_len()).then(|| nv_codecs::page_path(file, i as u32 + 1))
        } else {
            self.folder.files.get(i).cloned()
        }
    }

    pub(super) fn wanted_path(&self, i: usize) -> Option<PathBuf> {
        if self.is_cbz_document() { self.read_path(i) } else { self.folder.files.get(i).map(|_| self.load_path(i)) }
    }

    pub(super) fn wanted_id(&self, i: usize) -> u64 {
        self.wanted_path(i).map(|p| path_id(&p)).unwrap_or(0)
    }

    pub(super) fn is_current_unit(&self, i: usize) -> bool {
        self.read_pos() == i
    }

    /// Is page `i` a wide double-page scan? Read from the file's header once, then remembered.
    fn page_is_wide(&self, i: usize) -> bool {
        let Some(path) = self.read_path(i) else { return false };
        // In folder read mode a CBZ is a document boundary, never the partner of the picture beside it.
        if !self.current_is_cbz_path() && path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("cbz")) {
            return true;
        }
        let id = path_id(&path);
        let known = self.read.dims.borrow().get(&id).copied();
        let (w, h) = known.unwrap_or_else(|| {
            let d = if self.is_cbz_document() {
                self.meta.get(&id).map(|m| (m.width, m.height)).or_else(|| self.folder.current().and_then(|p| nv_codecs::cbz_page_size(p, i as u32 + 1)))
            } else {
                self.meta.get(&id).map(|m| (m.width, m.height)).or_else(|| nv_codecs::peek_size(&path))
            }.unwrap_or((0, 0));
            if d != (0, 0) {
                self.read.dims.borrow_mut().insert(id, d); // unknown headers may become known after the page decodes
            }
            d
        });
        spread::is_wide(w, h)
    }

    /// The spread (first page, page count) that holds page `page`. Without read mode every page is a spread of one.
    pub fn spread_at(&self, page: usize) -> (usize, usize) {
        if !self.read.on {
            return (page, 1);
        }
        let n = self.read_len();
        let key = path_id(&self.read_document_key());
        // Resume from the last known spread start when the page is at or after it. The document key keeps two CBZs with
        // the same page count from sharing each other's wide-page checkpoint.
        let from = match *self.read.checkpoint.borrow() {
            Some((saved, anchor, count, start)) if saved == key && anchor == self.read.anchor && count == n && start >= self.read.anchor && start <= page => start,
            _ => self.read.anchor,
        };
        let found = spread::spread_of(n, from, page, &|p| self.page_is_wide(p));
        if page >= self.read.anchor {
            *self.read.checkpoint.borrow_mut() = Some((key, self.read.anchor, n, found.0));
        }
        found
    }

    /// The spread on screen. CBZ pages can be paired; PDF pages and 3D models are not.
    pub fn current_spread(&self) -> (usize, usize) {
        let i = self.read_pos();
        if !self.read.on || self.mode != Mode::Viewer || self.folder.files.is_empty() || self.is_model() || (self.doc_pages().is_some() && !self.is_cbz_document()) || (self.current_is_cbz_path() && !self.is_cbz_document()) {
            return (i, 1);
        }
        self.spread_at(i)
    }

    /// Both pages of the spread on screen as one picture, or None when it is a single page (or nothing has loaded).
    pub fn spread_view(&self) -> Option<SpreadView> {
        if !self.read.on {
            return None;
        }
        let (start, len) = self.current_spread();
        if len < 2 || start + 1 >= self.read_len() {
            return None;
        }
        let (first, second) = (self.wanted_id(start), self.wanted_id(start + 1));
        let first_size = self.renderer.image_size_of(first)?;
        let second_size = self.renderer.image_size_of(second);
        // Until the partner has loaded it is assumed to be as big as its neighbour, so the first page already sits in
        // its half of the screen and does not jump when the second arrives (if they are alike).
        let sz2 = second_size.unwrap_or(first_size);
        let height = first_size.1.max(sz2.1).max(1) as f32;
        let wide = |s: (u32, u32)| s.0 as f32 * height / s.1.max(1) as f32;
        let virt = ((wide(first_size) + wide(sz2)).round().max(1.0) as u32, height as u32);
        let (left, right, left_size, right_size) =
            if self.settings.read_rtl { (second, first, second_size, Some(first_size)) } else { (first, second, Some(first_size), second_size) };
        Some(SpreadView { left, right, left_size, right_size, virt, height })
    }

    /// Draw the spread into `dst` (the rectangle of the whole pair): the seam is snapped to a whole pixel so the pages
    /// touch exactly, with no gap and no overlap.
    pub fn draw_spread(&mut self, sv: &SpreadView, dst: [f32; 4], nearest: bool) {
        let total_w = dst[2] - dst[0];
        // How wide the left page is as a share of the pair (the missing partner counts as the same width as its neighbour).
        let share = |s: Option<(u32, u32)>| s.map(|s| s.0 as f32 * sv.height / s.1.max(1) as f32);
        let fallback = share(sv.left_size).or(share(sv.right_size)).unwrap_or(1.0);
        let (wl, wr) = (share(sv.left_size).unwrap_or(fallback), share(sv.right_size).unwrap_or(fallback));
        let seam = (dst[0] + total_w * wl / (wl + wr)).round();
        let right_edge = dst[2].round();
        if sv.left_size.is_some() {
            let _ = self.renderer.draw_image(sv.left, [dst[0], dst[1], seam, dst[3]], nearest);
        }
        if sv.right_size.is_some() {
            let _ = self.renderer.draw_image(sv.right, [seam, dst[1], right_edge, dst[3]], nearest);
        }
    }

    /// File indices to keep decoded in read mode: the spread on screen first, then the spreads around it, as many
    /// as the memory choice keeps (Settings > Viewer): Low only the next one, Balanced (and Custom) the next one and
    /// the previous one, Fast also one more ahead. Both pages of each. A minimised window keeps only the spread on
    /// screen.
    pub fn read_wanted(&self) -> Vec<usize> {
        if self.current_is_cbz_path() && !self.is_cbz_document() {
            return vec![self.folder.index]; // wait for page 1 to supply the count before prefetching virtual pages
        }
        let n = self.read_len();
        let wide = |p: usize| self.page_is_wide(p);
        let (start, _) = self.current_spread();
        let next = |s: usize| spread::next_start(n, self.read.anchor, s, &wide);
        let prev = |s: usize| spread::prev_start(n, self.read.anchor, s, &wide);
        let mut starts = vec![start];
        if !self.minimized {
            let (ahead, behind) = if self.dir >= 0 { (next(start), prev(start)) } else { (prev(start), next(start)) };
            match self.settings.more.memory_use {
                MemoryUse::Low => starts.extend(ahead),
                MemoryUse::Balanced | MemoryUse::Custom => {
                    starts.extend(ahead);
                    starts.extend(behind);
                }
                MemoryUse::Fast => {
                    starts.extend(ahead);
                    starts.extend(behind);
                    if let Some(a) = ahead {
                        starts.extend(if self.dir >= 0 { next(a) } else { prev(a) });
                    }
                }
            }
        }
        let mut out = Vec::new();
        for s in starts {
            let (first, len) = self.spread_at(s);
            for p in first..first + len {
                if p < n && !out.contains(&p) {
                    out.push(p);
                }
            }
        }
        out
    }

    /// "3-4/120" in read mode with a pair on screen, "3/120" otherwise.
    pub fn position_text(&self) -> String {
        let (start, len) = self.current_spread();
        let n = self.read_len();
        if len == 2 {
            format!("{}-{}/{n}", start + 1, start + 2)
        } else {
            format!("{}/{n}", self.read_pos() + 1)
        }
    }

    /// The anchor a folder starts with: what the user set for it earlier this run, else the Settings page number.
    fn default_anchor(&self) -> usize {
        self.read.anchors.get(&self.read_document_key()).copied().unwrap_or_else(|| self.settings.read_start.saturating_sub(1) as usize)
    }

    /// A different folder was opened (or the list changed under us): measure its pages again, take its anchor.
    pub fn read_folder_changed(&mut self) {
        self.read.forget_sizes();
        let key = self.read_document_key();
        if self.read.anchor_dir != key {
            self.read.anchor_dir = key;
            self.read.anchor = self.default_anchor();
        }
        self.read_settle();
    }

    /// With read mode on, the current page must be the first page of its spread.
    pub fn read_settle(&mut self) {
        if !self.read.on || self.folder.files.is_empty() {
            return;
        }
        let key = self.read_document_key();
        if self.read.anchor_dir != key {
            self.read.anchor_dir = key.clone();
            self.read.anchor = self.default_anchor();
        }
        if self.is_cbz_document() {
            self.doc_page = self.spread_at(self.read_pos()).0 as u32 + 1;
        } else if !self.current_is_cbz_path() {
            self.folder.index = self.spread_at(self.folder.index).0;
        }
    }

    /// `B`: read mode on / off.
    pub fn toggle_read(&mut self) {
        if self.mode != Mode::Viewer || self.folder.files.is_empty() {
            return;
        }
        if !self.read.on && (self.is_model() || (self.doc_pages().is_some() && !self.is_cbz_document())) {
            self.toast("Read mode pairs folder pictures or CBZ pages; it does not apply to a PDF or a 3D model");
            return;
        }
        if !self.settle_rotation() {
            return;
        }
        self.read.on = !self.read.on;
        if self.read.on {
            self.read.anchor_dir = self.read_document_key();
            self.read.anchor = self.default_anchor();
            self.read_settle();
        }
        self.read_changed();
        if self.read.on {
            let dir = if self.settings.read_rtl { "Japanese, right to left" } else { "Western, left to right" };
            self.toast(nv_text::tf("toast.read_mode", &[&nv_text::tr(dir)]));
        } else {
            self.toast("Read mode off");
        }
    }

    /// `Shift+B`: the page on screen is the first of a pair; the pages before it stand alone.
    pub fn read_start_here(&mut self) {
        if self.mode != Mode::Viewer || self.folder.files.is_empty() {
            return;
        }
        if !self.read.on {
            self.toggle_read();
        }
        if !self.read.on {
            return;
        }
        let page = self.read_pos();
        self.read.anchor = page;
        self.read.anchors.insert(self.read_document_key(), page);
        self.read_changed();
        self.toast(nv_text::tf("toast.pairs_start", &[&(page + 1)]));
    }

    /// `Ctrl+B`: Western (left to right) or Japanese (right to left) reading. Japanese puts the first page of a pair on
    /// the right and makes the Left arrow turn forward; it applies to read mode.
    pub fn toggle_read_direction(&mut self) {
        self.settings.read_rtl = !self.settings.read_rtl;
        let on = self.settings.read_rtl;
        let _ = nv_core::settings::Settings::change(|s| s.read_rtl = on);
        self.read.invalidate();
        self.toast(if self.settings.read_rtl {
            "Japanese reading — right to left: the first page of a pair is on the right, Left arrow = next page"
        } else {
            "Western reading — left to right: the first page of a pair is on the left, Right arrow = next page"
        });
        invalidate(self.hwnd);
    }

    /// In read mode with Japanese reading the arrows are the other way round.
    pub fn japanese_arrows(&self) -> bool {
        self.read.on && self.settings.read_rtl && self.mode == Mode::Viewer && (self.doc_pages().is_none() || self.is_cbz_document())
    }

    /// The pairing changed: new view, new prefetch.
    fn read_changed(&mut self) {
        // A new pairing is a different virtual picture (its size and seam move), so the view always starts fresh
        // here, locked or not: keeping the old zoom would not line up with the spread that is now shown.
        self.view = self.view.fresh();
        self.refresh();
        invalidate(self.hwnd);
    }

    /// One step through the pairs (forward +1, back -1), keeping to the spread boundaries.
    pub fn read_step(&mut self, d: isize) {
        let n = self.read_len();
        let wide = |p: usize| self.page_is_wide(p);
        let (start, _) = self.current_spread();
        let target = if d > 0 { spread::next_start(n, self.read.anchor, start, &wide) } else { spread::prev_start(n, self.read.anchor, start, &wide) };
        if let Some(t) = target {
            if self.is_cbz_document() {
                self.set_page(t as u32 + 1);
            } else {
                self.navigate_with_dir(t, d.signum());
            }
        }
    }
}
