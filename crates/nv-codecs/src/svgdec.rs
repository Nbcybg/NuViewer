//! SVG / SVGZ, rendered with resvg (pure Rust). Vector art is rasterised at screen size (see `render_long_side`),
//! on white paper, so a logo with a transparent background is visible on the dark viewer background.

use crate::Image;
use resvg::{tiny_skia, usvg};
use std::sync::{Arc, OnceLock};

/// System fonts are slow to enumerate (hundreds of ms), so they are loaded once, and only when a file has text.
fn system_fonts() -> Arc<usvg::fontdb::Database> {
    static DB: OnceLock<Arc<usvg::fontdb::Database>> = OnceLock::new();
    DB.get_or_init(|| Arc::new(load_fonts())).clone()
}

fn cores() -> usize {
    std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1).clamp(1, 8)
}

#[cfg(not(windows))]
fn load_fonts() -> usvg::fontdb::Database {
    let mut db = usvg::fontdb::Database::new();
    db.load_system_fonts();
    db
}

/// The same folders `fontdb` scans on Windows, but the font files are read on every core: each thread opens its share into a database
/// of its own and the faces are merged afterwards (listing 600 fonts one after the other took 160 to 400 ms).
#[cfg(windows)]
fn load_fonts() -> usvg::fontdb::Database {
    use std::path::{Path, PathBuf};
    fn collect(dir: &Path, out: &mut Vec<PathBuf>, depth: u32) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        for e in rd.flatten() {
            let p = e.path();
            match e.file_type() {
                Ok(t) if t.is_file() => {
                    if p.extension().and_then(|x| x.to_str()).map(|x| matches!(x.to_ascii_lowercase().as_str(), "ttf" | "ttc" | "otf" | "otc")).unwrap_or(false) {
                        out.push(p);
                    }
                }
                Ok(t) if t.is_dir() && depth < 4 => collect(&p, out, depth + 1),
                _ => {}
            }
        }
    }
    let mut dirs = vec![std::env::var_os("SYSTEMROOT").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("C:\\Windows")).join("Fonts")];
    if let Some(home) = std::env::var_os("USERPROFILE").map(PathBuf::from) {
        dirs.push(home.join("AppData\\Local\\Microsoft\\Windows\\Fonts"));
        dirs.push(home.join("AppData\\Roaming\\Microsoft\\Windows\\Fonts"));
    }
    let mut files = Vec::new();
    for d in &dirs {
        collect(d, &mut files, 0);
    }
    let chunk = ((files.len() + cores() - 1) / cores()).max(8);
    let parts: Vec<usvg::fontdb::Database> = std::thread::scope(|s| {
        let handles: Vec<_> = files
            .chunks(chunk)
            .map(|part| {
                s.spawn(move || {
                    let mut db = usvg::fontdb::Database::new();
                    for f in part {
                        let _ = db.load_font_file(f);
                    }
                    db
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap_or_else(|_| usvg::fontdb::Database::new())).collect()
    });
    let mut db = usvg::fontdb::Database::new();
    for part in &parts {
        for face in part.faces() {
            db.push_face_info(face.clone());
        }
    }
    db
}

fn has_text(bytes: &[u8]) -> bool {
    // gzip-compressed (.svgz) files can't be scanned: assume they might contain text.
    bytes.starts_with(&[0x1F, 0x8B]) || bytes.windows(5).any(|w| w == b"<text")
}

/// A small icon from SVG source whose strokes are `currentColor`: drawn at `px` x `px` in the colour `rgb` (0xRRGGBB) on a transparent
/// background, as premultiplied BGRA (what GDI's AlphaBlend takes). Two-tone icons keep their softer plate.
pub fn render_icon(svg: &str, px: u32, rgb: u32) -> Option<Vec<u8>> {
    let svg = svg.replace("currentColor", &format!("#{rgb:06X}"));
    let tree = usvg::Tree::from_data(svg.as_bytes(), &usvg::Options::default()).ok()?;
    let size = tree.size();
    let mut pixmap = tiny_skia::Pixmap::new(px, px)?;
    resvg::render(&tree, tiny_skia::Transform::from_scale(px as f32 / size.width().max(1.0), px as f32 / size.height().max(1.0)), &mut pixmap.as_mut());
    let mut data = pixmap.take();
    for p in data.chunks_exact_mut(4) {
        p.swap(0, 2); // RGBA -> BGRA (tiny-skia is already premultiplied)
    }
    Some(data)
}

/// Start loading the system fonts on a background thread when the SVG at `path` has text (what its decode would otherwise wait for).
/// Called while the window of the viewer is still coming up, so the two overlap.
pub fn warm_fonts(path: std::path::PathBuf) {
    std::thread::spawn(move || {
        crate::progress::set_background(true);
        if std::fs::read(&path).map(|b| has_text(&b)).unwrap_or(false) {
            let _ = system_fonts();
        }
    });
}

/// The rows (in output pixels, a few spare ones each side) that the layer of every filter in the tree covers. A filter looks at the
/// pixels round its element, so a band edge must not run through one: it would see bare paper beyond the edge instead of the
/// neighbouring band. `None` = a layer whose place is not known.
fn filter_spans(g: &usvg::Group, sy: f32, out: &mut Vec<(f32, f32)>) -> Option<()> {
    if !g.filters().is_empty() {
        let r = g.abs_layer_bounding_box()?;
        out.push((r.top() * sy - 4.0, r.bottom() * sy + 4.0));
    }
    for n in g.children() {
        match n {
            usvg::Node::Group(c) => filter_spans(c, sy, out)?,
            usvg::Node::Image(img) => {
                if let usvg::ImageKind::SVG(t) = img.kind() {
                    filter_spans(t.root(), sy, out)?;
                }
            }
            _ => {}
        }
    }
    Some(())
}

/// Where to cut a picture of `h` rows into bands about `step` rows tall without cutting through a filter's rows (`spans`).
fn band_edges(h: u32, step: u32, spans: &mut [(f32, f32)]) -> Vec<u32> {
    spans.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    let mut merged: Vec<(f32, f32)> = Vec::new();
    for s in spans.iter() {
        match merged.last_mut() {
            Some(last) if s.0 <= last.1 => last.1 = last.1.max(s.1),
            _ => merged.push(*s),
        }
    }
    let mut edges = vec![0u32];
    let mut y = step;
    while y < h {
        if let Some(&(_, end)) = merged.iter().find(|&&(a, b)| (y as f32) > a && (y as f32) < b) {
            y = end.ceil().max(y as f32 + 1.0) as u32; // past that filter, then look again
            continue;
        }
        edges.push(y);
        y += step;
    }
    edges.push(h);
    edges
}

/// The picture at `w` x `h` on white paper as plain RGBA. tiny-skia draws on one thread, so a big picture is cut into bands of rows
/// and the bands are drawn side by side on every core (a complex logo or map: 1.8 s -> a fraction). Small pictures take the
/// single-threaded road; so does one with a filter that is as tall as the picture (nothing to cut).
fn render_rgba(tree: &usvg::Tree, w: u32, h: u32, sx: f32, sy: f32) -> Result<Vec<u8>, String> {
    let n = std::env::var("NV_VEC_THREADS").ok().and_then(|v| v.parse::<usize>().ok()).unwrap_or_else(cores).clamp(1, 8);
    render_rgba_on(tree, w, h, sx, sy, n, 1_000_000)
}

/// `render_rgba` with the number of threads and the least picture size (pixels) that is worth cutting up given.
fn render_rgba_on(tree: &usvg::Tree, w: u32, h: u32, sx: f32, sy: f32, cores: usize, min_pixels: u64) -> Result<Vec<u8>, String> {
    let step = ((h as usize + cores * 3 - 1) / (cores * 3)).max(64) as u32;
    let mut spans = Vec::new();
    let edges = if cores < 2 || (w as u64) * (h as u64) < min_pixels || h < step * 2 || filter_spans(tree.root(), sy, &mut spans).is_none() { vec![0, h] } else { band_edges(h, step, &mut spans) };
    if edges.len() < 3 {
        let mut pixmap = tiny_skia::Pixmap::new(w, h).ok_or("svg: image too large")?;
        pixmap.fill(tiny_skia::Color::WHITE);
        resvg::render(tree, tiny_skia::Transform::from_scale(sx, sy), &mut pixmap.as_mut());
        // tiny-skia stores premultiplied alpha; after filling with white everything is opaque, so the data is plain RGBA.
        return Ok(pixmap.take());
    }
    let bands = (edges.len() - 1) as u32;
    let next = std::sync::atomic::AtomicU32::new(0);
    let mut out = vec![0u8; w as usize * h as usize * 4];
    let done: Vec<(u32, Vec<u8>)> = std::thread::scope(|s| {
        let workers: Vec<_> = (0..cores)
            .map(|_| {
                s.spawn(|| {
                    let mut mine = Vec::new();
                    loop {
                        let b = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        if b >= bands {
                            break;
                        }
                        let y0 = edges[b as usize];
                        let bh = edges[b as usize + 1] - y0;
                        let Some(mut pm) = tiny_skia::Pixmap::new(w, bh) else { continue };
                        pm.fill(tiny_skia::Color::WHITE);
                        // The band is the window onto rows y0.. of the whole picture.
                        let t = tiny_skia::Transform::from_scale(sx, sy).post_translate(0.0, -(y0 as f32));
                        resvg::render(tree, t, &mut pm.as_mut());
                        mine.push((y0, pm.take()));
                    }
                    mine
                })
            })
            .collect();
        workers.into_iter().flat_map(|handle| handle.join().unwrap_or_default()).collect()
    });
    let row = w as usize * 4;
    let mut filled = 0usize;
    for (y0, data) in done {
        let at = y0 as usize * row;
        out[at..at + data.len()].copy_from_slice(&data);
        filled += data.len() / row;
    }
    if filled != h as usize {
        return Err("svg: a band could not be drawn".into());
    }
    Ok(out)
}

pub fn decode(bytes: &[u8], thumb: bool) -> Result<Image, String> {
    decode_sized(bytes, if thumb { 640 } else { crate::render_long_side() })
}

/// The drawing rasterised with `long_side` pixels on its long side.
pub fn decode_sized(bytes: &[u8], long_side: u32) -> Result<Image, String> {
    let trace = std::env::var_os("NV_VEC_TRACE").is_some();
    let t0 = std::time::Instant::now();
    let mut opt = usvg::Options::default();
    if has_text(bytes) {
        opt.fontdb = system_fonts();
    }
    let t_fonts = t0.elapsed().as_secs_f64() * 1000.0;
    let tree = usvg::Tree::from_data(bytes, &opt).map_err(|e| format!("svg: {e}"))?;
    let t_parse = t0.elapsed().as_secs_f64() * 1000.0;
    let size = tree.size();
    let (sw, sh) = (size.width().max(1.0), size.height().max(1.0));
    let s = long_side as f32 / sw.max(sh);
    let (w, h) = (((sw * s).ceil() as u32).max(1), ((sh * s).ceil() as u32).max(1));
    crate::check_size(w as u64, h as u64)?;
    let rgba = render_rgba(&tree, w, h, w as f32 / sw, h as f32 / sh)?;
    if trace {
        eprintln!("svg: fonts {t_fonts:.0} ms, parse {:.0} ms, render {:.0} ms ({w}x{h})", t_parse - t_fonts, t0.elapsed().as_secs_f64() * 1000.0 - t_parse);
    }
    Ok(Image::new(w, h, rgba))
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED_ON_BLUE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20" viewBox="0 0 40 20">
        <rect width="40" height="20" fill="#0000ff"/><rect x="10" y="5" width="20" height="10" fill="#ff0000"/></svg>"##;

    fn px(img: &Image, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * img.width + x) * 4) as usize;
        [img.rgba[i], img.rgba[i + 1], img.rgba[i + 2], img.rgba[i + 3]]
    }

    #[test]
    fn renders_shapes_at_screen_size_keeping_the_aspect() {
        let img = decode(RED_ON_BLUE.as_bytes(), true).unwrap();
        assert_eq!((img.width, img.height), (640, 320), "40x20 scaled so the long side is 640");
        assert_eq!(px(&img, 320, 160), [255, 0, 0, 255], "centre is the red rectangle");
        assert_eq!(px(&img, 10, 10), [0, 0, 255, 255], "corner is the blue background");
        let full = decode(RED_ON_BLUE.as_bytes(), false).unwrap();
        assert!(full.width >= 2048 && full.width == full.height * 2);
    }

    /// Cut into bands and drawn on several threads, the picture is the very same as drawn in one go (gradients, strokes and
    /// transparency cross the band borders), and a picture with a filter is not cut at all.
    #[test]
    fn bands_give_the_same_pixels_as_one_pass() {
        let looks = [
            ("a solid fill", r##"fill="#c33""##),
            ("a see-through fill", r##"fill="#c33" fill-opacity="0.6""##),
            ("a stroke", r##"fill="none" stroke="#000" stroke-width="1.5""##),
            ("a gradient", r##"fill="url(#g)""##),
            ("a gradient, see-through, with a stroke", r##"fill="url(#g)" fill-opacity="0.6" stroke="#000" stroke-width="1.5""##),
        ];
        let mut report = Vec::new();
        for (name, paint) in looks {
            let mut svg = String::from(r##"<svg xmlns="http://www.w3.org/2000/svg" width="300" height="200" viewBox="0 0 300 200"><defs><linearGradient id="g" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#e33"/><stop offset="1" stop-color="#33e"/></linearGradient></defs>"##);
            for i in 0..40 {
                let (x, y) = ((i * 37) % 280, (i * 53) % 180);
                svg.push_str(&format!(r##"<circle cx="{x}" cy="{y}" r="{}" {paint}/>"##, 8 + i % 30));
            }
            svg.push_str("</svg>");
            let tree = usvg::Tree::from_data(svg.as_bytes(), &usvg::Options::default()).unwrap();
            let (w, h) = (1200u32, 800u32);
            let one = render_rgba_on(&tree, w, h, 4.0, 4.0, 1, 0).unwrap();
            let many = render_rgba_on(&tree, w, h, 4.0, 4.0, 4, 0).unwrap();
            assert_eq!(one.len(), many.len());
            let worst = one.iter().zip(&many).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
            let bad = one.chunks_exact(4).zip(many.chunks_exact(4)).filter(|(a, b)| a.iter().zip(*b).any(|(x, y)| x.abs_diff(*y) > 2)).count();
            // A shape that a band edge cuts is flattened into lines a little differently (the renderer subdivides the clipped curve),
            // which moves its anti-aliased outline by a fraction of a pixel: a quarter of the grey level on the edge pixels of
            // those shapes only. Anything beyond that (a band drawn at the wrong place or scale, a gradient that starts over) is
            // far bigger and touches far more pixels.
            if worst > 96 || bad * 100 > (w * h) as usize {
                report.push(format!("{name}: off by {worst} in {bad} pixels"));
            }
        }
        assert!(report.is_empty(), "bands differ from one pass: {report:?}");
    }

    /// A blur (also in a picture whose viewBox is scaled) is the same cut into bands as drawn in one pass: bands never cut through it.
    #[test]
    fn filters_are_not_cut_by_a_band_edge() {
        let mut svg = String::from(r##"<svg xmlns="http://www.w3.org/2000/svg" width="150" height="100" viewBox="0 0 300 200"><filter id="b" x="-50%" y="-50%" width="200%" height="200%"><feGaussianBlur stdDeviation="9"/></filter><rect width="300" height="200" fill="#fff"/>"##);
        for i in 0..12 {
            let (x, y) = (20 + (i * 47) % 260, 20 + (i * 71) % 160);
            svg.push_str(&format!(r##"<circle cx="{x}" cy="{y}" r="{}" fill="#c00" filter="url(#b)"/><rect x="{}" y="{}" width="30" height="14" fill="#06c"/>"##, 14 + i % 9, x + 9, y - 7));
        }
        svg.push_str("</svg>");
        let tree = usvg::Tree::from_data(svg.as_bytes(), &usvg::Options::default()).unwrap();
        let (w, h, k) = (1200u32, 800u32, 8.0f32);
        let one = render_rgba_on(&tree, w, h, k, k, 1, 0).unwrap();
        let many = render_rgba_on(&tree, w, h, k, k, 4, 0).unwrap();
        let worst = one.iter().zip(&many).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
        assert!(worst <= 1, "bands differ from one pass by {worst}");
        let mut spans = Vec::new();
        assert!(filter_spans(tree.root(), k, &mut spans).is_some() && spans.len() == 12, "every blurred group has a span");
        // The cut points avoid the spans.
        let edges = band_edges(h, 100, &mut spans);
        assert!(edges.windows(2).all(|e| e[0] < e[1]) && *edges.last().unwrap() == h);
        assert!(edges[1..edges.len() - 1].iter().all(|&e| !spans.iter().any(|&(a, b)| (e as f32) > a && (e as f32) < b)));
    }

    #[test]
    fn transparent_art_sits_on_white() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><circle cx="5" cy="5" r="2" fill="#000"/></svg>"##;
        let img = decode(svg.as_bytes(), true).unwrap();
        assert_eq!(px(&img, 2, 2), [255, 255, 255, 255]);
        assert_eq!(px(&img, img.width / 2, img.height / 2)[..3], [0, 0, 0]);
    }

    #[test]
    fn gzip_compressed_svgz_works() {
        // gzip "stored" (uncompressed) block wrapper around the same SVG: valid gzip without a compressor.
        let data = RED_ON_BLUE.as_bytes();
        let crc = {
            let mut table = [0u32; 256];
            for i in 0..256u32 {
                let mut c = i;
                for _ in 0..8 {
                    c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
                }
                table[i as usize] = c;
            }
            !data.iter().fold(!0u32, |c, &b| table[((c ^ b as u32) & 0xFF) as usize] ^ (c >> 8))
        };
        let mut gz = vec![0x1F, 0x8B, 8, 0, 0, 0, 0, 0, 0, 255, 1];
        gz.extend((data.len() as u16).to_le_bytes());
        gz.extend((!(data.len() as u16)).to_le_bytes());
        gz.extend(data);
        gz.extend(crc.to_le_bytes());
        gz.extend((data.len() as u32).to_le_bytes());
        let img = decode(&gz, true).unwrap();
        assert_eq!(px(&img, 320, 160), [255, 0, 0, 255]);
    }

    #[test]
    fn text_renders_with_system_fonts_and_junk_is_an_error() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="60"><text x="5" y="45" font-size="48" font-family="Arial" fill="#000">Hi</text></svg>"##;
        let img = decode(svg.as_bytes(), true).unwrap();
        assert!(img.rgba.chunks_exact(4).any(|p| p[0] < 100), "some dark text pixels");
        assert!(decode(b"definitely not svg", true).is_err());
    }
}
