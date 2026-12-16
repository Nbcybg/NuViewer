//! Upscale by model: an AI network makes the picture larger, then a resize filter brings it to exactly the size that was
//! asked for. The networks are run by another program, `realesrgan-ncnn-vulkan.exe` (Vulkan, on the graphics card), which
//! lives with its models in the `upscale` folder next to the programs. See docs/upscale.md.
//!
//! What that program does, measured with the 2022-04-24 build, and what is done about it here:
//! * it ends with exit code 0 even when it could not read the picture -> success is "the result file is there";
//! * a model that is not there crashes it -> the model files are looked for before it is started;
//! * asked for 2x, a model made for 4x gives a picture of the right size that holds only the top left quarter, and says
//!   nothing -> a model is only ever run at a scale it was made for, and the size is corrected afterwards.

use crate::upscale::{self, Failure};
use nv_editor::convert::{self, Out};
use nv_editor::raster::Pixels;
use nv_editor::resample::{self, Algo};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

#[derive(PartialEq, Eq, Debug)]
pub struct Model {
    /// How settings and the queue name it.
    pub id: &'static str,
    /// How the engine names it (`-n`), which is also the name of its files.
    pub engine: &'static str,
    pub title: &'static str,
    /// What it is for, in two short lines for the window.
    pub about: &'static str,
    /// The scales it was made for, smallest first.
    pub scales: &'static [u32],
}

/// The models that come with NuViewer. What `about` says rests on a few test pictures on one PC (docs/upscale.md).
pub static MODELS: [Model; 4] = [
    Model { id: "anime6b", engine: "realesrgan-x4plus-anime", title: "Real-ESRGAN anime 6B", about: "Anime and line art: the cleanest lines. Photos start to look drawn. Medium speed.", scales: &[4] },
    Model { id: "remacri", engine: "remacri-4x", title: "Remacri (FoolhardyVEVO)", about: "Pictures in general, keeps much texture. On a heavily compressed JPEG it can invent shapes. Slow. Non-commercial licence.", scales: &[4] },
    Model { id: "x4plus", engine: "realesrgan-x4plus", title: "Real-ESRGAN x4plus", about: "Photos in general, evens out noise and JPEG damage. Some pictures come out darker. Slow.", scales: &[4] },
    Model { id: "animevideov3", engine: "realesr-animevideov3", title: "Real-ESRGAN animevideo v3", about: "Fast and light, made for anime video: drawings. Photos look drawn. The quickest of the four.", scales: &[2, 3, 4] },
];

pub fn model(id: &str) -> Option<&'static Model> {
    MODELS.iter().find(|m| m.id == id)
}

/// How large the result is to be. The shape of the picture stays.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Size {
    /// Both sides this many times (more than 1).
    Times(f32),
    LongEdge(u32),
    Width(u32),
    Height(u32),
    /// About this many million pixels.
    Megapixels(f32),
}

impl Size {
    pub const KINDS: [&'static str; 5] = ["times", "long", "width", "height", "mp"];

    pub fn kind(self) -> &'static str {
        match self {
            Size::Times(_) => "times",
            Size::LongEdge(_) => "long",
            Size::Width(_) => "width",
            Size::Height(_) => "height",
            Size::Megapixels(_) => "mp",
        }
    }

    pub fn value_text(self) -> String {
        match self {
            Size::Times(v) | Size::Megapixels(v) => upscale::factor_text(v),
            Size::LongEdge(v) | Size::Width(v) | Size::Height(v) => v.to_string(),
        }
    }

    /// What the user typed for `kind`; None when it can't be used.
    pub fn parse(kind: &str, value: &str) -> Option<Size> {
        let t: String = value.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_ascii_lowercase();
        let t = t.trim_end_matches("px").trim_end_matches("mp").trim_matches(|c| c == 'x' || c == '\u{d7}').replace(',', ".");
        let decimal = || t.parse::<f32>().ok().map(|v| (v * 100.0).round() / 100.0).filter(|v| v.is_finite());
        let pixels = || t.parse::<u32>().ok().filter(|v| *v >= 1);
        match kind {
            "times" => decimal().filter(|v| *v > 1.0).map(Size::Times),
            "mp" => decimal().filter(|v| *v > 0.0).map(Size::Megapixels),
            "long" => pixels().map(Size::LongEdge),
            "width" => pixels().map(Size::Width),
            "height" => pixels().map(Size::Height),
            _ => None,
        }
    }

    /// The size a `w` x `h` picture is to become (which may turn out not to be larger: see `plan`).
    pub fn target(self, w: u32, h: u32) -> (u64, u64) {
        let by = |k: f64| (((w as f64 * k).round() as u64).max(1), ((h as f64 * k).round() as u64).max(1));
        match self {
            Size::Times(f) => by(f as f64),
            Size::LongEdge(l) => by(l as f64 / w.max(h) as f64),
            Size::Width(x) => by(x as f64 / w as f64),
            Size::Height(y) => by(y as f64 / h as f64),
            Size::Megapixels(m) => by((m as f64 * 1_000_000.0 / (w as f64 * h as f64)).sqrt()),
        }
    }

    /// "2×", "3840 px long side", "8 MP".
    pub fn describe(self) -> String {
        let v = self.value_text();
        match self {
            Size::Times(_) => format!("{v}\u{d7}"),
            Size::LongEdge(_) => format!("{v} px long side"),
            Size::Width(_) => format!("{v} px wide"),
            Size::Height(_) => format!("{v} px high"),
            Size::Megapixels(_) => format!("{v} MP"),
        }
    }

    /// For the file name: "x2", "3840px", "w1920", "h1080", "8mp".
    pub fn tag(self) -> String {
        let v = self.value_text();
        match self {
            Size::Times(_) => format!("x{v}"),
            Size::LongEdge(_) => format!("{v}px"),
            Size::Width(_) => format!("w{v}"),
            Size::Height(_) => format!("h{v}"),
            Size::Megapixels(_) => format!("{v}mp"),
        }
    }
}

/// One choice of model, size and the filter that brings the model's picture to that size.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Spec {
    pub model: &'static Model,
    pub size: Size,
    pub algo: Algo,
}

impl Default for Spec {
    fn default() -> Spec {
        Spec { model: &MODELS[0], size: Size::Times(4.0), algo: Algo::Lanczos }
    }
}

impl Spec {
    /// "anime6b:times:2:lanczos", for the settings file and the queue.
    pub fn text(&self) -> String {
        format!("{}:{}:{}:{}", self.model.id, self.size.kind(), self.size.value_text(), self.algo.id())
    }

    pub fn parse(text: &str) -> Option<Spec> {
        let f: Vec<&str> = text.trim().split(':').collect();
        let [m, kind, value, algo] = f.as_slice() else { return None };
        Some(Spec { model: model(m)?, size: Size::parse(kind, value)?, algo: Algo::from_id(algo)? })
    }

    /// "Real-ESRGAN anime 6B, 2×".
    pub fn describe(&self) -> String {
        format!("{}, {}", self.model.title, self.size.describe())
    }

    /// "_anime6b_x2"
    pub fn suffix(&self) -> String {
        format!("_{}_{}", self.model.id, self.size.tag())
    }
}

/// How one picture is to be made.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Plan {
    /// The scale the model is run at.
    pub scale: u32,
    /// What the model gives.
    pub model_w: u64,
    pub model_h: u64,
    /// What is written.
    pub w: u32,
    pub h: u32,
}

/// The smallest scale the model was made for that reaches `ratio` (so that the filter only has to shrink), or its largest.
pub fn run_scale(m: &Model, ratio: f64) -> u32 {
    m.scales.iter().copied().find(|&s| s as f64 + 1e-3 >= ratio).unwrap_or_else(|| *m.scales.last().expect("a model has a scale"))
}

/// What happens to a `w` x `h` picture, or why nothing does.
pub fn plan(w: u32, h: u32, spec: &Spec) -> Result<Plan, String> {
    let (tw, th) = spec.size.target(w, h);
    if tw <= w as u64 && th <= h as u64 {
        return Err(format!("it is {w} x {h} px already, and {} would not make it larger", spec.size.describe()));
    }
    if tw > i32::MAX as u64 || th > i32::MAX as u64 {
        return Err(format!("{tw} x {th} px is more than a picture can be"));
    }
    let ratio = (tw as f64 / w as f64).max(th as f64 / h as f64);
    let scale = run_scale(spec.model, ratio);
    Ok(Plan { scale, model_w: w as u64 * scale as u64, model_h: h as u64 * scale as u64, w: tw as u32, h: th as u32 })
}

// ---- the engine ---------------------------------------------------------------------------------------------------

pub const ENGINE_EXE: &str = "realesrgan-ncnn-vulkan.exe";

/// The folder with the engine and `models\` (`NUVIEWER_UPSCALE_DIR` for tests).
pub fn engine_dir() -> Option<PathBuf> {
    if let Some(d) = std::env::var_os("NUVIEWER_UPSCALE_DIR") {
        return Some(PathBuf::from(d));
    }
    Some(std::env::current_exe().ok()?.parent()?.join("upscale"))
}

#[derive(Clone, Debug)]
pub struct Engine {
    pub exe: PathBuf,
    pub models: PathBuf,
}

impl Engine {
    pub fn at(dir: &Path) -> Result<Engine, String> {
        let exe = dir.join(ENGINE_EXE);
        if !exe.is_file() {
            return Err(format!("the AI upscaling engine is not there ({}): see docs\\upscale.md", exe.display()));
        }
        Ok(Engine { exe, models: dir.join("models") })
    }

    pub fn find() -> Result<Engine, String> {
        Engine::at(&engine_dir().ok_or("the program's own folder can't be found")?)
    }

    /// The name of the model's files at `scale` (without extension).
    fn stem(m: &Model, scale: u32) -> String {
        if m.scales.len() > 1 {
            format!("{}-x{scale}", m.engine)
        } else {
            m.engine.to_string()
        }
    }

    /// Are all files of the model there?
    pub fn has(&self, m: &Model) -> bool {
        m.scales.iter().all(|&s| ["param", "bin"].iter().all(|ext| self.models.join(format!("{}.{ext}", Engine::stem(m, s))).is_file()))
    }
}

/// What to tell the caller while the engine works.
pub struct Watch<'a> {
    pub cancel: &'a AtomicBool,
    /// How far the model is, 0..=1.
    pub progress: &'a (dyn Fn(f32) + Sync),
    /// The engine's process right after it started (NuTasks ties it to itself, so it can't outlive it).
    pub started: &'a (dyn Fn(&std::process::Child) + Sync),
}

/// "42.50%" -> 0.425
pub fn parse_progress(line: &str) -> Option<f32> {
    let v: f32 = line.trim().strip_suffix('%')?.parse().ok()?;
    (0.0..=100.0).contains(&v).then_some(v / 100.0)
}

#[derive(PartialEq, Debug)]
enum Said {
    Fine,
    /// The graphics card ran out of memory (or lost the work): smaller tiles may do.
    NoRoom,
    NoGraphics,
    Other(String),
}

/// What the engine's own lines say went wrong. It can print these and still end with exit code 0.
fn judge(lines: &[String]) -> Said {
    let has = |needle: &str| lines.iter().any(|l| l.contains(needle));
    if has("vkAllocateMemory failed") || has("vkQueueSubmit failed") || has("vkWaitForFences failed") {
        return Said::NoRoom;
    }
    if has("invalid gpu device") || has("vkCreateInstance failed") || has("vkCreateDevice failed") {
        return Said::NoGraphics;
    }
    match lines.iter().find(|l| l.contains("failed")) {
        Some(l) => Said::Other(l.trim().to_string()),
        None => Said::Fine,
    }
}

enum Run {
    Done,
    NoRoom,
    Failed(Failure),
}

fn run_once(engine: &Engine, input: &Path, output: &Path, m: &Model, scale: u32, tile: u32, watch: &Watch) -> Run {
    let _ = std::fs::remove_file(output);
    let mut c = Command::new(&engine.exe);
    c.arg("-i").arg(input).arg("-o").arg(output).arg("-m").arg(&engine.models).args(["-n", m.engine, "-s", &scale.to_string(), "-f", "png"]);
    if tile > 0 {
        c.args(["-t", &tile.to_string()]);
    }
    c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = match c.spawn() {
        Ok(child) => child,
        Err(e) => return Run::Failed(Failure::NoEngine(format!("the AI engine can't be started: {e}"))),
    };
    (watch.started)(&child);
    let stderr = child.stderr.take();
    let (status, lines) = std::thread::scope(|s| {
        let reader = s.spawn(move || {
            let mut kept = Vec::new();
            let Some(stderr) = stderr else { return kept };
            let mut r = BufReader::new(stderr);
            let mut buf = Vec::new();
            while r.read_until(b'\n', &mut buf).is_ok_and(|n| n > 0) {
                let line = String::from_utf8_lossy(&buf).trim_end().to_string();
                buf.clear();
                match parse_progress(&line) {
                    Some(p) => (watch.progress)(p),
                    // The lines about the card come first; what went wrong, if anything, comes last.
                    None => {
                        kept.push(line);
                        if kept.len() > 60 {
                            kept.remove(0);
                        }
                    }
                }
            }
            kept
        });
        let status = loop {
            if watch.cancel.load(Ordering::Relaxed) {
                let _ = child.kill();
            }
            match child.try_wait() {
                Ok(Some(status)) => break Some(status),
                Ok(None) => std::thread::sleep(std::time::Duration::from_millis(60)),
                Err(_) => break None,
            }
        };
        (status, reader.join().unwrap_or_default())
    });
    if watch.cancel.load(Ordering::Relaxed) {
        return Run::Failed(Failure::Cancelled);
    }
    let made = std::fs::metadata(output).is_ok_and(|m| m.len() > 0);
    match judge(&lines) {
        Said::NoRoom => Run::NoRoom,
        Said::NoGraphics => Run::Failed(Failure::NoEngine("the AI engine found no graphics card it can use (it needs a card with a Vulkan driver)".into())),
        Said::Other(why) => Run::Failed(Failure::Picture(format!("the AI engine: {why}"))),
        Said::Fine if made && status.is_some_and(|s| s.success()) => Run::Done,
        Said::Fine => Run::Failed(Failure::Picture(match status.and_then(|s| s.code()) {
            Some(0) => "the AI engine made no picture".into(),
            Some(code) => format!("the AI engine stopped (code {code})"),
            None => "the AI engine stopped".into(),
        })),
    }
}

/// A PNG of the engine's, read as it is: it has no profile, and no colour setting of the user's may be applied to it.
fn read_png(path: &Path) -> Result<Pixels, String> {
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut dec = png::Decoder::new(BufReader::new(file));
    dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut r = dec.read_info().map_err(|e| e.to_string())?;
    let size = r.output_buffer_size().ok_or("picture too large")?;
    let mut buf = nv_codecs::resources::zeroed(size as u64)?;
    let info = r.next_frame(&mut buf).map_err(|e| e.to_string())?;
    buf.truncate(info.buffer_size());
    let n = info.width as usize * info.height as usize;
    let rgba = match info.color_type {
        png::ColorType::Rgba => buf,
        png::ColorType::Rgb => {
            let mut out = nv_codecs::resources::zeroed(n as u64 * 4)?;
            for (d, s) in out.chunks_exact_mut(4).zip(buf.chunks_exact(3)) {
                d.copy_from_slice(&[s[0], s[1], s[2], 255]);
            }
            out
        }
        other => return Err(format!("unexpected {other:?} picture from the engine")),
    };
    if rgba.len() != n * 4 {
        return Err("the picture from the engine is cut short".into());
    }
    Ok(Pixels::new(info.width, info.height, rgba))
}

/// Nothing but black where something was to be seen: what a graphics card that failed quietly gives.
fn went_black(before: &Pixels, after: &Pixels) -> bool {
    let lit = |p: &Pixels| p.rgba.chunks_exact(4).step_by(7).any(|c| c[3] > 0 && c[..3].iter().any(|&v| v > 8));
    lit(before) && !lit(after)
}

/// A folder for the pictures handed to the engine and back, removed when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new(under: &Path) -> Result<Scratch, String> {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let d = under.join(format!("{}-{}", std::process::id(), SEQ.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir_all(&d).map_err(|e| format!("{}: {e}", d.display()))?;
        Ok(Scratch(d))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Where those folders are made for the pictures NuTasks works on (it clears the folder when it starts).
pub fn work_dir() -> PathBuf {
    crate::jobs::dir().join("work")
}

/// Where the lists of pictures for the "Upscale by model" window are written.
pub fn list_dir() -> PathBuf {
    crate::jobs::dir().join("windows")
}

/// Open the "Upscale by model" window (`nuviewer.exe --upscale-window <list>`) for these pictures.
pub fn open_window(files: &[PathBuf]) -> Result<(), String> {
    if files.is_empty() {
        return Err("nothing to upscale".into());
    }
    let exe = crate::jobs::agent_exe().ok_or("nuviewer.exe is missing next to this program")?;
    let dir = list_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let list = dir.join(format!("{stamp}-{}.lst", std::process::id()));
    let text: String = files.iter().map(|f| format!("{}\n", f.display())).collect();
    std::fs::write(&list, text).map_err(|e| format!("{}: {e}", list.display()))?;
    Command::new(&exe).arg("--upscale-window").arg(&list).spawn().map(|_| ()).map_err(|e| format!("{}: {e}", exe.display()))
}

/// Run the model alone on `src` at `scale` (one it was made for).
fn model_pass(engine: &Engine, src: &Pixels, m: &Model, scale: u32, work: &Path, watch: &Watch) -> Result<Pixels, Failure> {
    let fail = |e: String| Failure::Picture(e);
    if !engine.has(m) {
        return Err(Failure::NoEngine(format!("the files of the model {} are not in {}", m.title, engine.models.display())));
    }
    // The picture on its way in, the model's picture on its way out: both uncompressed at worst.
    let bytes = (src.w as u64 * src.h as u64 * 4).saturating_mul(1 + scale as u64 * scale as u64);
    nv_codecs::resources::need_disk(work, bytes).map_err(Failure::DiskFull)?;
    let scratch = Scratch::new(work).map_err(fail)?;
    let (input, output) = (scratch.0.join("in.png"), scratch.0.join("out.png"));
    let png = convert::encode(src, Out::Png, [0; 3], None).map_err(fail)?;
    std::fs::write(&input, png).map_err(|e| fail(format!("{}: {e}", input.display())))?;
    upscale::stop_if(watch.cancel)?;
    // The engine's own choice of tile size first, then smaller ones if the card runs out of memory.
    for tile in [0, 64, 32] {
        match run_once(engine, &input, &output, m, scale, tile, watch) {
            Run::Done => {
                let big = read_png(&output).map_err(fail)?;
                if (big.w as u64, big.h as u64) != (src.w as u64 * scale as u64, src.h as u64 * scale as u64) {
                    return Err(fail(format!("the AI engine made {} x {} px instead of {scale} times {} x {}", big.w, big.h, src.w, src.h)));
                }
                if went_black(src, &big) {
                    return Err(fail("the AI engine made a black picture (the graphics card or its driver failed)".into()));
                }
                return Ok(big);
            }
            Run::NoRoom => (watch.progress)(0.0),
            Run::Failed(f) => return Err(f),
        }
    }
    Err(fail("the graphics card ran out of memory, also with the smallest tiles: close other programs that use it, or take the smaller model".into()))
}

/// The memory this program needs for its side of a plan (the engine's own comes on top).
pub fn memory_needed(p: &Plan) -> u64 {
    let model = p.model_w.saturating_mul(p.model_h).saturating_mul(4);
    let result = (p.w as u64).saturating_mul(p.h as u64).saturating_mul(4);
    model.saturating_mul(2).saturating_add(result.saturating_mul(2))
}

/// Upscale one file. Returns the new file, `name_model_size.ext` next to it.
pub fn upscale_file(src: &Path, spec: &Spec, engine: &Engine, work: &Path, watch: &Watch) -> Result<PathBuf, Failure> {
    let fail = |e: String| Failure::Picture(e);
    upscale::stop_if(watch.cancel)?;
    let source = upscale::load_source(src)?;
    let p = plan(source.w, source.h, spec).map_err(fail)?;
    // What can't be written is refused now, not after minutes of work.
    upscale::target_size(p.w, p.h, 1.0, upscale::output_format(src)).map_err(fail)?;
    nv_codecs::resources::need_memory(memory_needed(&p)).map_err(fail)?;
    let big = model_pass(engine, &source, spec.model, p.scale, work, watch)?;
    drop(source);
    upscale::stop_if(watch.cancel)?;
    let result = resample::resize(&big, p.w, p.h, spec.algo); // the same size comes back unchanged
    drop(big);
    upscale::write_result(src, result, &spec.suffix(), watch.cancel)
}

// ---- the preview of one part --------------------------------------------------------------------------------------

/// A rectangle of the source picture, in its pixels.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Region {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

/// The part of a `sw` x `sh` picture, around (`cx`, `cy`), whose result fills a `view_w` x `view_h` window at one result
/// pixel per `zoom` window pixels; `ratio` is how much larger the result is than the source.
pub fn region_for(sw: u32, sh: u32, cx: u32, cy: u32, view_w: u32, view_h: u32, ratio: f64, zoom: f64) -> Region {
    let side = |view: u32, full: u32| ((view as f64 / (ratio * zoom).max(0.01)).ceil() as u32).clamp(16.min(full), full);
    let (w, h) = (side(view_w, sw), side(view_h, sh));
    Region { x: cx.saturating_sub(w / 2).min(sw - w), y: cy.saturating_sub(h / 2).min(sh - h), w, h }
}

/// Pixels around the region that the model sees too, so that the part looks as it will in the whole picture.
const MARGIN: u32 = 16;

fn crop(p: &Pixels, r: Region) -> Pixels {
    let mut out = Vec::with_capacity(r.w as usize * r.h as usize * 4);
    for y in r.y..r.y + r.h {
        let at = (y as usize * p.w as usize + r.x as usize) * 4;
        out.extend_from_slice(&p.rgba[at..at + r.w as usize * 4]);
    }
    Pixels::new(r.w, r.h, out)
}

pub struct Preview {
    /// The part made larger by the resize filter alone: what there is without a model.
    pub before: Pixels,
    /// The same part as the model and the filter make it.
    pub after: Pixels,
}

/// Make `region` of `source` the way the whole picture would be made.
pub fn preview(source: &Pixels, region: Region, spec: &Spec, engine: &Engine, work: &Path, watch: &Watch) -> Result<Preview, Failure> {
    let fail = |e: String| Failure::Picture(e);
    let p = plan(source.w, source.h, spec).map_err(fail)?;
    let (rx, ry) = (p.w as f64 / source.w as f64, p.h as f64 / source.h as f64);
    let x0 = region.x.saturating_sub(MARGIN);
    let y0 = region.y.saturating_sub(MARGIN);
    let padded = Region { x: x0, y: y0, w: (region.x + region.w + MARGIN).min(source.w) - x0, h: (region.y + region.h + MARGIN).min(source.h) - y0 };
    let part = crop(source, padded);
    // The padded part at the final scale, then the margin cut off again.
    let at = |v: u32, k: f64| ((v as f64 * k).round() as u32).max(1);
    let (pw, ph) = (at(padded.w, rx), at(padded.h, ry));
    let inner = |full_w: u32, full_h: u32| {
        let (x, y) = (at(region.x - padded.x, rx).min(full_w - 1), at(region.y - padded.y, ry).min(full_h - 1));
        let x = if region.x == padded.x { 0 } else { x };
        let y = if region.y == padded.y { 0 } else { y };
        Region { x, y, w: at(region.w, rx).min(full_w - x), h: at(region.h, ry).min(full_h - y) }
    };
    nv_codecs::resources::need_memory(memory_needed(&Plan { model_w: part.w as u64 * p.scale as u64, model_h: part.h as u64 * p.scale as u64, w: pw, h: ph, scale: p.scale })).map_err(fail)?;
    let big = model_pass(engine, &part, spec.model, p.scale, work, watch)?;
    let after = resample::resize(&big, pw, ph, spec.algo);
    let before = resample::resize(&part, pw, ph, spec.algo);
    let r = inner(pw, ph);
    Ok(Preview { before: crop(&before, r), after: crop(&after, r) })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(model_id: &str, size: Size) -> Spec {
        Spec { model: model(model_id).unwrap(), size, algo: Algo::Lanczos }
    }

    #[test]
    fn sizes_are_read_as_typed_and_keep_the_shape() {
        assert_eq!(Size::parse("times", " 2x "), Some(Size::Times(2.0)));
        assert_eq!(Size::parse("times", "1,5"), Some(Size::Times(1.5)));
        assert_eq!(Size::parse("long", "3840 px"), Some(Size::LongEdge(3840)));
        assert_eq!(Size::parse("mp", "8.3 MP"), Some(Size::Megapixels(8.3)));
        for (kind, bad) in [("times", "1"), ("times", "0.5"), ("times", "abc"), ("long", "0"), ("long", "12.5"), ("mp", "-1"), ("width", ""), ("area", "2")] {
            assert_eq!(Size::parse(kind, bad), None, "{kind} {bad}");
        }
        assert_eq!(Size::Times(2.0).target(1920, 1080), (3840, 2160));
        assert_eq!(Size::LongEdge(3840).target(1080, 1920), (2160, 3840));
        assert_eq!(Size::Width(1000).target(400, 300), (1000, 750));
        assert_eq!(Size::Height(900).target(400, 300), (1200, 900));
        let (w, h) = Size::Megapixels(8.0).target(1000, 500);
        assert_eq!((w, h), (4000, 2000));
    }

    #[test]
    fn a_choice_survives_being_written_down() {
        for s in [Spec::default(), Spec { model: model("remacri").unwrap(), size: Size::Megapixels(12.5), algo: Algo::Mitchell }, spec("animevideov3", Size::Width(2000))] {
            assert_eq!(Spec::parse(&s.text()), Some(s), "{}", s.text());
        }
        for bad in ["", "nomodel:times:2:lanczos", "remacri:times:1:lanczos", "remacri:times:2:magic", "remacri:times:2"] {
            assert_eq!(Spec::parse(bad), None, "{bad}");
        }
        assert_eq!(spec("anime6b", Size::Times(2.0)).suffix(), "_anime6b_x2");
        assert_eq!(spec("remacri", Size::LongEdge(3840)).suffix(), "_remacri_3840px");
    }

    #[test]
    fn a_model_is_only_run_at_a_scale_it_was_made_for() {
        for (ratio, scale) in [(1.5, 4), (2.0, 4), (4.0, 4), (6.0, 4)] {
            assert_eq!(run_scale(model("x4plus").unwrap(), ratio), scale);
        }
        for (ratio, scale) in [(1.5, 2), (2.0, 2), (2.01, 3), (3.0, 3), (3.5, 4), (9.0, 4)] {
            assert_eq!(run_scale(model("animevideov3").unwrap(), ratio), scale, "{ratio}");
        }
        // 2x with a 4x model: it runs at 4x and the result is brought down to 2x.
        let p = plan(1000, 500, &spec("anime6b", Size::Times(2.0))).unwrap();
        assert_eq!((p.scale, p.model_w, p.model_h, p.w, p.h), (4, 4000, 2000, 2000, 1000));
        assert!(plan(4000, 2000, &spec("anime6b", Size::LongEdge(3000))).unwrap_err().contains("would not make it larger"));
        assert!(plan(4000, 2000, &spec("anime6b", Size::LongEdge(4000))).is_err(), "the same size is not larger");
    }

    #[test]
    fn the_engines_own_words_are_believed_over_its_exit_code() {
        let lines = |t: &[&str]| t.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(judge(&lines(&["[0 Card]  queueC=2[8]", ""])), Said::Fine);
        assert_eq!(judge(&lines(&["decode image broken.png failed"])), Said::Other("decode image broken.png failed".into()));
        assert_eq!(judge(&lines(&["vkAllocateMemory failed -2", "encode image failed"])), Said::NoRoom);
        assert_eq!(judge(&lines(&["invalid gpu device"])), Said::NoGraphics);
        assert_eq!(parse_progress("42.50%"), Some(0.425));
        assert_eq!(parse_progress("100.00%"), Some(1.0));
        for no in ["[0 Card] %", "%", "101%", "done"] {
            assert_eq!(parse_progress(no), None, "{no}");
        }
    }

    #[test]
    fn the_previewed_part_fills_the_window_and_stays_inside_the_picture() {
        // 4x, one result pixel per window pixel, a 600 x 400 window: 150 x 100 source pixels.
        assert_eq!(region_for(1000, 800, 500, 400, 600, 400, 4.0, 1.0), Region { x: 425, y: 350, w: 150, h: 100 });
        // At a corner it is pushed inside.
        assert_eq!(region_for(1000, 800, 0, 799, 600, 400, 4.0, 1.0), Region { x: 0, y: 700, w: 150, h: 100 });
        // Twice zoomed: half as much. A picture smaller than the window: all of it.
        assert_eq!(region_for(1000, 800, 500, 400, 600, 400, 4.0, 2.0).w, 75);
        assert_eq!(region_for(100, 60, 50, 30, 600, 400, 2.0, 1.0), Region { x: 0, y: 0, w: 100, h: 60 });
        assert_eq!(region_for(9, 7, 4, 3, 600, 400, 4.0, 1.0), Region { x: 0, y: 0, w: 9, h: 7 });
    }

    #[test]
    fn a_missing_engine_or_model_is_said_plainly() {
        let d = std::env::temp_dir().join(format!("nv_ai_none_{}", std::process::id()));
        std::fs::create_dir_all(d.join("models")).unwrap();
        assert!(Engine::at(&d).unwrap_err().contains("is not there"));
        std::fs::write(d.join(ENGINE_EXE), b"x").unwrap();
        let e = Engine::at(&d).unwrap();
        assert!(!e.has(&MODELS[0]));
        for ext in ["param", "bin"] {
            std::fs::write(d.join("models").join(format!("realesrgan-x4plus-anime.{ext}")), b"x").unwrap();
        }
        assert!(e.has(model("anime6b").unwrap()));
        assert!(!e.has(model("animevideov3").unwrap()), "all its scales are needed");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn black_where_there_was_a_picture_is_noticed() {
        let grey = Pixels::new(8, 8, [90, 90, 90, 255].repeat(64));
        let black = Pixels::new(8, 8, [0, 0, 0, 255].repeat(64));
        assert!(went_black(&grey, &black));
        assert!(!went_black(&black, &black), "a black picture may stay black");
        assert!(!went_black(&grey, &grey));
    }

    /// With the real engine and models (skipped where they are not installed): every model, a size between the scales, a
    /// transparent picture and a preview.
    #[test]
    fn the_real_engine_makes_whole_pictures_of_the_asked_size() {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../third_party/upscale");
        let Ok(engine) = Engine::at(&dir) else {
            eprintln!("skipped: no engine in third_party/upscale");
            return;
        };
        let work = std::env::temp_dir().join(format!("nv_ai_real_{}", std::process::id()));
        std::fs::create_dir_all(&work).unwrap();
        // Four flat quarters in four colours: a result that holds only one quarter would be caught.
        let (w, h) = (64u32, 48u32);
        let colour = |x: u32, y: u32| -> [u8; 4] { [[200, 40, 40, 255], [40, 180, 60, 255], [40, 70, 200, 255], [210, 190, 50, 255]][(x >= w / 2) as usize + 2 * (y >= h / 2) as usize] };
        let src = Pixels::new(w, h, (0..h).flat_map(|y| (0..w).flat_map(move |x| colour(x, y))).collect());
        let file = work.join("quarters.png");
        std::fs::write(&file, convert::encode(&src, Out::Png, [0; 3], None).unwrap()).unwrap();
        let go = AtomicBool::new(false);
        // A picture this small is one tile: the engine reports "0.00%" for it and nothing more.
        let reports = std::sync::atomic::AtomicU32::new(0);
        let watch = Watch { cancel: &go, progress: &|_| { reports.fetch_add(1, Ordering::Relaxed); }, started: &|_| {} };
        let quarters_right = |p: &Pixels, what: &str| {
            for (qx, qy) in [(1u32, 1u32), (3, 1), (1, 3), (3, 3)] {
                let (x, y) = (p.w * qx / 4, p.h * qy / 4);
                let got = &p.rgba[(y as usize * p.w as usize + x as usize) * 4..][..3];
                let want = colour(w * qx / 4, h * qy / 4);
                assert!((0..3).all(|c| got[c].abs_diff(want[c]) < 45), "{what}: quarter {qx},{qy} is {got:?}, not {want:?}");
            }
        };
        for m in &MODELS {
            assert!(engine.has(m), "{}", m.id);
            let s = Spec { model: m, size: Size::Times(2.0), algo: Algo::Lanczos };
            let made = upscale_file(&file, &s, &engine, &work.join("work"), &watch).unwrap_or_else(|e| panic!("{}: {}", m.id, e.text()));
            assert_eq!(made.file_name().unwrap().to_string_lossy(), format!("quarters_{}_x2.png", m.id));
            let img = nv_codecs::decode_file_first_frame(&made).unwrap();
            assert_eq!((img.width, img.height), (128, 96), "{}", m.id);
            quarters_right(&Pixels::new(img.width, img.height, img.rgba), m.id);
        }
        assert!(reports.load(Ordering::Relaxed) >= MODELS.len() as u32, "the engine's progress was read");
        let part = preview(&src, Region { x: 0, y: 0, w: 64, h: 48 }, &spec("anime6b", Size::Times(3.0)), &engine, &work.join("work"), &watch).unwrap();
        assert_eq!((part.before.w, part.before.h, part.after.w, part.after.h), (192, 144, 192, 144));
        quarters_right(&part.after, "preview");
        // A part away from the corners: the place where the four colours meet must be in its middle, before and after.
        for part_of in [Region { x: 16, y: 12, w: 32, h: 24 }, Region { x: 24, y: 18, w: 24, h: 18 }] {
            let part = preview(&src, part_of, &spec("anime6b", Size::Times(4.0)), &engine, &work.join("work"), &watch).unwrap();
            assert_eq!((part.after.w, part.after.h), (part_of.w * 4, part_of.h * 4), "{part_of:?}");
            // Where the meeting point of the quarters is inside this part, in result pixels.
            let (mx, my) = ((w / 2 - part_of.x) * 4, (h / 2 - part_of.y) * 4);
            for p in [&part.before, &part.after] {
                for (dx, dy) in [(-10i32, -10i32), (10, -10), (-10, 10), (10, 10)] {
                    let (x, y) = ((mx as i32 + dx) as u32, (my as i32 + dy) as u32);
                    let got = &p.rgba[(y as usize * p.w as usize + x as usize) * 4..][..3];
                    let want = colour(if dx < 0 { 0 } else { w - 1 }, if dy < 0 { 0 } else { h - 1 });
                    assert!((0..3).all(|c| got[c].abs_diff(want[c]) < 45), "{part_of:?} at {dx},{dy}: {got:?}, not {want:?}");
                }
            }
        }
        // A cancel before the start writes nothing, and nothing is left in the work folder.
        let stop = AtomicBool::new(true);
        let stopped = Watch { cancel: &stop, progress: &|_| {}, started: &|_| {} };
        assert_eq!(upscale_file(&file, &Spec::default(), &engine, &work.join("work"), &stopped), Err(Failure::Cancelled));
        assert_eq!(std::fs::read_dir(work.join("work")).map(|d| d.count()).unwrap_or(0), 0);
        let _ = std::fs::remove_dir_all(&work);
    }
}
