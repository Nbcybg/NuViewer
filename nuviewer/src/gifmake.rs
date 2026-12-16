//! An animated GIF of the marked range of a video (or of the whole clip when nothing is marked). The frames come from the
//! same `VideoReader` the player uses, are resized with the editor's resampler, and are written by the existing GIF encoder
//! in `nv-editor`; no ffmpeg is needed.

use super::*;
use nv_editor::gifenc::{self, Frame};
use nv_editor::resample::{self, Algo};
use nv_editor::Pixels;
use nv_media::{Read, VideoReader};
use nv_win::ui::{Form, ID_CANCEL, ID_OK};
use std::sync::atomic::{AtomicBool, Ordering};

/// More than this many seconds of video is refused: a GIF that long is enormous and takes minutes to encode.
pub const MAX_MS: u64 = 60_000;

#[derive(Clone, Copy, Debug)]
pub struct GifOptions {
    pub fps: u32,
    /// Longest side of the frames (240, 360 or 480), so even a portrait clip stays small.
    pub width: u32,
    pub dither: bool,
}

impl Default for GifOptions {
    fn default() -> GifOptions {
        GifOptions { fps: 15, width: 480, dither: false }
    }
}

/// Decode `start_ms..end_ms` and keep one frame every `1000/fps` ms, resized to `width` on the long side.
pub fn collect_frames(path: &Path, start_ms: u64, end_ms: u64, opts: &GifOptions, cancel: &AtomicBool, progress: &mut dyn FnMut(f64)) -> Result<Vec<Frame>, String> {
    if end_ms <= start_ms {
        return Err("The end of the range must come after its start".into());
    }
    if end_ms - start_ms > MAX_MS {
        return Err(format!("A GIF can cover at most {} seconds; mark a shorter range", MAX_MS / 1000));
    }
    if cancel.load(Ordering::Relaxed) {
        return Err("cancelled".into());
    }
    let fps = opts.fps.clamp(1, 60);
    let delay = (1000.0 / fps as f64).round() as u32;
    let interval = 1000.0 / fps as f64;
    let vr = VideoReader::open(path)?;
    vr.seek(start_ms);
    let mut frames = Vec::new();
    let mut next_at = start_ms as f64;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err("cancelled".into());
        }
        match vr.read() {
            Read::Item(f) if f.ms + 1 < start_ms => continue,
            Read::Item(f) if f.ms >= end_ms => break,
            Read::Item(f) => {
                if (f.ms as f64) + 1.0 >= next_at {
                    let w = f.width.max(1);
                    let h = f.height.max(1);
                    let bgra = Pixels::new(w, h, f.bgra.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0], 255]).collect());
                    let small = resample::to_long_side(&bgra, opts.width.clamp(16, 480), Algo::Lanczos);
                    frames.push(Frame { pixels: small, delay_ms: delay.max(20) });
                    next_at += interval;
                    while next_at <= f.ms as f64 + 1.0 {
                        next_at += interval;
                    }
                    progress(((f.ms.saturating_sub(start_ms)) as f64 / (end_ms - start_ms) as f64).clamp(0.0, 1.0));
                }
            }
            Read::End => break,
            Read::Error(e) => return Err(e),
        }
    }
    if frames.is_empty() {
        return Err("No video frames could be read from this range".into());
    }
    progress(1.0);
    Ok(frames)
}

/// Decode, encode and write atomically. On cancellation / error no file is left behind.
pub fn save_gif(path: &Path, start_ms: u64, end_ms: u64, opts: &GifOptions, dest: &Path, cancel: &AtomicBool, progress: &mut dyn FnMut(f64)) -> Result<usize, String> {
    let frames = collect_frames(path, start_ms, end_ms, opts, cancel, progress)?;
    let bytes = gifenc::encode(&frames, opts.dither)?;
    nv_editor::save::write_atomic(dest, &bytes).map_err(|e| e.to_string())?;
    Ok(frames.len())
}

const FPS: u16 = 20;
const WIDTH: u16 = 21;
const DITHER: u16 = 22;

impl App {
    /// "Save GIF…": the marked range, or the whole clip, as an animated GIF next to it.
    pub fn save_gif(&mut self) {
        if !self.media.player.as_ref().is_some_and(|p| p.info.has_video) {
            return self.toast("A GIF needs a video on screen");
        }
        let (start, end) = match self.media_range() {
            Ok(r) => r,
            Err(e) => return self.toast(e),
        };
        if end - start > MAX_MS {
            return self.toast(nv_text::tf("gif.too_long", &[&(MAX_MS / 1000)]));
        }
        let form = match Form::new("Save GIF", 440, 260) {
            Ok(f) => f,
            Err(e) => return self.toast(e),
        };
        form.begin_page(0);
        form.label(16, 14, 408, 20, &nv_text::tf("gif.range", &[&controls::fmt_time(start), &controls::fmt_time(end), &controls::fmt_time(end - start)]));
        form.group(16, 42, 408, 150, "GIF");
        form.label(28, 66, 120, 20, "Frames per second:");
        form.combo(FPS, 152, 63, 120, 100, &["10", "15", "25"], 1);
        form.label(28, 98, 120, 20, "Width (long side):");
        form.combo(WIDTH, 152, 95, 120, 100, &["240", "360", "480"], 2);
        form.check(DITHER, 28, 126, 300, 22, "Dither (more colours, a little larger)", false);
        form.hint(16, 154, 408, "The GIF repeats for ever. A silent loop of this range; the source is not changed.");
        form.button(ID_OK, 230, 218, 86, 28, "Save GIF", true);
        form.button(ID_CANCEL, 326, 218, 86, 28, "Cancel", false);
        let mut opts = GifOptions::default();
        let mut go = false;
        form.run(&mut |f, id| match id {
            ID_OK => {
                opts = GifOptions {
                    fps: match f.combo_index(FPS) {
                        0 => 10,
                        2 => 25,
                        _ => 15,
                    },
                    width: match f.combo_index(WIDTH) {
                        0 => 240,
                        1 => 360,
                        _ => 480,
                    },
                    dither: f.is_checked(DITHER),
                };
                go = true;
                true
            }
            ID_CANCEL => true,
            _ => false,
        });
        if !go {
            return;
        }
        let src = self.media.origin.clone();
        if !src.is_file() {
            return self.toast("The file is not there any more");
        }
        let dir = src.parent().map(Path::to_path_buf).unwrap_or_default();
        let stem = src.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "clip".into());
        let dest = nv_core::fileops::unique_path(&dir, std::ffi::OsStr::new(&format!("{stem}_anim.gif")));
        if let Some(p) = &self.media.player {
            p.pause();
        }
        invalidate(self.hwnd);
        let dest2 = dest.clone();
        let name = src.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let result = nv_win::progress::run("Saving the GIF", &name, move |cancel, report| {
            save_gif(&src, start, end, &opts, &dest2, cancel, &mut |f| report.set((f * 1000.0) as usize, 1000))
        });
        if let Some(r) = result {
            match r {
                Ok(n) => {
                    let size = std::fs::metadata(&dest).map(|m| crate::hud::fmt_bytes(m.len())).unwrap_or_default();
                    let name = dest.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    self.toast(nv_text::tf("gif.saved", &[&name, &n, &size]));
                }
                Err(e) if e == "cancelled" => self.toast("GIF cancelled"),
                Err(e) => self.toast(nv_text::tf("gif.save_failed", &[&e])),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn temp_dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("nv_gif_{tag}_{}_{}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn make_clip(path: &Path) -> bool {
        let (w, h) = (320u32, 180u32);
        let mut writer = match nv_media::Mp4Writer::open(path, w, h, 20.0, nv_media::default_bitrate(w, h), false) {
            Ok(w) => w,
            Err(e) => {
                eprintln!("H.264 encoder unavailable, skipping: {e}");
                return false;
            }
        };
        for i in 0..40u64 {
            let v = (i * 5) as u8;
            let bgra: Vec<u8> = (0..w as usize * h as usize).flat_map(|_| [v, v, v, 255]).collect();
            writer.push_video(i * 50, &bgra).unwrap();
        }
        writer.finish().unwrap();
        true
    }

    #[test]
    fn frames_are_sampled_evenly_and_fit_the_width() {
        let dir = temp_dir("sample");
        let src = dir.join("clip.mp4");
        if !make_clip(&src) {
            return;
        }
        let cancel = AtomicBool::new(false);
        let frames = collect_frames(&src, 0, 2000, &GifOptions { fps: 10, width: 240, dither: false }, &cancel, &mut |_| {}).unwrap();
        assert!((18..=22).contains(&frames.len()), "{} frames", frames.len());
        assert!(frames.iter().all(|f| f.delay_ms == 100), "delays: {:?}", frames.iter().map(|f| f.delay_ms).collect::<Vec<_>>());
        assert!(frames.iter().all(|f| f.pixels.w.max(f.pixels.h) <= 240), "sizes: {:?}", frames.iter().map(|f| (f.pixels.w, f.pixels.h)).collect::<std::collections::HashSet<_>>());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_range_over_a_minute_is_refused_before_any_decoding() {
        let cancel = AtomicBool::new(false);
        let e = collect_frames(Path::new("missing.mp4"), 0, MAX_MS + 1, &GifOptions::default(), &cancel, &mut |_| {}).err().unwrap();
        assert!(e.contains("60 seconds"), "{e}");
        let e = collect_frames(Path::new("missing.mp4"), 5000, 5000, &GifOptions::default(), &cancel, &mut |_| {}).err().unwrap();
        assert!(e.contains("after"), "{e}");
    }
}
