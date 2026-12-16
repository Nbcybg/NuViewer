//! Quick upscale: a picture made N times as large with one of the resize filters of `nv_editor::resample` (no AI model:
//! no new detail is invented). The result goes next to the original as `name_x2.ext` (a free " (2)" name if that is taken);
//! the original is never touched. The work is done by NuTasks, one picture at a time (see `jobs`).

use nv_editor::convert::{self, Out};
use nv_editor::raster::Pixels;
use nv_editor::resample::{self, Algo};
use nv_editor::save;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// The smallest factor: less than twice as large is a resize, which "Save a copy" and Convert already do.
pub const MIN_FACTOR: f32 = 2.0;
/// Quality of a JPEG result (a JPEG made larger is re-encoded).
const JPEG_QUALITY: u8 = 95;

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Spec {
    /// Both sides are multiplied by this (>= `MIN_FACTOR`).
    pub factor: f32,
    pub algo: Algo,
}

impl Default for Spec {
    fn default() -> Spec {
        Spec { factor: MIN_FACTOR, algo: Algo::Lanczos }
    }
}

/// "2", "2.5", "3x", "× 4" -> the factor; None for anything below 2 or not a number. There is no upper limit here: what
/// is too large for the memory or the file format is refused when the picture's size is known.
pub fn parse_factor(text: &str) -> Option<f32> {
    let t: String = text.chars().filter(|c| !c.is_whitespace() && !matches!(c, 'x' | 'X' | '\u{d7}')).collect();
    let f: f32 = t.replace(',', ".").parse().ok()?;
    let f = (f * 100.0).round() / 100.0;
    (f.is_finite() && f >= MIN_FACTOR).then_some(f)
}

/// 2.0 -> "2", 2.5 -> "2.5".
pub fn factor_text(f: f32) -> String {
    let s = format!("{f:.2}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// The short name of a filter, for menus and lists.
pub fn algo_name(a: Algo) -> &'static str {
    match a {
        Algo::Nearest => "Nearest",
        Algo::Bilinear => "Bilinear",
        Algo::Bicubic => "Bicubic",
        Algo::Mitchell => "Mitchell",
        Algo::CatmullRom => "Catmull-Rom",
        Algo::Lanczos => "Lanczos",
        Algo::Area => "Area",
    }
}

/// What each filter does to a picture that is made larger, for the Settings list.
pub fn enlarge_label(a: Algo) -> &'static str {
    match a {
        Algo::Lanczos => "Lanczos: sharp, can leave a faint halo at hard edges (the default)",
        Algo::Bicubic => "Bicubic: sharp, close to what most editors call bicubic",
        Algo::Mitchell => "Mitchell: soft, hardly any halo",
        Algo::CatmullRom => "Catmull-Rom: sharp, a little halo",
        Algo::Bilinear => "Bilinear: soft and smooth",
        Algo::Nearest => "Nearest: hard square pixels (pixel art)",
        Algo::Area => "Area",
    }
}

/// The filters offered for making a picture larger ("area" only means something when shrinking).
pub const ALGOS: [Algo; 6] = [Algo::Lanczos, Algo::Bicubic, Algo::Mitchell, Algo::CatmullRom, Algo::Bilinear, Algo::Nearest];

impl Spec {
    /// "2× Lanczos".
    pub fn describe(&self) -> String {
        format!("{}\u{d7} {}", factor_text(self.factor), algo_name(self.algo))
    }

    /// What is added to the file name: "_x2", "_x2.5".
    pub fn suffix(&self) -> String {
        format!("_x{}", factor_text(self.factor))
    }
}

/// The format the result is written in: the original's when NuViewer can write it, otherwise PNG (nothing more is lost).
pub fn output_format(src: &Path) -> Out {
    match src.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default().as_str() {
        "jpg" | "jpeg" | "jpe" | "jfif" => Out::Jpeg(JPEG_QUALITY),
        "webp" => Out::Webp,
        "bmp" => Out::Bmp,
        "tif" | "tiff" => Out::Tiff,
        "tga" => Out::Tga,
        _ => Out::Png,
    }
}

/// The longest side a file of this format can have.
fn side_limit(out: Out) -> u64 {
    match out {
        Out::Webp => 16_383,
        Out::Jpeg(_) | Out::Tga => 65_535,
        _ => i32::MAX as u64,
    }
}

/// The size of the result, or why there can't be one in this format.
pub fn target_size(w: u32, h: u32, factor: f32, out: Out) -> Result<(u32, u32), String> {
    let by = |v: u32| ((v as f64 * factor as f64).round() as u64).max(1);
    let (tw, th) = (by(w), by(h));
    let limit = side_limit(out);
    if tw > limit || th > limit {
        return Err(format!("{tw} x {th} px is too large for a .{} file (at most {limit} px a side): use a smaller factor", out.ext()));
    }
    Ok((tw as u32, th as u32))
}

/// About how many bytes making `sw` x `sh` into `tw` x `th` asks for, beyond the decoded source: the resize works on a
/// copy of the source and an in-between picture, then the result, then the encoder holds about another result.
pub fn memory_needed(sw: u32, sh: u32, tw: u32, th: u32) -> u64 {
    let px = |w: u32, h: u32| (w as u64).saturating_mul(h as u64).saturating_mul(4);
    let between = px(tw, sh).min(px(sw, th));
    px(sw, sh).saturating_add(between).saturating_add(px(tw, th).saturating_mul(2))
}

#[derive(Clone, PartialEq, Debug)]
pub enum Failure {
    /// Stopped by the user before the result was written.
    Cancelled,
    /// The disk is full: every following picture would fail the same way, so the queue stops here.
    DiskFull(String),
    /// The AI engine can't run at all (missing, no usable graphics card): the queue stops here too.
    NoEngine(String),
    /// This picture only.
    Picture(String),
}

impl Failure {
    /// The words of it ("cancelled" for a cancel).
    pub fn text(&self) -> &str {
        match self {
            Failure::Cancelled => "cancelled",
            Failure::DiskFull(e) | Failure::NoEngine(e) | Failure::Picture(e) => e,
        }
    }
}

fn is_disk_full(e: &std::io::Error) -> bool {
    // ERROR_HANDLE_DISK_FULL, ERROR_DISK_FULL
    e.kind() == std::io::ErrorKind::StorageFull || matches!(e.raw_os_error(), Some(39) | Some(112))
}

/// Can a quick upscale be offered for this file? (A first, cheap look at the name; decoding has the last word.)
pub fn can_upscale(path: &Path) -> bool {
    let (real, _) = nv_codecs::split_page(path);
    real == path && nv_codecs::media::media_kind_of(path).is_none() && !crate::textfiles::is_text_path(path)
}

pub(crate) fn stop_if(cancel: &AtomicBool) -> Result<(), Failure> {
    if cancel.load(Ordering::Relaxed) {
        Err(Failure::Cancelled)
    } else {
        Ok(())
    }
}

/// The pixels of `src` at full size, ready to be made larger: upright, its own colour profile turned into sRGB.
pub fn load_source(src: &Path) -> Result<Pixels, Failure> {
    let fail = |e: String| Failure::Picture(e);
    if !src.is_file() {
        return Err(fail("the file is not there any more".into()));
    }
    if !can_upscale(src) {
        return Err(fail("only still pictures can be upscaled".into()));
    }
    let img = crate::quick::decode_copy_source(src, src).map_err(fail)?;
    if img.mesh.is_some() {
        return Err(fail("a 3D model is not a picture".into()));
    }
    if img.reduced_from.is_some() {
        return Err(fail("this format can only be read reduced at this size, so the result would not be made from all its pixels".into()));
    }
    let img = img.finish_for_cpu(); // embedded profile -> sRGB, upright
    Ok(Pixels::new(img.width, img.height, img.rgba))
}

/// Write the larger picture next to `src` as `stem{suffix}.ext` (a free name, never over a file), in the format
/// `output_format` gives, with a JPEG's camera data and the original's date.
pub(crate) fn write_result(src: &Path, big: Pixels, suffix: &str, cancel: &AtomicBool) -> Result<PathBuf, Failure> {
    let fail = |e: String| Failure::Picture(e);
    let out = output_format(src);
    let exif = match out {
        // A JPEG made from a JPEG keeps the camera's data, with the new size and the orientation set to upright.
        Out::Jpeg(_) => std::fs::read(src).ok().and_then(|b| save::exif_of_jpeg(&b, (big.w, big.h))),
        _ => None,
    };
    let bytes = convert::encode(&big, out, [255, 255, 255], exif.as_deref()).map_err(fail)?;
    drop(big);
    stop_if(cancel)?;
    let dir = src.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let stem = src.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "picture".into());
    let dst = crate::fileops::unique_path(dir, std::ffi::OsStr::new(&format!("{stem}{suffix}.{}", out.ext())));
    save::write_atomic(&dst, &bytes).map_err(|e| {
        let text = format!("{}: {e}", dst.display());
        if is_disk_full(&e) {
            Failure::DiskFull(text)
        } else {
            Failure::Picture(text)
        }
    })?;
    // The copy keeps the original's date, as the other conversions do.
    if let Some((_, modified)) = crate::batch::read_file_times(src) {
        let _ = crate::batch::set_file_times(&dst, modified, crate::batch::WhichTimes { created: false, modified: true, accessed: false });
    }
    Ok(dst)
}

/// Upscale one file. Returns the new file. `cancel` is looked at between the steps; nothing is written once it is set.
pub fn upscale_file(src: &Path, spec: &Spec, cancel: &AtomicBool) -> Result<PathBuf, Failure> {
    let fail = |e: String| Failure::Picture(e);
    stop_if(cancel)?;
    let source = load_source(src)?;
    stop_if(cancel)?;
    let (tw, th) = target_size(source.w, source.h, spec.factor, output_format(src)).map_err(fail)?;
    nv_codecs::resources::need_memory(memory_needed(source.w, source.h, tw, th)).map_err(fail)?;
    let big = resample::resize(&source, tw, th, spec.algo);
    drop(source);
    stop_if(cancel)?;
    write_result(src, big, &spec.suffix(), cancel)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("nv_upscale_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn write_png(path: &Path, w: u32, h: u32) {
        let rgba: Vec<u8> = (0..w * h).flat_map(|i| [(i % 251) as u8, (i * 7 % 253) as u8, 90, 255]).collect();
        std::fs::write(path, convert::encode(&Pixels::new(w, h, rgba), Out::Png, [255; 3], None).unwrap()).unwrap();
    }

    #[test]
    fn factors_are_read_as_typed_and_never_below_two() {
        assert_eq!(parse_factor("2"), Some(2.0));
        assert_eq!(parse_factor(" 3x "), Some(3.0));
        assert_eq!(parse_factor("\u{d7} 2,5"), Some(2.5));
        assert_eq!(parse_factor("16"), Some(16.0), "no upper limit of our own");
        for bad in ["1.99", "1", "0", "-3", "", "two", "inf", "nan"] {
            assert_eq!(parse_factor(bad), None, "{bad}");
        }
        assert_eq!((factor_text(2.0), factor_text(2.5), factor_text(2.25)), ("2".into(), "2.5".into(), "2.25".into()));
        assert_eq!(Spec { factor: 2.5, algo: Algo::Nearest }.suffix(), "_x2.5");
        assert_eq!(Spec::default().describe(), "2\u{d7} Lanczos");
    }

    #[test]
    fn the_format_stays_when_it_can_be_written_and_its_limits_are_kept() {
        assert_eq!(output_format(Path::new("a.JPG")), Out::Jpeg(95));
        assert_eq!(output_format(Path::new("a.webp")), Out::Webp);
        assert_eq!(output_format(Path::new("a.psd")), Out::Png);
        assert_eq!(output_format(Path::new("a.cr3")), Out::Png);
        assert_eq!(target_size(101, 33, 2.5, Out::Png), Ok((253, 83)));
        assert!(target_size(10_000, 100, 2.0, Out::Webp).unwrap_err().contains("16383"));
        assert!(target_size(40_000, 100, 2.0, Out::Jpeg(95)).is_err());
        assert!(target_size(40_000, 100, 2.0, Out::Png).is_ok());
    }

    #[test]
    fn the_result_is_a_new_file_of_the_asked_size_and_the_original_stays() {
        let d = temp("file");
        let src = d.join("a.png");
        write_png(&src, 30, 20);
        let before = std::fs::read(&src).unwrap();
        let go = AtomicBool::new(false);
        let spec = Spec { factor: 3.0, algo: Algo::Nearest };
        let first = upscale_file(&src, &spec, &go).unwrap();
        assert_eq!(first, d.join("a_x3.png"));
        let img = nv_codecs::decode_file_first_frame(&first).unwrap().finish_for_cpu();
        assert_eq!((img.width, img.height), (90, 60));
        let second = upscale_file(&src, &spec, &go).unwrap();
        assert_eq!(second, d.join("a_x3 (2).png"), "a second run never writes over the first");
        assert_eq!(std::fs::read(&src).unwrap(), before);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn cancelled_or_hopeless_work_writes_nothing() {
        let d = temp("no");
        let src = d.join("a.png");
        write_png(&src, 64, 64);
        let count = || std::fs::read_dir(&d).unwrap().count();
        assert_eq!(upscale_file(&src, &Spec::default(), &AtomicBool::new(true)), Err(Failure::Cancelled));
        // 64 x 5,000,000 = 320,000,000 px a side: more memory than any PC has, refused before it is asked for.
        let huge = Spec { factor: 5_000_000.0, algo: Algo::Nearest };
        assert!(matches!(upscale_file(&src, &huge, &AtomicBool::new(false)), Err(Failure::Picture(_))));
        assert!(matches!(upscale_file(&d.join("gone.png"), &Spec::default(), &AtomicBool::new(false)), Err(Failure::Picture(_))));
        std::fs::write(d.join("broken.png"), b"not a picture").unwrap();
        assert!(matches!(upscale_file(&d.join("broken.png"), &Spec::default(), &AtomicBool::new(false)), Err(Failure::Picture(_))));
        assert_eq!(count(), 2, "only the two inputs are there");
        let _ = std::fs::remove_dir_all(&d);
    }
}
