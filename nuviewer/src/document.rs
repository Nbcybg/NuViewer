//! Sharp document pages on demand. PDF pages are vector art, so the first screen-sized render is only a preview: when the
//! user zooms past one source pixel per screen pixel, ask the background loader for a larger render and swap it in without
//! changing the size or position of the page on screen.

use super::*;

const DETAIL_DELAY: Duration = Duration::from_millis(140);
const DETAIL_MAX_LONG: u32 = 8000;

fn detail_target(current_long: u32, scale: f32) -> Option<u32> {
    if scale <= 1.02 {
        return None;
    }
    let wanted = ((current_long as f32 * scale * 1.12).ceil() as u32).max(256).min(DETAIL_MAX_LONG);
    let wanted = (wanted.saturating_add(255) / 256 * 256).min(DETAIL_MAX_LONG);
    (wanted > current_long.saturating_mul(115) / 100).then_some(wanted)
}

fn compensated_zoom(zoom: f32, old_width: u32, new_width: u32, fit: bool) -> f32 {
    if fit { zoom } else { (zoom * old_width as f32 / new_width.max(1) as f32).clamp(0.02, 64.0) }
}

struct Pending {
    path: PathBuf,
    long_side: u32,
    ready_at: Instant,
}

pub(super) struct DocDetail {
    source: PathBuf,
    page: u32,
    active_path: Option<PathBuf>,
    active_long: u32,
    pending: Option<Pending>,
}

impl DocDetail {
    fn new(source: PathBuf, page: u32, long_side: u32) -> Self {
        Self { source, page, active_path: None, active_long: long_side, pending: None }
    }
}

impl App {
    pub(super) fn reset_document_detail(&mut self) {
        if self.doc_detail.take().is_some() {
            kill_timer(self.hwnd, TIMER_DOC_DETAIL);
        }
    }

    fn doc_detail_matches(&self, file: &Path, page: u32) -> bool {
        self.doc_detail.as_ref().is_some_and(|d| d.page == page && d.source == file && self.folder.files.get(self.folder.index).map(PathBuf::as_path) == Some(file))
    }

    pub(super) fn doc_detail_active_path(&self, file: &Path, page: u32) -> Option<PathBuf> {
        self.doc_detail_matches(file, page).then(|| self.doc_detail.as_ref()?.active_path.clone()).flatten()
    }

    pub(super) fn doc_detail_pending_ready(&self) -> Option<PathBuf> {
        let d = self.doc_detail.as_ref()?;
        let file = self.folder.files.get(self.folder.index)?;
        if !self.doc_detail_matches(file, d.page) {
            return None;
        }
        d.pending.as_ref().filter(|p| p.ready_at <= Instant::now()).map(|p| p.path.clone())
    }

    /// Called from painting and after a page arrives. A short delay keeps a wheel gesture from starting several expensive
    /// Windows PDF renders; only the last requested size is queued.
    pub(super) fn maybe_refine_document(&mut self) {
        if self.mode != Mode::Viewer || self.folder.files.is_empty() || self.view.held.is_some() || self.view.area.is_some() {
            return;
        }
        let file = self.folder.files[self.folder.index].clone();
        let (real, _) = nv_codecs::split_page(&file);
        let ext = real.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
        if !matches!(ext.as_str(), "pdf" | "ai") {
            return;
        }
        let page = self.doc_page;
        let current = self.doc_detail_active_path(&file, page).unwrap_or_else(|| self.load_path(self.folder.index));
        let Some(meta) = self.meta.get(&path_id(&current)) else { return };
        if meta.page.is_none() {
            return;
        }
        let Some((w, h)) = self.renderer.image_size() else { return };
        let Some(view_size) = self.view_size() else { return };
        let scale = self.view.scale(view_size, self.renderer.size());
        if scale <= 1.02 {
            if let Some(old) = self.doc_detail.as_ref().and_then(|d| d.pending.as_ref()).map(|p| p.path.clone()) {
                self.doc_detail.as_mut().unwrap().pending = None;
                kill_timer(self.hwnd, TIMER_DOC_DETAIL);
                if self.loader.state_of(&old).is_some() {
                    self.refresh();
                }
            }
            return;
        }

        let current_long = w.max(h);
        let Some(wanted) = detail_target(current_long, scale) else { return };

        if !self.doc_detail_matches(&file, page) {
            self.reset_document_detail();
            self.doc_detail = Some(DocDetail::new(file.clone(), page, current_long));
        }
        let d = self.doc_detail.as_mut().unwrap();
        if wanted <= d.active_long.saturating_mul(115) / 100 {
            return;
        }
        if d.pending.as_ref().is_some_and(|p| p.long_side == wanted) {
            return;
        }
        d.pending = Some(Pending { path: nv_codecs::sized_page_path(&file, page, Some(wanted)), long_side: wanted, ready_at: Instant::now() + DETAIL_DELAY });
        set_timer(self.hwnd, TIMER_DOC_DETAIL, DETAIL_DELAY.as_millis() as u32);
    }

    pub(super) fn document_detail_timer(&mut self) {
        if self.doc_detail_pending_ready().is_some() {
            self.refresh();
        }
    }

    /// A requested refinement failed: keep the ordinary page, stop retrying the same size on every paint, and allow a
    /// genuinely higher zoom tier to try again later.
    pub(super) fn document_detail_failed(&mut self, id: u64) {
        let Some(d) = self.doc_detail.as_mut() else { return };
        let Some(pending) = d.pending.as_ref() else { return };
        if path_id(&pending.path) == id {
            d.active_long = d.active_long.max(pending.long_side);
            d.pending = None;
            kill_timer(self.hwnd, TIMER_DOC_DETAIL);
        }
    }

    /// Make a finished sharper render current. Explicit zoom is compensated for the larger pixel dimensions; fit already
    /// preserves the apparent size because it derives its scale from the new texture.
    pub(super) fn activate_document_detail(&mut self, id: u64, new_size: (u32, u32)) -> bool {
        let (page, pending_id) = {
            let Some(d) = self.doc_detail.as_ref() else { return false };
            let Some(pending) = d.pending.as_ref() else { return false };
            (d.page, path_id(&pending.path))
        };
        let file_matches = self.folder.files.get(self.folder.index).is_some_and(|f| self.doc_detail_matches(f, page));
        if pending_id != id || !file_matches {
            return false;
        }
        let d = self.doc_detail.as_mut().unwrap();
        let old_size = self.renderer.image_size().unwrap_or(new_size);
        if !self.view.fit {
            self.view.zoom = compensated_zoom(self.view.zoom, old_size.0, new_size.0, false);
            self.view.clamp_pan(new_size, self.renderer.size());
        }
        let pending = d.pending.take().unwrap();
        d.active_long = pending.long_side;
        d.active_path = Some(pending.path);
        kill_timer(self.hwnd, TIMER_DOC_DETAIL);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sharper_page_is_only_requested_past_one_pixel_per_screen_pixel() {
        assert_eq!(detail_target(2880, 1.0), None);
        assert_eq!(detail_target(2880, 1.01), None, "small changes do not rerender");
        assert_eq!(detail_target(2880, 2.0), Some(6656));
        assert_eq!(detail_target(6000, 8.0), Some(8000), "the render stays inside the memory-safe cap");
    }

    #[test]
    fn replacing_the_raster_keeps_the_apparent_size() {
        assert_eq!(compensated_zoom(4.0, 2880, 5760, false), 2.0);
        assert_eq!(compensated_zoom(4.0, 2880, 5760, true), 4.0, "fit derives its scale from the texture");
    }
}
