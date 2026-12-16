//! Batch-convert one still picture (convert-plan §4.1): decode at full size, apply the picture's
//! NuEditor edits / a chosen preset when asked, apply the alpha rule (§4.4) and the downscale
//! clamp (§4.5), then encode — in-process through `nv_editor::export` for the builtin formats
//! (the original gallery path unchanged, target-size search and EXIF carrying included), and
//! through ffmpeg (`crate::ffmpeg::encode_still`, after `export::prepare`) for AVIF / JPEG XL /
//! lossy WebP. The original is never modified (INV-2): `delete_originals`, `write_log` and
//! `after` are carried in the spec for the batch runner, which owns recycling the original
//! after success, the log file (§7) and the power action (§8); `strip_metadata` is the P4
//! backlog field (§11), reserved but not wired in Phase 1.
//!
//! Never overwrites (INV-1): builtin results go through `nv_editor::save::write_atomic`;
//! ffmpeg results are written to a `.part` sibling by `encode_still` and renamed only on
//! success. Every `.part` is removed on error or cancel.

use nv_editor::convert::Out;
use nv_editor::engine;
use nv_editor::export::{self, Export, Mark, SizeMode};
use nv_editor::preset;
use nv_editor::recipe::Recipe;
use nv_editor::resample::Algo;
use nv_editor::save;
use nv_editor::sidecar::{self, Source};
use nv_editor::Pixels;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::upscale::Failure;

/// What a converted copy can be: an in-process builtin format, or one of the three still
/// formats only ffmpeg can encode (convert-plan §4.1).
#[derive(Clone, Debug, PartialEq)]
pub enum ConvertFormat {
    Builtin(Out), // Jpeg/Png/Webp(lossless)/Bmp/Tiff/Tga/Qoi
    Avif { quality: u8 },
    Jxl { distance: f32 }, // 0.0 = lossless
    WebpLossy { quality: u8 },
}

/// What happens to transparency a format cannot carry (§4.4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlphaPolicy {
    /// Keep it: save as PNG instead (with a note), never flatten silently.
    KeepOrPng,
    /// Flatten onto this colour and keep the chosen format.
    Flatten([u8; 3]),
}

/// How the transparency of one file ended up (§4.4 step 4; for the log, §7).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlphaResult {
    /// The format carries alpha (or there was none to lose).
    Kept,
    /// The format could not, so the file was saved as PNG instead.
    ForcedPng,
    Flattened,
}

impl ConvertFormat {
    /// File extension without the dot ("jpg", "avif", …).
    pub fn ext(self) -> &'static str {
        match self {
            ConvertFormat::Builtin(o) => o.ext(),
            ConvertFormat::Avif { .. } => "avif",
            ConvertFormat::Jxl { .. } => "jxl",
            ConvertFormat::WebpLossy { .. } => "webp",
        }
    }

    /// Short label for menus and the result message.
    pub fn label(self) -> String {
        match self {
            ConvertFormat::Builtin(o) => o.label(),
            ConvertFormat::Avif { .. } => "AVIF".into(),
            ConvertFormat::Jxl { .. } => "JPEG XL".into(),
            ConvertFormat::WebpLossy { .. } => "WebP (lossy)".into(),
        }
    }
}

/// One conversion, fully described. `dest: None` = next to the source.
/// No `Debug`/`PartialEq`: `Mark` (in `watermark`) derives neither, and nothing compares or prints a whole spec.
#[derive(Clone)]
pub struct CoreSpec {
    pub format: ConvertFormat,
    /// Downscale only; enforced inside `convert_one_core` (§4.5, never upscales).
    pub size: SizeMode,
    pub algo: Algo,
    pub colours: Option<u32>,
    pub target_kb: Option<u32>,
    pub remove_bg: Option<f32>,
    /// Watermark stamp, already rendered by the caller. Rendering text needs `nv_win::text`,
    /// which nv-core must not depend on, so the gallery renders the text to a `Mark` and passes
    /// it here (lead resolution of the watermark layer question, Wave 2 merge).
    pub watermark_mark: Option<Mark>,
    pub apply_edits: bool,
    pub preset: Option<PathBuf>,
    pub dest: Option<PathBuf>,
    pub suffix: String,
    /// For the caller/runner: recycle the original after its copy succeeded (INV-2, §5.2).
    /// This function never touches the original.
    pub delete_originals: bool,
    pub alpha: AlphaPolicy,
    /// For the runner: write the per-run log (§7). Not used here.
    pub write_log: bool,
    /// For the runner: after-job power action (§8). Not used here.
    pub after: crate::power::AfterAction,
    /// P4 backlog (§11): reserved in Phase 1, not yet wired.
    pub strip_metadata: bool,
    /// P5 backlog (§11): when the exact destination name already exists, write nothing and
    /// report the file as skipped (`Outcome::skipped`) instead of making a " (2)" copy.
    pub skip_existing: bool,
}

/// What one conversion made.
#[derive(Clone, Debug, PartialEq)]
pub struct Outcome {
    pub dest: PathBuf,
    pub alpha_result: AlphaResult,
    pub src_w: u32,
    pub src_h: u32,
    pub dst_w: u32,
    pub dst_h: u32,
    pub src_bytes: u64,
    pub dst_bytes: u64,
    pub note: String,
    pub encoder: String,
    /// Nothing was written: the exact destination already existed and `skip_existing` was on.
    /// `dest` is that existing file; `dst_w` / `dst_h` / `dst_bytes` / `encoder` are empty.
    pub skipped: bool,
}

/// Can `format` carry transparency? (The §4.4 matrix: every builtin `Out::has_alpha` format,
/// plus all three ffmpeg still formats.)
fn keeps_alpha(format: &ConvertFormat) -> bool {
    match format {
        ConvertFormat::Builtin(out) => out.has_alpha(),
        ConvertFormat::Avif { .. } | ConvertFormat::Jxl { .. } | ConvertFormat::WebpLossy { .. } => true,
    }
}

fn format_ext(format: &ConvertFormat) -> &'static str {
    match format {
        ConvertFormat::Builtin(out) => out.ext(),
        ConvertFormat::Avif { .. } => "avif",
        ConvertFormat::Jxl { .. } => "jxl",
        ConvertFormat::WebpLossy { .. } => "webp",
    }
}

/// The name the forced-PNG note blames: the format that could not keep the transparency
/// (wording pattern from `frames::Sink::finish`, §4.4).
fn no_alpha_label(format: &ConvertFormat) -> &'static str {
    match format {
        ConvertFormat::Builtin(Out::Jpeg(_)) => "JPEG",
        ConvertFormat::Builtin(Out::Bmp) => "BMP",
        ConvertFormat::Builtin(Out::Tiff) => "TIFF",
        _ => "that format",
    }
}

/// §4.5 clamp: never upscale. Percent is clamped to 1..=100; any mode whose target is not
/// smaller than the picture becomes `Original` and reports so (the caller adds the note).
fn clamp_downscale(size: SizeMode, w: u32, h: u32) -> (SizeMode, bool) {
    let size = match size {
        SizeMode::Percent(p) if p.is_finite() => SizeMode::Percent(p.clamp(1.0, 100.0)),
        SizeMode::Percent(_) => SizeMode::Original,
        other => other,
    };
    let (tw, th) = size.target(w, h);
    if tw >= w && th >= h {
        (SizeMode::Original, true)
    } else {
        (size, false)
    }
}

fn is_disk_full(e: &std::io::Error) -> bool {
    // ERROR_HANDLE_DISK_FULL, ERROR_DISK_FULL (mirrors `upscale::is_disk_full`).
    e.kind() == std::io::ErrorKind::StorageFull || matches!(e.raw_os_error(), Some(39) | Some(112))
}

fn write_fail(dst: &Path, e: std::io::Error) -> Failure {
    let text = format!("{}: {e}", dst.display());
    if is_disk_full(&e) {
        Failure::DiskFull(text)
    } else {
        Failure::Picture(text)
    }
}

/// The path `encode_still` writes: the destination name plus `.part`, beside the destination.
fn part_path(dst: &Path) -> PathBuf {
    let mut name = dst.as_os_str().to_os_string();
    name.push(".part");
    PathBuf::from(name)
}

fn still_encoder_label(format: &crate::ffmpeg::StillFormat) -> &'static str {
    match format {
        // `encode_still` prefers libsvtav1 and falls back to libaom-av1; it caches the
        // `-encoders` listing, so asking again here costs nothing after the encode.
        crate::ffmpeg::StillFormat::Avif { .. } => {
            if crate::ffmpeg::has_encoder("libsvtav1") {
                "libsvtav1"
            } else {
                "libaom-av1"
            }
        }
        crate::ffmpeg::StillFormat::Jxl { .. } => "libjxl",
        crate::ffmpeg::StillFormat::WebpLossy { .. } => "libwebp",
    }
}

/// Convert one picture to a new file next to it (or in `spec.dest`), never over an existing
/// file and never touching the original. One file's failure is `Failure::Picture` (the batch
/// continues, INV-5); a full disk is `Failure::DiskFull`; a stopped job is `Failure::Cancelled`.
pub fn convert_one_core(src: &Path, spec: &CoreSpec, cancel: &AtomicBool) -> Result<Outcome, Failure> {
    let fail = |e: String| Failure::Picture(e);
    crate::upscale::stop_if(cancel)?;
    let src_bytes = std::fs::metadata(src).map(|m| m.len()).unwrap_or(0);
    let ext = src.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    // INV-3: whole-size decode; a reduced decode is never converted from. INV-4: a 3D model
    // is an error for this file only.
    let img = crate::quick::decode_copy_source(src, src).map_err(fail)?;
    if img.mesh.is_some() {
        return Err(fail("3D models can't be converted to a picture".into()));
    }
    if img.reduced_from.is_some() {
        return Err(fail("this format can only be read reduced at this size, so converting it would lose pixels".into()));
    }
    crate::upscale::stop_if(cancel)?;
    let img = img.finish_for_cpu(); // embedded profile -> sRGB, upright
    let (src_w, src_h) = (img.width, img.height);
    let mut pixels = Pixels::new(img.width, img.height, img.rgba);
    // The edits made in NuEditor: the picture's pair file, then the chosen preset's look over
    // it (logic copied from the gallery's `convert_one`).
    if spec.apply_edits || spec.preset.is_some() {
        let mut recipe = Recipe::default();
        if spec.apply_edits {
            if let Ok(Some((r, info))) = sidecar::load(src) {
                if info.matches(&Source { width: pixels.w, height: pixels.h, ..Default::default() }) {
                    recipe = r;
                }
            }
        }
        if let Some(look) = spec.preset.as_ref().and_then(|p| preset::load(p).ok()) {
            recipe = preset::apply(&recipe, &look);
        }
        if !recipe.is_identity() {
            pixels = engine::render(&pixels, &recipe);
        }
    }
    crate::upscale::stop_if(cancel)?;
    // §4.4: scan the pixels that will actually be encoded (after the edits above) and pick
    // the effective format before anything is encoded.
    let had_alpha = crate::frames::has_alpha(&pixels.rgba);
    let background = match spec.alpha {
        AlphaPolicy::Flatten(bg) => bg,
        AlphaPolicy::KeepOrPng => [255, 255, 255],
    };
    let mut notes: Vec<String> = Vec::new();
    let (effective, alpha_result) = if had_alpha && !keeps_alpha(&spec.format) {
        match spec.alpha {
            AlphaPolicy::KeepOrPng => {
                notes.push(format!("Saved as PNG: {} cannot keep transparency.", no_alpha_label(&spec.format)));
                (ConvertFormat::Builtin(Out::Png), AlphaResult::ForcedPng)
            }
            AlphaPolicy::Flatten(_) => (spec.format.clone(), AlphaResult::Flattened),
        }
    } else {
        (spec.format.clone(), AlphaResult::Kept)
    };
    // §4.5: downscale only, clamped against the picture as edited.
    let (size, clamped) = clamp_downscale(spec.size, pixels.w, pixels.h);
    if clamped {
        notes.push("not resized (target not smaller)".into());
    }
    let dir = spec.dest.clone().or_else(|| src.parent().map(Path::to_path_buf)).ok_or_else(|| fail("no folder".into()))?;
    let stem = src.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "picture".into());
    let want = format!("{stem}{}.{}", spec.suffix, format_ext(&effective));
    // P5 (§11): exactly this result already exists -> nothing is encoded or written. The
    // check sits after the alpha rule above because that rule can change the extension; a
    // skipped file was still decoded to know it. The existing file is not touched.
    if spec.skip_existing && dir.join(&want).exists() {
        return Ok(Outcome {
            dest: dir.join(&want),
            alpha_result,
            src_w,
            src_h,
            dst_w: 0,
            dst_h: 0,
            src_bytes,
            dst_bytes: 0,
            note: "already converted (the file exists); skipped".into(),
            encoder: String::new(),
            skipped: true,
        });
    }
    let dst = crate::fileops::unique_path(&dir, OsStr::new(&want));

    let (encoder, dst_w, dst_h) = match &effective {
        ConvertFormat::Builtin(out) => {
            // A JPEG made from a JPEG keeps its EXIF, with the orientation set to upright.
            let exif_source = if matches!(effective, ConvertFormat::Builtin(Out::Jpeg(_))) && matches!(ext.as_str(), "jpg" | "jpeg" | "jpe" | "jfif") { std::fs::read(src).ok() } else { None };
            let mut e = Export::new(*out);
            e.mark = spec.watermark_mark.clone();
            e.background = background;
            e.size = size;
            e.algo = spec.algo;
            e.colours = spec.colours;
            e.target_kb = spec.target_kb;
            e.remove_bg = spec.remove_bg;
            crate::upscale::stop_if(cancel)?;
            // The original export path: `prepare()` inside `run()`, target-size search included.
            let exported = export::run(pixels, &e, exif_source.as_deref()).map_err(fail)?;
            crate::upscale::stop_if(cancel)?;
            save::write_atomic(&dst, &exported.bytes).map_err(|err| write_fail(&dst, err))?;
            if !exported.note.is_empty() {
                notes.push(exported.note.clone());
            }
            (format!("builtin {}", out.ext()), exported.w, exported.h)
        }
        still => {
            let still = match still {
                ConvertFormat::Avif { quality } => crate::ffmpeg::StillFormat::Avif { quality: *quality },
                ConvertFormat::Jxl { distance } => crate::ffmpeg::StillFormat::Jxl { distance: *distance },
                ConvertFormat::WebpLossy { quality } => crate::ffmpeg::StillFormat::WebpLossy { quality: *quality },
                ConvertFormat::Builtin(_) => unreachable!("the builtin arm above took it"),
            };
            // `prepare()` is the shared pipeline (background removal -> resize -> watermark ->
            // colours). Its Export format is read only for the no-transparency note, and every
            // ffmpeg still format keeps alpha, so PNG stands in for it here.
            let mut e = Export::new(Out::Png);
            e.mark = spec.watermark_mark.clone();
            e.background = background;
            e.size = size;
            e.algo = spec.algo;
            e.colours = spec.colours;
            e.remove_bg = spec.remove_bg;
            let (mut prepared, prep_notes) = export::prepare(pixels, &e);
            notes.extend(prep_notes);
            if let Some(kb) = spec.target_kb {
                // `encode_still` has no target-size search; say so rather than drop it silently.
                notes.push(format!("target size {kb} KB not applied to ffmpeg formats"));
            }
            crate::upscale::stop_if(cancel)?;
            // Reachable only for a future ffmpeg format without alpha: flatten pixels first,
            // as §4.4 prescribes (all three current ones keep alpha, so this stays unused).
            if alpha_result == AlphaResult::Flattened {
                nv_editor::raster::flatten(&mut prepared, background);
            }
            let prepared_alpha = crate::frames::has_alpha(&prepared.rgba);
            let (dst_w, dst_h) = (prepared.w, prepared.h);
            let part = part_path(&dst);
            if let Err(e) = crate::ffmpeg::encode_still(&part, prepared.w, prepared.h, &prepared.rgba, &still, prepared_alpha, cancel) {
                let _ = std::fs::remove_file(&part);
                if cancel.load(Ordering::Relaxed) {
                    return Err(Failure::Cancelled);
                }
                return Err(fail(e));
            }
            if crate::upscale::stop_if(cancel).is_err() {
                let _ = std::fs::remove_file(&part);
                return Err(Failure::Cancelled);
            }
            if let Err(err) = std::fs::rename(&part, &dst) {
                let _ = std::fs::remove_file(&part);
                return Err(write_fail(&dst, err));
            }
            (still_encoder_label(&still).to_string(), dst_w, dst_h)
        }
    };

    let dst_bytes = std::fs::metadata(&dst).map(|m| m.len()).unwrap_or(0);
    // The copy keeps the original's date.
    if let Some((_, modified)) = crate::batch::read_file_times(src) {
        let _ = crate::batch::set_file_times(&dst, modified, crate::batch::WhichTimes { created: false, modified: true, accessed: false });
    }
    let note = notes.into_iter().filter(|n| !n.is_empty()).collect::<Vec<_>>().join("; ");
    Ok(Outcome { dest: dst, alpha_result, src_w, src_h, dst_w, dst_h, src_bytes, dst_bytes, note, encoder, skipped: false })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("nv_convert_{tag}_{}_{}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn spec(format: ConvertFormat) -> CoreSpec {
        CoreSpec {
            format,
            size: SizeMode::Original,
            algo: Algo::Lanczos,
            colours: None,
            target_kb: None,
            remove_bg: None,
            watermark_mark: None,
            apply_edits: false,
            preset: None,
            dest: None,
            suffix: String::new(),
            delete_originals: false,
            alpha: AlphaPolicy::KeepOrPng,
            write_log: false,
            after: crate::power::AfterAction::Nothing,
            strip_metadata: false,
            skip_existing: false,
        }
    }

    fn write_png(path: &Path, w: u32, h: u32, rgba: Vec<u8>) {
        std::fs::write(path, nv_editor::convert::encode(&Pixels::new(w, h, rgba), Out::Png, [255; 3], None).unwrap()).unwrap();
    }

    fn dir_names(dir: &Path) -> Vec<String> {
        std::fs::read_dir(dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect()
    }

    fn no_part_left(dir: &Path) {
        assert!(!dir_names(dir).iter().any(|n| n.ends_with(".part")), "a .part file was left behind in {}", dir.display());
    }

    #[test]
    fn transparent_png_to_jpeg_spec_becomes_png_with_alpha_kept() {
        let d = scratch("alpha");
        let src = d.join("pic.png");
        // 2x2, the last pixel fully transparent.
        let rgba = vec![200, 30, 30, 255, 30, 200, 30, 255, 30, 30, 200, 255, 10, 10, 10, 0];
        write_png(&src, 2, 2, rgba.clone());
        let out = convert_one_core(&src, &spec(ConvertFormat::Builtin(Out::Jpeg(90))), &AtomicBool::new(false)).unwrap();
        assert_eq!(out.alpha_result, AlphaResult::ForcedPng);
        assert_eq!(out.dest.extension().unwrap(), "png", "{}", out.dest.display());
        assert_ne!(out.dest, src, "the original is never overwritten");
        assert!(out.note.contains("Saved as PNG: JPEG cannot keep transparency"), "{}", out.note);
        assert_eq!((out.src_w, out.src_h, out.dst_w, out.dst_h), (2, 2, 2, 2));
        assert_eq!(out.encoder, "builtin png");
        let back = nv_codecs::decode_file(&out.dest).unwrap();
        assert_eq!(&back.rgba[3 * 4 + 3], &0, "the transparent pixel kept alpha 0");
        assert_eq!(back.rgba, rgba, "PNG is lossless: every pixel survives exactly");
        no_part_left(&d);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn opaque_png_to_jpeg_spec_is_a_jpg() {
        let d = scratch("opaque");
        let src = d.join("pic.png");
        write_png(&src, 4, 3, (0..12).flat_map(|i| [((i * 37) % 256) as u8, ((i * 91) % 256) as u8, ((i * 53) % 256) as u8, 255]).collect());
        let out = convert_one_core(&src, &spec(ConvertFormat::Builtin(Out::Jpeg(90))), &AtomicBool::new(false)).unwrap();
        assert_eq!(out.alpha_result, AlphaResult::Kept);
        assert_eq!(out.dest.extension().unwrap(), "jpg", "{}", out.dest.display());
        assert!(src.exists(), "the original is still there");
        let back = nv_codecs::decode_file(&out.dest).unwrap();
        assert_eq!((back.width, back.height), (4, 3));
        no_part_left(&d);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn skip_existing_leaves_the_file_alone_and_reports_skipped() {
        let d = scratch("skip");
        let src = d.join("pic.png");
        // Opaque on purpose: JPEG keeps the alpha rule out of the name.
        write_png(&src, 4, 3, (0..12).flat_map(|i| [((i * 37) % 256) as u8, ((i * 91) % 256) as u8, ((i * 53) % 256) as u8, 255]).collect());
        let mut s = spec(ConvertFormat::Builtin(Out::Jpeg(90)));
        s.skip_existing = true;
        let first = convert_one_core(&src, &s, &AtomicBool::new(false)).unwrap();
        assert!(!first.skipped);
        let bytes = std::fs::read(&first.dest).unwrap();
        // The exact name exists now: skip, no " (2)" copy, and the file is not rewritten.
        let second = convert_one_core(&src, &s, &AtomicBool::new(false)).unwrap();
        assert!(second.skipped, "{}", second.dest.display());
        assert_eq!(second.dest, first.dest);
        assert_eq!(second.dst_bytes, 0);
        assert_eq!(std::fs::read(&second.dest).unwrap(), bytes, "the existing file is untouched");
        assert_eq!(dir_names(&d).iter().filter(|n| n.ends_with(".jpg")).count(), 1, "{:?}", dir_names(&d));
        // Off, the old behaviour: a second file next to the first.
        let third = convert_one_core(&src, &spec(ConvertFormat::Builtin(Out::Jpeg(90))), &AtomicBool::new(false)).unwrap();
        assert!(!third.skipped);
        assert_ne!(third.dest, first.dest);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn flatten_policy_keeps_the_format_and_flattens_on_the_background() {
        let d = scratch("flatten");
        let src = d.join("pic.png");
        // 16x16: left half transparent black, right half opaque blue.
        let mut rgba = Vec::new();
        for y in 0..16 {
            for x in 0..16 {
                rgba.extend(if x < 8 { [10, 10, 10, 0] } else { [30, 30, 200, 255] });
                let _ = y;
            }
        }
        write_png(&src, 16, 16, rgba);
        let mut s = spec(ConvertFormat::Builtin(Out::Jpeg(95)));
        s.alpha = AlphaPolicy::Flatten([255, 255, 255]);
        let out = convert_one_core(&src, &s, &AtomicBool::new(false)).unwrap();
        assert_eq!(out.alpha_result, AlphaResult::Flattened);
        assert_eq!(out.dest.extension().unwrap(), "jpg", "{}", out.dest.display());
        let back = nv_codecs::decode_file(&out.dest).unwrap();
        let px = |x: u32, y: u32| {
            let o = ((y * back.width + x) * 4) as usize;
            [back.rgba[o], back.rgba[o + 1], back.rgba[o + 2]]
        };
        let flat = px(4, 8);
        assert!(flat.iter().all(|&c| c > 180), "the transparent half became the white background, got {flat:?}");
        no_part_left(&d);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn downscale_clamp() {
        assert_eq!(clamp_downscale(SizeMode::Original, 8, 6), (SizeMode::Original, true));
        assert_eq!(clamp_downscale(SizeMode::Percent(150.0), 8, 6), (SizeMode::Original, true));
        assert_eq!(clamp_downscale(SizeMode::Percent(50.0), 8, 6), (SizeMode::Percent(50.0), false));
        assert_eq!(clamp_downscale(SizeMode::LongEdge(1000), 8, 6), (SizeMode::Original, true));
        assert_eq!(clamp_downscale(SizeMode::LongEdge(4), 8, 6), (SizeMode::LongEdge(4), false));
        assert_eq!(clamp_downscale(SizeMode::Width(8), 8, 6), (SizeMode::Original, true));
        assert_eq!(clamp_downscale(SizeMode::Height(3), 8, 6), (SizeMode::Height(3), false));
    }

    #[test]
    fn a_target_larger_than_the_picture_is_not_resized_and_says_so() {
        let d = scratch("big");
        let src = d.join("pic.png");
        write_png(&src, 8, 6, (0..48).flat_map(|i| [((i * 37) % 256) as u8, ((i * 91) % 256) as u8, ((i * 53) % 256) as u8, 255]).collect());
        let mut s = spec(ConvertFormat::Builtin(Out::Png));
        s.size = SizeMode::LongEdge(1000);
        let out = convert_one_core(&src, &s, &AtomicBool::new(false)).unwrap();
        assert_eq!((out.dst_w, out.dst_h), (8, 6));
        assert!(out.note.contains("not resized (target not smaller)"), "{}", out.note);
        // And a target that is smaller does resize, without that note.
        let mut s = spec(ConvertFormat::Builtin(Out::Png));
        s.size = SizeMode::LongEdge(4);
        let out = convert_one_core(&src, &s, &AtomicBool::new(false)).unwrap();
        assert_eq!((out.dst_w, out.dst_h), (4, 3), "{}", out.note);
        assert!(!out.note.contains("not resized"), "{}", out.note);
        no_part_left(&d);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_3d_model_is_a_picture_error_and_writes_nothing() {
        let d = scratch("stl");
        // A tetrahedron as an ASCII STL (the small fixture from the frames tests).
        let stl = "solid t\nfacet normal 0 0 0\nouter loop\nvertex 0 0 0\nvertex 10 0 0\nvertex 0 10 0\nendloop\nendfacet\nfacet normal 0 0 0\nouter loop\nvertex 0 0 0\nvertex 0 10 0\nvertex 0 0 10\nendloop\nendfacet\nendsolid t\n";
        let src = d.join("t.stl");
        std::fs::write(&src, stl).unwrap();
        let err = convert_one_core(&src, &spec(ConvertFormat::Builtin(Out::Jpeg(90))), &AtomicBool::new(false)).unwrap_err();
        assert!(matches!(err, Failure::Picture(_)), "{err:?}");
        assert_eq!(dir_names(&d), vec!["t.stl".to_string()], "nothing but the original may be left");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn cancelling_at_the_start_writes_nothing() {
        let d = scratch("cancel");
        let src = d.join("pic.png");
        write_png(&src, 2, 2, vec![255; 16]);
        let err = convert_one_core(&src, &spec(ConvertFormat::Builtin(Out::Jpeg(90))), &AtomicBool::new(true)).unwrap_err();
        assert_eq!(err, Failure::Cancelled);
        assert_eq!(dir_names(&d), vec!["pic.png".to_string()], "no output and no .part may be left");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn ffmpeg_formats_encode_through_the_part_file() {
        // Integration only: skipped (not failed) when ffmpeg or the encoder is absent (INV-9).
        if crate::ffmpeg::find().is_none() {
            return;
        }
        let d = scratch("ffmpeg");
        let src = d.join("pic.png");
        write_png(&src, 16, 12, (0..16 * 12).flat_map(|i| [((i * 37) % 256) as u8, ((i * 91) % 256) as u8, ((i * 53) % 256) as u8, 255]).collect());
        let cases: [(ConvertFormat, &str); 3] = [
            (ConvertFormat::Avif { quality: 80 }, "avif"),
            (ConvertFormat::Jxl { distance: 2.0 }, "jxl"),
            (ConvertFormat::WebpLossy { quality: 80 }, "webp"),
        ];
        for (format, ext) in cases {
            let encoder_ok = match &format {
                ConvertFormat::Avif { .. } => crate::ffmpeg::has_encoder("libsvtav1") || crate::ffmpeg::has_encoder("libaom-av1"),
                ConvertFormat::Jxl { .. } => crate::ffmpeg::has_encoder("libjxl"),
                ConvertFormat::WebpLossy { .. } => crate::ffmpeg::has_encoder("libwebp"),
                ConvertFormat::Builtin(_) => unreachable!(),
            };
            if !encoder_ok {
                continue;
            }
            let out = convert_one_core(&src, &spec(format), &AtomicBool::new(false)).unwrap();
            assert_eq!(out.dest.extension().unwrap(), ext, "{}", out.dest.display());
            assert!(out.dest.is_file() && out.dst_bytes > 0, "{out:?}");
            assert_eq!((out.dst_w, out.dst_h), (16, 12));
            assert!(!out.encoder.is_empty() && out.encoder != "builtin png", "{out:?}");
        }
        no_part_left(&d);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_watermark_mark_is_stamped() {
        let d = scratch("mark");
        let src = d.join("pic.png");
        // A black picture; the mark is a small solid-white stamp.
        let black: Vec<u8> = (0..80 * 40).flat_map(|_| [0, 0, 0, 255]).collect();
        write_png(&src, 80, 40, black);
        let mut s = spec(ConvertFormat::Builtin(Out::Png));
        s.watermark_mark = Some(Mark { image: Pixels::new(4, 2, vec![255; 4 * 2 * 4]), place: nv_editor::watermark::Place::TopLeft, width_frac: 0.25, opacity: 1.0 });
        let out = convert_one_core(&src, &s, &AtomicBool::new(false)).unwrap();
        let back = nv_codecs::decode_file(&out.dest).unwrap();
        assert!(back.rgba.iter().any(|&b| b == 255), "the mark is in the file");
        no_part_left(&d);
        let _ = std::fs::remove_dir_all(&d);
    }
}
