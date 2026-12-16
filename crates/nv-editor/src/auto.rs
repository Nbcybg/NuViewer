//! NuEditor's **Auto** button: one measurement of the source picture that writes white balance, exposure and the
//! black / white points into the *existing* sliders. It is a one-shot computation, not a new engine stage: the
//! values it finds live in the recipe like any value the user typed, and Ctrl+Z takes the whole press back.
//!
//! Everything here works on plain RGBA8 pixels, so it is unit-tested without a window. The caller must pass the
//! **pre-recipe** buffer (the same one the white-balance picker samples): measuring the engine output would make a
//! second press change the result again.

use crate::raster::Pixels;
use crate::recipe::{AutoMode, Recipe, P};
use crate::scopes::{histogram, Hist};

/// The same cap the scopes use, so Auto costs about the same as drawing a histogram.
const MAX_SAMPLES: usize = 1_500_000;

/// Middle grey in linear light. The old RAW development used 0.22 / 0.20; 0.20 is the one this button keeps.
const MID_GREY: f32 = 0.20;

/// A mean darker than this (all three channels) is not usable for white balance ("that spot is black").
const WB_MIN_MEAN: f32 = 0.002;

/// A cast wider than this (in EV) is treated as intentional colour and only partly corrected.
const STRONG_CAST_EV: f32 = 0.75;

/// How much of a strong cast survives: the applied gains become `gain^0.55`, so a sunset keeps about 45% of its warmth.
const STRONG_CAST_KEEP: f32 = 0.55;

/// Auto exposure never moves more than this far in one press.
const EXPOSURE_CLAMP: f32 = 1.5;

/// A correction inside this many EV is not worth a visible slider move.
const EXPOSURE_DEADZONE: f32 = 0.10;

/// With more than this share of blown highlights, Auto never pushes exposure up.
const CLIPPED_HIGHLIGHT_LIMIT: f32 = 0.10;

/// The endpoints the black / white point stretch aims for (share of samples).
const ENDPOINT_LOW: f32 = 0.005;
const ENDPOINT_HIGH: f32 = 0.995;

/// Do not stretch an end that is already this close to black / white.
const LOW_SKIP: f32 = 0.02;
const HIGH_SKIP: f32 = 0.98;

/// Do not stretch a channel end when that much is already clipped.
const CLIP_GUARD: f32 = 0.01;

/// A picture with less range than this has nothing to stretch (a flat colour would otherwise be pushed hard).
const MIN_RANGE: f32 = 0.02;

/// `engine::tone_tables` turns the Black point slider into `-slider/100*0.2`; 500 is its inverse for a 0..1 endpoint.
const SLIDER_PER_ENDPOINT: f32 = 500.0;

/// What Auto measured and set. Returned so the caller can report it; every value already lives in the recipe's
/// sliders when [`apply`] returns.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AutoReport {
    /// Full gray-world cast width in EV (before the strong-cast guard).
    pub wb_spread_ev: f32,
    /// True when the cast was strong enough to be corrected only partly.
    pub wb_partial: bool,
    /// Exposure written into `P::Exposure`, in EV.
    pub exposure_ev: f32,
    /// Black point slider written (`P::Blacks`, negative stretches the low end).
    pub blacks: f32,
    /// White point slider written (`P::Whites`, positive stretches the high end).
    pub whites: f32,
    /// Reserved for a future mid-tone contrast; Auto uses the endpoint sliders, so this stays 0.
    pub contrast: f32,
}

impl Default for AutoReport {
    fn default() -> AutoReport {
        AutoReport { wb_spread_ev: 0.0, wb_partial: false, exposure_ev: 0.0, blacks: 0.0, whites: 0.0, contrast: 0.0 }
    }
}

/// Measure `src` (pre-recipe proxy, RGBA8) and write the results into `recipe`.
/// Replaces (not adds to) the sliders it owns; never touches other fields.
/// Deterministic: same pixels in, same recipe out (idempotent by construction).
pub fn apply(src: &Pixels, recipe: &mut Recipe, mode: AutoMode) -> AutoReport {
    let mut report = AutoReport::default();
    if mode == AutoMode::Off {
        return report;
    }
    let hist = histogram(src);
    let sample = Sample::of(src);

    if matches!(mode, AutoMode::Color | AutoMode::Both) {
        let (spread, partial) = apply_white_balance(sample.mean, recipe);
        report.wb_spread_ev = spread;
        report.wb_partial = partial;
    }
    if matches!(mode, AutoMode::Tone | AutoMode::Both) {
        report.exposure_ev = apply_exposure(sample.luma_lin, hist.clipped().1, recipe);
        let (blacks, whites) = apply_endpoints(&hist, report.exposure_ev, recipe);
        report.blacks = blacks;
        report.whites = whites;
    }
    report
}

// ---------------------------------------------------------------------------------------------------- sampling

struct Sample {
    /// Linear mean of the pixels kept for white balance.
    mean: [f32; 3],
    /// Linear luma mean of the same pixels.
    luma_lin: f32,
}

impl Sample {
    fn of(src: &Pixels) -> Sample {
        let step = row_step(src.w, src.h);
        let mut sum = [0.0f64; 3];
        let mut luma = 0.0f64;
        let mut n = 0.0f64;
        for y in (0..src.h as usize).step_by(step) {
            let row = &src.rgba[y * src.w as usize * 4..(y + 1) * src.w as usize * 4];
            for px in row.chunks_exact(4) {
                // Blown highlights and clipped blacks would skew a gray-world mean; leave them out.
                let luma_display = (px[0] as u32 * 54 + px[1] as u32 * 183 + px[2] as u32 * 19) >> 8;
                if px[0] >= 254 || px[1] >= 254 || px[2] >= 254 || luma_display <= 2 {
                    continue;
                }
                let lin = [srgb_to_linear(px[0]), srgb_to_linear(px[1]), srgb_to_linear(px[2])];
                for c in 0..3 {
                    sum[c] += lin[c] as f64;
                }
                luma += (0.2126 * lin[0] + 0.7152 * lin[1] + 0.0722 * lin[2]) as f64;
                n += 1.0;
            }
        }
        if n == 0.0 {
            return Sample { mean: [0.0; 3], luma_lin: 0.0 };
        }
        Sample {
            mean: [(sum[0] / n) as f32, (sum[1] / n) as f32, (sum[2] / n) as f32],
            luma_lin: (luma / n) as f32,
        }
    }
}

/// The same sRGB -> linear curve the white-balance picker uses.
fn srgb_to_linear(v: u8) -> f32 {
    srgb_to_linear_f(v as f32 / 255.0)
}

fn srgb_to_linear_f(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// The inverse curve, for working out where an endpoint lands after the engine's exposure gain.
fn linear_to_srgb(l: f32) -> f32 {
    let l = l.clamp(0.0, 1.0);
    if l <= 0.0031308 {
        l * 12.92
    } else {
        1.055 * l.powf(1.0 / 2.4) - 0.055
    }
}

/// Row step so that a big picture gives no more than [`MAX_SAMPLES`] samples (the scopes' own rule).
fn row_step(w: u32, h: u32) -> usize {
    ((w as usize * h as usize).div_ceil(MAX_SAMPLES)).max(1)
}

// ---------------------------------------------------------------------------------------------------- white balance

/// Gray-world white balance with the strong-cast guard. Returns `(full spread in EV, was it attenuated)`.
fn apply_white_balance(mean: [f32; 3], recipe: &mut Recipe) -> (f32, bool) {
    if mean.iter().all(|c| *c < WB_MIN_MEAN) {
        // Nothing usable to measure (like the picker's "that spot is black" case): leave the recipe alone.
        return (0.0, false);
    }
    let g = mean[1].max(1e-4);
    let gain_r = g / mean[0].max(1e-4);
    let gain_b = g / mean[2].max(1e-4);
    let spread = (gain_r.log2().max(gain_b.log2()) - gain_r.log2().min(gain_b.log2())).abs();
    let partial = spread > STRONG_CAST_EV;
    let f = if partial { STRONG_CAST_KEEP } else { 1.0 };
    // The engine turns a chart `c` into gains `[g/c0, 1, g/c2]`; storing `g / gain^f` applies `gain^f`.
    let chart = [g / gain_r.powf(f), g, g / gain_b.powf(f)];
    // A balanced picture needs no chart at all (and the identity test asks for none).
    recipe.wb_chart = (spread > 1e-4).then_some(chart);
    (spread, partial)
}

// ---------------------------------------------------------------------------------------------------- tone

/// Exposure toward middle grey, clamped and kept out of the way of blown highlights.
fn apply_exposure(luma_lin: f32, clipped_hi: f32, recipe: &mut Recipe) -> f32 {
    let mut ev = if luma_lin > 0.0 { (MID_GREY / luma_lin).log2() } else { 0.0 };
    ev = ev.clamp(-EXPOSURE_CLAMP, EXPOSURE_CLAMP);
    if ev.abs() <= EXPOSURE_DEADZONE {
        ev = 0.0;
    }
    if clipped_hi > CLIPPED_HIGHLIGHT_LIMIT && ev > 0.0 {
        ev = 0.0;
    }
    recipe.set(P::Exposure, ev);
    ev
}

/// Endpoint stretch through the Black / White point sliders. Returns the two slider values written.
///
/// The tone tables run *after* white balance and exposure, so the measured source endpoints are first moved through
/// the exposure gain (the same `exp2` the engine uses). Otherwise a dark picture would be stretched and then darkened
/// again, and its ends would no longer reach 0 / 255.
fn apply_endpoints(hist: &Hist, exposure_ev: f32, recipe: &mut Recipe) -> (f32, f32) {
    // The guards read the *measured* source ends; only the slider arithmetic uses the exposure-adjusted values.
    let lo_src = percentile(hist, ENDPOINT_LOW);
    let hi_src = percentile(hist, ENDPOINT_HIGH);
    let gain = exposure_ev.exp2();
    let through_gain = |v: f32| linear_to_srgb(srgb_to_linear_f(v) * gain);
    let (clip_lo, clip_hi) = hist.clipped();
    let mut blacks = 0.0;
    let mut whites = 0.0;
    if hi_src - lo_src >= MIN_RANGE {
        if lo_src > LOW_SKIP && clip_lo <= CLIP_GUARD {
            // `lo` in the tone table comes from `-Blacks/100*0.2`; a negative slider lifts the black point.
            // The exact value may pass the printed -100..100 slider range (the recipe allows that on purpose); capping
            // it there would leave the measured percentile short of 0.
            blacks = -through_gain(lo_src) * SLIDER_PER_ENDPOINT;
        }
        if hi_src < HIGH_SKIP && clip_hi <= CLIP_GUARD {
            // `hi` in the tone table is `1 - Whites/100*0.2`; a positive slider lowers the white point.
            whites = ((1.0 - through_gain(hi_src)) * SLIDER_PER_ENDPOINT).max(0.0);
        }
    }
    recipe.set(P::Blacks, blacks);
    recipe.set(P::Whites, whites);
    (blacks, whites)
}

/// The luma value (0..1) at `frac` of the cumulative histogram.
fn percentile(hist: &Hist, frac: f32) -> f32 {
    let total = hist.samples.max(1);
    let target = ((total as f64 * frac as f64).ceil() as u64).max(1);
    let mut cum = 0u64;
    for (i, n) in hist.luma.iter().enumerate() {
        cum += *n as u64;
        if cum >= target {
            return i as f32 / 255.0;
        }
    }
    1.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine;
    use crate::sidecar;
    use crate::recipe::Recipe;

    fn enc_linear(l: f32) -> u8 {
        let v = if l <= 0.0031308 { l * 12.92 } else { 1.055 * l.powf(1.0 / 2.4) - 0.055 };
        (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
    }

    fn solid_linear(w: u32, h: u32, rgb: [f32; 3]) -> Pixels {
        let px = [enc_linear(rgb[0]), enc_linear(rgb[1]), enc_linear(rgb[2]), 255];
        Pixels::new(w, h, (0..w * h).flat_map(|_| px).collect())
    }

    fn ramp_luma(lo: u8, hi: u8) -> Pixels {
        let n = hi as usize - lo as usize + 1;
        let mut v = Vec::with_capacity(n * 4);
        for i in 0..n {
            let g = lo + i as u8;
            v.extend_from_slice(&[g, g, g, 255]);
        }
        Pixels::new(n as u32, 1, v)
    }

    fn channel_means(p: &Pixels) -> [f32; 3] {
        let mut s = [0.0f64; 3];
        for px in p.rgba.chunks_exact(4) {
            for c in 0..3 {
                s[c] += px[c] as f64;
            }
        }
        let n = (p.rgba.len() / 4).max(1) as f64;
        [(s[0] / n) as f32, (s[1] / n) as f32, (s[2] / n) as f32]
    }

    #[test]
    fn identity_balanced_mid_grey_is_a_no_op() {
        let src = solid_linear(8, 8, [0.20, 0.20, 0.20]);
        let mut r = Recipe::default();
        let report = apply(&src, &mut r, AutoMode::Both);
        assert!(r.wb_chart.is_none(), "a neutral picture needs no chart");
        for p in [P::Exposure, P::Blacks, P::Whites] {
            assert!(r.get(p).abs() < 1e-4, "{p:?} moved: {}", r.get(p));
        }
        assert_eq!(report.wb_spread_ev, 0.0);
        assert_eq!(report.exposure_ev, 0.0);
        assert_eq!((report.blacks, report.whites), (0.0, 0.0));
        assert_eq!(r, Recipe::default());
    }

    #[test]
    fn a_mild_blue_cast_is_neutralised_through_the_real_engine() {
        let src = solid_linear(32, 32, [0.20, 0.20, 0.27]);
        let mut r = Recipe::default();
        let report = apply(&src, &mut r, AutoMode::Both);
        assert!(r.wb_chart.is_some(), "the blue cast must set a chart");
        assert!(!report.wb_partial, "0.43 EV is a normal cast, not a sunset");
        let out = engine::render(&src, &r);
        let m = channel_means(&out);
        let (lo, hi) = (m.iter().copied().fold(f32::MAX, f32::min), m.iter().copied().fold(0.0, f32::max));
        assert!(hi - lo <= hi * 0.03 + 2.0, "channels still disagree: {m:?}");
    }

    #[test]
    fn the_sunset_guard_keeps_part_of_a_strong_warm_cast() {
        let src = solid_linear(32, 32, [0.30, 0.18, 0.08]);
        let mut r = Recipe::default();
        let report = apply(&src, &mut r, AutoMode::Both);
        assert!(report.wb_partial && report.wb_spread_ev > STRONG_CAST_EV, "{report:?}");
        let c = r.wb_chart.expect("a warm cast sets a chart");
        let g = c[1];
        let (gain_r, gain_b) = (g / c[0], g / c[2]);
        let applied = (gain_r.log2().max(gain_b.log2()) - gain_r.log2().min(gain_b.log2())).abs();
        assert!((applied - STRONG_CAST_KEEP * report.wb_spread_ev).abs() < 0.01, "applied {applied}, full {}", report.wb_spread_ev);
        let out = engine::render(&src, &r);
        let m = channel_means(&out);
        let spread = m.iter().copied().fold(0.0, f32::max) - m.iter().copied().fold(f32::MAX, f32::min);
        assert!(spread > 20.0, "the scene must stay warm, means {m:?}");
    }

    #[test]
    fn a_dark_picture_gets_the_clamped_positive_exposure() {
        let src = solid_linear(8, 8, [0.05, 0.05, 0.05]);
        let mut r = Recipe::default();
        let report = apply(&src, &mut r, AutoMode::Both);
        assert!((report.exposure_ev - 1.5).abs() < 1e-4, "{report:?}");
        assert!((r.get(P::Exposure) - 1.5).abs() < 1e-4);
    }

    #[test]
    fn blown_highlights_stop_exposure_from_going_up() {
        // 15% of the pixels are fully blown; the rest is dark, so the naive correction would be positive.
        let mut rgba = Vec::new();
        for i in 0..1000 {
            if i < 150 {
                rgba.extend_from_slice(&[255, 255, 255, 255]);
            } else {
                let v = enc_linear(0.045);
                rgba.extend_from_slice(&[v, v, v, 255]);
            }
        }
        let src = Pixels::new(100, 10, rgba);
        let mut r = Recipe::default();
        let report = apply(&src, &mut r, AutoMode::Both);
        assert!(report.exposure_ev <= 0.0, "exposure was pushed up: {report:?}");
        assert!(r.get(P::Exposure) <= 0.0);
    }

    #[test]
    fn a_flat_picture_is_stretched_to_the_ends() {
        let src = ramp_luma(40, 215);
        let mut r = Recipe::default();
        let report = apply(&src, &mut r, AutoMode::Both);
        assert!(report.blacks < 0.0 && report.whites > 0.0, "{report:?}");
        assert!(r.get(P::Blacks) < 0.0 && r.get(P::Whites) > 0.0);
        let out = engine::render(&src, &r);
        let h = histogram(&out);
        let lo = percentile(&h, ENDPOINT_LOW) * 255.0;
        let hi = percentile(&h, ENDPOINT_HIGH) * 255.0;
        assert!(lo <= 3.0, "low end stayed at {lo}");
        assert!(hi >= 252.0, "high end stayed at {hi}");
    }

    #[test]
    fn an_already_contrasty_picture_keeps_both_ends() {
        let src = ramp_luma(0, 255);
        let mut r = Recipe::default();
        let report = apply(&src, &mut r, AutoMode::Both);
        assert_eq!((report.blacks, report.whites), (0.0, 0.0));
        assert_eq!((r.get(P::Blacks), r.get(P::Whites)), (0.0, 0.0));
    }

    #[test]
    fn pressing_twice_gives_the_same_recipe() {
        let src = ramp_luma(30, 220);
        let mut a = Recipe::default();
        let mut b = Recipe::default();
        let ra = apply(&src, &mut a, AutoMode::Both);
        let rb = apply(&src, &mut b, AutoMode::Both);
        assert_eq!(ra, rb);
        apply(&src, &mut b, AutoMode::Both);
        assert_eq!(a, b, "Auto must replace its own values, not add to them");
    }

    #[test]
    fn auto_provenance_and_values_survive_the_pair_file() {
        let src = solid_linear(8, 8, [0.25, 0.20, 0.15]);
        let mut r = Recipe::default();
        apply(&src, &mut r, AutoMode::Both);
        r.auto = AutoMode::Both;
        let text = sidecar::to_text(&r, &sidecar::Source::default());
        let (back, _) = sidecar::from_text(&text).unwrap();
        assert_eq!(back, r);
        assert_eq!(back.auto, AutoMode::Both);
    }

    #[test]
    fn tone_and_colour_modes_only_touch_their_own_values() {
        let src = solid_linear(8, 8, [0.30, 0.18, 0.08]);
        let mut tone = Recipe::default();
        tone.wb_chart = Some([0.3, 0.2, 0.1]);
        let before = tone.wb_chart;
        apply(&src, &mut tone, AutoMode::Tone);
        assert_eq!(tone.wb_chart, before, "Tone must leave the chart alone");

        let mut colour = Recipe::default();
        colour.set(P::Exposure, 0.5);
        apply(&src, &mut colour, AutoMode::Color);
        assert_eq!(colour.get(P::Exposure), 0.5, "Color must leave exposure alone");
        assert!(colour.wb_chart.is_some());
    }
}
