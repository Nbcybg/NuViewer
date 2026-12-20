//! Making a slideshow MP4 (or WebM through a user-installed ffmpeg) from the selected pictures, the sibling of "Make a PDF".
//! Every picture is letterboxed on one common even-size canvas, held for the chosen time, and joined with an optional
//! cross-fade that overlaps the previous picture's tail. The frames are written through the one Media Foundation writer in
//! `nv-media`, so there is no second video pipeline.

use crate::app::{App, JobResult};
use crate::tools::is_picture;
use nv_core::fileops;
use nv_editor::resample::{self, Algo};
use nv_editor::Pixels;
use nv_win::ui::{Form, ID_CANCEL, ID_OK};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

const FPS: f32 = 25.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Res {
    P720,
    P1080,
    Long1280,
}

impl Res {
    pub const ALL: [Res; 3] = [Res::P720, Res::P1080, Res::Long1280];

    pub fn label(self) -> &'static str {
        match self {
            Res::P720 => "720p (1280 x 720)",
            Res::P1080 => "1080p (1920 x 1080)",
            Res::Long1280 => "Long edge 1280 (1280 x 720)",
        }
    }

    /// The common canvas, always even (H.264 needs even sides).
    pub fn canvas(self) -> (u32, u32) {
        match self {
            Res::P720 | Res::Long1280 => (1280, 720),
            Res::P1080 => (1920, 1080),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Format {
    Mp4,
    Webm,
}

#[derive(Clone, Debug)]
pub struct Options {
    /// How long each picture is on screen, in seconds.
    pub seconds: f32,
    /// How long the cross-fade lasts, in ms (0 = a cut). It overlaps the previous picture's tail.
    pub fade_ms: u32,
    pub res: Res,
    pub label: bool,
    pub format: Format,
}

impl Default for Options {
    fn default() -> Options {
        Options { seconds: 3.0, fade_ms: 300, res: Res::P1080, label: false, format: Format::Mp4 }
    }
}

#[derive(Clone, Debug)]
pub struct SlideInfo {
    pub duration_ms: u64,
    pub frames: usize,
    pub width: u32,
    pub height: u32,
}

/// Where a picture goes on the canvas: centred, aspect kept, never enlarged past the canvas.
pub fn fit_rect(sw: u32, sh: u32, cw: u32, ch: u32) -> (u32, u32, u32, u32) {
    if sw == 0 || sh == 0 || cw == 0 || ch == 0 {
        return (0, 0, 0, 0);
    }
    let k = (cw as f64 / sw as f64).min(ch as f64 / sh as f64);
    let w = ((sw as f64 * k).round() as u32).clamp(1, cw);
    let h = ((sh as f64 * k).round() as u32).clamp(1, ch);
    ((cw - w) / 2, (ch - h) / 2, w, h)
}

/// Put `src` on a `cw` x `ch` black canvas, aspect kept.
pub fn letterbox(src: &Pixels, cw: u32, ch: u32) -> Pixels {
    let mut out = vec![0u8; cw as usize * ch as usize * 4];
    for px in out.chunks_exact_mut(4) {
        px[3] = 255;
    }
    if src.w == 0 || src.h == 0 {
        return Pixels::new(cw, ch, out);
    }
    let (x, y, w, h) = fit_rect(src.w, src.h, cw, ch);
    let fitted = if (src.w, src.h) == (w, h) { src.clone() } else { resample::resize(src, w, h, Algo::Lanczos) };
    for row in 0..h as usize {
        let s = row * w as usize * 4;
        let d = ((y as usize + row) * cw as usize + x as usize) * 4;
        out[d..d + w as usize * 4].copy_from_slice(&fitted.rgba[s..s + w as usize * 4]);
    }
    Pixels::new(cw, ch, out)
}

/// Linear blend `a * (1 - t) + b * t`; the two must have the same size.
pub fn blend(a: &Pixels, b: &Pixels, t: f32) -> Pixels {
    let t = t.clamp(0.0, 1.0);
    let mut out = Vec::with_capacity(a.rgba.len());
    for (pa, pb) in a.rgba.chunks_exact(4).zip(b.rgba.chunks_exact(4)) {
        for c in 0..4 {
            out.push((pa[c] as f32 * (1.0 - t) + pb[c] as f32 * t).round().clamp(0.0, 255.0) as u8);
        }
    }
    Pixels::new(a.w, a.h, out)
}

/// Total length when every fade overlaps the previous picture's tail: `n*s - (n-1)*fade`.
pub fn total_ms(pictures: usize, seconds: f32, fade_ms: u32) -> u64 {
    if pictures == 0 {
        return 0;
    }
    let s = (seconds.max(0.1) * 1000.0) as f64;
    let f = fade_ms.min((s * 0.9) as u32) as f64;
    (pictures as f64 * s - (pictures.saturating_sub(1)) as f64 * f).round().max(1.0) as u64
}

/// The picture shown at `t` and, when it is fading in, the previous one and the mix (0 = old, 1 = new).
pub fn sample(t_ms: f64, pictures: usize, seconds: f32, fade_ms: u32) -> (usize, Option<(usize, f32)>) {
    if pictures == 0 {
        return (0, None);
    }
    let s = (seconds.max(0.1) * 1000.0) as f64;
    let f = fade_ms.min((s * 0.9) as u32) as f64;
    let step = (s - f).max(1.0);
    let i = ((t_ms / step).floor() as usize).min(pictures - 1);
    if i > 0 && f > 0.0 && t_ms < i as f64 * step + f {
        let alpha = ((t_ms - i as f64 * step) / f).clamp(0.0, 1.0) as f32;
        (i, Some((i - 1, alpha)))
    } else {
        (i, None)
    }
}

/// Draw `text` in the lower-left corner (white letters with a dark plate), clipped to the canvas.
fn overlay_label(canvas: &mut Pixels, text: &str) {
    let px = (canvas.h / 22).clamp(14, 42) as i32;
    let bmp = nv_win::text::render_lines(&[text.to_string()], px, 4);
    let (bw, bh) = (bmp.width as i64, bmp.height as i64);
    let (cw, ch) = (canvas.w as i64, canvas.h as i64);
    let x0 = 16i64;
    let y0 = (ch - bh - 16).max(0);
    // A soft dark plate so the white text reads over a bright picture too.
    for y in 0..bh {
        for x in 0..bw {
            let (dx, dy) = (x0 + x, y0 + y);
            if dx < 0 || dy < 0 || dx >= cw || dy >= ch {
                continue;
            }
            let a = bmp.rgba[((y * bw + x) * 4 + 3) as usize] as u32;
            let i = ((dy * cw + dx) * 4) as usize;
            let plate = 70 * a / 255;
            for c in 0..3 {
                canvas.rgba[i + c] = (canvas.rgba[i + c] as u32 * (255 - plate) / 255) as u8;
            }
        }
    }
    for y in 0..bh {
        for x in 0..bw {
            let (dx, dy) = (x0 + x, y0 + y);
            if dx < 0 || dy < 0 || dx >= cw || dy >= ch {
                continue;
            }
            let a = bmp.rgba[((y * bw + x) * 4 + 3) as usize] as u32;
            if a == 0 {
                continue;
            }
            let i = ((dy * cw + dx) * 4) as usize;
            for c in 0..3 {
                canvas.rgba[i + c] = (canvas.rgba[i + c] as u32 * (255 - a) / 255 + 255 * a / 255) as u8;
            }
        }
    }
}

struct Cache {
    slots: [Option<(usize, Pixels)>; 2],
    canvas: (u32, u32),
    label: bool,
}

impl Cache {
    fn new(canvas: (u32, u32), label: bool) -> Cache {
        Cache { slots: [None, None], canvas, label }
    }

    fn get(&mut self, index: usize, sources: &[PathBuf]) -> Result<&Pixels, String> {
        if self.slots.iter().any(|s| s.as_ref().is_some_and(|(i, _)| *i == index)) {
            // Already there (the borrow checker needs the explicit lookup below).
        } else {
            let path = sources.get(index).ok_or_else(|| format!("picture {index} is missing"))?;
            let img = nv_codecs::decode_file_first_frame(path)?.finish_for_cpu();
            let mut px = Pixels::new(img.width, img.height, img.rgba);
            if self.label {
                let name = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                overlay_label(&mut px, &name);
            }
            let px = letterbox(&px, self.canvas.0, self.canvas.1);
            // Replace the slot that does not hold the picture we are about to show.
            let slot = self.slots.iter().position(|s| s.is_none()).unwrap_or(0);
            self.slots[slot] = Some((index, px));
        }
        Ok(self.slots.iter().find_map(|s| s.as_ref().filter(|(i, _)| *i == index).map(|(_, p)| p)).expect("just ensured"))
    }
}

fn rgba_to_bgra(mut p: Pixels) -> Vec<u8> {
    for px in p.rgba.chunks_exact_mut(4) {
        px.swap(0, 2);
    }
    p.rgba
}

/// Write the slideshow. `progress(done, total)` returns false to stop; a half-made file is removed.
pub fn make(dest: &Path, sources: &[PathBuf], opts: &Options, progress: &mut dyn FnMut(usize, usize) -> bool) -> Result<SlideInfo, String> {
    if sources.is_empty() {
        return Err("No pictures to put in a slideshow".into());
    }
    let (cw, ch) = opts.res.canvas();
    let total = total_ms(sources.len(), opts.seconds, opts.fade_ms);
    let frames = ((total as f64 * FPS as f64 / 1000.0).round() as usize).max(1);
    let mut cache = Cache::new((cw, ch), opts.label);
    let frame_pixels = |cache: &mut Cache, n: usize| -> Result<Pixels, String> {
        let t = n as f64 * 1000.0 / FPS as f64;
        let (i, fade) = sample(t, sources.len(), opts.seconds, opts.fade_ms);
        let cur = cache.get(i, sources)?.clone();
        match fade {
            Some((prev, alpha)) => {
                let old = cache.get(prev, sources)?.clone();
                Ok(blend(&old, &cur, alpha))
            }
            None => Ok(cur),
        }
    };
    let result = (|| -> Result<SlideInfo, String> {
        match opts.format {
            Format::Mp4 => {
                let mut writer = nv_media::Mp4Writer::open(dest, cw, ch, FPS, nv_media::default_bitrate(cw, ch), false)?;
                for n in 0..frames {
                    if !progress(n, frames) {
                        return Err("cancelled".into());
                    }
                    let px = frame_pixels(&mut cache, n)?;
                    writer.push_video((n as f64 * 1000.0 / FPS as f64).round() as u64, &rgba_to_bgra(px))?;
                }
                writer.finish()?;
            }
            Format::Webm => {
                let stop = AtomicBool::new(false);
                let mut frame = |n: usize| -> Vec<u8> {
                    if !progress(n, frames) {
                        stop.store(true, Ordering::Relaxed);
                    }
                    frame_pixels(&mut cache, n).map(|p| p.rgba).unwrap_or_default()
                };
                nv_core::ffmpeg::encode_webm_alpha(dest, cw as usize, ch as usize, FPS, frames, &stop, &mut frame)?;
                if stop.load(Ordering::Relaxed) {
                    return Err("cancelled".into());
                }
            }
        }
        if !progress(frames, frames) {
            return Err("cancelled".into());
        }
        let p = nv_media::probe(dest)?;
        Ok(SlideInfo { duration_ms: if p.duration_ms > 0 { p.duration_ms } else { total }, frames, width: cw, height: ch })
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(dest);
    }
    result
}

// ---- the dialog and the job -------------------------------------------------------------------------------------------

const SECONDS: u16 = 10;
const FADE: u16 = 11;
const RES: u16 = 12;
const LABEL: u16 = 13;
const FORMAT: u16 = 14;

impl App {
    /// "Make a slideshow": the selected pictures (or the whole folder), with a dialog for timing, size and format.
    pub fn make_slideshow(&mut self) {
        let picked = if self.sel.count(&self.listing) > 0 { self.picked_paths() } else { Vec::new() };
        let mut sources: Vec<PathBuf> = Vec::new();
        let mut label = self.listing.dir.clone();
        if picked.is_empty() {
            match &self.listing.collection {
                Some(c) => sources.extend(c.data.paths().iter().filter(|p| crate::tools::is_picture(p)).cloned()),
                // A search gathers pictures from many folders: its hits are what a slideshow of them means.
                None if self.listing.is_search() => sources.extend(self.listing.iter().filter(|e| !e.is_dir() && crate::tools::is_picture(&e.path)).map(|e| e.path.clone())),
                None => sources.extend(crate::tools::pictures_in(&self.listing.dir)),
            }
        } else {
            label = picked[0].clone();
            for p in &picked {
                if p.is_dir() {
                    sources.extend(crate::tools::pictures_in(p));
                } else if is_picture(p) {
                    sources.push(p.clone());
                }
            }
        }
        if sources.is_empty() {
            return self.toast("No pictures to put in a slideshow here");
        }
        let ffmpeg = nv_core::ffmpeg::find();
        let formats: &[&str] = if ffmpeg.is_some() { &["MP4", "WebM (needs ffmpeg)"] } else { &["MP4"] };
        let form = match Form::new("Make a slideshow", 460, 360) {
            Ok(f) => f,
            Err(e) => return self.toast(e),
        };
        form.begin_page(0);
        form.label(16, 14, 428, 20, &nv_text::tf("dialog.pictures_n", &[&sources.len()]));
        form.group(16, 40, 428, 94, "Timing");
        form.label(28, 66, 210, 20, "Seconds per picture (0.5 to 10):");
        form.slider(SECONDS, 250, 64, 180, 24, 5, 100, 30);
        form.label(28, 96, 210, 20, "Cross-fade (ms):");
        form.slider(FADE, 250, 94, 180, 24, 0, 1000, 300);
        form.group(16, 142, 428, 80, "Picture");
        form.label(28, 166, 100, 20, "Resolution:");
        form.combo(RES, 132, 163, 296, 120, &Res::ALL.map(|r| r.label()), 1);
        form.check(LABEL, 28, 192, 380, 22, "File name in the corner", false);
        form.group(16, 230, 428, 72, "Format");
        form.label(28, 254, 100, 20, "File:");
        form.combo(FORMAT, 132, 251, 296, 100, formats, 0);
        form.hint(16, 304, 428, if ffmpeg.is_some() { "WebM is written by your own ffmpeg; MP4 needs nothing extra." } else { "WebM needs ffmpeg (Settings > Archives & tools says where to get it)." });
        form.button(ID_OK, 250, 324, 86, 28, "Make", true);
        form.button(ID_CANCEL, 346, 324, 86, 28, "Cancel", false);

        let (mut opts, mut format_index) = (Options::default(), 0usize);
        let mut go = false;
        form.run(&mut |f, id| match id {
            ID_OK => {
                let secs = f.slider_value(SECONDS).clamp(5, 100) as f32 / 10.0;
                let fade = f.slider_value(FADE).clamp(0, 1000) as u32;
                opts = Options {
                    seconds: secs,
                    fade_ms: fade,
                    res: Res::ALL.get(f.combo_index(RES)).copied().unwrap_or(Res::P1080),
                    label: f.is_checked(LABEL),
                    format: if f.combo_index(FORMAT) == 1 { Format::Webm } else { Format::Mp4 },
                };
                format_index = f.combo_index(FORMAT);
                go = true;
                true
            }
            ID_CANCEL => true,
            _ => false,
        });
        if !go {
            return;
        }
        if format_index == 1 && ffmpeg.is_none() {
            return self.toast("WebM needs the ffmpeg add-on, which is not installed");
        }
        let dir = self.real_dir().unwrap_or_else(|| self.listing.dir.clone());
        let stem = label.file_stem().or_else(|| label.file_name()).map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "Pictures".into());
        let ext = if opts.format == Format::Webm { "webm" } else { "mp4" };
        let dest = fileops::unique_path(&dir, std::ffi::OsStr::new(&format!("{stem}_slideshow.{ext}")));
        let dest2 = dest.clone();
        self.spawn_job("Making slideshow", move |progress, _cancel| {
            let total = sources.len();
            let mut last = 0;
            let r = make(&dest2, &sources, &opts, &mut |done, frames| {
                // The job's line follows the picture being shown, not every frame.
                if frames > 0 {
                    let picture = (done * total / frames.max(1)).min(total.saturating_sub(1));
                    if picture != last || done + 1 == frames {
                        last = picture;
                        return progress(format!("{} / {total} pictures", picture + 1));
                    }
                }
                true
            });
            match r {
                Ok(info) => {
                    let size = std::fs::metadata(&dest2).map(|m| crate::draw::fmt_bytes(m.len())).unwrap_or_default();
                    let secs = info.duration_ms as f64 / 1000.0;
                    JobResult { message: format!("Created {} — {} pictures at {}x{}, {secs:.1} s, {size}", dest2.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), info.frames, info.width, info.height), refresh: true, select: vec![dest2.clone()] }
                }
                Err(e) if e == "cancelled" => JobResult { message: "Slideshow cancelled".into(), refresh: true, select: Vec::new() },
                Err(e) => JobResult { message: format!("Couldn't make the slideshow: {e}"), refresh: true, select: Vec::new() },
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("nv_slideshow_{tag}_{}_{}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn solid(w: u32, h: u32, rgba: [u8; 4]) -> Pixels {
        Pixels::new(w, h, (0..w * h).flat_map(|_| rgba).collect())
    }

    fn write_png(path: &Path, w: u32, h: u32, rgba: [u8; 4]) {
        let bytes = nv_editor::save::encode(&solid(w, h, rgba), nv_editor::save::Format::Png, None).unwrap();
        std::fs::write(path, bytes).unwrap();
    }

    #[test]
    fn the_canvas_is_even_and_the_aspect_is_kept() {
        for r in Res::ALL {
            let (w, h) = r.canvas();
            assert_eq!(w % 2, 0, "{r:?}");
            assert_eq!(h % 2, 0, "{r:?}");
        }
        let (x, y, w, h) = fit_rect(400, 300, 1280, 720);
        assert_eq!((x, y, w, h), (160, 0, 960, 720), "a 4:3 picture on a 16:9 canvas gets side bars");
        assert!((w as f32 / h as f32 - 4.0 / 3.0).abs() < 0.01);
        let (_, _, w, h) = fit_rect(16, 9, 1920, 1080);
        assert_eq!((w, h), (1920, 1080));
        let (_, _, w, h) = fit_rect(100, 400, 1280, 720);
        assert!(h == 720 && w < 200, "a tall picture is letterboxed by height: {w}x{h}");
    }

    #[test]
    fn a_cross_fade_at_the_halfway_point_is_an_even_mix() {
        let a = solid(2, 1, [0, 0, 0, 255]);
        let b = solid(2, 1, [200, 100, 20, 255]);
        let m = blend(&a, &b, 0.5);
        assert_eq!(&m.rgba[..4], &[100, 50, 10, 255]);
        assert_eq!(&blend(&a, &b, 0.0).rgba[..4], &[0, 0, 0, 255]);
        assert_eq!(&blend(&a, &b, 1.0).rgba[..4], &[200, 100, 20, 255]);
    }

    #[test]
    fn fades_overlap_the_previous_tail_and_the_last_picture_holds() {
        // 3 x 1 s with 300 ms fades: 3 s - 2 * 0.3 s.
        assert_eq!(total_ms(3, 1.0, 300), 2400);
        assert_eq!(total_ms(1, 1.0, 300), 1000);
        let (i, fade) = sample(0.0, 3, 1.0, 300);
        assert_eq!((i, fade), (0, None));
        // 700 ms = the first moment the second picture is mixed in, at alpha 0.
        let (i, fade) = sample(700.0, 3, 1.0, 300);
        assert_eq!(i, 1);
        assert_eq!(fade.map(|f| f.0), Some(0));
        assert!(fade.unwrap().1.abs() < 1e-6);
        // 850 ms = half way through that fade.
        let (_, fade) = sample(850.0, 3, 1.0, 300);
        assert!((fade.unwrap().1 - 0.5).abs() < 1e-6);
        // The last picture is still shown at the very end.
        let (i, _) = sample(2399.0, 3, 1.0, 300);
        assert_eq!(i, 2);
    }

    #[test]
    fn a_slideshow_of_three_pictures_has_the_expected_length() {
        let dir = temp_dir("e2e");
        let p = |n: &str, c: [u8; 4]| {
            let path = dir.join(n);
            write_png(&path, 64, 48, c);
            path
        };
        let sources = vec![p("a.png", [220, 20, 20, 255]), p("b.png", [20, 220, 20, 255]), p("c.png", [20, 20, 220, 255])];
        let out = dir.join("cut.mp4");
        let opts = Options { seconds: 1.0, fade_ms: 0, res: Res::P720, label: false, format: Format::Mp4 };
        let info = match make(&out, &sources, &opts, &mut |_, _| true) {
            Ok(i) => i,
            Err(e) => {
                eprintln!("H.264 encoder unavailable, skipping: {e}");
                return;
            }
        };
        assert_eq!(info.frames, 75);
        let p = nv_media::probe(&out).unwrap();
        assert!((2850..=3150).contains(&p.duration_ms), "duration {} ms", p.duration_ms);
        assert_eq!((p.width, p.height), (1280, 720));

        let out = dir.join("fade.mp4");
        let opts = Options { seconds: 1.0, fade_ms: 300, res: Res::P720, label: false, format: Format::Mp4 };
        let info = make(&out, &sources, &opts, &mut |_, _| true).unwrap();
        assert_eq!(info.frames, 60);
        let p = nv_media::probe(&out).unwrap();
        assert!((2250..=2550).contains(&p.duration_ms), "duration {} ms", p.duration_ms);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_cancelled_slideshow_leaves_no_file() {
        let dir = temp_dir("cancel");
        let path = dir.join("a.png");
        write_png(&path, 16, 16, [1, 2, 3, 255]);
        let out = dir.join("no.mp4");
        let opts = Options { seconds: 1.0, fade_ms: 0, res: Res::P720, label: false, format: Format::Mp4 };
        assert_eq!(make(&out, &[path], &opts, &mut |_, _| false).unwrap_err(), "cancelled");
        assert!(!out.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
