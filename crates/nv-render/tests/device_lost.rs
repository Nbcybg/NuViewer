//! A lost graphics device: after `simulate_loss` nothing is drawn, `recreate` makes a working device on the same
//! window, and a picture uploaded again looks exactly as before. Three times in a row, in the 8-bit and the
//! floating-point output. Needs a real (hidden) window and a graphics card: skipped without one.

use nv_codecs::Image;
use nv_render::{HdrChoice, Renderer};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use windows::core::w;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, WINDOW_EX_STYLE, WS_POPUP};

const SIDE: u32 = 64;
const COLOUR: [u8; 4] = [200, 100, 50, 255];

fn picture() -> Image {
    Image::new(SIDE, SIDE, COLOUR.iter().cycle().take((SIDE * SIDE * 4) as usize).copied().collect())
}

/// Draw `id` over the whole window and return the middle pixel (linear RGBA as the frame holds it).
fn middle(r: &mut Renderer, id: u64) -> [f32; 4] {
    assert!(r.begin([0.0, 0.0, 0.0, 1.0]), "a frame can start");
    r.draw_image(id, [0.0, 0.0, SIDE as f32, SIDE as f32], true).unwrap();
    let p = r.frame_pixels().unwrap()[((SIDE / 2) * SIDE + SIDE / 2) as usize];
    r.end().unwrap();
    p
}

fn close(got: [f32; 4], want: [f32; 4], what: &str) {
    for c in 0..4 {
        assert!((got[c] - want[c]).abs() <= 0.01, "{what}: got {got:?}, wanted {want:?}");
    }
}

#[test]
fn a_lost_device_is_made_again_and_the_picture_comes_back() {
    let hwnd = unsafe {
        let module = GetModuleHandleW(None).unwrap();
        CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), w!("nv-render device test"), WS_POPUP, 0, 0, SIDE as i32, SIDE as i32, None, None, Some(module.into()), None).unwrap()
    };
    let mut r = match Renderer::new(hwnd, SIDE, SIDE) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("skipped: no graphics device here ({e})");
            return;
        }
    };
    let woken = Arc::new(AtomicUsize::new(0));
    let w = woken.clone();
    let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
        w.fetch_add(1, Ordering::SeqCst);
    });
    r.watch_loss(wake);
    const ID: u64 = 1;
    r.upload(ID, &picture()).unwrap();
    let want = middle(&mut r, ID);

    // Three times in a row: lost, nothing drawn, made again, the same picture.
    for round in 0..3 {
        r.simulate_loss();
        assert!(r.is_lost(), "round {round}: the loss is remembered");
        assert!(r.lost_reason().is_some());
        assert!(woken.load(Ordering::SeqCst) > round, "round {round}: the app was woken");
        assert!(!r.begin([0.0, 0.0, 0.0, 1.0]), "round {round}: nothing is drawn on a device that is gone");
        if round == 1 {
            // The size is the window's again, whatever the old one was.
            r.resize(SIDE + 16, SIDE + 8).ok();
        }
        r.recreate(hwnd).unwrap();
        assert!(!r.is_lost(), "round {round}: the new device works");
        assert!(!r.has(ID), "round {round}: what was on the old card is gone");
        assert_eq!(r.current(), None);
        assert_eq!(r.size(), (SIDE, SIDE), "round {round}: at the window's client size");
        r.upload(ID, &picture()).unwrap();
        close(middle(&mut r, ID), want, &format!("round {round}: the same pixels"));
    }

    // The floating-point output (and an assumed HDR screen) also comes back as it was.
    std::env::set_var("NV_HDR_ASSUME", "200");
    assert!(r.set_hdr(hwnd, HdrChoice::Auto).unwrap());
    assert!(r.output().float && r.output().hdr);
    r.upload(ID, &picture()).unwrap();
    let want = middle(&mut r, ID);
    r.simulate_loss();
    r.recreate(hwnd).unwrap();
    assert!(r.output().float && r.output().hdr, "the HDR output is set up again: {:?}", r.output());
    r.upload(ID, &picture()).unwrap();
    close(middle(&mut r, ID), want, "float output: the same pixels");
    std::env::remove_var("NV_HDR_ASSUME");
    assert!(r.set_hdr(hwnd, HdrChoice::Off).unwrap());
    assert!(!r.output().float);

    // A picture half way to the card when the device went is handed back, not lost.
    r.begin_upload(7, picture(), 3.5).map_err(|(_, e)| e).unwrap();
    r.simulate_loss();
    r.recreate(hwnd).unwrap();
    let (id, img, tag) = r.take_recovered_upload().expect("the pending upload is kept");
    assert_eq!((id, tag, img.width, img.height), (7, 3.5, SIDE, SIDE));
    assert!(r.take_recovered_upload().is_none());

    drop(r);
    unsafe {
        let _ = DestroyWindow(hwnd);
    }
}
