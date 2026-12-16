#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! NuImporter: bring pictures in from wherever they are.
//!
//! The main window is drawn by hand (a dark studio layout: sources on the left, the preview and film strip in
//! the centre, what-happens-next on the right), following the custom-window pattern of NuEditor and NuGallery.
//! The sources and settings are wired up (see `app`); the preview, film strip and the commands on the selected
//! picture are the remaining phases.
//!
//! Started from NuGallery (Tools > Import) or on its own: `nuimporter.exe [--from gallery] [--into <folder>] [--shot region|full]`.

mod app;
#[path = "../../nugallery/src/gfx.rs"]
#[allow(dead_code)]
mod gfx;
mod widgets;

use app::{App, Msg};
use nv_win::instance::{self, Instance, OpenRequest, Program};
use nv_win::{Event, WindowHandle};
use std::path::PathBuf;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::{mpsc, Arc};

fn main() {
    nv_win::crash::install();
    let s = nv_core::settings::Settings::load();
    nv_codecs::cachedir::configure(&s.more.cache_dir);
    nv_core::i18n::init(&s.more.language, &nv_win::ui_language());
    nv_core::ffmpeg::configure(&s.more.ffmpeg);
    nv_codecs::set_raw_mode(s.raw_mode);

    let args: Vec<String> = std::env::args().skip(1).collect();
    let arg_after = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned();
    let from_gallery = arg_after("--from").as_deref() == Some("gallery");
    let start_dir = arg_after("--into").map(PathBuf::from).filter(|p| p.is_dir()).unwrap_or_default();
    let shot_mode = arg_after("--shot");

    // One importer window: a second launch brings the first one to the front; a `--shot` launch hands the
    // screenshot request to the running window (the mode, and the `--into` folder, ride in the request path).
    let request_path = if let Some(mode) = &shot_mode {
        Some(format!("{}{}\n{}", app::SHOT_FORWARD_PREFIX, if mode == "region" { "region" } else { "full" }, start_dir.display()))
    } else if start_dir.as_os_str().is_empty() {
        None
    } else {
        Some(start_dir.display().to_string())
    };
    let request = OpenRequest { path: request_path, gallery: false, from_gallery, enter: false };
    if let Instance::Forwarded = instance::claim_or_forward_as(Program::Importer, &request) {
        return;
    }

    let title = nv_text::t("importer.title").to_string();
    let hwnd_slot = Arc::new(AtomicIsize::new(0));
    let wake: Arc<dyn Fn() + Send + Sync> = {
        let slot = hwnd_slot.clone();
        Arc::new(move || {
            let h = slot.load(Ordering::Acquire);
            if h != 0 {
                nv_win::post_user_raw(h);
            }
        })
    };
    // The GPU driver on its own thread, like the other programs.
    let (gpu_tx, gpu_rx) = mpsc::channel();
    {
        let wake = wake.clone();
        std::thread::spawn(move || {
            let _ = gpu_tx.send(nv_render::create_device());
            wake();
        });
    }
    let (tx, rx) = mpsc::channel::<Msg>();

    // Windowed by default: fullscreen is never asked for, and no shared window state is consulted here.
    let result = nv_win::run_as(Program::Importer, &title, 1280, 800, false, move |hwnd: WindowHandle, w, h| {
        hwnd_slot.store(hwnd.0 as isize, Ordering::Release);
        let mut app = App::new(hwnd, (w, h), nv_win::dpi_scale(hwnd), wake.clone(), gpu_rx, tx, rx, from_gallery, start_dir, shot_mode);
        Ok(Box::new(move |ev: Event| app.handle(ev)) as Box<dyn FnMut(Event)>)
    });
    if let Err(e) = result {
        eprintln!("NuImporter error: {e}");
        std::process::exit(1);
    }
}
