//! Pixel operations. Rotation is clockwise, like on screen.

/// RGBA8, straight (not premultiplied) alpha, rows top to bottom.
#[derive(Clone, Debug, PartialEq)]
pub struct Pixels {
    pub w: u32,
    pub h: u32,
    pub rgba: Vec<u8>,
}

impl Pixels {
    pub fn new(w: u32, h: u32, rgba: Vec<u8>) -> Pixels {
        assert_eq!(rgba.len(), w as usize * h as usize * 4, "pixel buffer doesn't match {w}x{h}");
        Pixels { w, h, rgba }
    }
}

/// Angle in degrees brought into 0..360.
pub fn normalize_degrees(d: f32) -> f32 {
    let r = d.rem_euclid(360.0);
    if (r - 360.0).abs() < 1e-4 { 0.0 } else { r }
}

/// A right angle (0, 90, 180, 270) as a number of clockwise quarter turns.
pub fn quarter_turns(d: f32) -> Option<u8> {
    let r = normalize_degrees(d);
    let q = (r / 90.0).round();
    ((r - q * 90.0).abs() < 1e-3).then_some((q as u8) % 4)
}

/// Size of the canvas that holds a `w` x `h` picture turned by `degrees`.
pub fn rotated_size(w: u32, h: u32, degrees: f32) -> (u32, u32) {
    if let Some(q) = quarter_turns(degrees) {
        return if q % 2 == 1 { (h, w) } else { (w, h) };
    }
    let a = degrees.to_radians();
    let (s, c) = (a.sin().abs(), a.cos().abs());
    let (fw, fh) = (w as f32, h as f32);
    (((fw * c + fh * s) - 1e-3).ceil().max(1.0) as u32, ((fw * s + fh * c) - 1e-3).ceil().max(1.0) as u32)
}

/// The picture turned clockwise by `degrees`. Right angles are exact pixel moves; other angles grow the canvas and leave
/// the corners transparent (the edges are smoothed).
pub fn rotate(src: &Pixels, degrees: f32) -> Pixels {
    match quarter_turns(degrees) {
        Some(0) => src.clone(),
        Some(q) => rotate_quarter(src, q),
        None => rotate_any(src, degrees),
    }
}

fn rotate_quarter(src: &Pixels, q: u8) -> Pixels {
    let (w, h) = (src.w as usize, src.h as usize);
    let (ow, oh) = if q % 2 == 1 { (h, w) } else { (w, h) };
    let mut out = vec![0u8; ow * oh * 4];
    parallel_rows(&mut out, ow * 4, |y, row| {
        for x in 0..ow {
            let (sx, sy) = match q {
                1 => (y, h - 1 - x),
                2 => (w - 1 - x, h - 1 - y),
                _ => (w - 1 - y, x),
            };
            row[x * 4..x * 4 + 4].copy_from_slice(&src.rgba[(sy * w + sx) * 4..(sy * w + sx) * 4 + 4]);
        }
    });
    Pixels { w: ow as u32, h: oh as u32, rgba: out }
}

fn rotate_any(src: &Pixels, degrees: f32) -> Pixels {
    let (ow, oh) = rotated_size(src.w, src.h, degrees);
    let a = degrees.to_radians();
    let (sin, cos) = (a.sin(), a.cos());
    let (w, h) = (src.w as i32, src.h as i32);
    let (scx, scy) = (src.w as f32 / 2.0, src.h as f32 / 2.0);
    let (ocx, ocy) = (ow as f32 / 2.0, oh as f32 / 2.0);
    let mut out = vec![0u8; ow as usize * oh as usize * 4];
    // Premultiplied sample of the source; outside the picture is transparent.
    let texel = |x: i32, y: i32| -> [f32; 4] {
        if x < 0 || y < 0 || x >= w || y >= h {
            return [0.0; 4];
        }
        let o = (y as usize * w as usize + x as usize) * 4;
        let a = src.rgba[o + 3] as f32;
        [src.rgba[o] as f32 * a, src.rgba[o + 1] as f32 * a, src.rgba[o + 2] as f32 * a, a]
    };
    parallel_rows(&mut out, ow as usize * 4, |y, row| {
        for x in 0..ow as usize {
            let (dx, dy) = (x as f32 + 0.5 - ocx, y as f32 + 0.5 - ocy);
            // Back to the source: undo the clockwise turn.
            let (sx, sy) = (dx * cos + dy * sin + scx - 0.5, -dx * sin + dy * cos + scy - 0.5);
            let (x0, y0) = (sx.floor(), sy.floor());
            let (fx, fy) = (sx - x0, sy - y0);
            let (x0, y0) = (x0 as i32, y0 as i32);
            let mut acc = [0.0f32; 4];
            for (dxi, dyi, wgt) in [(0, 0, (1.0 - fx) * (1.0 - fy)), (1, 0, fx * (1.0 - fy)), (0, 1, (1.0 - fx) * fy), (1, 1, fx * fy)] {
                if wgt > 0.0 {
                    let t = texel(x0 + dxi, y0 + dyi);
                    for k in 0..4 {
                        acc[k] += t[k] * wgt;
                    }
                }
            }
            let o = x * 4;
            if acc[3] > 0.0 {
                row[o] = (acc[0] / acc[3]).round().clamp(0.0, 255.0) as u8;
                row[o + 1] = (acc[1] / acc[3]).round().clamp(0.0, 255.0) as u8;
                row[o + 2] = (acc[2] / acc[3]).round().clamp(0.0, 255.0) as u8;
                row[o + 3] = acc[3].round().clamp(0.0, 255.0) as u8;
            }
        }
    });
    Pixels { w: ow, h: oh, rgba: out }
}

/// Keystone and zoom, on a canvas of the same size: the picture is a flat sheet seen from a camera; `pitch` tips the sheet
/// about the horizontal axis (top away / towards you), `yaw` about the vertical one, each -100..100 (100 = 40 degrees),
/// `zoom` (percent, 100 = none) enlarges the middle and `shift_x` / `shift_y` move the sheet on the canvas after that
/// (-100..100, 100 = half the canvas width / height). The corners the tilt leaves empty are transparent.
/// The sheet's two axes and its normal for a pitch / yaw (each -100..100 = up to 40 degrees).
fn sheet_axes(pitch: f32, yaw: f32) -> ([f32; 3], [f32; 3], [f32; 3]) {
    let (t, p) = ((pitch / 100.0 * 40.0).to_radians(), (yaw / 100.0 * 40.0).to_radians());
    let (st, ct, sp, cp) = (t.sin(), t.cos(), p.sin(), p.cos());
    // R = Ry(yaw) * Rx(pitch); its columns are the sheet's two axes and its normal.
    ([cp, 0.0, -sp], [sp * st, ct, cp * st], [sp * ct, -st, cp * ct])
}

/// Where the point (`x`, `y`) of a `w` x `h` canvas goes when `perspective` is applied with the same arguments: the other
/// direction of that function's mapping. None if the point is behind the camera (it can't be seen).
pub fn perspective_forward(w: u32, h: u32, pitch: f32, yaw: f32, zoom: f32, shift_x: f32, shift_y: f32, x: f32, y: f32) -> Option<(f32, f32)> {
    let (r1, r2, _) = sheet_axes(pitch, yaw);
    let f = 0.9 * w.max(h) as f32;
    let k = 100.0 / zoom.clamp(100.0, 400.0);
    let (cx, cy) = (w as f32 / 2.0, h as f32 / 2.0);
    // The shift is added after the projection (and its zoom), so 100 always means half the canvas.
    let (ox, oy) = (shift_x / 100.0 * w as f32 / 2.0, shift_y / 100.0 * h as f32 / 2.0);
    let (a, b) = (x - cx, y - cy);
    let xc = [a * r1[0] + b * r2[0], a * r1[1] + b * r2[1], a * r1[2] + b * r2[2]];
    let pz = xc[2] + f;
    if pz <= 1e-3 * f {
        return None;
    }
    Some((cx + ox + f * xc[0] / pz / k, cy + oy + f * xc[1] / pz / k))
}

pub fn perspective(src: &Pixels, pitch: f32, yaw: f32, zoom: f32, shift_x: f32, shift_y: f32) -> Pixels {
    let (w, h) = (src.w as usize, src.h as usize);
    if w == 0 || h == 0 || (pitch == 0.0 && yaw == 0.0 && zoom == 100.0 && shift_x == 0.0 && shift_y == 0.0) {
        return src.clone();
    }
    let (r1, r2, r3) = sheet_axes(pitch, yaw);
    let f = 0.9 * w.max(h) as f32;
    let k = 100.0 / zoom.clamp(100.0, 400.0);
    let (cx, cy) = (w as f32 / 2.0, h as f32 / 2.0);
    // Undo the shift first: it was added to the projected point.
    let (ox, oy) = (shift_x / 100.0 * w as f32 / 2.0, shift_y / 100.0 * h as f32 / 2.0);
    let texel = |x: i32, y: i32| -> [f32; 4] {
        if x < 0 || y < 0 || x >= w as i32 || y >= h as i32 {
            return [0.0; 4];
        }
        let o = (y as usize * w + x as usize) * 4;
        let a = src.rgba[o + 3] as f32;
        [src.rgba[o] as f32 * a, src.rgba[o + 1] as f32 * a, src.rgba[o + 2] as f32 * a, a]
    };
    let mut out = vec![0u8; w * h * 4];
    parallel_rows(&mut out, w * 4, |y, row| {
        for x in 0..w {
            let (u, v) = ((x as f32 + 0.5 - cx - ox) * k, (y as f32 + 0.5 - cy - oy) * k);
            let d = [u, v, f];
            let denom = d[0] * r3[0] + d[1] * r3[1] + d[2] * r3[2];
            if denom < 1e-3 * f {
                continue; // the ray never meets the tipped sheet
            }
            let lambda = f * r3[2] / denom;
            let xc = [d[0] * lambda, d[1] * lambda, d[2] * lambda - f];
            let a = xc[0] * r1[0] + xc[1] * r1[1] + xc[2] * r1[2];
            let b = xc[0] * r2[0] + xc[1] * r2[1] + xc[2] * r2[2];
            let (sx, sy) = (cx + a - 0.5, cy + b - 0.5);
            let (x0, y0) = (sx.floor(), sy.floor());
            let (fx, fy) = (sx - x0, sy - y0);
            let (x0, y0) = (x0 as i32, y0 as i32);
            let mut acc = [0.0f32; 4];
            for (dxi, dyi, wgt) in [(0, 0, (1.0 - fx) * (1.0 - fy)), (1, 0, fx * (1.0 - fy)), (0, 1, (1.0 - fx) * fy), (1, 1, fx * fy)] {
                if wgt > 0.0 {
                    let tx = texel(x0 + dxi, y0 + dyi);
                    for c in 0..4 {
                        acc[c] += tx[c] * wgt;
                    }
                }
            }
            let o = x * 4;
            if acc[3] > 0.0 {
                row[o] = (acc[0] / acc[3]).round().clamp(0.0, 255.0) as u8;
                row[o + 1] = (acc[1] / acc[3]).round().clamp(0.0, 255.0) as u8;
                row[o + 2] = (acc[2] / acc[3]).round().clamp(0.0, 255.0) as u8;
                row[o + 3] = acc[3].round().clamp(0.0, 255.0) as u8;
            }
        }
    });
    Pixels { w: src.w, h: src.h, rgba: out }
}

/// How much curvature the Fisheye slider puts into the picture: `amount` ±100 uses `|k| = FISHEYE_K` in the
/// Brown-Conrady k1 radial map `r * (1 + k * r²)`.
pub const FISHEYE_K: f32 = 0.6;

/// The Brown-Conrady k1 polynomial: where radius `r` of the source appears on the bent picture.
#[inline]
fn fisheye_polynomial(r: f32, k: f32) -> f32 {
    r * (1.0 + k * r * r)
}

/// The positive radius of the source that appears at `r` on the picture: solves `s * (1 + k * s²) = r`.
/// Newton from `r`; with one k only this is deterministic and converges in a handful of steps.
fn fisheye_undo(r: f32, k: f32) -> f32 {
    if r <= 0.0 || k <= 0.0 {
        return r.max(0.0);
    }
    let mut s = r;
    for _ in 0..16 {
        let f = s + k * s * s * s - r;
        let d = 1.0 + 3.0 * k * s * s;
        s = (s - f / d).max(0.0);
    }
    s
}

/// The pixel the fisheye radius is measured from: the middle of the picture, moved by the centre sliders
/// (`cx` / `cy` -100..100 = from the left / top edge to the right / bottom one).
fn fisheye_centre(w: u32, h: u32, cx: f32, cy: f32) -> (f32, f32) {
    let (hw, hh) = (w.saturating_sub(1) as f32 / 2.0, h.saturating_sub(1) as f32 / 2.0);
    (hw * (1.0 + cx / 100.0), hh * (1.0 + cy / 100.0))
}

/// The source point sampled for output point (`x`, `y`) of a `w` x `h` canvas. Positive amounts sample inside
/// (the picture bends / barrel); negative amounts sample outside (defish). Opposite amounts undo each other.
fn fisheye_inverse_point(w: u32, h: u32, amount: f32, cx: f32, cy: f32, x: f32, y: f32) -> (f32, f32) {
    let k = amount.abs() / 100.0 * FISHEYE_K;
    let (ccx, ccy) = fisheye_centre(w, h, cx, cy);
    let scale = (w.max(h) as f32 / 2.0).max(1.0);
    let (dx, dy) = (x - ccx, y - ccy);
    let r = (dx * dx + dy * dy).sqrt() / scale;
    if r <= 0.0 {
        return (ccx, ccy);
    }
    let rr = if amount > 0.0 { fisheye_undo(r, k) } else { fisheye_polynomial(r, k) };
    let f = rr / r;
    (ccx + dx * f, ccy + dy * f)
}

/// Where point (`x`, `y`) of a `w` x `h` source appears on the bent picture: the other direction of
/// `fisheye`. Positive amounts push points outward (barrel), negative amounts pull them in (defish).
pub fn fisheye_forward(w: u32, h: u32, amount: f32, cx: f32, cy: f32, x: f32, y: f32) -> (f32, f32) {
    let k = amount.abs() / 100.0 * FISHEYE_K;
    let (ccx, ccy) = fisheye_centre(w, h, cx, cy);
    let scale = (w.max(h) as f32 / 2.0).max(1.0);
    let (dx, dy) = (x - ccx, y - ccy);
    let r = (dx * dx + dy * dy).sqrt() / scale;
    if r <= 0.0 {
        return (ccx, ccy);
    }
    let rr = if amount > 0.0 { fisheye_polynomial(r, k) } else { fisheye_undo(r, k) };
    let f = rr / r;
    (ccx + dx * f, ccy + dy * f)
}

/// Radial lens distortion (Brown-Conrady, k1 only) on a canvas of the same size: positive `amount` bends the
/// picture (barrel / fisheye curvature), negative straightens a fisheye shot. The radius is measured from the
/// centre (`cx` / `cy` move it, 0 = the middle) and normalised so the corner is about 1.41. Corners that the
/// mapping leaves empty are transparent.
pub fn fisheye(src: &Pixels, amount: f32, cx: f32, cy: f32) -> Pixels {
    let (w, h) = (src.w as usize, src.h as usize);
    if w == 0 || h == 0 || amount == 0.0 {
        return src.clone();
    }
    let texel = |x: i32, y: i32| -> [f32; 4] {
        if x < 0 || y < 0 || x >= w as i32 || y >= h as i32 {
            return [0.0; 4];
        }
        let o = (y as usize * w + x as usize) * 4;
        let a = src.rgba[o + 3] as f32;
        [src.rgba[o] as f32 * a, src.rgba[o + 1] as f32 * a, src.rgba[o + 2] as f32 * a, a]
    };
    let mut out = vec![0u8; w * h * 4];
    parallel_rows(&mut out, w * 4, |y, row| {
        for x in 0..w {
            let (sx, sy) = fisheye_inverse_point(src.w, src.h, amount, cx, cy, x as f32, y as f32);
            let (x0, y0) = (sx.floor(), sy.floor());
            let (fx, fy) = (sx - x0, sy - y0);
            let (x0, y0) = (x0 as i32, y0 as i32);
            let mut acc = [0.0f32; 4];
            for (dxi, dyi, wgt) in [(0, 0, (1.0 - fx) * (1.0 - fy)), (1, 0, fx * (1.0 - fy)), (0, 1, (1.0 - fx) * fy), (1, 1, fx * fy)] {
                if wgt > 0.0 {
                    let tx = texel(x0 + dxi, y0 + dyi);
                    for c in 0..4 {
                        acc[c] += tx[c] * wgt;
                    }
                }
            }
            let o = x * 4;
            if acc[3] > 0.0 {
                row[o] = (acc[0] / acc[3]).round().clamp(0.0, 255.0) as u8;
                row[o + 1] = (acc[1] / acc[3]).round().clamp(0.0, 255.0) as u8;
                row[o + 2] = (acc[2] / acc[3]).round().clamp(0.0, 255.0) as u8;
                row[o + 3] = acc[3].round().clamp(0.0, 255.0) as u8;
            }
        }
    });
    Pixels { w: src.w, h: src.h, rgba: out }
}

pub fn flip_horizontal(src: &Pixels) -> Pixels {
    let w = src.w as usize;
    let mut out = vec![0u8; src.rgba.len()];
    parallel_rows(&mut out, w * 4, |y, row| {
        for x in 0..w {
            let s = (y * w + (w - 1 - x)) * 4;
            row[x * 4..x * 4 + 4].copy_from_slice(&src.rgba[s..s + 4]);
        }
    });
    Pixels { w: src.w, h: src.h, rgba: out }
}

pub fn flip_vertical(src: &Pixels) -> Pixels {
    let (w, h) = (src.w as usize, src.h as usize);
    let mut out = vec![0u8; src.rgba.len()];
    for y in 0..h {
        out[y * w * 4..(y + 1) * w * 4].copy_from_slice(&src.rgba[(h - 1 - y) * w * 4..(h - y) * w * 4]);
    }
    Pixels { w: src.w, h: src.h, rgba: out }
}

/// Composite onto an opaque background (for formats without alpha, such as JPEG). Alpha becomes 255.
pub fn flatten(p: &mut Pixels, bg: [u8; 3]) {
    for px in p.rgba.chunks_exact_mut(4) {
        let a = px[3] as u32;
        if a == 255 {
            continue;
        }
        for k in 0..3 {
            px[k] = ((px[k] as u32 * a + bg[k] as u32 * (255 - a) + 127) / 255) as u8;
        }
        px[3] = 255;
    }
}

/// Fill `buf` (rows of `stride` bytes) by calling `f(row_index, row)` on several threads.
fn parallel_rows(buf: &mut [u8], stride: usize, f: impl Fn(usize, &mut [u8]) + Sync) {
    let rows = buf.len() / stride.max(1);
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1).min(8).min(rows.max(1));
    if threads <= 1 || rows < 64 {
        for (y, row) in buf.chunks_exact_mut(stride).enumerate() {
            f(y, row);
        }
        return;
    }
    let per = rows.div_ceil(threads);
    std::thread::scope(|s| {
        for (t, chunk) in buf.chunks_mut(per * stride).enumerate() {
            let f = &f;
            s.spawn(move || {
                for (i, row) in chunk.chunks_exact_mut(stride).enumerate() {
                    f(t * per + i, row);
                }
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn perspective_forward_lands_where_the_picture_really_goes() {
        // Red = x, green = y: after the warp, the output pixel at forward(x, y) must still carry that colour.
        let (w, h) = (200u32, 160u32);
        let mut rgba = Vec::new();
        for y in 0..h {
            for x in 0..w {
                rgba.extend_from_slice(&[x as u8, y as u8, 0, 255]);
            }
        }
        let src = Pixels::new(w, h, rgba);
        for (pitch, yaw, zoom, shift_x, shift_y) in
            [(30.0, 0.0, 100.0, 0.0, 0.0), (0.0, -40.0, 100.0, 0.0, 0.0), (25.0, 20.0, 150.0, 0.0, 0.0), (25.0, 20.0, 150.0, 15.0, -10.0), (0.0, 0.0, 100.0, 20.0, -8.0)]
        {
            let out = perspective(&src, pitch, yaw, zoom, shift_x, shift_y);
            for (x, y) in [(100.0, 80.0), (60.0, 40.0), (150.0, 110.0)] {
                let Some((fx, fy)) = perspective_forward(w, h, pitch, yaw, zoom, shift_x, shift_y, x, y) else { continue };
                if fx < 2.0 || fy < 2.0 || fx > w as f32 - 3.0 || fy > h as f32 - 3.0 {
                    continue;
                }
                let o = ((fy as usize) * w as usize + fx as usize) * 4;
                assert!(out.rgba[o + 3] > 0, "{pitch} {yaw} {zoom} {shift_x} {shift_y} ({x},{y}) -> ({fx},{fy}) is empty");
                assert!((out.rgba[o] as f32 - x).abs() <= 4.0 && (out.rgba[o + 1] as f32 - y).abs() <= 4.0, "{pitch} {yaw} {zoom} {shift_x} {shift_y}: ({x},{y}) -> ({fx},{fy}) holds {:?}", &out.rgba[o..o + 2]);
            }
        }
        // No tilt, no zoom: every point stays - with shift 0 exactly where it was, and a shift only moves it.
        let (x, y) = perspective_forward(200, 160, 0.0, 0.0, 100.0, 0.0, 0.0, 37.0, 51.0).unwrap();
        assert!((x - 37.0).abs() < 1e-3 && (y - 51.0).abs() < 1e-3);
        let (x, y) = perspective_forward(200, 160, 0.0, 0.0, 100.0, 100.0, 100.0, 37.0, 51.0).unwrap();
        assert!((x - (37.0 + 100.0)).abs() < 1e-3 && (y - (51.0 + 80.0)).abs() < 1e-3, "100 = half the canvas: ({x}, {y})");
    }

    #[test]
    fn fisheye_zero_is_an_exact_copy_and_the_centre_stays_put() {
        let p = sample();
        assert_eq!(fisheye(&p, 0.0, 0.0, 0.0), p);
        let (mut rgba, w, h) = (Vec::new(), 101u32, 101u32);
        for y in 0..h {
            for x in 0..w {
                rgba.extend_from_slice(&[x as u8, y as u8, 128, 255]);
            }
        }
        let p = Pixels::new(w, h, rgba);
        let mid = ((50 * w + 50) * 4) as usize;
        for amount in [60.0, -60.0, 100.0, -100.0] {
            let out = fisheye(&p, amount, 0.0, 0.0);
            assert_eq!(&out.rgba[mid..mid + 4], &p.rgba[mid..mid + 4], "amount {amount}");
        }
    }

    #[test]
    fn fisheye_forward_undoes_the_point_the_inverse_mapping_samples() {
        let (w, h) = (201u32, 151u32);
        let points = [(0.0f32, 0.0f32), (50.0, 40.0), (200.0, 150.0), (100.0, 75.0), (170.0, 20.0)];
        for amount in [-100.0f32, -60.0, -20.0, 20.0, 60.0, 100.0] {
            for (x, y) in points {
                let (sx, sy) = fisheye_inverse_point(w, h, amount, 0.0, 0.0, x, y);
                let (fx, fy) = fisheye_forward(w, h, amount, 0.0, 0.0, sx, sy);
                assert!((fx - x).abs() < 2e-3 && (fy - y).abs() < 2e-3, "{amount}: ({x},{y}) -> ({sx},{sy}) -> ({fx},{fy})");
            }
        }
    }

    #[test]
    fn bending_then_defishing_brings_a_straight_line_back() {
        let (w, h) = (160u32, 120u32);
        let line_y = 30u32;
        let mut rgba = Vec::new();
        for y in 0..h {
            for x in 0..w {
                let g = (x * 255 / (w - 1)) as u8;
                let on_line = (line_y - 2..=line_y + 2).contains(&y);
                let px = if on_line { [255, 255, 255, 255] } else { [g, g, g, 255] };
                rgba.extend_from_slice(&px);
            }
        }
        let p = Pixels::new(w, h, rgba);
        // The first pass must really bend the line (otherwise the round trip below tests nothing).
        let bent = fisheye(&p, 60.0, 0.0, 0.0);
        let line_at = |img: &Pixels, x: u32| {
            let mut best = (0u32, 0u8);
            for y in 10..110 {
                let v = img.rgba[((y * w + x) * 4) as usize];
                if v > best.1 {
                    best = (y, v);
                }
            }
            best.0 as i32
        };
        let straight_level = line_at(&bent, 80);
        assert!(line_at(&bent, 40).abs_diff(straight_level) > 1 || line_at(&bent, 120).abs_diff(straight_level) > 1, "the bend left the line straight");
        let back = fisheye(&bent, -60.0, 0.0, 0.0);
        // The outer ring samples beyond the bent picture; compare the part that stays inside.
        let (mut se, mut n) = (0.0f64, 0u64);
        for y in 20..100 {
            for x in 50..110 {
                let o = ((y * w + x) * 4) as usize;
                for c in 0..3 {
                    let d = back.rgba[o + c] as f64 - p.rgba[o + c] as f64;
                    se += d * d;
                    n += 1;
                }
            }
        }
        let mse = se / n as f64;
        let psnr = 10.0 * (255.0 * 255.0 / mse.max(1e-9)).log10();
        assert!(psnr > 22.0, "round trip PSNR {psnr:.1} dB");
        // The line itself is straight again, in the middle where the mapping is inside the picture.
        for x in 50..110 {
            let y = line_at(&back, x);
            assert!((y - line_y as i32).abs() <= 2, "column {x} put the line at {y}");
        }
    }

    #[test]
    fn fisheye_is_centred_and_radial() {
        let (w, h) = (101u32, 101u32);
        let centre = (50.0f32, 50.0f32);
        for amount in [60.0f32, -60.0] {
            assert_eq!(fisheye_inverse_point(w, h, amount, 0.0, 0.0, centre.0, centre.1), centre);
            assert_eq!(fisheye_forward(w, h, amount, 0.0, 0.0, centre.0, centre.1), centre);
        }
        // Displacement grows with the strength, in both directions.
        for sign in [1.0f32, -1.0] {
            let distance = |a: f32| {
                let (x, y) = fisheye_forward(w, h, sign * a, 0.0, 0.0, 0.0, 0.0);
                ((x - centre.0).powi(2) + (y - centre.1).powi(2)).sqrt()
            };
            let base = centre.0 * 2f32.sqrt();
            let (d20, d60, d100) = ((distance(20.0) - base).abs(), (distance(60.0) - base).abs(), (distance(100.0) - base).abs());
            assert!(d20 < d60 && d60 < d100, "sign {sign}: {d20} {d60} {d100}");
        }
        // A square picture moves all four corners by the same amount: the map is radial.
        for amount in [60.0f32, -60.0] {
            let q = [(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0)].map(|(x, y)| fisheye_forward(w, h, amount, 0.0, 0.0, x, y));
            let d = |p: (f32, f32)| ((p.0 - centre.0).powi(2) + (p.1 - centre.1).powi(2)).sqrt();
            for corner in q {
                assert!((d(corner) - d(q[0])).abs() < 1e-3, "{amount}: {q:?}");
            }
        }
    }

    #[test]
    fn fisheye_centre_moves_the_radius_and_the_chosen_centre_stays_put() {
        let (w, h) = (201u32, 151u32);
        // Centre 0 is the middle, 100 an edge (the tests above run at 0 and are unchanged by the new arguments).
        for (cx, cy) in [(0.0f32, 0.0f32), (60.0, -40.0), (-100.0, 100.0)] {
            let centre = ((w - 1) as f32 / 2.0 * (1.0 + cx / 100.0), (h - 1) as f32 / 2.0 * (1.0 + cy / 100.0));
            for amount in [60.0f32, -60.0] {
                assert_eq!(fisheye_inverse_point(w, h, amount, cx, cy, centre.0, centre.1), centre);
                assert_eq!(fisheye_forward(w, h, amount, cx, cy, centre.0, centre.1), centre);
                // Forward still undoes the inverse with the centre away from the middle.
                for (x, y) in [(30.0f32, 120.0f32), (190.0, 10.0), (100.0, 75.0)] {
                    let (sx, sy) = fisheye_inverse_point(w, h, amount, cx, cy, x, y);
                    let (fx, fy) = fisheye_forward(w, h, amount, cx, cy, sx, sy);
                    assert!((fx - x).abs() < 4e-3 && (fy - y).abs() < 4e-3, "{cx},{cy} {amount}: ({x},{y}) -> ({sx},{sy}) -> ({fx},{fy})");
                }
            }
        }
        // 100 is really the edge: the centre sits at the last pixel.
        assert_eq!(fisheye_centre(201, 151, 100.0, 100.0), (200.0, 150.0));
        assert_eq!(fisheye_centre(201, 151, -100.0, -100.0), (0.0, 0.0));
        assert_eq!(fisheye_centre(201, 151, 0.0, 0.0), (100.0, 75.0));
    }

    /// 3x2 picture with a distinct colour per pixel: red channel = x + 10*y.
    fn sample() -> Pixels {
        let mut rgba = Vec::new();
        for y in 0..2u8 {
            for x in 0..3u8 {
                rgba.extend_from_slice(&[x + 10 * y, 0, 0, 255]);
            }
        }
        Pixels::new(3, 2, rgba)
    }

    fn reds(p: &Pixels) -> Vec<u8> {
        p.rgba.chunks_exact(4).map(|c| c[0]).collect()
    }

    #[test]
    fn quarter_turns_move_pixels_clockwise() {
        let p = sample(); // rows: [0 1 2] / [10 11 12]
        let cw = rotate(&p, 90.0);
        assert_eq!((cw.w, cw.h), (2, 3));
        assert_eq!(reds(&cw), vec![10, 0, 11, 1, 12, 2], "first column of the source (top to bottom) becomes the top row, right to left... read as rows");
        let half = rotate(&p, 180.0);
        assert_eq!(reds(&half), vec![12, 11, 10, 2, 1, 0]);
        let ccw = rotate(&p, -90.0);
        assert_eq!((ccw.w, ccw.h), (2, 3));
        assert_eq!(reds(&ccw), vec![2, 12, 1, 11, 0, 10]);
        assert_eq!(rotate(&p, 360.0), p);
        assert_eq!(rotate(&rotate(&p, 90.0), 270.0), p);
    }

    #[test]
    fn four_quarter_turns_are_the_identity_for_bigger_pictures() {
        let (w, h) = (130u32, 97u32);
        let rgba: Vec<u8> = (0..w * h * 4).map(|i| (i * 7 % 251) as u8).collect();
        let p = Pixels::new(w, h, rgba);
        let r = rotate(&rotate(&rotate(&rotate(&p, 90.0), 90.0), 90.0), 90.0);
        assert_eq!(r, p);
    }

    #[test]
    fn canvas_for_45_degrees_holds_the_whole_picture() {
        let (w, h) = rotated_size(100, 100, 45.0);
        assert!((w as i32 - 142).abs() <= 1 && (h as i32 - 142).abs() <= 1, "{w}x{h}");
        assert_eq!(rotated_size(300, 200, 90.0), (200, 300));
        assert_eq!(rotated_size(300, 200, 180.0), (300, 200));
        let (w2, h2) = rotated_size(300, 200, 45.0);
        assert_eq!(w2, h2, "a 45 degree turn gives a square-ish canvas: (w+h)/sqrt2 both ways");
    }

    #[test]
    fn rotating_45_keeps_the_centre_and_leaves_the_corners_transparent() {
        let (w, h) = (64u32, 64u32);
        let mut rgba = vec![0u8; (w * h * 4) as usize];
        for px in rgba.chunks_exact_mut(4) {
            px.copy_from_slice(&[200, 100, 50, 255]);
        }
        let r = rotate(&Pixels::new(w, h, rgba), 45.0);
        let at = |x: u32, y: u32| &r.rgba[((y * r.w + x) * 4) as usize..((y * r.w + x) * 4) as usize + 4];
        assert_eq!(at(r.w / 2, r.h / 2), &[200, 100, 50, 255], "the middle is untouched");
        assert_eq!(at(0, 0)[3], 0, "the canvas corner is empty");
        assert_eq!(at(r.w - 1, r.h - 1)[3], 0);
        // The middle of each canvas edge is a corner of the picture: still covered.
        assert!(at(r.w / 2, 2)[3] > 128);
    }

    #[test]
    fn eight_turns_of_45_return_close_to_the_start() {
        // A smooth gradient survives the resampling well enough (this checks direction and centring, not exactness).
        let (w, h) = (80u32, 60u32);
        let mut rgba = Vec::new();
        for y in 0..h {
            for x in 0..w {
                rgba.extend_from_slice(&[(x * 3) as u8, (y * 4) as u8, 128, 255]);
            }
        }
        let p = Pixels::new(w, h, rgba);
        let r = rotate(&p, 45.0);
        // 45 clockwise then 315 clockwise: back to upright, on a bigger canvas. Compare the central region.
        let back = rotate(&r, -45.0);
        let (ox, oy) = ((back.w - w) / 2, (back.h - h) / 2);
        let mut worst = 0i32;
        for y in 8..h - 8 {
            for x in 8..w - 8 {
                let a = &p.rgba[((y * w + x) * 4) as usize..][..3];
                let b = &back.rgba[(((y + oy) * back.w + x + ox) * 4) as usize..][..3];
                for k in 0..3 {
                    worst = worst.max((a[k] as i32 - b[k] as i32).abs());
                }
            }
        }
        assert!(worst <= 14, "round trip drifted by {worst}");
    }

    #[test]
    fn flips_and_flatten() {
        let p = sample();
        assert_eq!(reds(&flip_horizontal(&p)), vec![2, 1, 0, 12, 11, 10]);
        assert_eq!(reds(&flip_vertical(&p)), vec![10, 11, 12, 0, 1, 2]);
        let mut t = Pixels::new(1, 2, vec![255, 0, 0, 0, 255, 0, 0, 255]);
        flatten(&mut t, [0, 0, 255]);
        assert_eq!(t.rgba, vec![0, 0, 255, 255, 255, 0, 0, 255], "transparent becomes the background, opaque is kept");
    }

    #[test]
    fn angles_normalise() {
        assert_eq!(normalize_degrees(-45.0), 315.0);
        assert_eq!(normalize_degrees(405.0), 45.0);
        assert_eq!(quarter_turns(270.0), Some(3));
        assert_eq!(quarter_turns(-90.0), Some(3));
        assert_eq!(quarter_turns(45.0), None);
    }
}
