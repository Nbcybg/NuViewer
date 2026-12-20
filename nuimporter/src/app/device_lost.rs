//! Surviving a lost graphics device. A driver restart, a driver update or a TDR (the driver stopped
//! answering and Windows reset the card) takes the device away: every D3D call answers
//! DXGI_ERROR_DEVICE_REMOVED / DEVICE_RESET from then on. The renderer remembers that (see
//! `nv_render::loss`); here the importer makes a new device on the same window, retrying on a timer
//! while the driver restarts, uploads the pictures again and says so once in the status bar.
//!
//! The sources are not touched: a running camera connection, live view or transfer keeps going (only
//! its pictures on the card are gone and are uploaded again), and nothing of the session is lost.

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
    pub(super) fn recover_device(&mut self) {
        let Some(r) = self.renderer.as_ref() else { return };
        if !r.is_lost() {
            return;
        }
        let now = std::time::Instant::now();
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

    /// The new device works: put the pictures back on it and say so once (a driver that keeps
    /// resetting is not announced again).
    fn device_back(&mut self) {
        let repeat = self.lost.rec.made(std::time::Instant::now());
        nv_win::kill_timer(self.hwnd, TIMER_LOST);
        self.reupload_after_loss();
        if !repeat {
            self.status_top = nv_text::t("The graphics driver was restarted; everything is back").to_string();
        }
        invalidate(self.hwnd);
    }

    /// Every texture was on the old card; each "already uploaded" note is forgotten so the usual
    /// paths make them again. The pixels are kept in the session (`Thumb::Pixels`) or on disk, and a
    /// live frame comes from the running stream: nothing is asked of the user or of the camera.
    fn reupload_after_loss(&mut self) {
        self.preview_uploaded = None; // the selected preview uploads again (kept pixels, or a decode)
        self.preview_failed = None; // a failure while the card was gone is not the picture's fault
        self.thumb_failed.clear(); // the film strip's thumbnails are made again
        self.scope_cache = None; // the scope bitmap is drawn again from `scope_src`
        self.gp_ready = false; // the live texture: the next frame of the still-running stream uploads
        self.uvc_ready = false;
        invalidate(self.hwnd);
    }
}
