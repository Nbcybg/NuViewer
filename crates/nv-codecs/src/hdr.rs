//! Pictures that hold more light than a standard screen shows (Radiance HDR, OpenEXR).
//!
//! Such a file is kept twice: as the ordinary 8-bit sRGB picture, tone mapped (what thumbnails, editing, the clipboard
//! and a first frame use), and as the light itself in 16-bit floating point (`HdrPixels`), which the viewer hands to the
//! graphics card. The card then shows it as it is on an HDR screen, or tone maps it for a standard one with whatever
//! exposure is chosen. 1.0 is the white of a standard picture; values above it are the highlights.
//!
//! The numbers are taken to be linear light with the primaries of sRGB (BT.709). A file that says otherwise (an ACES
//! EXR) is shown as if they were: its chromaticities are not read.

/// The light of a picture: straight-alpha RGBA, four half floats a pixel, row after row.
pub struct HdrPixels {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u16>,
    /// The value the tone mapping brings to standard white (1.0 = nothing to compress): see `tone_value`.
    pub white: f32,
    /// The brightest colour value in the picture.
    pub peak: f32,
}

/// The largest number a half float holds.
const F16_MAX: f32 = 65_504.0;

/// A float as a half float (rounded to the nearest; what is out of range becomes the largest value, NaN becomes 0).
pub fn to_f16(v: f32) -> u16 {
    if v.is_nan() {
        return 0;
    }
    let v = v.clamp(-F16_MAX, F16_MAX);
    let bits = v.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let a = bits & 0x7FFF_FFFF;
    if a < 0x3880_0000 {
        // Below the smallest normal half float (2^-14): a denormal, in steps of 2^-24.
        let steps = (f32::from_bits(a) * 16_777_216.0 + 0.5) as u32;
        return sign | steps as u16;
    }
    // Re-bias the exponent and round the 13 bits that are dropped (a carry into the exponent is what it should do).
    let h = (a - 0x3800_0000 + 0x0FFF + ((a >> 13) & 1)) >> 13;
    sign | h.min(0x7BFF) as u16
}

pub fn from_f16(h: u16) -> f32 {
    let sign = if h & 0x8000 != 0 { -1.0 } else { 1.0 };
    let exp = ((h >> 10) & 0x1F) as i32;
    let man = (h & 0x3FF) as f32;
    sign * match exp {
        0 => man / 16_777_216.0,
        31 => {
            if man == 0.0 {
                f32::INFINITY
            } else {
                f32::NAN
            }
        }
        _ => (1.0 + man / 1024.0) * 2f32.powi(exp - 15),
    }
}

/// The white of the tone mapping for these values: the 99.5th percentile of the brightest channel (so that a few sparks
/// don't darken the whole picture), and never below 1.0.
pub fn tone_white(rgba: &[f32]) -> f32 {
    let pixels = rgba.len() / 4;
    let step = (pixels / 200_000).max(1);
    let mut samples: Vec<f32> = (0..pixels).step_by(step).map(|i| rgba[i * 4].max(rgba[i * 4 + 1]).max(rgba[i * 4 + 2])).filter(|v| v.is_finite()).collect();
    samples.sort_by(|a, b| a.total_cmp(b));
    samples.get(samples.len().saturating_sub(1) * 995 / 1000).copied().unwrap_or(1.0).max(1.0)
}

/// One linear colour value for a standard screen: unchanged (and clipped at 1.0) when there is nothing to compress,
/// otherwise the extended Reinhard curve that takes `white` to 1.0. The shader (`quad.hlsl`) does the same.
pub fn tone_value(c: f32, white: f32) -> f32 {
    let c = if c.is_finite() { c.max(0.0) } else { 0.0 };
    let c = if white > 1.0 { c * (1.0 + c / (white * white)) / (1.0 + c) } else { c };
    c.clamp(0.0, 1.0)
}

/// The white to use when the picture is shown `stops` brighter or darker: the curve moves with the light, so darkening a
/// picture ends in no compression at all (what is in range is shown as it is), and brightening keeps the highlights.
pub fn white_at(white: f32, stops: f32) -> f32 {
    (white * 2f32.powf(stops)).max(1.0)
}

impl HdrPixels {
    /// From linear straight-alpha RGBA floats (`width * height * 4` of them).
    pub fn from_linear(width: u32, height: u32, rgba: &[f32]) -> HdrPixels {
        let mut peak = 0.0f32;
        let mut out = Vec::with_capacity(rgba.len());
        for p in rgba.chunks_exact(4) {
            for &c in &p[..3] {
                let c = if c.is_finite() { c.clamp(0.0, F16_MAX) } else { 0.0 };
                peak = peak.max(c);
                out.push(to_f16(c));
            }
            let a = if p[3].is_finite() { p[3].clamp(0.0, 1.0) } else { 1.0 };
            out.push(to_f16(a));
        }
        HdrPixels { width, height, rgba: out, white: tone_white(rgba), peak }
    }

    /// The bytes of the pixels, as a texture takes them.
    pub fn bytes(&self) -> &[u8] {
        // A u16 slice read as bytes: no padding, and u8 has no alignment to keep.
        unsafe { std::slice::from_raw_parts(self.rgba.as_ptr() as *const u8, self.rgba.len() * 2) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn half_floats_keep_what_a_picture_needs() {
        for (v, bits) in [(0.0f32, 0u16), (1.0, 0x3C00), (0.5, 0x3800), (2.0, 0x4000), (-2.0, 0xC000), (65_504.0, 0x7BFF), (1e9, 0x7BFF), (6.103_515_6e-5, 0x0400), (5.960_464_5e-8, 0x0001)] {
            assert_eq!(to_f16(v), bits, "{v}");
        }
        assert_eq!(to_f16(f32::NAN), 0);
        // Round trips stay within half a step of the 11-bit mantissa, from deep shadow to far above white.
        let mut v = 0.000_1f32;
        while v < 60_000.0 {
            let back = from_f16(to_f16(v));
            assert!((back - v).abs() <= v / 2000.0, "{v} -> {back}");
            v *= 1.013;
        }
    }

    #[test]
    fn the_tone_curve_takes_its_white_to_one_and_leaves_a_plain_picture_alone() {
        assert_eq!(tone_value(0.5, 1.0), 0.5);
        assert_eq!(tone_value(3.0, 1.0), 1.0);
        assert!((tone_value(16.0, 16.0) - 1.0).abs() < 1e-5);
        assert!(tone_value(4.0, 16.0) < tone_value(8.0, 16.0));
        assert_eq!(tone_value(f32::NAN, 4.0), 0.0);
        assert_eq!(tone_value(-1.0, 4.0), 0.0);
        // Four stops darker, a 16x picture has nothing left to compress.
        assert_eq!(white_at(16.0, -4.0), 1.0);
        assert_eq!(white_at(16.0, -9.0), 1.0);
        assert_eq!(white_at(16.0, 1.0), 32.0);
        assert_eq!(white_at(1.0, 2.0), 4.0);
    }

    #[test]
    fn the_light_is_kept_and_bad_numbers_are_not() {
        let h = HdrPixels::from_linear(2, 1, &[0.25, 8.0, f32::INFINITY, 1.0, -3.0, f32::NAN, 0.5, 0.5]);
        let v: Vec<f32> = h.rgba.iter().map(|&x| from_f16(x)).collect();
        assert_eq!(v, vec![0.25, 8.0, 0.0, 1.0, 0.0, 0.0, 0.5, 0.5]);
        assert_eq!(h.peak, 8.0);
        assert_eq!(h.bytes().len(), 16);
    }
}
