//! The "Upscale by model" window: `nuviewer.exe --upscale-window <list>` (a process of its own, started by the right-click
//! menu of NuViewer, NuGallery and NuEditor).
//!
//! The left side compares one part of a picture: resize alone on the left of the line, the model on the right. Only that
//! part is run through the model, so trying a model takes seconds and not the minutes of a whole picture. "Upscale" then
//! sends every picture of the list to NuTasks with the choices on screen.

use nv_core::ai_upscale::{self, Engine, Region, Size, Spec, MODELS};
use nv_core::jobs::{self, Task};
use nv_core::settings::Settings;
use nv_core::upscale::{self, Failure, ALGOS};
use nv_editor::raster::Pixels;
use nv_win::picview::{self, Bitmap};
use nv_win::ui::{Form, ID_CANCEL, SELECTION_CHANGED};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Instant;

const ID_TICK: u16 = 100;
const ID_VIEW: u16 = 101;
const ID_STATUS: u16 = 102;
const ID_BAR: u16 = 103;
const ID_STOP: u16 = 104;
const ID_FILE: u16 = 105;
const ID_OVERVIEW: u16 = 106;
const ID_MODEL: u16 = 107;
const ID_ABOUT: u16 = 108;
const ID_KIND: u16 = 109;
const ID_VALUE: u16 = 110;
const ID_RESULT: u16 = 111;
const ID_ALGO: u16 = 112;
const ID_ZOOM: u16 = 113;
const ID_PREVIEW: u16 = 114;
const ID_GO: u16 = 115;

const KIND_NAMES: [&str; 5] = ["Times the size of the picture", "Long side, pixels", "Width, pixels", "Height, pixels", "Megapixels"];
/// What the value box starts with when the kind is chosen.
const KIND_START: [&str; 5] = ["4", "3840", "3840", "2160", "8"];

const HOW_TO: &str = "Choose a model and a size, then press Preview.\n\nThe part inside the frame (top right; click there to move it) is run through the model. Then drag the line: resize alone is on the left, the model on the right.";

/// Not the folder NuTasks works in, which it empties when it starts.
fn preview_dir() -> PathBuf {
    jobs::dir().join("preview")
}

fn file_name(p: &std::path::Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| p.display().to_string())
}

/// What the choices on screen would do to a `w` x `h` picture, in words; and whether it can be done.
pub fn result_line(w: u32, h: u32, spec: &Spec, out: nv_editor::convert::Out) -> (String, bool) {
    let p = match ai_upscale::plan(w, h, spec) {
        Ok(p) => p,
        Err(e) => return (format!("Nothing to do: {e}."), false),
    };
    if let Err(e) = upscale::target_size(p.w, p.h, 1.0, out) {
        return (e, false);
    }
    let mp = |a: u64, b: u64| (a * b) as f64 / 1_000_000.0;
    let mut text = format!("{w} \u{d7} {h}  \u{2192}  {} \u{d7} {} px ({:.1} MP). ", p.w, p.h, mp(p.w as u64, p.h as u64));
    let reached = (p.model_w, p.model_h);
    text += &if reached == (p.w as u64, p.h as u64) {
        format!("The model runs at {}\u{d7}.", p.scale)
    } else if reached.0 > p.w as u64 {
        format!("The model runs at {}\u{d7}, then the filter shrinks to this size.", p.scale)
    } else {
        format!("The model gives {}\u{d7}; the rest of the way is the filter alone.", p.scale)
    };
    (text, true)
}

/// The list the right-click menu wrote: one path a line. It is read once and removed.
fn take_list(list: &std::path::Path) -> Vec<PathBuf> {
    let text = std::fs::read_to_string(list).unwrap_or_default();
    // Only a list from the folder the programs write theirs to is removed: a path typed on a command line stays.
    if list.parent() == Some(ai_upscale::list_dir().as_path()) {
        let _ = std::fs::remove_file(list);
    }
    text.lines().map(str::trim).filter(|l| !l.is_empty()).map(PathBuf::from).collect()
}

enum Done {
    Loaded { index: usize, result: Result<Pixels, String> },
    Previewed { run: u64, shown: Shown, result: Result<ai_upscale::Preview, Failure>, took: f32 },
}

/// What a preview was made from.
#[derive(Clone, Copy, PartialEq)]
struct Shown {
    file: usize,
    region: Region,
    spec: Spec,
    zoom: u32,
}

struct Working {
    /// Which preview this is: a result that arrives late, of a stopped one, has another number.
    run: u64,
    cancel: Arc<AtomicBool>,
    permille: Arc<AtomicU32>,
    since: Instant,
    thread: std::thread::JoinHandle<()>,
}

struct Window {
    files: Vec<PathBuf>,
    index: usize,
    source: Option<Arc<Pixels>>,
    /// The middle of the part to preview, as fractions of the picture.
    centre: (f32, f32),
    engine: Result<Engine, String>,
    tx: mpsc::Sender<Done>,
    rx: mpsc::Receiver<Done>,
    working: Option<Working>,
    runs: u64,
    shown: Option<Shown>,
    /// What the controls said at the last look (they are only polled: an edit box does not report typing).
    seen: String,
    status: String,
    last_busy_look: Instant,
    tasks_busy: bool,
}

impl Window {
    fn spec(&self, f: &Form) -> Option<Spec> {
        let model = &MODELS[f.combo_index(ID_MODEL).min(MODELS.len() - 1)];
        let size = Size::parse(Size::KINDS[f.combo_index(ID_KIND).min(4)], &f.text(ID_VALUE))?;
        let algo = ALGOS[f.combo_index(ID_ALGO).min(ALGOS.len() - 1)];
        Some(Spec { model, size, algo })
    }

    fn zoom(&self, f: &Form) -> u32 {
        if f.is_checked(ID_ZOOM) {
            2
        } else {
            1
        }
    }

    /// The part that a preview made now would cover.
    fn region(&self, f: &Form, spec: &Spec) -> Option<Region> {
        let s = self.source.as_ref()?;
        let view = picview::size(f.control(ID_VIEW)?);
        let (tw, _) = spec.size.target(s.w, s.h);
        let ratio = (tw as f64 / s.w as f64).max(1.0);
        let at = |c: f32, full: u32| ((c as f64 * full as f64) as u32).min(full.saturating_sub(1));
        Some(ai_upscale::region_for(s.w, s.h, at(self.centre.0, s.w), at(self.centre.1, s.h), view.0, view.1, ratio, self.zoom(f) as f64))
    }

    fn frame(&self, r: Region) -> [f32; 4] {
        let Some(s) = &self.source else { return [0.0, 0.0, 1.0, 1.0] };
        [r.x as f32 / s.w as f32, r.y as f32 / s.h as f32, r.w as f32 / s.w as f32, r.h as f32 / s.h as f32]
    }

    fn load(&mut self, f: &Form, index: usize) {
        self.stop();
        self.index = index;
        self.source = None;
        self.shown = None;
        self.centre = (0.5, 0.5);
        self.status = format!("Reading {}\u{2026}", file_name(&self.files[index]));
        if let (Some(view), Some(over)) = (f.control(ID_VIEW), f.control(ID_OVERVIEW)) {
            picview::show_words(view, HOW_TO);
            picview::show_words(over, "Reading the picture\u{2026}");
        }
        let (tx, path) = (self.tx.clone(), self.files[index].clone());
        std::thread::spawn(move || {
            let result = std::panic::catch_unwind(|| upscale::load_source(&path).map_err(|e| e.text().to_string())).unwrap_or_else(|_| Err("the picture can't be decoded".into()));
            let _ = tx.send(Done::Loaded { index, result });
        });
    }

    /// Stop the preview that is being made and wait until the engine has ended.
    fn stop(&mut self) {
        if let Some(w) = self.working.take() {
            w.cancel.store(true, Ordering::Relaxed);
            let _ = w.thread.join();
            self.status = "Preview stopped".into();
        }
    }

    fn start_preview(&mut self, f: &Form) {
        if self.working.is_some() {
            return;
        }
        let engine = match &self.engine {
            Ok(e) => e.clone(),
            Err(e) => {
                self.status = e.clone();
                return;
            }
        };
        let (Some(source), Some(spec)) = (self.source.clone(), self.spec(f)) else { return };
        let Some(region) = self.region(f, &spec) else { return };
        let shown = Shown { file: self.index, region, spec, zoom: self.zoom(f) };
        let cancel = Arc::new(AtomicBool::new(false));
        let permille = Arc::new(AtomicU32::new(0));
        let (tx, flag, far) = (self.tx.clone(), cancel.clone(), permille.clone());
        let since = Instant::now();
        self.runs += 1;
        let run = self.runs;
        let work = preview_dir();
        let thread = std::thread::spawn(move || {
            let progress = |p: f32| far.store((p * 1000.0) as u32, Ordering::Relaxed);
            let watch = ai_upscale::Watch { cancel: &flag, progress: &progress, started: &|_| {} };
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| ai_upscale::preview(&source, region, &spec, &engine, &work, &watch)))
                .unwrap_or_else(|_| Err(Failure::Picture("the preview failed".into())));
            let _ = tx.send(Done::Previewed { run, shown, result, took: since.elapsed().as_secs_f32() });
        });
        self.working = Some(Working { run, cancel, permille, since, thread });
        self.status = format!("Running {} on a part of {} \u{d7} {} px\u{2026}", spec.model.title, region.w, region.h);
    }

    fn take_results(&mut self, f: &Form) {
        while let Ok(done) = self.rx.try_recv() {
            match done {
                Done::Loaded { index, result } => {
                    if index != self.index {
                        continue;
                    }
                    match result {
                        Ok(p) => {
                            if let Some(over) = f.control(ID_OVERVIEW) {
                                let (cw, ch) = picview::size(over);
                                let (_, _, w, h) = picview::fitted(p.w, p.h, cw, ch);
                                let small = nv_editor::resample::resize(&p, w as u32, h as u32, nv_editor::resample::Algo::Area);
                                picview::show_overview(over, Bitmap::from_rgba(small.w, small.h, &small.rgba), [0.0, 0.0, 1.0, 1.0]);
                            }
                            self.source = Some(Arc::new(p));
                            self.status = "Ready".into();
                        }
                        Err(e) => {
                            self.status = format!("{}: {e}", file_name(&self.files[index]));
                            if let Some(over) = f.control(ID_OVERVIEW) {
                                picview::show_words(over, "This picture can't be read.");
                            }
                        }
                    }
                    self.seen.clear();
                }
                Done::Previewed { run, shown, result, took } => {
                    // What a stopped preview sends in late is dropped.
                    if self.working.as_ref().is_none_or(|w| w.run != run) {
                        continue;
                    }
                    if let Some(w) = self.working.take() {
                        let _ = w.thread.join();
                    }
                    if shown.file != self.index {
                        continue;
                    }
                    let Some(view) = f.control(ID_VIEW) else { continue };
                    match result {
                        Ok(p) => {
                            let left = format!("Resize only ({})", upscale::algo_name(shown.spec.algo));
                            picview::show_compare(view, Bitmap::from_rgba(p.before.w, p.before.h, &p.before.rgba), Bitmap::from_rgba(p.after.w, p.after.h, &p.after.rgba), &left, shown.spec.model.title, shown.zoom);
                            self.shown = Some(shown);
                            self.status = format!("Preview made in {took:.1} s. Drag the line to compare.");
                        }
                        Err(e) => {
                            self.status = format!("Preview failed: {}", e.text());
                            picview::show_words(view, &format!("The preview failed:\n{}", e.text()));
                            self.shown = None;
                        }
                    }
                    self.seen.clear();
                }
            }
        }
    }

    /// Bring words and buttons up to date with the controls and the work.
    fn refresh(&mut self, f: &Form) {
        if self.last_busy_look.elapsed().as_millis() > 1500 {
            self.last_busy_look = Instant::now();
            let q = jobs::load(&jobs::dir());
            self.tasks_busy = q.counts().running > 0;
        }
        match &self.working {
            Some(w) => {
                f.progress_set(ID_BAR, w.permille.load(Ordering::Relaxed) as usize, 1000);
                let busy = if self.tasks_busy { "  NuTasks is working too: both share the graphics card." } else { "" };
                f.set_text(ID_STATUS, &format!("{}  {:.0} s{busy}", self.status, w.since.elapsed().as_secs_f32()));
            }
            None => {
                f.progress_set(ID_BAR, 0, 0);
                f.set_text(ID_STATUS, &self.status);
            }
        }
        let spec = self.spec(f);
        let now = format!("{}|{}|{}|{}|{}|{:?}|{}|{}", f.combo_index(ID_MODEL), f.combo_index(ID_KIND), f.text(ID_VALUE), f.combo_index(ID_ALGO), f.is_checked(ID_ZOOM), self.centre, self.working.is_some(), self.source.is_some());
        if now == self.seen {
            return;
        }
        self.seen = now;
        let model = &MODELS[f.combo_index(ID_MODEL).min(MODELS.len() - 1)];
        let missing = match &self.engine {
            Ok(e) if !e.has(model) => Some(format!("The files of this model are not in {}", e.models.display())),
            Ok(_) => None,
            Err(e) => Some(e.clone()),
        };
        f.set_text(ID_ABOUT, missing.as_deref().unwrap_or(model.about));
        let (line, possible) = match (&self.source, spec) {
            (_, None) => ("Type a size: more than 1 for \"times\", whole pixels for a side.".to_string(), false),
            (None, Some(_)) => (String::new(), false),
            (Some(s), Some(spec)) => result_line(s.w, s.h, &spec, upscale::output_format(&self.files[self.index])),
        };
        let stale = match (self.shown, spec) {
            (Some(shown), Some(spec)) => self.region(f, &spec).map(|region| Shown { file: self.index, region, spec, zoom: self.zoom(f) }) != Some(shown),
            _ => false,
        };
        f.set_text(ID_RESULT, &if stale { format!("{line}  (The preview shows the earlier choices.)") } else { line });
        if let (Some(spec), Some(over)) = (spec, f.control(ID_OVERVIEW)) {
            if let Some(r) = self.region(f, &spec) {
                picview::set_frame(over, self.frame(r));
            }
        }
        let ready = missing.is_none() && spec.is_some();
        f.enable(ID_PREVIEW, ready && possible && self.working.is_none());
        f.enable(ID_STOP, self.working.is_some());
        // With several pictures, the one on screen need not be one the choice can do something with.
        f.enable(ID_GO, ready && (possible || self.files.len() > 1));
    }

    /// Hand every picture to NuTasks. True when it was taken over.
    fn send(&mut self, f: &Form) -> bool {
        let Some(spec) = self.spec(f) else { return false };
        self.stop();
        let _ = Settings::change(|s| s.upscale_model = spec);
        match jobs::submit_shown(&Task::Model(spec), &self.files) {
            Ok(()) => true,
            Err(e) => {
                self.status = format!("Could not start: {e}");
                false
            }
        }
    }
}

/// Show the window for the pictures listed in `list`; returns when it is closed.
pub fn run(list: &std::path::Path) {
    let files: Vec<PathBuf> = take_list(list).into_iter().filter(|p| upscale::can_upscale(p)).collect();
    if files.is_empty() {
        nv_win::shell::message("Upscale by model: there is no still picture to work on.");
        return;
    }
    let settings = Settings::load();
    crate::colour::apply_at_startup(&settings);
    nv_core::plugins::load(settings.plugins);
    let Ok(form) = Form::new("NuViewer \u{2014} Upscale by model", 1096, 690) else { return };
    let last = settings.upscale_model;

    form.picture_view(ID_VIEW, 16, 16, 712, 600);
    form.label_id(ID_STATUS, 16, 624, 712, 20, "");
    form.progress(ID_BAR, 16, 650, 592, 18);
    form.button(ID_STOP, 618, 644, 110, 30, "Stop preview", false);

    let x = 746;
    form.label(x, 16, 334, 20, if files.len() == 1 { "Picture:" } else { "Preview picture (all of them are upscaled):" });
    let names: Vec<String> = files.iter().map(|p| file_name(p)).collect();
    form.combo(ID_FILE, x, 38, 334, 300, &names.iter().map(String::as_str).collect::<Vec<_>>(), 0);
    form.picture_view(ID_OVERVIEW, x, 70, 334, 180);
    form.label(x, 254, 334, 20, "Click or drag there to choose the part to preview.");
    form.label(x, 282, 334, 20, "Model:");
    let titles: Vec<&str> = MODELS.iter().map(|m| m.title).collect();
    form.combo(ID_MODEL, x, 304, 334, 200, &titles, MODELS.iter().position(|m| m == last.model).unwrap_or(0));
    form.label_id(ID_ABOUT, x, 336, 334, 54, "");
    form.label(x, 396, 334, 20, "Size of the result:");
    let kind = Size::KINDS.iter().position(|k| *k == last.size.kind()).unwrap_or(0);
    form.combo(ID_KIND, x, 418, 224, 160, &KIND_NAMES, kind);
    form.edit(ID_VALUE, x + 232, 418, 102, 24, &last.size.value_text());
    form.label_id(ID_RESULT, x, 450, 334, 58, "");
    form.label(x, 512, 334, 20, "Filter that brings the model's picture to that size:");
    let filters: Vec<&str> = ALGOS.iter().map(|&a| upscale::algo_name(a)).collect();
    form.combo(ID_ALGO, x, 534, 334, 160, &filters, ALGOS.iter().position(|a| *a == last.algo).unwrap_or(0));
    form.check(ID_ZOOM, x, 568, 334, 22, "Show the preview at 200%", false);
    form.button(ID_PREVIEW, x, 598, 160, 34, "Preview", true);
    let go = if files.len() == 1 { "Upscale".to_string() } else { format!("Upscale {} pictures", files.len()) };
    form.button(ID_GO, x, 644, 220, 30, &go, false);
    form.button(ID_CANCEL, x + 232, 644, 102, 30, "Close", false);

    let (tx, rx) = mpsc::channel();
    let mut window = Window {
        files,
        index: 0,
        source: None,
        centre: (0.5, 0.5),
        engine: Engine::find(),
        tx,
        rx,
        working: None,
        runs: 0,
        shown: None,
        seen: String::new(),
        status: String::new(),
        last_busy_look: Instant::now(),
        tasks_busy: false,
    };
    window.load(&form, 0);

    // The window asks for news ten times a second.
    let handle = form.hwnd.0 as isize;
    let closed = Arc::new(AtomicBool::new(false));
    let stop_ticking = closed.clone();
    let ticker = std::thread::spawn(move || {
        while !stop_ticking.load(Ordering::Relaxed) {
            if !nv_win::post_command(handle, ID_TICK) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    });

    form.run(&mut |f, id| {
        let changed = id & SELECTION_CHANGED != 0;
        match id & !SELECTION_CHANGED {
            ID_CANCEL => {
                window.stop();
                return true;
            }
            ID_TICK => window.take_results(f),
            ID_FILE if changed => {
                let i = f.combo_index(ID_FILE).min(window.files.len() - 1);
                if i != window.index {
                    window.load(f, i);
                }
            }
            ID_KIND if changed => f.set_text(ID_VALUE, KIND_START[f.combo_index(ID_KIND).min(4)]),
            ID_OVERVIEW => {
                if let Some(over) = f.control(ID_OVERVIEW) {
                    window.centre = picview::point(over);
                    window.seen.clear();
                }
            }
            ID_PREVIEW => window.start_preview(f),
            ID_STOP => {
                window.stop();
                window.seen.clear();
            }
            ID_GO => {
                if window.send(f) {
                    return true;
                }
            }
            _ => {}
        }
        window.refresh(f);
        false
    });
    window.stop(); // the close box while a preview runs: the engine is ended before this process is
    closed.store(true, Ordering::Relaxed);
    let _ = ticker.join();
}

#[cfg(test)]
mod tests {
    use super::*;
    use nv_editor::convert::Out;
    use nv_editor::resample::Algo;

    #[test]
    fn the_result_line_says_what_the_model_and_the_filter_will_each_do() {
        let spec = |id: &str, size| Spec { model: ai_upscale::model(id).unwrap(), size, algo: Algo::Lanczos };
        let (t, ok) = result_line(1000, 500, &spec("anime6b", Size::Times(4.0)), Out::Png);
        assert!(ok && t.contains("4000 \u{d7} 2000 px (8.0 MP)") && t.ends_with("The model runs at 4\u{d7}."), "{t}");
        let (t, _) = result_line(1000, 500, &spec("anime6b", Size::Times(2.0)), Out::Png);
        assert!(t.contains("runs at 4\u{d7}, then the filter shrinks"), "{t}");
        let (t, _) = result_line(1000, 500, &spec("remacri", Size::LongEdge(6000)), Out::Png);
        assert!(t.contains("the rest of the way is the filter alone"), "{t}");
        let (t, ok) = result_line(4000, 2000, &spec("remacri", Size::LongEdge(2000)), Out::Png);
        assert!(!ok && t.starts_with("Nothing to do"), "{t}");
        let (t, ok) = result_line(9000, 100, &spec("remacri", Size::Times(2.0)), Out::Webp);
        assert!(!ok && t.contains("16383"), "{t}");
    }
}
