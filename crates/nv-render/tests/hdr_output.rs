//! What the graphics card really puts into the frame, read back before it is shown: standard pictures unchanged, a
//! picture with light tone mapped like the 8-bit one, exposure, the floating-point buffer, and an HDR screen (assumed
//! with `NV_HDR_ASSUME`, so the numbers can be checked on any PC; how it looks on a real HDR screen is not tested).
//! One test, because the assumed screen is an environment variable of the whole process.

use nv_codecs::hdr::{tone_value, white_at, HdrPixels};
use nv_codecs::Image;
use nv_render::{HdrChoice, Renderer};
use std::sync::Arc;
use windows::core::w;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, WINDOW_EX_STYLE, WS_POPUP};

const SIDE: u32 = 64;
/// The light of the test picture, one grey step a column: shadow, middle, white, and three highlights.
const LIGHT: [f32; 6] = [0.05, 0.5, 1.0, 2.0, 8.0, 16.0];
const COLUMN: u32 = 10;

fn srgb(v: f32) -> f32 {
    if v <= 0.003_130_8 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    }
}

fn linear(s: f32) -> f32 {
    if s <= 0.04045 {
        s / 12.92
    } else {
        ((s + 0.055) / 1.055).powf(2.4)
    }
}

/// A picture `LIGHT.len()` x 1 with its light, and the 8-bit form the decoder would give it.
fn light_picture(white: f32) -> Image {
    let floats: Vec<f32> = LIGHT.iter().flat_map(|&v| [v, v, v, 1.0]).collect();
    let bytes: Vec<u8> = LIGHT.iter().flat_map(|&v| { let b = (srgb(tone_value(v, white)) * 255.0 + 0.5) as u8; [b, b, b, 255] }).collect();
    let mut kept = HdrPixels::from_linear(LIGHT.len() as u32, 1, &floats);
    kept.white = white;
    let mut img = Image::new(LIGHT.len() as u32, 1, bytes);
    img.hdr = Some(Arc::new(kept));
    img
}

/// A standard picture of the same shape with these greys.
const GREYS: [u8; 6] = [0, 40, 100, 188, 230, 255];
fn plain_picture() -> Image {
    Image::new(6, 1, GREYS.iter().flat_map(|&g| [g, g, g, 255]).collect())
}

/// Draw picture `id` (one row of pixels) into the top left and return the red of each of its pixels: with `nearest` as
/// blocks of `COLUMN` pixels, with the bicubic filter at 1:1, where each frame pixel sits exactly on one picture pixel
/// (enlarged, the filter rightly mixes in the neighbours anywhere off a pixel's middle).
fn columns(r: &mut Renderer, id: u64, nearest: bool) -> Vec<f32> {
    let cell = if nearest { COLUMN } else { 1 };
    assert!(r.begin([0.0, 0.0, 0.0, 1.0]));
    r.draw_image(id, [0.0, 0.0, (LIGHT.len() as u32 * cell) as f32, cell as f32], nearest).unwrap();
    let pixels = r.frame_pixels().unwrap();
    let row = (cell / 2 * SIDE) as usize;
    let out = (0..LIGHT.len() as u32).map(|c| pixels[row + (c * cell + cell / 2) as usize][0]).collect();
    r.end().unwrap();
    out
}

fn close(got: &[f32], want: &[f32], within: f32, what: &str) {
    for (i, (g, w)) in got.iter().zip(want).enumerate() {
        assert!((g - w).abs() <= within.max(w.abs() * 0.01), "{what}, column {i}: got {g}, wanted {w}\n all: {got:?}\nwant: {want:?}");
    }
}

#[test]
fn standard_and_hdr_frames_hold_the_numbers_they_should() {
    std::env::remove_var("NV_HDR_ASSUME");
    let hwnd = unsafe {
        let module = GetModuleHandleW(None).unwrap();
        CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), w!("nv-render test"), WS_POPUP, 0, 0, SIDE as i32, SIDE as i32, None, None, Some(module.into()), None).unwrap()
    };
    let mut r = match Renderer::new(hwnd, SIDE, SIDE) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("skipped: no graphics device here ({e})");
            return;
        }
    };
    const PLAIN: u64 = 1;
    const BRIGHT: u64 = 2;
    let white = 16.0;
    r.upload(PLAIN, &plain_picture()).unwrap();
    r.upload(BRIGHT, &light_picture(white)).unwrap();
    assert!(!r.has_light(PLAIN) && r.has_light(BRIGHT));
    let greys: Vec<f32> = GREYS.iter().map(|&g| g as f32 / 255.0).collect();
    let mapped = |stops: f32| -> Vec<f32> { LIGHT.iter().map(|&v| tone_value(v * 2f32.powf(stops), white_at(white, stops))).collect() };
    let step = 1.5 / 255.0;

    // 1. The ordinary 8-bit output, as it always was.
    assert!(!r.output().float);
    for nearest in [true, false] {
        close(&columns(&mut r, PLAIN, nearest), &greys, step, "a standard picture is not changed");
    }
    // 2. Light on a standard screen: the same as the 8-bit picture the decoder makes.
    let decoder: Vec<f32> = light_picture(white).rgba.chunks_exact(4).map(|p| p[0] as f32 / 255.0).collect();
    for nearest in [true, false] {
        close(&columns(&mut r, BRIGHT, nearest), &decoder, step, "light, tone mapped like the 8-bit picture");
    }
    // 3. Exposure: four stops darker the highlights come apart and nothing is compressed; two brighter they stay in range.
    for stops in [-4.0f32, -1.0, 2.0] {
        r.set_exposure(stops);
        let want: Vec<f32> = mapped(stops).into_iter().map(srgb).collect();
        close(&columns(&mut r, BRIGHT, true), &want, step, &format!("exposure {stops}"));
    }
    r.set_exposure(-4.0);
    let darker = columns(&mut r, BRIGHT, true);
    assert!(darker[5] > darker[4] + 0.2 && darker[5] > 0.99, "16x is white and 8x clearly below it: {darker:?}");
    close(&columns(&mut r, PLAIN, true), &greys, step, "exposure leaves a standard picture alone");
    r.set_exposure(0.0);

    // 4. The floating-point buffer on a standard screen: linear numbers, light still tone mapped.
    assert!(r.set_hdr(hwnd, HdrChoice::Float).unwrap());
    let state = r.output();
    assert!(state.float);
    if !state.hdr {
        let want: Vec<f32> = greys.iter().map(|&g| linear(g)).collect();
        close(&columns(&mut r, PLAIN, true), &want, 0.004, "float buffer: a standard picture in linear light");
        close(&columns(&mut r, BRIGHT, true), &mapped(0.0), 0.004, "float buffer on a standard screen: tone mapped");
    }

    // 5. An HDR screen with standard white at 200 nits: everything 2.5 times in scRGB, light passed on above white.
    std::env::set_var("NV_HDR_ASSUME", "200");
    assert!(r.set_hdr(hwnd, HdrChoice::Auto).unwrap());
    let state = r.output();
    assert!(state.float && state.hdr && (state.screen.white_scale() - 2.5).abs() < 1e-6);
    for nearest in [true, false] {
        let want: Vec<f32> = greys.iter().map(|&g| linear(g) * 2.5).collect();
        close(&columns(&mut r, PLAIN, nearest), &want, 0.008, "HDR: standard white at the screen's brightness");
    }
    let want: Vec<f32> = LIGHT.iter().map(|&v| v * 2.5).collect();
    let got = columns(&mut r, BRIGHT, true);
    close(&got, &want, 0.004, "HDR: the light as it is, nothing tone mapped");
    assert!(got[5] > 39.0, "far above white: {got:?}");
    r.set_exposure(1.0);
    let want: Vec<f32> = LIGHT.iter().map(|&v| v * 5.0).collect();
    close(&columns(&mut r, BRIGHT, true), &want, 0.004, "HDR with one stop more");
    r.set_exposure(0.0);

    // 6. A new size while in HDR, then back to the standard output: exactly as at the start.
    r.resize(SIDE + 16, SIDE).unwrap();
    r.resize(SIDE, SIDE).unwrap();
    let want: Vec<f32> = greys.iter().map(|&g| linear(g) * 2.5).collect();
    close(&columns(&mut r, PLAIN, true), &want, 0.008, "HDR after a resize");
    assert!(r.set_hdr(hwnd, HdrChoice::Off).unwrap());
    assert!(!r.output().float);
    close(&columns(&mut r, PLAIN, true), &greys, step, "back to the 8-bit output");
    std::env::remove_var("NV_HDR_ASSUME");

    // 7. A picture uploaded in bands keeps its light too.
    let mut big = light_picture(white);
    let side = 64u32;
    let floats: Vec<f32> = (0..side * side).flat_map(|_| [4.0, 4.0, 4.0, 1.0]).collect();
    big.width = side;
    big.height = side;
    big.rgba = [255u8; 4].repeat((side * side) as usize);
    big.hdr = Some(Arc::new(HdrPixels::from_linear(side, side, &floats)));
    r.begin_upload(3, big, 0.0).map_err(|(_, e)| e).unwrap();
    while r.step_upload(std::time::Duration::from_millis(50)).unwrap().is_none() {}
    assert!(r.has_light(3));
    r.set_exposure(-2.0);
    assert!(r.begin([0.0, 0.0, 0.0, 1.0]));
    r.draw_image(3, [0.0, 0.0, side as f32, side as f32], true).unwrap();
    let p = r.frame_pixels().unwrap()[(32 * SIDE + 32) as usize][0];
    r.end().unwrap();
    assert!((p - 1.0).abs() < 0.01, "4.0 two stops darker is white: {p}");

    // 8. The other ways a picture is drawn follow the light too: the 360 view and the blurred background.
    let middle = |r: &mut Renderer, pano: bool| -> f32 {
        assert!(r.begin([0.0, 0.0, 0.0, 1.0]));
        if pano {
            r.draw_pano(3, 0.3, 0.1, 1.6).unwrap();
        } else {
            r.draw_blurred(3, [0.0, 0.0, SIDE as f32, SIDE as f32], 2).unwrap();
        }
        let v = r.frame_pixels().unwrap()[(32 * SIDE + 32) as usize][0];
        r.end().unwrap();
        v
    };
    r.set_exposure(-3.0); // 4.0 becomes 0.5, nothing left to compress
    for pano in [true, false] {
        let v = middle(&mut r, pano);
        assert!((v - srgb(0.5)).abs() < 0.01, "pano={pano}, standard screen: {v}");
    }
    std::env::set_var("NV_HDR_ASSUME", "160");
    r.set_hdr(hwnd, HdrChoice::Auto).unwrap();
    r.set_exposure(0.0);
    for pano in [true, false] {
        let v = middle(&mut r, pano);
        assert!((v - 8.0).abs() < 0.05, "pano={pano}, HDR with white at 160 nits: 4.0 x 2: {v}");
    }
    std::env::remove_var("NV_HDR_ASSUME");

    drop(r);
    unsafe {
        let _ = DestroyWindow(hwnd);
    }
}
