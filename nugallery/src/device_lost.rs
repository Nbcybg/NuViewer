//! Surviving a lost graphics device. A driver restart, a driver update or a TDR (the driver stopped
//! answering and Windows reset the card) takes the device away: every D3D call answers
//! DXGI_ERROR_DEVICE_REMOVED / DEVICE_RESET from then on. The renderer remembers that (see
//! `nv_render::loss`); here the gallery makes a new device on the same window, retrying on a timer while
//! the driver restarts, puts everything back on the screen and tells the user once.
//!
//! Nothing of the user's state is touched: the folder, selection, scroll, search and panels stay. Only
//! what was *on the card* is forgotten (thumbnails, overlays, the preview and its frames), so the usual
//! "it isn't uploaded yet" paths ask for it again (from RAM or from the disk cache, not by decoding
//! everything again).

use crate::app::{App, TIMER_LOST};
use nv_win::{invalidate, kill_timer, set_timer};
use std::time::Instant;

/// A loss being recovered from (the renderer has the HRESULT; this is the app's side of it).
pub struct DeviceLost {
    /// The retry bookkeeping (shared with the other programs): when, how often, the backoff.
    rec: nv_render::loss::Recovery,
    /// Pictures whose upload failed because the card was gone: their pixels stay in RAM and go on the new
    /// device at once, so a worker that already answered is never asked again (bounded: the visible ones).
    pending: Vec<(u64, nv_codecs::Image)>,
}

/// Most pictures kept while the device is gone (a full screen of tiles and the preview).
const PENDING_MAX: usize = 128;

impl DeviceLost {
    pub fn new() -> DeviceLost {
        DeviceLost { rec: nv_render::loss::Recovery::new(), pending: Vec::new() }
    }

    /// Keep a picture whose upload failed because the device was lost.
    pub fn keep(&mut self, key: u64, img: nv_codecs::Image) {
        if self.pending.len() < PENDING_MAX {
            self.pending.push((key, img));
        }
    }

    /// Put the kept pictures on the new device (what still fails is dropped: it will be asked for again).
    fn flush(&mut self, r: &mut nv_render::Renderer) {
        self.pending.retain(|(key, img)| r.upload_thumb(*key, img).is_err());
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
                set_timer(self.hwnd, TIMER_LOST, wait.as_millis().max(1) as u32);
            }
        }
        if !self.lost.rec.may_try(now) {
            return;
        }
        match self.renderer.as_mut().map(|r| r.recreate(self.hwnd)) {
            Some(Ok(())) => self.device_back(),
            Some(Err(_)) => {
                let wait = self.lost.rec.failed(now);
                set_timer(self.hwnd, TIMER_LOST, wait.as_millis().max(1) as u32);
            }
            None => {}
        }
    }

    /// The new device works: put everything that was on the old card in line to be made again, and say
    /// so once (a driver that keeps resetting is not announced again).
    fn device_back(&mut self) {
        let repeat = self.lost.rec.made(Instant::now());
        kill_timer(self.hwnd, TIMER_LOST);
        self.reupload_after_loss();
        if !repeat {
            self.toast("The graphics driver was restarted; everything is back");
        }
        invalidate(self.hwnd);
    }

    /// Every field that remembered "this is on the card" is cleared here (or asks the renderer's
    /// `has*`, false now, and is fetched again by itself): thumbnails (their pixels are still in RAM in
    /// `staged`, or in the disk cache), the preview and its frames, the text bitmaps (content keys).
    fn reupload_after_loss(&mut self) {
        // Thumbnails decoded before the card was ready are in RAM: put them on the new card now.
        self.upload_staged();
        // And the pictures whose upload failed while the card was gone (they were already decoded).
        if let Some(r) = self.renderer.as_mut() {
            self.lost.flush(r);
        }
        // The visible thumbnails are asked for again (the disk cache answers, not a fresh decode), and
        // the preview picture of the focused item too.
        self.request_thumbs();
        if let Some((_, path)) = self.preview_wanted.clone() {
            self.previews.request(vec![path]);
        }
        // The preview's own textures: animation frames, video frame, model picture, sharper decode.
        self.pv_after_loss();
    }
}
