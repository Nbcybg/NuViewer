//! Video and sound in the viewer: when the picture on screen is a media file, a `Player` (nv-media) is opened for it on a
//! worker thread, its frames are copied into the picture's own texture (so zoom, pan, fit and the film strip work on a video
//! like on any picture), and the playback bar (`controls.rs`) drives it. A sound shows its waveform as the picture.

use super::controls::{fmt_time, Controller, MediaKind};
use super::*;
use nv_codecs::media::{media_kind_of, proxy_for, MediaKind as FileKind};
use nv_media::{Player, Scrubber};

/// Overlay texture id of the picture over the seek bar.
pub(crate) const SCRUB_ID: u64 = 0x5C20_BB1E_0000_0001;
/// Position text and the bar refresh this often while a sound plays (a video redraws with every frame).
const TICK_MS: u32 = 120;

pub struct Media {
    pub player: Option<Player>,
    /// The file the viewer asked for, the file the player really has open (a proxy for a professional clip or for video Windows
    /// can't decode), and the picture id it draws into.
    pub origin: PathBuf,
    path: PathBuf,
    id: u64,
    opening: Option<mpsc::Receiver<(PathBuf, Result<Player, String>)>>,
    /// ffmpeg is making a playable copy of `origin`.
    proxy: Option<mpsc::Receiver<(PathBuf, Result<PathBuf, String>)>>,
    proxy_stop: Arc<std::sync::atomic::AtomicBool>,
    /// A file that could not be opened: not tried again until another one is shown.
    failed: Option<PathBuf>,
    scrub: Option<Scrubber>,
    scrub_for: PathBuf,
    scrub_size: Option<(u32, u32)>,
    scrub_asked: Option<u64>,
    pub vol_drag: bool,
    /// The frame on screen (kept for a snapshot when ffmpeg isn't there).
    pub last: Option<nv_media::Frame>,
    /// Trim marks (ms): reset whenever another file is shown.
    pub mark_in: Option<u64>,
    pub mark_out: Option<u64>,
    /// A device loss hid the picture for a moment: keep the player until it is shown again (the
    /// position must survive the recovery).
    pub keep: bool,
}

impl Media {
    pub fn new() -> Media {
        Media { player: None, origin: PathBuf::new(), path: PathBuf::new(), id: 0, opening: None, proxy: None, proxy_stop: Arc::new(std::sync::atomic::AtomicBool::new(false)), failed: None, scrub: None, scrub_for: PathBuf::new(), scrub_size: None, scrub_asked: None, vol_drag: false, last: None, mark_in: None, mark_out: None, keep: false }
    }
}

impl App {
    /// The file on screen is a video, a sound or a professional clip.
    pub fn media_current(&self) -> bool {
        self.mode == Mode::Viewer && self.folder.files.get(self.folder.index).map(|p| media_kind_of(p).is_some()).unwrap_or(false)
    }

    /// What to open for the file on screen: the file, or the proxy beside a professional clip.
    fn media_source(&self) -> Option<PathBuf> {
        let p = self.folder.files.get(self.folder.index)?;
        match media_kind_of(p)? {
            FileKind::Pro => proxy_for(p),
            // MIDI: played from a WAV that the built-in synthesizer renders once (kept in the cache folder).
            _ if p.extension().and_then(|e| e.to_str()).is_some_and(nv_codecs::midi::is_ext) => nv_codecs::midi::playable_wav(p).ok(),
            _ => Some(p.clone()),
        }
    }

    /// Keep the player in step with what is on screen: open one for a media file once its picture is up, drop it when
    /// something else is shown.
    pub fn media_sync(&mut self) {
        let want = if self.media_current() && self.renderer.current() == Some(self.id_at(self.folder.index)) { self.media_source() } else { None };
        match want {
            Some(src) => {
                self.media.keep = false; // the picture is shown again
                if self.media.origin == src && (self.media.player.is_some() || self.media.opening.is_some() || self.media.proxy.is_some()) || self.media.failed.as_ref() == Some(&src) {
                    return;
                }
                self.media_close();
                self.media.origin = src.clone();
                self.media.id = self.id_at(self.folder.index);
                self.media_open(src);
            }
            None => {
                if !self.media.keep && (self.media.player.is_some() || self.media.opening.is_some() || self.media.proxy.is_some()) {
                    self.media_close();
                }
                if !self.media_current() {
                    self.media.keep = false;
                    self.media.failed = None;
                }
            }
        }
    }

    /// The graphics device was lost: the video picture and the seek-bar preview are made again from what
    /// the player already has (it keeps running; the next frames arrive as usual).
    pub fn media_after_loss(&mut self) {
        if let Some(f) = self.media.last.take() {
            let _ = self.renderer.upload_video(self.media.id, f.width, f.height, &f.bgra);
            self.media.last = Some(f);
        }
        self.media.scrub_size = None;
        self.media.scrub_asked = None;
    }

    pub fn media_close(&mut self) {
        // Stopping a player waits for its threads: do it off the UI thread.
        if let Some(p) = self.media.player.take() {
            std::thread::spawn(move || drop(p));
        }
        if let Some(s) = self.media.scrub.take() {
            std::thread::spawn(move || drop(s));
        }
        self.media.opening = None;
        self.media.proxy = None;
        self.media.proxy_stop.store(true, std::sync::atomic::Ordering::SeqCst); // an unfinished proxy is dropped
        self.media.scrub_size = None;
        self.media.scrub_asked = None;
        self.media.origin = PathBuf::new();
        self.media.path = PathBuf::new();
        self.media.mark_in = None;
        self.media.mark_out = None;
        kill_timer(self.hwnd, TIMER_MEDIA);
    }

    /// A wake-up from the player threads: take a finished open, new frames, new preview pictures, errors.
    pub fn media_pump(&mut self) {
        if let Some(rx) = &self.media.opening {
            if let Ok((src, res)) = rx.try_recv() {
                self.media.opening = None;
                match res {
                    Ok(p) if src == self.media.path => {
                        p.set_loop(self.settings.more.play_loop);
                        p.set_speed(self.anim_speed);
                        self.media.player = Some(p);
                        self.media_apply_volume();
                        if self.settings.more.autoplay {
                            if let Some(p) = &self.media.player {
                                p.play();
                            }
                        }
                        set_timer(self.hwnd, TIMER_MEDIA, TICK_MS);
                        invalidate(self.hwnd);
                    }
                    Ok(_) => {}
                    Err(e) => self.media_failed(e),
                }
            }
        }
        if let Some(rx) = &self.media.proxy {
            if let Ok((origin, res)) = rx.try_recv() {
                self.media.proxy = None;
                match res {
                    Ok(p) if origin == self.media.origin => {
                        self.toast("Playable copy ready");
                        self.media_open(p);
                    }
                    Ok(_) => {}
                    Err(e) => {
                        self.media.failed = Some(origin);
                        self.toast(nv_text::tf("toast.playable_copy_failed", &[&e]));
                    }
                }
            }
        }
        let Some(p) = &self.media.player else { return };
        if let Some(f) = p.take_frame() {
            if self.renderer.upload_video(self.media.id, f.width, f.height, &f.bgra).is_ok() {
                invalidate(self.hwnd);
            }
            self.media.last = Some(f);
        }
        if let Some(n) = p.take_notice() {
            self.toast(n);
        }
        let Some(p) = &self.media.player else { return };
        if let Some(e) = p.error() {
            self.media_failed(e);
        }
        if let Some(s) = &self.media.scrub {
            if let Some((_, f)) = s.take() {
                let mut rgba = f.bgra;
                for px in rgba.chunks_exact_mut(4) {
                    px.swap(0, 2);
                }
                let img = nv_codecs::Image::new(f.width, f.height, rgba);
                if self.renderer.upload_overlay(SCRUB_ID, &img).is_ok() {
                    self.media.scrub_size = Some((f.width, f.height));
                    invalidate(self.hwnd);
                }
            }
        }
    }

    /// `TIMER_MEDIA`: keep the position moving on screen while something plays and the bar is up.
    pub fn media_timer(&mut self) {
        match &self.media.player {
            Some(p) if p.is_playing() => {
                if self.controls_visible() {
                    invalidate(self.hwnd);
                }
            }
            Some(_) if self.controls_visible() => invalidate(self.hwnd),
            _ => {}
        }
    }

    pub fn media_controller(&self, id: u64) -> Option<Controller> {
        let p = self.media.player.as_ref()?;
        if self.media.id != id {
            return None;
        }
        let dur = p.info.duration_ms;
        let pos = p.position_ms();
        let (level, muted) = (self.settings.more.volume as f32 / 100.0, self.settings.more.muted);
        let frac = |ms: u64| if dur > 0 { Some((ms as f32 / dur as f32).clamp(0.0, 1.0)) } else { None };
        Some(Controller {
            kind: if p.info.has_video { MediaKind::Video } else { MediaKind::Audio },
            playing: p.is_playing(),
            progress: if dur > 0 { (pos as f32 / dur as f32).clamp(0.0, 1.0) } else { 0.0 },
            seekable: dur > 0,
            time: if dur > 0 { format!("{} / {}", fmt_time(pos), fmt_time(dur)) } else { fmt_time(pos) },
            speed: self.anim_speed,
            looping: self.settings.more.play_loop,
            pingpong: None,
            volume: p.info.has_audio.then_some((level, muted)),
            mark_in: self.media.mark_in.and_then(frac),
            mark_out: self.media.mark_out.and_then(frac),
        })
    }

    pub fn media_duration_ms(&self) -> u64 {
        self.media.player.as_ref().map(|p| p.info.duration_ms).unwrap_or(0)
    }

    pub fn media_toggle_play(&mut self) {
        if let Some(p) = &self.media.player {
            if p.is_playing() {
                p.pause();
            } else {
                p.play();
            }
        } else if self.media.opening.is_none() && self.media_current() {
            // Not open yet (autoplay is off, or it failed before): try again.
            self.media.failed = None;
            self.media_sync();
        }
    }

    pub fn media_seek_fraction(&mut self, frac: f32) {
        if let Some(p) = &self.media.player {
            p.seek((frac as f64 * p.info.duration_ms as f64) as u64);
        }
    }

    pub fn media_jump(&mut self, delta_ms: i64) {
        if let Some(p) = &self.media.player {
            let to = (p.position_ms() as i64 + delta_ms).clamp(0, p.info.duration_ms as i64);
            p.seek(to as u64);
        }
    }

    /// One frame forward / back (`,` and `.`, the two buttons of the bar). A video steps exactly; an animation or a sequence
    /// takes one picture; a sound has no frames.
    pub fn frame_step(&mut self, forward: bool) {
        if self.spine_active() {
            self.spine_frame_step(forward);
            invalidate(self.hwnd);
            return;
        }
        if self.l2d_active() {
            self.l2d_frame_step(forward);
            invalidate(self.hwnd);
            return;
        }
        if let Some(p) = &self.media.player {
            p.step_frame(forward);
            invalidate(self.hwnd);
        } else if self.controller().is_some() {
            self.step_frame(if forward { 1 } else { -1 });
        }
    }

    pub fn media_apply_speed(&self) {
        if let Some(p) = &self.media.player {
            p.set_speed(self.anim_speed);
        }
    }

    pub fn media_apply_loop(&self) {
        if let Some(p) = &self.media.player {
            p.set_loop(self.settings.more.play_loop);
        }
    }

    pub fn media_apply_volume(&self) {
        if let Some(p) = &self.media.player {
            p.set_volume(if self.settings.more.muted { 0.0 } else { self.settings.more.volume as f32 / 100.0 });
        }
    }

    /// The pointer is over the seek track at time `ms`: ask for the picture of that spot (a video only).
    pub fn media_request_preview(&mut self, ms: u64) {
        let Some(p) = &self.media.player else { return };
        if !p.info.has_video {
            return;
        }
        if self.media.scrub.is_none() || self.media.scrub_for != self.media.path {
            self.media.scrub = Some(Scrubber::open(&self.media.path, self.wake.clone()));
            self.media.scrub_for = self.media.path.clone();
            self.media.scrub_size = None;
            self.media.scrub_asked = None;
        }
        // About 10 asks a second is plenty: the answer is a key frame anyway.
        let slot = ms / 100;
        if self.media.scrub_asked != Some(slot) {
            self.media.scrub_asked = Some(slot);
            if let Some(s) = &self.media.scrub {
                s.request(ms);
            }
        }
    }

    pub fn media_preview_size(&self) -> Option<(u32, u32)> {
        self.media.scrub_size
    }

    pub fn media_draw_preview(&mut self, r: [f32; 4]) {
        self.hud.used.insert(SCRUB_ID);
        let _ = self.renderer.draw_overlay(SCRUB_ID, r[0], r[1], [1.0; 4]);
    }

    /// Shift+Left / Shift+Right: five seconds back / forward.
    pub fn media_nudge(&mut self, forward: bool) -> bool {
        if self.media.player.is_none() {
            return false;
        }
        self.media_jump(if forward { 5000 } else { -5000 });
        invalidate(self.hwnd);
        true
    }

    // ---- trim marks and "Save trim" -------------------------------------------------------------------------------------

    pub fn media_mark_in(&mut self) {
        let Some(p) = &self.media.player else { return self.toast("Nothing to mark here") };
        self.media.mark_in = Some(p.position_ms());
        self.toast(nv_text::tf("trim.range_start", &[&fmt_time(p.position_ms())]));
        invalidate(self.hwnd);
    }

    pub fn media_mark_out(&mut self) {
        let Some(p) = &self.media.player else { return self.toast("Nothing to mark here") };
        self.media.mark_out = Some(p.position_ms());
        self.toast(nv_text::tf("trim.range_end", &[&fmt_time(p.position_ms())]));
        invalidate(self.hwnd);
    }

    /// The marked range, or the whole clip when nothing was marked. Err says what is wrong.
    pub fn media_range(&self) -> Result<(u64, u64), String> {
        let Some(p) = &self.media.player else { return Err("Nothing is playing".into()) };
        let dur = p.info.duration_ms;
        let range = match (self.media.mark_in, self.media.mark_out) {
            (None, None) => (0, dur),
            (Some(a), None) => (a, dur),
            (None, Some(b)) => (0, b),
            (Some(a), Some(b)) => (a, b),
        };
        if range.1 <= range.0 {
            return Err("The end of the marked range must come after its start".into());
        }
        Ok(range)
    }

    /// Save the marked range as a new MP4 next to the source (re-encoded, never stream-copied).
    pub fn save_trim(&mut self) {
        let Some(p) = &self.media.player else { return self.toast("Open a video or a sound first") };
        if self.media.mark_in.is_none() || self.media.mark_out.is_none() {
            return self.toast("Mark the start and the end of the range first (Shift+Home / Shift+End)");
        }
        let (start, end) = match self.media_range() {
            Ok(r) => r,
            Err(e) => return self.toast(e),
        };
        let src = self.media.origin.clone();
        if !src.is_file() {
            return self.toast("The file is not there any more");
        }
        let dir = src.parent().map(Path::to_path_buf).unwrap_or_default();
        let stem = src.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "clip".into());
        let dest = nv_core::fileops::unique_path(&dir, std::ffi::OsStr::new(&format!("{stem}_trim.mp4")));
        p.pause();
        invalidate(self.hwnd);
        let dest2 = dest.clone();
        let name = src.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let result = nv_win::progress::run("Saving the trim", &name, move |cancel, report| {
            nv_media::trim(&src, start, end, &dest2, cancel, &mut |f| report.set((f * 1000.0) as usize, 1000))
        });
        if let Some(r) = result {
            match r {
                Ok(info) => {
                    let name = dest.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    self.toast(nv_text::tf("trim.saved", &[&name, &fmt_time(info.duration_ms)]));
                }
                Err(e) if e == "cancelled" => self.toast("Trim cancelled"),
                Err(e) => self.toast(nv_text::tf("trim.save_failed", &[&e])),
            }
        }
    }
}

impl App {
    /// Open a player on `path` (the file itself, or its playable copy) on a worker thread.
    fn media_open(&mut self, path: PathBuf) {
        self.media.path = path.clone();
        let (tx, rx) = mpsc::channel();
        self.media.opening = Some(rx);
        let wake = self.wake.clone();
        std::thread::spawn(move || {
            let r = Player::open(&path, wake.clone());
            let _ = tx.send((path, r));
            wake();
        });
    }

    /// The player could not be opened or stopped with an error: for video Windows has no decoder for, ffmpeg (when it is
    /// there) makes a playable copy in the background and that is played instead; otherwise the message is shown.
    fn media_failed(&mut self, error: String) {
        let origin = self.media.origin.clone();
        let no_decoder = error.contains("no decoder") || error.contains("no suitable") || error.contains("can't be played") || nv_codecs::media::needs_helper_path(&origin);
        let already_proxy = self.media.path != origin;
        if let Some(p) = self.media.player.take() {
            std::thread::spawn(move || drop(p));
        }
        self.media.opening = None;
        if no_decoder && !already_proxy && nv_core::ffmpeg::find().is_some() && self.media.proxy.is_none() {
            let dest = nv_core::ffmpeg::proxy_path(&origin);
            if dest.is_file() {
                self.media_open(dest);
                return;
            }
            self.toast("Windows can't play this video: ffmpeg is making a playable copy (kept in a cache)…");
            let (tx, rx) = mpsc::channel();
            self.media.proxy = Some(rx);
            self.media.proxy_stop.store(false, std::sync::atomic::Ordering::SeqCst);
            let (stop, wake) = (self.media.proxy_stop.clone(), self.wake.clone());
            std::thread::spawn(move || {
                let r = nv_core::ffmpeg::make_proxy(&origin, &dest, &|| !stop.load(std::sync::atomic::Ordering::SeqCst)).map(|_| dest.clone());
                let _ = tx.send((origin, r));
                wake();
            });
            return;
        }
        self.media.failed = Some(origin);
        if no_decoder && nv_core::ffmpeg::find().is_none() {
            self.toast("Windows can't play this video. Install the ffmpeg add-on (Settings > Archives & tools > Install ffmpeg), then open it again.");
        } else {
            self.toast(error);
        }
    }
}
