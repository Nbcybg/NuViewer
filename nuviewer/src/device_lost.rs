//! Surviving a lost graphics device. A driver restart, a driver update or a TDR (the driver stopped
//! answering and Windows reset the card) takes the device away: every D3D call answers
//! DXGI_ERROR_DEVICE_REMOVED / DEVICE_RESET from then on. The renderer remembers that (see
//! `nv_render::loss`); here the viewer makes a new device on the same window, retrying on a timer while
//! the driver restarts, puts everything back on the screen and tells the user once.
//!
//! The retry bookkeeping itself (when the loss was seen, the backoff, the HDR rule) is the shared
//! `nv_render::loss::Recovery`; this file keeps only what is the viewer's own: the animation frame and
//! the toast.
//!
//! Nothing of the user's state is touched: this only forgets what was *on the card* (textures,
//! thumbnails, overlays, the 3D pipeline, the spine atlas, video frames), so the usual "it isn't
//! uploaded yet" paths ask for it again.

use super::*;

/// A loss being recovered from (the renderer has the HRESULT; this is the app's side of it).
pub struct DeviceLost {
    /// The shared retry bookkeeping.
    rec: nv_render::loss::Recovery,
    /// Frame of an animation that was showing: it is put back on that frame once the picture is uploaded again.
    frames: HashMap<u64, usize>,
    /// The HDR rule turned the output off at this loss: the toast that says so replaces the usual one.
    hdr_off_this_loss: bool,
}

impl DeviceLost {
    pub fn new() -> DeviceLost {
        DeviceLost { rec: nv_render::loss::Recovery::new(), frames: HashMap::new(), hdr_off_this_loss: false }
    }
}

impl App {
    /// When the graphics device is gone: make a new one, or come back later. Called when the driver's
    /// removed event wakes the app, at the start of every draw and after a resize. The retry times are
    /// 250 ms, 500 ms, 1 s, then every 2 s: a restarted driver needs a moment, and the window must keep
    /// answering keys meanwhile (each try is on a timer, never a wait).
    pub fn recover_device(&mut self) {
        if !self.renderer.is_lost() {
            return;
        }
        let now = Instant::now();
        if !self.lost.rec.active() {
            let float = self.renderer.output().float;
            let seen = self.lost.rec.seen(now, float);
            if let Some(wait) = seen.wait {
                set_timer(self.hwnd, TIMER_LOST, wait.as_millis().max(1) as u32);
            }
            self.loss_happened(seen.hdr_off);
        }
        if !self.lost.rec.may_try(now) {
            return;
        }
        match self.renderer.recreate(self.hwnd) {
            Ok(()) => self.device_back(),
            Err(_) => {
                let wait = self.lost.rec.failed(now);
                set_timer(self.hwnd, TIMER_LOST, wait.as_millis().max(1) as u32);
            }
        }
    }

    /// First sight of a loss: apply the HDR rule and keep the animation frame that was showing.
    fn loss_happened(&mut self, hdr_off: bool) {
        // Two losses within ten minutes, both with the floating-point buffer, is the driver stopping twice:
        // HDR is given up for the rest of the run (a second stop is not another program's fault). One loss
        // keeps it. The user can switch it on again in the settings.
        if !self.hdr.forced_off && hdr_off {
            self.hdr.forced_off = true;
            // Said once the picture is back (the toast is one line and would be drawn over otherwise).
            self.lost.hdr_off_this_loss = true;
        }
        // An animation keeps its frame: the texture starts at frame 0 again when it is uploaded.
        if !self.folder.files.is_empty() {
            let id = self.id_at(self.folder.index);
            if self.renderer.frame_count(id) > 1 {
                self.lost.frames.insert(id, self.renderer.frame_index(id));
            }
        }
    }

    /// The picture `id` is on the card again: an animation returns to the frame it was showing.
    pub fn resume_frame(&mut self, id: u64) {
        let Some(f) = self.lost.frames.remove(&id) else { return };
        // Only the picture the loss found on screen: not the same file opened again much later.
        if !self.folder.files.is_empty() && id == self.id_at(self.folder.index) {
            self.renderer.set_frame(id, f);
        }
    }

    /// The new device works: forget every "it is on the card" note, put the picture back and say so once.
    fn device_back(&mut self) {
        let repeat = self.lost.rec.made(Instant::now());
        kill_timer(self.hwnd, TIMER_LOST);
        // The output set up again for the settings (and the HDR rule): colour space included.
        self.apply_hdr_setting();
        // A running video keeps its player (and position) while its picture is not on the card for a moment.
        if self.media.player.is_some() {
            self.media.keep = true;
        }
        self.reupload_after_loss();
        // One toast per loss. When the HDR rule just turned the output off, that message says more than
        // "the picture is back" and takes its place. A driver that keeps resetting is not announced again.
        if self.lost.hdr_off_this_loss {
            self.lost.hdr_off_this_loss = false;
            self.toast("HDR output was turned off until the next start: the graphics driver stopped twice");
        } else if !repeat {
            self.toast("The graphics driver was restarted; the picture is back");
        }
        invalidate(self.hwnd);
        self.refresh();
        if self.mode == Mode::Gallery {
            self.request_thumbs();
        }
    }

    /// Put everything that was on the old card in line to be made again. Anything that only remembered
    /// "this one is on the GPU" in a field of its own is cleared here; the rest asks the renderer's
    /// `has*` (false now) and is therefore fetched again by itself.
    fn reupload_after_loss(&mut self) {
        // A big picture that was half way to the card goes back into the queue.
        if let Some((id, img, _tag)) = self.renderer.take_recovered_upload() {
            if !self.staged.iter().any(|s| s.id == id) {
                let (decode_ms, read) = self.uploading.take().map(|u| (u.1, u.2)).unwrap_or((0.0, None));
                self.staged.push_front(Staged { id, img, decode_ms, read });
            }
        }
        self.uploading = None;
        // A sharper document page was a texture of its own: start over from the ordinary page.
        self.reset_document_detail();
        // The main picture's metadata goes with its texture (evict keeps only what is on the card).
        self.evict();
        // Thumbnails: the gallery's and the film strip's "already asked for" notes, and tiles that failed
        // while the card was gone.
        self.gallery.failed.clear();
        self.gallery.ready_ms = None;
        self.gallery.req_start = Some(Instant::now());
        self.strip.requested = None;
        // The CPU-made first frame and the canvas picture were textures too.
        self.display_after_loss();
        // Compare: a downscaled reference is either kept (try it again) or has to be made again.
        if let Some(id) = self.reference_id() {
            if self.compare_reduced.active_for(id) {
                if self.compare_reduced.small.is_some() {
                    self.retry_compare_small();
                } else {
                    self.reset_compare_reduction();
                }
            }
        }
        self.compare_waiting = false;
        // Spine: the atlas and the layer thumbnails are made again on the next frame; a player that gave
        // up on the GPU (gpu_off) may try again.
        self.spine_after_loss();
        // Live2D draws into the picture's texture again on its next tick.
        if let Some(p) = self.l2d.player.as_mut() {
            p.dirty = true;
        }
        // Layers: a flattened picture on the card is made again from the same layer set.
        self.layers_after_loss();
        // Video: the last frame goes back into its texture (the player keeps sending the next ones).
        self.media_after_loss();
        // The info panel's text bitmaps are made again when asked for.
        self.hud.info_for = None;
        // Whatever failed to upload while the card was gone is not the picture's fault: the retry flag
        // makes the normal path ask again.
        self.retry = true;
    }
}
