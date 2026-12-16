//! Contact sheets: the selected pictures (or a folder) as one PNG grid with file-name captions.
//!
//! Pure pixels in, pure pixels out: `compose_sheet` does no I/O, so the layout is unit-tested on synthetic pictures.
//! The caller loads the cached thumbnails and encodes the result (`tools.rs::make_contact_sheet`).

use nv_codecs::Image;
use nv_editor::raster::Pixels;
use nv_editor::resample::{resize, Algo};

/// Margin around the grid and gap between cells, in output pixels (the gallery's tiles use the same rhythm).
pub const MARGIN: u32 = 8;
pub const GAP: u32 = 8;
/// Height of the caption strip below each picture, when captions are on.
pub const CAPTION_H: u32 = 22;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SheetOpts {
    /// Pictures across (the dialog offers 2..=8; the pure function accepts 1..=32).
    pub columns: u32,
    /// Side of the square picture box, in output pixels.
    pub cell: u32,
    /// Draw the file name under each picture.
    pub caption: bool,
    /// The tile background colour (sRGB), opaque.
    pub background: [u8; 3],
}

impl Default for SheetOpts {
    fn default() -> Self {
        SheetOpts { columns: 4, cell: 160, caption: true, background: [0x2A, 0x2C, 0x30] }
    }
}

/// Lay `pictures` out as one grid. `Err` when there is nothing to draw (and when the requested grid would be absurdly
/// large, so a bad dialog value can't ask for gigabytes).
pub fn compose_sheet(pictures: &[(Image, String)], opts: SheetOpts) -> Result<Pixels, String> {
    if pictures.is_empty() {
        return Err("no pictures for a contact sheet".into());
    }
    // Never leave empty columns on the right when there are fewer pictures than asked for (1 picture = 1 x 1).
    let columns = opts.columns.clamp(1, 32).min(pictures.len() as u32);
    let cell = opts.cell.clamp(16, 1024);
    let caption_h = if opts.caption { CAPTION_H } else { 0 };
    let tile_h = cell + caption_h;
    let rows = (pictures.len() as u32).div_ceil(columns);
    let width = MARGIN
        .checked_mul(2)
        .and_then(|m| m.checked_add(columns.checked_mul(cell)?))
        .and_then(|w| w.checked_add((columns - 1).checked_mul(GAP)?))
        .ok_or("the contact sheet is too large")?;
    let height = MARGIN
        .checked_mul(2)
        .and_then(|m| m.checked_add(rows.checked_mul(tile_h)?))
        .and_then(|h| h.checked_add((rows - 1).checked_mul(GAP)?))
        .ok_or("the contact sheet is too large")?;
    // A 1024 px cell across 32 columns is nowhere near this, but keep the guard for hand-edited values.
    if width > 100_000 || height > 100_000 || width as u64 * height as u64 > 1_000_000_000 {
        return Err(format!("{width}x{height} is too large for a contact sheet"));
    }

    let mut out = Pixels::new(width, height, vec![255u8; width as usize * height as usize * 4]);
    for px in out.rgba.chunks_exact_mut(4) {
        px[..3].copy_from_slice(&opts.background);
    }

    for (i, (img, name)) in pictures.iter().enumerate() {
        let col = i as u32 % columns;
        let row = i as u32 / columns;
        let cell_x = MARGIN + col * (cell + GAP);
        let cell_y = MARGIN + row * (tile_h + GAP);
        draw_picture(&mut out, img, cell_x, cell_y, cell);
        if opts.caption {
            draw_caption(&mut out, name, cell_x, cell_y + cell, cell, caption_h);
        }
    }
    Ok(out)
}

/// The picture scaled to fit the square cell and centred in it, its aspect ratio kept.
fn draw_picture(out: &mut Pixels, img: &Image, x: u32, y: u32, cell: u32) {
    if img.width == 0 || img.height == 0 {
        return;
    }
    let scale = (cell as f64 / img.width as f64).min(cell as f64 / img.height as f64);
    let w = ((img.width as f64 * scale).round() as u32).clamp(1, cell);
    let h = ((img.height as f64 * scale).round() as u32).clamp(1, cell);
    let src = Pixels::new(img.width, img.height, img.rgba.clone());
    let scaled = if w == img.width && h == img.height { src } else { resize(&src, w, h, Algo::Lanczos) };
    blit(out, &scaled, x + (cell - w) / 2, y + (cell - h) / 2);
}

/// The file name as white letters with a shadow, scaled to fit the cell width and the caption strip.
fn draw_caption(out: &mut Pixels, name: &str, x: u32, y: u32, cell: u32, caption_h: u32) {
    let Some((w, h, rgba)) = nv_win::text::watermark_bitmap(name) else { return };
    if w == 0 || h == 0 || caption_h < 4 || cell < 4 {
        return;
    }
    let mark = Pixels::new(w, h, rgba);
    let max_w = (cell - 4).max(1);
    let max_h = (caption_h - 4).max(1);
    let scale = (max_w as f32 / w as f32).min(max_h as f32 / h as f32);
    let mw = ((w as f32 * scale).round() as u32).clamp(1, max_w);
    let mh = ((h as f32 * scale).round() as u32).clamp(1, max_h);
    let scaled = resize(&mark, mw, mh, Algo::Lanczos);
    blit(out, &scaled, x + (cell - mw) / 2, y + (caption_h - mh) / 2);
}

/// Alpha-composite `src` onto `dst` at (`ox`, `oy`), clipping at the edges.
fn blit(dst: &mut Pixels, src: &Pixels, ox: u32, oy: u32) {
    let (dw, dh) = (dst.w as i64, dst.h as i64);
    for sy in 0..src.h as i64 {
        let py = oy as i64 + sy;
        if py < 0 || py >= dh {
            continue;
        }
        for sx in 0..src.w as i64 {
            let px = ox as i64 + sx;
            if px < 0 || px >= dw {
                continue;
            }
            let s = ((sy * src.w as i64 + sx) * 4) as usize;
            let d = ((py * dw + px) * 4) as usize;
            blend(&mut dst.rgba[d..d + 4], &src.rgba[s..s + 4]);
        }
    }
}

fn blend(dst: &mut [u8], src: &[u8]) {
    let a = src[3] as f32 / 255.0;
    if a <= 0.0 {
        return;
    }
    let da = dst[3] as f32 / 255.0;
    let out_a = a + da * (1.0 - a);
    for c in 0..3 {
        let v = (src[c] as f32 * a + dst[c] as f32 * da * (1.0 - a)) / out_a.max(1e-6);
        dst[c] = (v + 0.5).clamp(0.0, 255.0) as u8;
    }
    dst[3] = (out_a * 255.0 + 0.5).min(255.0) as u8;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(w: u32, h: u32, colour: [u8; 4]) -> Image {
        Image::new(w, h, colour.iter().copied().cycle().take((w * h * 4) as usize).collect())
    }

    fn pixel(p: &Pixels, x: u32, y: u32) -> [u8; 4] {
        let o = ((y * p.w + x) * 4) as usize;
        [p.rgba[o], p.rgba[o + 1], p.rgba[o + 2], p.rgba[o + 3]]
    }

    /// The bounding box (x0, y0, x1, y1) of pixels inside `rect` that differ from the background. `None` when empty.
    fn bbox(p: &Pixels, bg: [u8; 3], rect: (u32, u32, u32, u32)) -> Option<(u32, u32, u32, u32)> {
        let (x0, y0, w, h) = rect;
        let (mut lo_x, mut lo_y, mut hi_x, mut hi_y) = (u32::MAX, u32::MAX, 0, 0);
        for y in y0..(y0 + h).min(p.h) {
            for x in x0..(x0 + w).min(p.w) {
                let px = pixel(p, x, y);
                if px[..3] != bg || px[3] != 255 {
                    lo_x = lo_x.min(x);
                    lo_y = lo_y.min(y);
                    hi_x = hi_x.max(x + 1);
                    hi_y = hi_y.max(y + 1);
                }
            }
        }
        (lo_x != u32::MAX).then_some((lo_x, lo_y, hi_x, hi_y))
    }

    #[test]
    fn one_picture_makes_a_one_by_one_grid() {
        let pics = vec![(solid(100, 100, [255, 0, 0, 255]), "one.jpg".to_string())];
        let opts = SheetOpts { columns: 4, cell: 160, caption: false, background: [0, 0, 0] };
        let out = compose_sheet(&pics, opts).unwrap();
        assert_eq!((out.w, out.h), (MARGIN * 2 + 160, MARGIN * 2 + 160));
        let b = bbox(&out, [0, 0, 0], (MARGIN, MARGIN, 160, 160)).unwrap();
        assert_eq!((b.2 - b.0, b.3 - b.1), (160, 160));
    }

    #[test]
    fn cells_keep_each_pictures_aspect_ratio() {
        let pics = vec![
            (solid(200, 100, [255, 0, 0, 255]), "wide.jpg".to_string()),
            (solid(100, 200, [255, 0, 0, 255]), "tall.jpg".to_string()),
            (solid(100, 100, [255, 0, 0, 255]), "square.jpg".to_string()),
        ];
        let opts = SheetOpts { columns: 3, cell: 160, caption: false, background: [0, 0, 0] };
        let out = compose_sheet(&pics, opts).unwrap();
        assert_eq!((out.w, out.h), (MARGIN * 2 + 3 * 160 + 2 * GAP, MARGIN * 2 + 160));
        let cell_x = |i: u32| MARGIN + i * (160 + GAP);
        let size = |i: u32| {
            let b = bbox(&out, [0, 0, 0], (cell_x(i), MARGIN, 160, 160)).unwrap();
            (b.2 - b.0, b.3 - b.1)
        };
        assert_eq!(size(0), (160, 80), "200 x 100 fills the width, letterboxed");
        assert_eq!(size(1), (80, 160), "100 x 200 fills the height");
        assert_eq!(size(2), (160, 160));
        // The first picture is centred in its cell: the empty bands above and below are the same height.
        let b = bbox(&out, [0, 0, 0], (cell_x(0), MARGIN, 160, 160)).unwrap();
        assert_eq!(b.1 - MARGIN, MARGIN + 160 - b.3);
    }

    #[test]
    fn a_caption_fills_its_strip_only_when_asked() {
        let with = compose_sheet(&[(solid(100, 100, [255, 0, 0, 255]), "photo.jpg".to_string())], SheetOpts { columns: 1, cell: 160, caption: true, background: [0, 0, 0] }).unwrap();
        assert_eq!(with.h, MARGIN * 2 + 160 + CAPTION_H);
        let strip = (MARGIN, MARGIN + 160, 160, CAPTION_H);
        assert!(bbox(&with, [0, 0, 0], strip).is_some(), "the caption strip has letters in it");

        let without = compose_sheet(&[(solid(100, 100, [255, 0, 0, 255]), "photo.jpg".to_string())], SheetOpts { columns: 1, cell: 160, caption: false, background: [0, 0, 0] }).unwrap();
        assert_eq!(without.h, MARGIN * 2 + 160, "no strip when captions are off");
    }

    #[test]
    fn an_odd_last_row_has_no_phantom_cells() {
        let pics: Vec<(Image, String)> = (0..5).map(|i| (solid(100, 100, [255, 0, 0, 255]), format!("p{i}.jpg"))).collect();
        let out = compose_sheet(&pics, SheetOpts { columns: 2, cell: 160, caption: false, background: [0, 0, 0] }).unwrap();
        assert_eq!((out.w, out.h), (MARGIN * 2 + 2 * 160 + GAP, MARGIN * 2 + 3 * 160 + 2 * GAP));
        let last_y = MARGIN + 2 * (160 + GAP);
        assert!(bbox(&out, [0, 0, 0], (MARGIN, last_y, 160, 160)).is_some(), "the fifth picture is in the last row");
        assert!(bbox(&out, [0, 0, 0], (MARGIN + 160 + GAP, last_y, 160, 160)).is_none(), "nothing is drawn in the empty half of the last row");
    }

    #[test]
    fn no_pictures_is_an_error() {
        assert!(compose_sheet(&[], SheetOpts::default()).is_err());
    }
}
