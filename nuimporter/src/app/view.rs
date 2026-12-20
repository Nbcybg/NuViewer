//! The picture preview: selection, fit / zoom / pan and the scope bitmap.

use super::*;
use super::types::*;
use super::camera_tools::displayed_to_camera;

impl App {
    /// Point the preview at `idx` (or nothing), dropping whatever it was showing.
    pub(super) fn apply_selection(&mut self, idx: Option<usize>) {
        if self.selected != idx {
            self.selected = idx;
            self.preview_gen += 1;
            self.preview_loading = None;
            self.preview_ready = None;
            self.preview_uploaded = None;
            self.preview_failed = None;
            self.reset_zoom();
        }
        invalidate(self.hwnd);
    }

    pub(super) fn reset_zoom(&mut self) {
        self.zoom_pct = None;
        self.pan = (0.0, 0.0);
        self.pan_drag = None;
    }

    /// The previewed picture's displayed size and its fit scale for the current layout.
    pub(super) fn preview_disp(&self, l: &Layout) -> Option<((u32, u32), f32)> {
        let (dw, dh) = self.renderer.as_ref()?.image_size_of(ID_PREVIEW)?;
        if dw == 0 || dh == 0 {
            return None;
        }
        let inset = 12.0 * self.dpi;
        let aw = (l.preview[2] - l.preview[0] - 2.0 * inset).max(1.0);
        let ah = (l.preview[3] - l.preview[1] - 2.0 * inset).max(1.0);
        Some(((dw, dh), (aw / dw as f32).min(ah / dh as f32)))
    }

    pub(super) fn clamp_pan(&mut self, l: &Layout, disp: (u32, u32), scale: f32) {
        let inset = 12.0 * self.dpi;
        let aw = (l.preview[2] - l.preview[0] - 2.0 * inset).max(1.0);
        let ah = (l.preview[3] - l.preview[1] - 2.0 * inset).max(1.0);
        let (w, h) = (disp.0 as f32 * scale, disp.1 as f32 * scale);
        if w <= aw && h <= ah {
            self.pan = (0.0, 0.0);
            return;
        }
        let bx = ((w + aw) / 2.0 - 24.0 * self.dpi).max(0.0);
        let by = ((h + ah) / 2.0 - 24.0 * self.dpi).max(0.0);
        self.pan.0 = self.pan.0.clamp(-bx, bx);
        self.pan.1 = self.pan.1.clamp(-by, by);
    }

    /// Set an absolute zoom percent, keeping the image point under `anchor` (client px) stationary
    /// when one is given (wheel / double-click), around the centre otherwise (the +/- buttons).
    pub(super) fn set_zoom_pct(&mut self, pct: f32, anchor: Option<(f32, f32)>) {
        let l = self.layout();
        let Some(((dw, dh), fit)) = self.preview_disp(&l) else { return };
        if self.preview_uploaded != self.selected {
            return;
        }
        let old_scale = self.zoom_pct.map(|p| p / 100.0).unwrap_or(fit);
        let new_pct = pct.clamp(5.0, 800.0);
        let new_scale = new_pct / 100.0;
        if let Some((ax, ay)) = anchor {
            let pcx = (l.preview[0] + l.preview[2]) / 2.0;
            let pcy = (l.preview[1] + l.preview[3]) / 2.0;
            let px = (ax - (pcx + self.pan.0)) / old_scale;
            let py = (ay - (pcy + self.pan.1)) / old_scale;
            self.pan = (ax - px * new_scale - pcx, ay - py * new_scale - pcy);
        }
        self.zoom_pct = Some(new_pct);
        self.clamp_pan(&l, (dw, dh), new_scale);
        invalidate(self.hwnd);
    }

    pub(super) fn zoom_step(&mut self, factor: f32, anchor: Option<(f32, f32)>) {
        let l = self.layout();
        let Some((_, fit)) = self.preview_disp(&l) else { return };
        let cur = self.zoom_pct.unwrap_or(fit * 100.0);
        self.set_zoom_pct(cur * factor, anchor);
    }

    /// Back to following new arrivals (LIVE in the Camera tab): the preview jumps to the live picture.
    pub(super) fn back_to_live(&mut self) {
        self.preview_pin = None;
        self.follow_strip = true;
        let target = self.live_index();
        self.apply_selection(target);
    }

    /// Pin the preview on one still picture: new arrivals keep arriving (and fill the strip) but do
    /// not steal the preview. Outside the Camera tab the newest picture itself is not a pin.
    pub(super) fn pin_to(&mut self, idx: usize) {
        if idx >= self.session.len() {
            return;
        }
        if self.active_tab == SrcTab::Camera {
            self.preview_pin = Some(idx);
        } else {
            let newest = self.session.len() - 1;
            self.preview_pin = if idx == newest { None } else { Some(idx) };
        }
        self.follow_strip = self.preview_pin.is_none();
        self.apply_selection(Some(idx));
    }

    /// A click on a film-strip thumbnail: pin that still (in the Camera tab clicking the pinned
    /// thumbnail again releases it back to LIVE).
    pub(super) fn click_thumb(&mut self, idx: usize) {
        if self.overlay.is_some() {
            // Overlay mode: a film-strip click chooses the still ghosted over the live frame
            // instead of pinning the preview on it.
            self.overlay_still = Some(idx);
            invalidate(self.hwnd);
            return;
        }
        if self.active_tab == SrcTab::Camera && self.preview_pin == Some(idx) {
            self.back_to_live();
        } else {
            self.pin_to(idx);
        }
    }
}

impl App {
    // ---------------------------------------------------------------------------------------------- preview

    /// Make sure the selected picture's preview is on its way / on the GPU. Called at the top of every frame;
    /// for a saved file the decode runs on a thread (`Msg::Preview`), for pixels it arrived as the small copy
    /// kept in the session is uploaded straight away.
    pub(super) fn ensure_preview(&mut self) {
        let Some(idx) = self.selected else { return };
        if self.preview_uploaded == Some(idx) || self.preview_failed == Some(idx) {
            return;
        }
        if matches!(self.preview_ready, Some((i, _)) if i == idx) {
            if self.renderer.is_none() {
                return; // the GPU is not up yet; the next frame retries
            }
            let (_, image) = self.preview_ready.take().unwrap();
            self.upload_preview(idx, image);
            return;
        }
        let Some(thumb) = self.session.get(idx).map(|it| it.thumb.clone()) else { return };
        match thumb {
            Thumb::Pixels(pixels) => {
                if self.renderer.is_some() {
                    self.upload_preview(idx, nv_codecs::Image::new(pixels.w, pixels.h, pixels.rgba.clone()));
                }
            }
            Thumb::Path(path) => {
                if matches!(self.preview_loading, Some((_, i)) if i == idx) {
                    return;
                }
                self.preview_gen += 1;
                let gen = self.preview_gen;
                self.preview_loading = Some((gen, idx));
                let (tx, wake) = (self.tx.clone(), self.wake.clone());
                std::thread::spawn(move || {
                    // The whole first frame as an `Image` (orientation/ICC kept for the GPU, like the
                    // viewer), capped at a 4096 edge; flattening to pixels here would lose the EXIF
                    // orientation and show portrait pictures sideways.
                    let (dims, image) = match nv_codecs::decode_file_first_frame(&path) {
                        Ok(img) => {
                            let shown = img.display_size();
                            let dims = match img.reduced_from {
                                Some((rw, rh)) if img.orientation >= 5 => (rh, rw),
                                Some(r) => r,
                                None => shown,
                            };
                            let image = if img.width.max(img.height) > 4096 {
                                nv_codecs::downscale(&img, 4096)
                            } else {
                                img
                            };
                            (Some(dims), Some(image))
                        }
                        Err(_) => (None, None),
                    };
                    let _ = tx.send(Msg::Preview { gen, idx, dims, image });
                    wake();
                });
            }
        }
    }

    /// Make sure the scope bitmap (waveform / parade / vector) for the current scope source and
    /// mode is uploaded under ID_SCOPE. The histogram mode draws directly and needs none of this.
    pub(super) fn ensure_scope(&mut self, hr: [f32; 4]) {
        if self.scope_mode == ScopeMode::Hist {
            return;
        }
        if self.scope_cache == Some((self.scope_src_gen, self.scope_mode)) {
            return;
        }
        let Some(src) = self.scope_src.clone() else { return };
        let wpx = ((hr[2] - hr[0]).ceil() as usize).max(16);
        let hpx = ((hr[3] - hr[1]).ceil() as usize).max(16);
        let bmp = match self.scope_mode {
            ScopeMode::Wave => nv_editor::scopes::waveform_bitmap(&src, wpx, hpx),
            ScopeMode::Parade => nv_editor::scopes::parade_bitmap(&src, wpx, hpx),
            ScopeMode::Vector => {
                let s = wpx.min(hpx).max(16);
                nv_editor::scopes::vectorscope_bitmap(&src, s)
            }
            ScopeMode::Hist => return,
        };
        if let Some(r) = self.renderer.as_mut() {
            let mut im = nv_codecs::Image::new(bmp.w, bmp.h, bmp.rgba);
            im.srgb_to_output();
            if r.upload_thumb(ID_SCOPE, &im).is_ok() {
                self.scope_cache = Some((self.scope_src_gen, self.scope_mode));
            }
        }
    }

    /// A live picture is on the preview: UVC stream, or gphoto2 preview frames while not pinned
    /// on a still.
    pub(super) fn live_active(&self) -> bool {
        self.is_uvc_live() || (self.gp_live_req && self.gp_ready && self.preview_pin.is_none())
    }

    /// Map a right-click in live view to (displayed fraction, camera-frame fraction): first
    /// against the fitted image rectangle exactly as `draw` places it, then back through the
    /// view flips/turns and the digital-zoom crop (`displayed_to_camera`). `None` outside the
    /// fitted picture (letterbox) or before the first live frame is up.
    pub(super) fn af_click(&self, x: i32, y: i32, l: &Layout) -> Option<((f32, f32), (f32, f32))> {
        // Live frames (UVC and gphoto2 alike) upload to the live texture; the still preview
        // texture is never consulted here.
        let tex = ID_LIVE;
        let (iw, ih) = self.renderer.as_ref()?.image_size_of(tex)?;
        if iw == 0 || ih == 0 {
            return None;
        }
        let d = self.dpi;
        let inset = 12.0 * d;
        let area = [l.preview[0] + inset, l.preview[1] + inset, l.preview[2] - inset, l.preview[3] - inset];
        let fit = ((area[2] - area[0]) / iw as f32).min((area[3] - area[1]) / ih as f32);
        let s = self.zoom_pct.map(|p| p / 100.0).unwrap_or(fit);
        let pcx = (l.preview[0] + l.preview[2]) / 2.0 + self.pan.0;
        let pcy = (l.preview[1] + l.preview[3]) / 2.0 + self.pan.1;
        let (w, h) = (iw as f32 * s, ih as f32 * s);
        if w <= 0.0 || h <= 0.0 {
            return None;
        }
        let u = (x as f32 - (pcx - w / 2.0)) / w;
        let v = (y as f32 - (pcy - h / 2.0)) / h;
        if !(0.0..=1.0).contains(&u) || !(0.0..=1.0).contains(&v) {
            return None;
        }
        let cam = displayed_to_camera(u, v, self.view_fliph, self.view_flipv, self.view_rot, self.live_zoom, self.live_pan);
        Some(((u, v), cam))
    }
}
