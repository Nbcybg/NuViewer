//! Surviving a lost graphics device. A driver restart, a driver update or a TDR (the driver stopped
//! answering and Windows reset the card) takes the device away: every D3D call answers
//! DXGI_ERROR_DEVICE_REMOVED / DEVICE_RESET from then on. The renderer remembers that (see
//! `nv_render::loss`); here the editor makes a new device on the same window, retrying on a timer while
//! the driver restarts, uploads the picture again and tells the user once.
//!
//! No edit, undo step or unsaved state is touched (the recipe, the undo history and the pixels in RAM
//! stay exactly as they were) and nothing is saved: only the textures of the old card are gone, and
//! every one of them can be made again from the pixels in RAM.

use super::*;

/// A loss being recovered from (the renderer has the HRESULT; this is the app's side of it).
pub struct DeviceLost {
    /// The retry bookkeeping (shared with the other programs): when, how often, the backoff.
    rec: nv_render::loss::Recovery,
}

impl DeviceLost {
    pub fn new() -> DeviceLost {
        DeviceLost { rec: nv_render::loss::Recovery::new() }
    }
}

impl App {
    /// When the graphics device is gone: make a new one, or come back later. Called when the driver's
    /// removed event wakes the window, at the start of every draw and after a resize. The retry times
    /// are 250 ms, 500 ms, 1 s, then every 2 s: a restarted driver needs a moment, and the window must
    /// keep answering keys meanwhile (each try is on a timer, never a wait).
    pub fn recover_device(&mut self) {
        let Some(r) = self.renderer.as_ref() else { return };
        if !r.is_lost() {
            return;
        }
        let now = Instant::now();
        if !self.lost.rec.active() {
            // No HDR output here, so the floating-point rule has nothing to decide.
            let seen = self.lost.rec.seen(now, false);
            if let Some(wait) = seen.wait {
                nv_win::set_timer(self.hwnd, TIMER_LOST, wait.as_millis().max(1) as u32);
            }
        }
        if !self.lost.rec.may_try(now) {
            return;
        }
        match self.renderer.as_mut().map(|r| r.recreate(self.hwnd)) {
            Some(Ok(())) => self.device_back(),
            Some(Err(_)) => {
                let wait = self.lost.rec.failed(now);
                nv_win::set_timer(self.hwnd, TIMER_LOST, wait.as_millis().max(1) as u32);
            }
            None => {}
        }
    }

    /// The new device works: upload the picture again and say so once (a driver that keeps resetting
    /// is not announced again).
    fn device_back(&mut self) {
        let repeat = self.lost.rec.made(Instant::now());
        nv_win::kill_timer(self.hwnd, TIMER_LOST);
        self.reupload_after_loss();
        if !repeat {
            self.say("The graphics driver was restarted; the picture is back");
        }
        invalidate(self.hwnd);
    }

    /// Every texture was on the old card; each comes back from what is in RAM:
    /// `ID_ORIG` from `proxy`, `ID_EDIT` and `ID_SCOPE` by rendering the recipe again (`rerender` ->
    /// `update_scope`), `ID_DETAIL` / `ID_DETAIL_ORIG` through `view.detail_dirty`, and the wheel /
    /// warp textures are made again by the draw when `image_size_of` no longer knows their size.
    /// The text bitmaps are content-keyed and are uploaded again when drawn.
    fn reupload_after_loss(&mut self) {
        self.view.detail_dirty = true;
        // A first frame kept from before the GPU existed is re-rendered from the recipe like any other:
        // dropping it makes `upload_all` run the engine again (which also draws `ID_SCOPE`).
        self.shown = None;
        self.upload_all();
    }
}
