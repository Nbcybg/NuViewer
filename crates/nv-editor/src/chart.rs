//! The classic 24-patch ColorChecker: where its patches are in a picture and the 3x3 colour correction that
//! brings them back to their published values.
//!
//! This is the arithmetic behind NuEditor's **Colour checker** tool (the four corners, the patch means, the
//! least-squares solve). It works on plain pixels, so it is unit-tested without a window. The reference bytes are
//! the ColorChecker 2005 sRGB set published by BabelColor (Danny Pascale), "RGB Coordinates of the Macbeth
//! ColorChecker", Table 2 (sRGB, 8-bit, D65):
//! <https://babelcolor.com/index_htm_files/RGB%20Coordinates%20of%20the%20Macbeth%20ColorChecker.pdf>
//! The same 24 triplets are reproduced by Colour-Science's `colour.characterisation` ColorChecker 2005 data.
//!
//! The order is the chart's own layout: 6 columns, 4 rows, left to right and top to bottom. Row 1 is dark skin
//! to bluish green, row 4 is white to black.
//!
//! The correction is a plain row-major 3x3 matrix applied in **linear light**. It has no offset term and no fourth
//! row: a chart photograph's cast, cross-talk and saturation error are close enough to linear over the sRGB range,
//! and a minimal matrix is easier to explain and to keep stable than a 3x4 fit.

use crate::raster::Pixels;

/// Columns and rows of the classic chart.
pub const COLS: usize = 6;
pub const ROWS: usize = 4;
pub const PATCHES: usize = COLS * ROWS;

/// The ColorChecker 2005 sRGB values (8-bit), in the chart's layout (6 across, 4 down). Source in the module comment.
pub const PATCHES_SRGB: [[u8; 3]; PATCHES] = [
    [115, 82, 68],   // 1  dark skin
    [194, 150, 130], // 2  light skin
    [98, 122, 157],  // 3  blue sky
    [87, 108, 67],   // 4  foliage
    [133, 128, 177], // 5  blue flower
    [103, 189, 170], // 6  bluish green
    [214, 126, 44],  // 7  orange
    [80, 91, 166],   // 8  purplish blue
    [193, 90, 99],   // 9  moderate red
    [94, 60, 108],   // 10 purple
    [157, 188, 64],  // 11 yellow green
    [224, 163, 46],  // 12 orange yellow
    [56, 61, 150],   // 13 blue
    [70, 148, 73],   // 14 green
    [175, 54, 60],   // 15 red
    [231, 199, 31],  // 16 yellow
    [187, 86, 149],  // 17 magenta
    [8, 133, 161],   // 18 cyan
    [243, 243, 242], // 19 white
    [200, 200, 200], // 20 neutral 8
    [160, 160, 160], // 21 neutral 6.5
    [122, 122, 121], // 22 neutral 5
    [85, 85, 85],    // 23 neutral 3.5
    [52, 52, 52],    // 24 black
];

/// A channel at or above this (8-bit average) counts as clipped: the chart is telling us less than it could.
const CLIPPED_AT: f32 = 254.0;

/// The chart's own shape is about 1.49 (6 square patches across, 4 down). A click quad far from that is not a chart.
const ASPECT_MIN: f32 = 0.8;
const ASPECT_MAX: f32 = 2.5;

/// The sRGB byte -> linear-light value (the same curve the engine and the picker use).
pub fn srgb_to_linear(v: u8) -> f32 {
    let c = v as f32 / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// The published patches in linear light, in the same order as [`PATCHES_SRGB`].
pub fn linear_reference() -> [[f32; 3]; PATCHES] {
    PATCHES_SRGB.map(|p| [srgb_to_linear(p[0]), srgb_to_linear(p[1]), srgb_to_linear(p[2])])
}

fn dist(a: (f32, f32), b: (f32, f32)) -> f32 {
    ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt()
}

fn lerp(a: (f32, f32), b: (f32, f32), t: f32) -> (f32, f32) {
    (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t)
}

/// Average width and height of the quad, in the same units as the corners.
fn quad_size(c: &[(f32, f32); 4]) -> (f32, f32) {
    let w = (dist(c[0], c[1]) + dist(c[3], c[2])) * 0.5;
    let h = (dist(c[0], c[3]) + dist(c[1], c[2])) * 0.5;
    (w, h)
}

/// The 24 patch centres of the quad, given the chart's four **outer** corners in the order top-left, top-right,
/// bottom-right, bottom-left (as the chart lies on screen). The grid is a bilinear map of the quad; `None` when
/// the corners are not a convex rectangle-ish quad in that order.
pub fn patch_centers(corners: [(f32, f32); 4]) -> Option<Vec<(f32, f32)>> {
    // Convexity and order in one test: walking the four edges, every turn must go the same way. A swapped or
    // repeated corner, or one that lies inside the others, flips a turn and is refused.
    let mut sign = 0.0f32;
    for i in 0..4 {
        let a = corners[i];
        let b = corners[(i + 1) % 4];
        let c = corners[(i + 2) % 4];
        let cross = (b.0 - a.0) * (c.1 - b.1) - (b.1 - a.1) * (c.0 - b.0);
        if cross.abs() < 1e-3 {
            return None;
        }
        if sign == 0.0 {
            sign = cross;
        } else if sign * cross < 0.0 {
            return None;
        }
    }
    let (w, h) = quad_size(&corners);
    if w < 4.0 || h < 4.0 {
        return None;
    }
    // Either orientation: a picture turned by 90 degrees puts the chart on its side, and that is still a chart.
    let ratio = w / h;
    if !((ASPECT_MIN..=ASPECT_MAX).contains(&ratio) || (ASPECT_MIN..=ASPECT_MAX).contains(&(1.0 / ratio))) {
        return None;
    }
    let [tl, tr, br, bl] = corners;
    let mut out = Vec::with_capacity(PATCHES);
    for row in 0..ROWS {
        let v = (row as f32 + 0.5) / ROWS as f32;
        let left = lerp(tl, bl, v);
        let right = lerp(tr, br, v);
        for col in 0..COLS {
            let u = (col as f32 + 0.5) / COLS as f32;
            out.push(lerp(left, right, u));
        }
    }
    Some(out)
}

/// What one chart measurement found: each patch's average in linear light and whether any patch channel was clipped.
#[derive(Clone, Debug, PartialEq)]
pub struct Measured {
    pub linear: [[f32; 3]; PATCHES],
    /// A patch channel's 8-bit average is at or above 254: the correction can only be approximate there.
    pub clipped: bool,
}

/// Average each patch's **central 40%** in linear light. `corners` are in pixels of `img`, in the same order as
/// [`patch_centers`]. `None` when the quad is not usable or a patch falls outside the picture.
pub fn measure(img: &Pixels, corners: [(f32, f32); 4]) -> Option<Measured> {
    let centers = patch_centers(corners)?;
    let (qw, qh) = quad_size(&corners);
    let (cell_w, cell_h) = (qw / COLS as f32, qh / ROWS as f32);
    // 40% of a patch: a half-window of 0.2 cells each way.
    let half_x = (cell_w * 0.2).max(0.5);
    let half_y = (cell_h * 0.2).max(0.5);
    let mut linear = [[0.0f32; 3]; PATCHES];
    let mut clipped = false;
    for (k, &(cx, cy)) in centers.iter().enumerate() {
        let x0 = ((cx - half_x).floor() as i64).max(0);
        let x1 = ((cx + half_x).ceil() as i64).min(img.w as i64 - 1);
        let y0 = ((cy - half_y).floor() as i64).max(0);
        let y1 = ((cy + half_y).ceil() as i64).min(img.h as i64 - 1);
        if x1 < x0 || y1 < y0 {
            return None;
        }
        let mut sums = [0.0f64; 3];
        let mut bytes = [0.0f64; 3];
        let mut n = 0.0f64;
        for y in y0..=y1 {
            for x in x0..=x1 {
                let i = ((y as usize * img.w as usize) + x as usize) * 4;
                for c in 0..3 {
                    let b = img.rgba[i + c];
                    bytes[c] += b as f64;
                    sums[c] += srgb_to_linear(b) as f64;
                }
                n += 1.0;
            }
        }
        if n == 0.0 {
            return None;
        }
        for c in 0..3 {
            linear[k][c] = (sums[c] / n) as f32;
            if (bytes[c] / n) as f32 >= CLIPPED_AT {
                clipped = true;
            }
        }
    }
    Some(Measured { linear, clipped })
}

fn det3(m: &[f64; 9]) -> f64 {
    m[0] * (m[4] * m[8] - m[5] * m[7]) - m[1] * (m[3] * m[8] - m[5] * m[6]) + m[2] * (m[3] * m[7] - m[4] * m[6])
}

/// The inverse of a 3x3 matrix (row-major) by Cramer's rule; `None` when it is singular.
fn inv3(m: &[f64; 9], det: f64) -> Option<[f64; 9]> {
    if !det.is_finite() || det.abs() < 1e-12 {
        return None;
    }
    let r = 1.0 / det;
    Some([
        (m[4] * m[8] - m[5] * m[7]) * r,
        (m[2] * m[7] - m[1] * m[8]) * r,
        (m[1] * m[5] - m[2] * m[4]) * r,
        (m[5] * m[6] - m[3] * m[8]) * r,
        (m[0] * m[8] - m[2] * m[6]) * r,
        (m[2] * m[3] - m[0] * m[5]) * r,
        (m[3] * m[7] - m[4] * m[6]) * r,
        (m[1] * m[6] - m[0] * m[7]) * r,
        (m[0] * m[4] - m[1] * m[3]) * r,
    ])
}

/// Least-squares solve of `M * measured` ≈ `reference`, row-major, one 3x3 normal system per output channel.
///
/// `None` when the 24 measured colours do not span three dimensions (a flat or single-hue "chart"): the normal
/// matrix is singular and a matrix would only amplify noise.
pub fn solve(measured: &[[f32; 3]; PATCHES], reference: &[[f32; 3]; PATCHES]) -> Option<[f32; 9]> {
    // A^T A, symmetric.
    let mut n = [0.0f64; 9];
    for a in measured {
        for i in 0..3 {
            for j in 0..3 {
                n[i * 3 + j] += a[i] as f64 * a[j] as f64;
            }
        }
    }
    let det = det3(&n);
    if !det.is_finite() || det.abs() < 1e-9 {
        return None;
    }
    let inv = inv3(&n, det)?;
    let mut out = [0.0f32; 9];
    for c in 0..3 {
        let mut rhs = [0.0f64; 3];
        for (i, a) in measured.iter().enumerate() {
            for j in 0..3 {
                rhs[j] += a[j] as f64 * reference[i][c] as f64;
            }
        }
        for j in 0..3 {
            out[c * 3 + j] = (inv[j * 3] * rhs[0] + inv[j * 3 + 1] * rhs[1] + inv[j * 3 + 2] * rhs[2]) as f32;
        }
    }
    out.iter().all(|v| v.is_finite()).then_some(out)
}

/// Is this matrix (row-major) the identity within float noise? An identity correction is treated as "no matrix":
/// the engine can keep its fast path and the pair file leaves it out.
pub fn matrix_is_identity(m: &[f32; 9]) -> bool {
    const I: [f32; 9] = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];
    m.iter().zip(I).all(|(a, b)| (a - b).abs() < 1e-6)
}

/// The largest diagonal change of the matrix, as (channel, EV): what the success toast reports.
pub fn largest_diagonal_ev(m: &[f32; 9]) -> (usize, f32) {
    let mut best = (0usize, 0.0f32);
    for c in 0..3 {
        let ev = m[c * 3 + c].abs().max(1e-6).log2();
        if ev.abs() > best.1.abs() {
            best = (c, ev);
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    fn patch_chart(cell: u32, mut colour: impl FnMut([u8; 3]) -> [u8; 3]) -> Pixels {
        let (w, h) = (COLS as u32 * cell, ROWS as u32 * cell);
        let mut rgba = vec![0u8; (w * h * 4) as usize];
        for row in 0..ROWS {
            for col in 0..COLS {
                let c = colour(PATCHES_SRGB[row * COLS + col]);
                for y in row * cell as usize..(row + 1) * cell as usize {
                    for x in col * cell as usize..(col + 1) * cell as usize {
                        let i = (y * w as usize + x) * 4;
                        rgba[i..i + 4].copy_from_slice(&[c[0], c[1], c[2], 255]);
                    }
                }
            }
        }
        Pixels::new(w, h, rgba)
    }

    fn corners_of(cell: u32) -> [(f32, f32); 4] {
        let (w, h) = ((COLS as u32 * cell) as f32, (ROWS as u32 * cell) as f32);
        [(0.0, 0.0), (w, 0.0), (w, h), (0.0, h)]
    }

    fn encode(v: f32) -> u8 {
        let l = v.clamp(0.0, 1.0);
        let s = if l <= 0.0031308 { l * 12.92 } else { 1.055 * l.powf(1.0 / 2.4) - 0.055 };
        (s * 255.0 + 0.5).clamp(0.0, 255.0) as u8
    }

    fn mul(a: &[f32; 9], b: &[f32; 9]) -> [f32; 9] {
        let mut o = [0.0f32; 9];
        for r in 0..3 {
            for c in 0..3 {
                o[r * 3 + c] = (0..3).map(|k| a[r * 3 + k] * b[k * 3 + c]).sum();
            }
        }
        o
    }

    /// A known, well-conditioned cast: red and blue a little low, green a little high, a little cross-talk.
    const CAST: [f32; 9] = [0.95, 0.01, 0.01, 0.01, 0.99, 0.01, 0.01, 0.01, 0.93];

    fn distorted_chart(cell: u32) -> Pixels {
        patch_chart(cell, |p| {
            let l = [srgb_to_linear(p[0]), srgb_to_linear(p[1]), srgb_to_linear(p[2])];
            let mut o = [0.0f32; 3];
            for c in 0..3 {
                o[c] = CAST[c * 3] * l[0] + CAST[c * 3 + 1] * l[1] + CAST[c * 3 + 2] * l[2];
            }
            [encode(o[0]), encode(o[1]), encode(o[2])]
        })
    }

    #[test]
    fn the_table_is_the_classic_chart() {
        assert_eq!(PATCHES_SRGB[0], [115, 82, 68]);
        assert_eq!(PATCHES_SRGB[11], [224, 163, 46]);
        assert_eq!(PATCHES_SRGB[18], [243, 243, 242]);
        assert_eq!(PATCHES_SRGB[23], [52, 52, 52]);
        assert_eq!(linear_reference()[18][0], srgb_to_linear(243));
    }

    #[test]
    fn a_known_cast_is_undone_in_linear_light() {
        let img = distorted_chart(20);
        let corners = corners_of(20);
        let m = measure(&img, corners).expect("the grid is measurable");
        assert!(!m.clipped, "the distorted chart has no clipped patch");
        let solved = solve(&m.linear, &linear_reference()).expect("three-dimensional data");
        // The solve is the inverse of the cast: solved * CAST is the identity to within 2%.
        let round = mul(&solved, &CAST);
        for r in 0..3 {
            for c in 0..3 {
                let want = if r == c { 1.0 } else { 0.0 };
                assert!((round[r * 3 + c] - want).abs() < 0.02, "solved * cast at {r},{c} = {}", round[r * 3 + c]);
            }
        }
    }

    #[test]
    fn the_engine_brings_the_patches_back_to_the_reference() {
        let img = distorted_chart(20);
        let corners = corners_of(20);
        let measured = measure(&img, corners).unwrap();
        let solved = solve(&measured.linear, &linear_reference()).unwrap();
        let mut r = crate::recipe::Recipe::default();
        r.color_matrix = Some(solved);
        let fixed = crate::engine::render(&img, &r);
        let back = measure(&fixed, corners).unwrap();
        for i in 0..PATCHES {
            for c in 0..3 {
                let got = encode(back.linear[i][c]);
                assert!(got.abs_diff(PATCHES_SRGB[i][c]) <= 3, "patch {i} channel {c}: {got} vs {}", PATCHES_SRGB[i][c]);
            }
        }
    }

    #[test]
    fn a_turned_chart_still_has_its_patch_centres_in_place() {
        let base = [(0.0f32, 0.0f32), (150.0, 0.0), (150.0, 100.0), (0.0, 100.0)];
        let angle = 0.35f32;
        let t = (40.0f32, 30.0f32);
        let rotate = |p: (f32, f32)| {
            let (dx, dy) = (p.0 - 75.0, p.1 - 50.0);
            (dx * angle.cos() - dy * angle.sin() + 75.0 + t.0, dx * angle.sin() + dy * angle.cos() + 50.0 + t.1)
        };
        let turned = base.map(rotate);
        let got = patch_centers(turned).expect("a rotated rectangle is still a chart");
        let expected = patch_centers(base).unwrap();
        for (g, e) in got.iter().zip(expected) {
            let e = rotate(e);
            assert!((g.0 - e.0).abs() < 1e-3 && (g.1 - e.1).abs() < 1e-3, "{g:?} vs {e:?}");
        }
    }

    #[test]
    fn wrong_order_concave_and_wrong_shape_are_refused() {
        let c = corners_of(20);
        // Top-left, bottom-right, top-right, bottom-left: the turns reverse.
        assert_eq!(patch_centers([c[0], c[2], c[1], c[3]]), None);
        // One corner pulled inside the others: the turns reverse as well.
        assert_eq!(patch_centers([(0.0, 0.0), (100.0, 0.0), (50.0, 30.0), (0.0, 100.0)]), None);
        // Collinear / zero-size.
        assert_eq!(patch_centers([(0.0, 0.0), (100.0, 0.0), (200.0, 0.0), (0.0, 100.0)]), None);
        // A 21:1 strip is not a chart.
        assert_eq!(patch_centers([(0.0, 0.0), (210.0, 0.0), (210.0, 10.0), (0.0, 10.0)]), None);
        // The normal chart, and the same chart on its side, are both accepted.
        assert!(patch_centers(c).is_some());
        let turned = [(0.0f32, 0.0f32), (0.0, 120.0), (80.0, 120.0), (80.0, 0.0)];
        assert!(patch_centers(turned).is_some(), "a picture turned 90 degrees is still a chart");
    }

    #[test]
    fn a_flat_or_single_coloured_chart_has_no_usable_solve() {
        let flat = [[0.2f32, 0.1, 0.05]; PATCHES];
        assert_eq!(solve(&flat, &linear_reference()), None);
    }

    #[test]
    fn a_clipped_white_patch_still_solves_but_is_flagged() {
        let corners = corners_of(20);
        let img = patch_chart(20, |p| if p == PATCHES_SRGB[18] { [255, 255, 255] } else { p });
        let m = measure(&img, corners).expect("still measurable");
        assert!(m.clipped, "the white patch is at 255");
        assert!(solve(&m.linear, &linear_reference()).is_some(), "a clipped patch is a warning, not a refusal");
        let clean = measure(&patch_chart(20, |p| p), corners).unwrap();
        assert!(!clean.clipped, "the published white (243) is not clipped");
    }

    #[test]
    fn identity_is_recognised_and_a_change_is_reported() {
        assert!(matrix_is_identity(&[1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]));
        assert!(!matrix_is_identity(&CAST));
        let (c, ev) = largest_diagonal_ev(&[1.15, 0.0, 0.0, 0.0, 0.95, 0.0, 0.0, 0.0, 1.0]);
        assert_eq!(c, 0);
        assert!((ev - 1.15f32.log2()).abs() < 1e-6);
    }
}
