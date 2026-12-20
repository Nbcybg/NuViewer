//! The preview in the gallery's right panel, with the controls the viewer has: a still picture zooms (wheel, around the
//! pointer) and pans (drag; double click = fit ⇄ zoomed) and gets a sharper decode once you zoom in; an animated GIF / WebP /
//! APNG and a folded image sequence play, with a bar to pause, step and scrub; a 3D model turns when you drag and zooms with the
//! wheel. Everything is decoded off the UI thread and only for the item the pointer has rested on.

use crate::app::{App, Msg};
use crate::gfx::{contains, line_h, outline, pal, rgb, Text};
use crate::info;
use crate::model::Kind;
use nv_codecs::model::{Mesh, Orbit};
use nv_codecs::Image;
use nv_render::Renderer;
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

pub const TIMER_PREVIEW: u32 = 6;
/// Most frames kept for a preview animation or sequence (longer runs show every n-th frame).
const MAX_FRAMES: usize = 120;
/// Longest edge of a preview frame.
const FRAME_EDGE: u32 = 480;
/// Longest edge of a video frame in the preview (the graphics card shrinks it while decoding).
const PLAYER_EDGE: u32 = 720;
/// Longest edge of the sharper picture decoded when you zoom in.
const BIG_EDGE: u32 = 3072;
pub const ZOOM_MAX: f32 = 8.0;
const HEAD: f32 = 36.0;

fn frame_key(id: u64, k: usize) -> u64 {
    info::preview_key(id) ^ (k as u64 + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15)
}

fn mesh_key(id: u64) -> u64 {
    info::preview_key(id) ^ 0x4D45_5348_4D45_5348
}

fn big_key(id: u64) -> u64 {
    info::preview_key(id) ^ 0x4249_4721_4249_4721
}

fn media_key(id: u64) -> u64 {
    info::preview_key(id) ^ 0x4D45_4449_4131_5051
}

/// A video or sound in the preview: its player (opened off the UI thread), and what the bar shows.
pub struct MediaPv {
    pub player: Option<nv_media::Player>,
    pub loading: bool,
    pub error: Option<String>,
    pub has_video: bool,
    pub duration: u64,
    pub volume: f32,
    pub muted: bool,
    /// A frame of the video is on the GPU (until then the poster shows).
    pub got_frame: bool,
    /// The newest frame taken from the player, kept so a lost device can put it back at once: a paused (or
    /// ended) video sends no new one.
    pub last: Option<Image>,
}

/// Where the controls of a video sit in the preview box `r`: a strip along its bottom.
pub struct MediaBar {
    pub strip: [f32; 4],
    pub play: [f32; 4],
    pub track: [f32; 4],
    pub time_right: f32,
    pub vol: [f32; 4],
}

pub fn media_bar(r: [f32; 4], d: f32) -> MediaBar {
    let h = 30.0 * d;
    let strip = [r[0], r[3] - h, r[2], r[3]];
    let b = 24.0 * d;
    let y0 = strip[1] + (h - b) / 2.0;
    let play = [strip[0] + 6.0 * d, y0, strip[0] + 6.0 * d + b, y0 + b];
    let vol = [strip[2] - 6.0 * d - 34.0 * d, y0, strip[2] - 6.0 * d, y0 + b];
    let time_right = vol[0] - 6.0 * d;
    let track = [play[2] + 8.0 * d, strip[1] + h / 2.0 - 2.0 * d, time_right - 84.0 * d, strip[1] + h / 2.0 + 2.0 * d];
    MediaBar { strip, play, track, time_right, vol }
}

fn fmt_ms(ms: u64) -> String {
    let s = ms / 1000;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

/// The frames of an animation or sequence that are on the GPU, and where playback is.
pub struct Anim {
    pub keys: Vec<u64>,
    pub delays: Vec<u32>,
    pub total: usize,
    pub index: usize,
    pub playing: bool,
    pub label: String,
    /// After a loss the frames are decoded again: the frame to come back to, and whether it is back yet.
    pub resume: Option<usize>,
}

/// What the model's render thread is asked: where to look from and how big to draw.
#[derive(Clone, Copy)]
struct MeshJob {
    orbit: Orbit,
    w: u32,
    h: u32,
}

struct MeshJobs {
    slot: Mutex<(Option<MeshJob>, bool)>,
    cv: Condvar,
}

/// Draws a model off the UI thread. Asks overwrite each other (only the newest counts), so turning a heavy model never
/// queues work or stops the window: a light copy of the model is drawn at once for the turning, and when the pointer has
/// rested for a moment the full picture follows.
pub struct MeshWorker {
    jobs: Arc<MeshJobs>,
}

/// Triangles in the light copy that is drawn while the model turns.
const PROXY_TRIS: usize = 45_000;
/// Triangles in the copy drawn when the pointer rests.
const FINE_TRIS: usize = 260_000;
/// Longest edge of the picture drawn while turning.
const TURN_EDGE: u32 = 420;
/// How long the pointer rests before the full picture is drawn.
const REST: Duration = Duration::from_millis(140);

impl MeshWorker {
    fn start(id: u64, mesh: Arc<Mesh>, tx: std::sync::mpsc::Sender<Msg>, wake: Arc<dyn Fn() + Send + Sync>) -> MeshWorker {
        let jobs = Arc::new(MeshJobs { slot: Mutex::new((None, false)), cv: Condvar::new() });
        let j = jobs.clone();
        std::thread::spawn(move || {
            let proxy = nv_codecs::model::proxy_mesh(&mesh, PROXY_TRIS);
            let light: &Mesh = proxy.as_ref().unwrap_or(&mesh);
            let mut fine_proxy: Option<Option<Mesh>> = None;
            let send = |job: &MeshJob, m: &Mesh, scale: f32| {
                let (w, h) = (((job.w as f32 * scale) as u32).max(64), ((job.h as f32 * scale) as u32).max(64));
                let mut img = Image::new(w, h, nv_codecs::model::render_preview(m, &job.orbit, w, h));
                img.srgb_to_output();
                let _ = tx.send(Msg::MeshFrame { id, img });
                wake();
            };
            let take = |wait: Option<Duration>| -> Option<Option<MeshJob>> {
                let mut g = j.slot.lock().unwrap();
                loop {
                    if g.1 {
                        return None; // asked to stop
                    }
                    if let Some(job) = g.0.take() {
                        return Some(Some(job));
                    }
                    match wait {
                        None => g = j.cv.wait(g).unwrap(),
                        Some(d) => {
                            let (ng, to) = j.cv.wait_timeout(g, d).unwrap();
                            g = ng;
                            if to.timed_out() && g.0.is_none() {
                                return Some(None);
                            }
                        }
                    }
                }
            };
            while let Some(Some(mut job)) = take(None) {
                loop {
                    let turn = TURN_EDGE as f32 / job.w.max(job.h) as f32;
                    send(&job, light, turn.min(1.0));
                    match take(Some(REST)) {
                        None => return,
                        Some(Some(newer)) => job = newer, // still moving: draw the light picture again
                        Some(None) => {
                            // At rest: a denser copy at the box's size (the full model is drawn from a sample of its
                            // triangles when it has millions, which leaves holes; a welded copy has none), unless
                            // something new comes in meanwhile.
                            if proxy.is_some() || turn < 1.0 {
                                let fine = fine_proxy.get_or_insert_with(|| nv_codecs::model::proxy_mesh(&mesh, FINE_TRIS));
                                send(&job, fine.as_ref().unwrap_or(&mesh), 1.0);
                            }
                            break;
                        }
                    }
                }
            }
        });
        MeshWorker { jobs }
    }

    fn ask(&self, orbit: Orbit, w: u32, h: u32) {
        *self.jobs.slot.lock().unwrap() = (Some(MeshJob { orbit, w, h }), false);
        self.jobs.cv.notify_all();
    }
}

impl Drop for MeshWorker {
    fn drop(&mut self) {
        self.jobs.slot.lock().unwrap().1 = true;
        self.jobs.cv.notify_all();
    }
}

pub struct Preview {
    /// The item this state belongs to.
    pub id: Option<u64>,
    pub zoom: f32,
    /// Offset of the picture's centre from the middle of the preview box, in pixels.
    pub pan: (f32, f32),
    /// A drag in progress: (where it started, the pan or the orbit at that moment).
    pub drag: Option<((f32, f32), (f32, f32))>,
    pub anim: Option<Anim>,
    pub scrubbing: bool,
    pub mesh: Option<Arc<Mesh>>,
    mesh_worker: Option<MeshWorker>,
    pub media: Option<MediaPv>,
    pub orbit: Orbit,
    /// A sharper decode was asked for / has arrived.
    pub big_asked: bool,
    pub big_ready: bool,
}

impl Preview {
    pub fn new(id: Option<u64>) -> Preview {
        Preview { id, zoom: 1.0, pan: (0.0, 0.0), drag: None, anim: None, scrubbing: false, mesh: None, mesh_worker: None, media: None, orbit: Orbit::default(), big_asked: false, big_ready: false }
    }

    /// The texture keys this state put on the GPU (so they can be dropped when the item changes).
    fn keys(&self) -> Vec<u64> {
        let Some(id) = self.id else { return Vec::new() };
        let mut v = vec![mesh_key(id), big_key(id), media_key(id)];
        if let Some(a) = &self.anim {
            v.extend(a.keys.iter().copied());
        }
        v
    }
}

/// Where the controls of an animation sit in the preview box `r`: a strip along its bottom.
pub struct AnimBar {
    pub strip: [f32; 4],
    pub prev: [f32; 4],
    pub play: [f32; 4],
    pub next: [f32; 4],
    pub track: [f32; 4],
    pub label_right: f32,
}

pub fn anim_bar(r: [f32; 4], d: f32) -> AnimBar {
    let h = 30.0 * d;
    let strip = [r[0], r[3] - h, r[2], r[3]];
    let b = 24.0 * d;
    let y0 = strip[1] + (h - b) / 2.0;
    let mut x = strip[0] + 6.0 * d;
    let prev = [x, y0, x + b, y0 + b];
    x += b + 2.0 * d;
    let play = [x, y0, x + b, y0 + b];
    x += b + 2.0 * d;
    let next = [x, y0, x + b, y0 + b];
    x += b + 8.0 * d;
    let label_w = 62.0 * d;
    let track = [x, strip[1] + h / 2.0 - 2.0 * d, strip[2] - label_w - 6.0 * d, strip[1] + h / 2.0 + 2.0 * d];
    AnimBar { strip, prev, play, next, track, label_right: strip[2] - 6.0 * d }
}

/// How far the picture may be moved so it still covers the box (a picture that is not bigger than the box stays centred).
fn pan_limits(box_w: f32, box_h: f32, w: f32, h: f32) -> (f32, f32) {
    (((w - box_w) / 2.0).max(0.0), ((h - box_h) / 2.0).max(0.0))
}

/// The rectangle the picture of size (`tw`, `th`) occupies in box `r` at `zoom` with `pan`.
pub fn picture_rect(r: [f32; 4], tw: u32, th: u32, zoom: f32, pan: (f32, f32)) -> [f32; 4] {
    let (cw, ch) = (r[2] - r[0], r[3] - r[1]);
    let s = (cw / tw as f32).min(ch / th as f32) * zoom;
    let (w, h) = (tw as f32 * s, th as f32 * s);
    let (lx, ly) = pan_limits(cw, ch, w, h);
    let (px, py) = (pan.0.clamp(-lx, lx), pan.1.clamp(-ly, ly));
    let (cx, cy) = (r[0] + cw / 2.0 + px, r[1] + ch / 2.0 + py);
    [cx - w / 2.0, cy - h / 2.0, cx + w / 2.0, cy + h / 2.0]
}

/// Draw the preview into box `rect`. `clip` is the part of the panel that is visible (the box may be scrolled partly away).
/// `key` is the texture of the still picture (the small preview, or its thumbnail while that loads).
#[allow(clippy::too_many_arguments)]
pub fn draw(r: &mut Renderer, text: &mut Text, pv: &Preview, rect: [f32; 4], clip: [f32; 4], id: u64, key: u64, ext: &str, d: f32) {
    let vis = [rect[0].max(clip[0]), rect[1].max(clip[1]), rect[2].min(clip[2]), rect[3].min(clip[3])];
    if vis[2] <= vis[0] || vis[3] <= vis[1] {
        return;
    }
    r.set_clip(Some(vis));
    let mine = pv.id == Some(id);
    // What to show: the current frame of an animation, the turned model, the sharp decode, or the small preview.
    let shown = if let (true, Some(a)) = (mine, pv.anim.as_ref().filter(|a| !a.keys.is_empty())) {
        Some(a.keys[a.index.min(a.keys.len() - 1)])
    } else if mine && pv.media.as_ref().is_some_and(|m| m.got_frame) && r.has_thumb(media_key(id)) {
        Some(media_key(id))
    } else if mine && pv.mesh.is_some() && r.has_thumb(mesh_key(id)) {
        Some(mesh_key(id))
    } else if mine && pv.big_ready && r.has_thumb(big_key(id)) {
        Some(big_key(id))
    } else if r.thumb_size(key).is_some() {
        Some(key)
    } else {
        None
    };
    match shown.and_then(|k| r.thumb_size(k).map(|s| (k, s))) {
        Some((k, (tw, th))) => {
            let is_mesh = Some(k) == pv.id.map(mesh_key);
            let dst = if is_mesh { picture_rect(rect, tw, th, 1.0, (0.0, 0.0)) } else { picture_rect(rect, tw, th, if mine { pv.zoom } else { 1.0 }, if mine { pv.pan } else { (0.0, 0.0) }) };
            let _ = r.draw_thumb(k, [dst[0].round(), dst[1].round(), dst[2].round(), dst[3].round()]);
        }
        None => crate::draw::draw_card(r, text, rect, ext, false, d),
    }
    let small = (11.0 * d).round() as i32;
    // Animation controls.
    if let (true, Some(a)) = (mine, pv.anim.as_ref()) {
        let bar = anim_bar(rect, d);
        let _ = r.fill_rect(bar.strip, rgb(0x000000, 0.66));
        for (rc, glyph) in [(bar.prev, "◀"), (bar.play, if a.playing { "❚❚" } else { "▶" }), (bar.next, "▶")] {
            let _ = r.fill_rect(rc, rgb(0x2B2E33, 0.95));
            text.draw_centered(r, glyph, (11.0 * d).round() as i32, (rc[0] + rc[2]) / 2.0, rc[1] + (rc[3] - rc[1] - line_h(small)) / 2.0, rgb(pal::text(), 1.0));
        }
        let _ = r.fill_rect(bar.track, rgb(0xFFFFFF, 0.2));
        let frac = if a.total > 1 { a.index as f32 / (a.total - 1) as f32 } else { 0.0 };
        let knob = bar.track[0] + (bar.track[2] - bar.track[0]) * frac;
        let _ = r.fill_rect([bar.track[0], bar.track[1], knob, bar.track[3]], rgb(pal::accent(), 1.0));
        let _ = r.fill_rect([knob - 4.0 * d, bar.track[1] - 5.0 * d, knob + 4.0 * d, bar.track[3] + 5.0 * d], rgb(0xE8E8E8, 1.0));
        text.draw_right(r, &format!("{}/{}", a.index + 1, a.total), small, bar.label_right, bar.strip[1] + (bar.strip[3] - bar.strip[1] - line_h(small)) / 2.0, rgb(pal::dim(), 1.0));
        let tag = text.width(&a.label, small) as f32 + 12.0 * d;
        let _ = r.fill_rect([rect[0] + 6.0 * d, rect[1] + 6.0 * d, rect[0] + 6.0 * d + tag, rect[1] + 6.0 * d + line_h(small) + 4.0 * d], rgb(0x000000, 0.7));
        text.draw(r, &a.label, small, rect[0] + 12.0 * d, rect[1] + 8.0 * d, rgb(pal::text(), 1.0));
    } else if let (true, Some(m)) = (mine, pv.media.as_ref()) {
        let bar = media_bar(rect, d);
        let _ = r.fill_rect(bar.strip, rgb(0x000000, 0.7));
        let playing = m.player.as_ref().is_some_and(|p| p.is_playing());
        let glyph = if m.player.is_none() { "…" } else if playing { "❚❚" } else { "▶" };
        let _ = r.fill_rect(bar.play, rgb(0x2B2E33, 0.95));
        text.draw_centered(r, glyph, small, (bar.play[0] + bar.play[2]) / 2.0, bar.play[1] + (bar.play[3] - bar.play[1] - line_h(small)) / 2.0, rgb(pal::text(), 1.0));
        if let Some(e) = &m.error {
            let text_msg = nv_text::tf("gallery.cant_play", &[e]);
            let msg = text.fit(&text_msg, small, (bar.strip[2] - bar.play[2] - 20.0 * d) as i32);
            text.draw(r, &msg, small, bar.play[2] + 8.0 * d, bar.strip[1] + (bar.strip[3] - bar.strip[1] - line_h(small)) / 2.0, rgb(pal::error(), 1.0));
        } else {
            let pos = m.player.as_ref().map(|p| p.position_ms()).unwrap_or(0);
            let frac = if m.duration > 0 { (pos as f32 / m.duration as f32).clamp(0.0, 1.0) } else { 0.0 };
            let _ = r.fill_rect(bar.track, rgb(0xFFFFFF, 0.2));
            let knob = bar.track[0] + (bar.track[2] - bar.track[0]) * frac;
            let _ = r.fill_rect([bar.track[0], bar.track[1], knob, bar.track[3]], rgb(pal::accent(), 1.0));
            let _ = r.fill_rect([knob - 4.0 * d, bar.track[1] - 5.0 * d, knob + 4.0 * d, bar.track[3] + 5.0 * d], rgb(0xE8E8E8, 1.0));
            let label = if m.player.is_some() { format!("{} / {}", fmt_ms(pos), fmt_ms(m.duration)) } else { nv_text::t("opening…").to_string() };
            text.draw_right(r, &label, small, bar.time_right, bar.strip[1] + (bar.strip[3] - bar.strip[1] - line_h(small)) / 2.0, rgb(pal::dim(), 1.0));
        }
        let (vl, vc) = if m.muted || m.volume <= 0.01 { (nv_text::t("Mute"), pal::error()) } else { (nv_text::t("Vol"), pal::text()) };
        let _ = r.fill_rect(bar.vol, rgb(0x2B2E33, 0.95));
        text.draw_centered(r, vl, (10.0 * d).round() as i32, (bar.vol[0] + bar.vol[2]) / 2.0, bar.vol[1] + (bar.vol[3] - bar.vol[1] - line_h((10.0 * d).round() as i32)) / 2.0, rgb(vc, 1.0));
        let tag = if m.has_video { nv_text::t("Video") } else { nv_text::t("Sound") };
        let tw = text.width(tag, small) as f32 + 12.0 * d;
        let _ = r.fill_rect([rect[0] + 6.0 * d, rect[1] + 6.0 * d, rect[0] + 6.0 * d + tw, rect[1] + 6.0 * d + line_h(small) + 4.0 * d], rgb(0x000000, 0.7));
        text.draw(r, tag, small, rect[0] + 12.0 * d, rect[1] + 8.0 * d, rgb(pal::text(), 1.0));
    } else if mine && pv.mesh.is_some() {
        let hint = nv_text::t("drag: turn · wheel: zoom · double-click: reset");
        let w = text.width(hint, small) as f32 + 12.0 * d;
        let _ = r.fill_rect([rect[0] + 6.0 * d, rect[3] - line_h(small) - 10.0 * d, rect[0] + 6.0 * d + w, rect[3] - 6.0 * d], rgb(0x000000, 0.6));
        text.draw(r, hint, small, rect[0] + 12.0 * d, rect[3] - line_h(small) - 8.0 * d, rgb(pal::dim(), 1.0));
    } else if mine && (pv.zoom - 1.0).abs() > 0.01 {
        let label = format!("×{:.1}", pv.zoom);
        let w = text.width(&label, small) as f32 + 12.0 * d;
        let _ = r.fill_rect([rect[2] - w - 6.0 * d, rect[1] + 6.0 * d, rect[2] - 6.0 * d, rect[1] + 6.0 * d + line_h(small) + 4.0 * d], rgb(0x000000, 0.7));
        text.draw(r, &label, small, rect[2] - w, rect[1] + 8.0 * d, rgb(pal::text(), 1.0));
    }
    outline(r, rect, 1.0, rgb(pal::edge(), 1.0));
    r.set_clip(Some(clip));
}

impl App {
    /// The part of the preview box that can be seen (the panel scrolls it under the header).
    pub(crate) fn preview_visible(&self) -> Option<([f32; 4], [f32; 4])> {
        let geo = self.right_geo()?;
        let d = self.dpi;
        let p = geo.panel;
        let clip = [p[0], p[1] + HEAD * d, p[2], p[3]];
        let r = geo.preview;
        let vis = [r[0].max(clip[0]), r[1].max(clip[1]), r[2].min(clip[2]), r[3].min(clip[3])];
        (vis[2] > vis[0] && vis[3] > vis[1]).then_some((r, vis))
    }

    // ---- what the focused item needs ------------------------------------------------------------------------

    /// The focus moved to a new item: forget the old preview state and start what this item needs (frames, a model).
    pub fn pv_begin(&mut self, id: u64, path: PathBuf, kind: Kind, ext: &str) {
        self.pv_drop_textures();
        self.pv = Preview::new(Some(id));
        self.pv_start_frames(id, path, kind, ext);
    }

    /// What a lost graphics device took from the preview: the textures are gone but their state stays. The
    /// animation's frames are decoded again (they were only on the card), the video keeps its player, the
    /// model is drawn again and the sharper picture is decoded again when zoomed.
    pub fn pv_after_loss(&mut self) {
        if let Some(a) = self.pv.anim.as_mut() {
            // Come back to the frame that was showing; the frames are decoded again.
            a.resume = Some(a.index.min(a.keys.len().saturating_sub(1)));
            a.keys.clear();
            a.delays.clear();
        }
        // The newest video frame is kept in RAM: put it back at once. A paused (or ended) player sends no new
        // one, and the player itself is not touched, so nothing starts playing.
        if let Some(id) = self.pv.id {
            if let Some(m) = self.pv.media.as_mut() {
                m.got_frame = false;
            }
            if let Some(img) = self.pv.media.as_mut().and_then(|m| m.last.take()) {
                let ok = self.renderer.as_mut().map(|r| r.upload_thumb(media_key(id), &img).is_ok()).unwrap_or(false);
                if let Some(m) = self.pv.media.as_mut() {
                    m.got_frame = ok;
                    m.last = Some(img);
                }
            }
        }
        if self.pv.mesh.is_some() {
            self.pv_render_mesh();
        }
        self.pv.big_ready = false;
        self.pv.big_asked = false;
        if self.pv.zoom > 1.3 {
            self.pv_ask_big();
        }
        // The animation frames are asked for again, without touching the zoom / pan / orbit.
        if self.pv.anim.is_some() {
            if let Some(e) = self.pv.id.and_then(|id| self.listing.iter().find(|e| e.id == id)) {
                let (id, path, kind, ext) = (e.id, e.path.clone(), e.kind, e.ext.clone());
                self.pv_start_frames(id, path, kind, &ext);
            }
        }
    }

    /// Start the frames (animation, sequence), the player (video, sound) or the model picture of an item.
    fn pv_start_frames(&mut self, id: u64, path: PathBuf, kind: Kind, ext: &str) {
        let (tx, wake) = (self.tx.clone(), self.wake.clone());
        let fps = self.settings.fps.clamp(1, 60);
        if let Some(files) = self.listing.sequence_files(id) {
            std::thread::spawn(move || {
                let n = files.len();
                let stride = n.div_ceil(MAX_FRAMES).max(1);
                let picked: Vec<&PathBuf> = files.iter().step_by(stride).collect();
                let total = picked.len();
                let label = if stride > 1 { nv_text::tf("gallery.sequence_frames_stride", &[&n, &stride]) } else { nv_text::tf("gallery.sequence_frames", &[&n]) };
                for (i, p) in picked.into_iter().enumerate() {
                    if let Ok(img) = info::frame_decode(p, FRAME_EDGE) {
                        let _ = tx.send(Msg::AnimFrame { id, img, delay: (1000 / fps).max(10), total, label: label.clone() });
                        wake();
                    }
                    let _ = i;
                }
            });
        } else if kind == Kind::Picture && matches!(ext, "gif" | "webp" | "apng") {
            std::thread::spawn(move || {
                let Ok(img) = nv_codecs::decode_file(&path) else { return };
                if img.extra_frames.is_empty() {
                    return;
                }
                let (w, h, mut delay) = (img.width, img.height, img.delay_ms);
                let total = 1 + img.extra_frames.len();
                let label = nv_text::tf("gallery.animation_frames", &[&total]);
                let mut frames = vec![(img.rgba, delay)];
                frames.extend(img.extra_frames.into_iter().map(|f| (f.rgba, f.delay_ms)));
                let stride = total.div_ceil(MAX_FRAMES).max(1);
                let kept = frames.len().div_ceil(stride);
                for (rgba, d) in frames.into_iter().step_by(stride) {
                    delay = d.max(20) * stride as u32;
                    let small = info::finish_frame(Image::new(w, h, rgba), FRAME_EDGE);
                    let _ = tx.send(Msg::AnimFrame { id, img: small, delay, total: kept, label: label.clone() });
                    wake();
                }
            });
        } else if kind == Kind::Picture && nv_codecs::media::media_kind(ext).is_some() {
            self.pv_media_open(id, path);
        } else if kind == Kind::Model {
            std::thread::spawn(move || {
                if let Ok(img) = nv_codecs::decode_file(&path) {
                    if let Some(mesh) = img.mesh {
                        let _ = tx.send(Msg::Mesh { id, mesh });
                        wake();
                    }
                }
            });
        }
    }

    /// Open a player for a video or sound (off the UI thread: Media Foundation can take a while).
    fn pv_media_open(&mut self, id: u64, path: PathBuf) {
        let (tx, wake) = (self.tx.clone(), self.wake.clone());
        let src = nv_codecs::media::media_kind_of(&path);
        let path2 = path.clone();
        self.pv.media = Some(MediaPv { player: None, loading: true, error: None, has_video: !matches!(src, Some(nv_codecs::media::MediaKind::Audio)), duration: 0, volume: 0.8, muted: false, got_frame: false, last: None });
        std::thread::spawn(move || {
            // A professional clip is played from the proxy beside it; the sounds of MIDI files from their rendered WAV.
            let source = match src {
                Some(nv_codecs::media::MediaKind::Pro) => nv_codecs::media::proxy_for(&path2).ok_or_else(|| "no proxy file beside it".to_string()),
                _ if path2.extension().and_then(|e| e.to_str()).is_some_and(nv_codecs::midi::is_ext) => nv_codecs::midi::playable_wav(&path2).map_err(|e| e.to_string()),
                _ => Ok(path2.clone()),
            };
            // Frames no bigger than the box shows; a clip Windows cannot decode, or one with an alpha channel, comes through ffmpeg.
            let opts = nv_media::Opts { max_edge: PLAYER_EDGE, ffmpeg_fallback: true };
            let result = source.and_then(|p| nv_media::Player::open_with(&p, wake.clone(), opts));
            let _ = tx.send(Msg::PreviewPlayer { id, result });
            wake();
        });
    }

    /// The player is ready (or could not be made).
    pub fn pv_media_ready(&mut self, id: u64, result: Result<nv_media::Player, String>) {
        let mine = self.pv.id == Some(id) && self.pv.media.is_some();
        match result {
            Ok(p) if mine => {
                p.set_loop(true);
                p.set_volume(0.8);
                if let Some(m) = self.pv.media.as_mut() {
                    m.loading = false;
                    m.has_video = p.info.has_video;
                    m.duration = p.info.duration_ms;
                    m.player = Some(p);
                }
            }
            Ok(p) => {
                std::thread::spawn(move || drop(p));
            }
            Err(e) if mine => {
                if let Some(m) = self.pv.media.as_mut() {
                    m.loading = false;
                    m.error = Some(e);
                }
            }
            Err(_) => {}
        }
        if self.test_mode {
            self.update_title();
        }
        nv_win::invalidate(self.hwnd);
    }

    /// New video frames: copy the newest one to the GPU (small: it is shown in the preview box).
    pub fn pv_media_pump(&mut self) {
        let Some(id) = self.pv.id else { return };
        let Some(m) = self.pv.media.as_mut() else { return };
        let Some(p) = m.player.as_ref() else { return };
        let mut got_first = false;
        if let Some(e) = p.error() {
            m.error = Some(e);
        }
        if let Some(f) = p.take_frame() {
            let mut rgba = f.bgra;
            for px in rgba.chunks_exact_mut(4) {
                px.swap(0, 2);
            }
            let img = Image::new(f.width, f.height, rgba);
            let img = if f.width.max(f.height) > PLAYER_EDGE { nv_codecs::downscale(&img, PLAYER_EDGE) } else { img };
            let uploaded = self.renderer.as_mut().map(|r| r.upload_thumb(media_key(id), &img).is_ok()).unwrap_or(false);
            // Kept even when the upload failed: a lost device puts the newest frame back when it returns.
            m.last = Some(img);
            if uploaded && !m.got_frame {
                m.got_frame = true;
                got_first = true;
            }
            nv_win::invalidate(self.hwnd);
        }
        if got_first && self.test_mode {
            self.update_title();
        }
    }

    /// Drop the GPU textures of the preview state that is being replaced.
    pub fn pv_drop_textures(&mut self) {
        // A player waits for its threads when it is dropped: do that away from the window.
        if let Some(p) = self.pv.media.take().and_then(|m| m.player) {
            std::thread::spawn(move || drop(p));
        }
        let keys = self.pv.keys();
        if keys.is_empty() {
            return;
        }
        if let Some(r) = self.renderer.as_mut() {
            r.retain_thumbs(|k| !keys.contains(&k));
        }
        nv_win::kill_timer(self.hwnd, TIMER_PREVIEW);
    }

    /// One frame of an animation or sequence arrived.
    pub fn pv_frame(&mut self, id: u64, img: Image, delay: u32, total: usize, label: String) {
        if self.pv.id != Some(id) {
            return; // the focus has moved on
        }
        let Some(r) = self.renderer.as_mut() else { return };
        let a = self.pv.anim.get_or_insert_with(|| Anim { keys: Vec::new(), delays: Vec::new(), total, index: 0, playing: true, label, resume: None });
        let k = frame_key(id, a.keys.len());
        if r.upload_thumb(k, &img).is_err() {
            return;
        }
        a.keys.push(k);
        a.delays.push(delay);
        a.total = total;
        // The frame the loss interrupted is back: carry on from it (playing or paused as it was).
        if let Some(want) = a.resume {
            if a.keys.len() > want {
                a.index = want;
                a.resume = None;
            }
        }
        let first = a.keys.len() == 1;
        if first {
            nv_win::set_timer(self.hwnd, TIMER_PREVIEW, delay.max(20));
        }
        nv_win::invalidate(self.hwnd);
    }

    /// A model's geometry arrived: draw it.
    pub fn pv_mesh(&mut self, id: u64, mesh: Arc<Mesh>) {
        if self.pv.id != Some(id) {
            return;
        }
        self.pv.mesh_worker = Some(MeshWorker::start(id, mesh.clone(), self.tx.clone(), self.wake.clone()));
        self.pv.mesh = Some(mesh);
        self.pv_render_mesh();
    }

    /// The render thread finished a picture of the model.
    pub fn pv_mesh_frame(&mut self, id: u64, mut img: Image) {
        if self.pv.id != Some(id) || self.pv.mesh.is_none() {
            return;
        }
        if let Some(r) = self.renderer.as_mut() {
            let _ = r.upload_thumb(mesh_key(id), &img);
            img.rgba = Vec::new();
        }
        nv_win::invalidate(self.hwnd);
    }

    /// The sharper picture (decoded after the user zoomed in) arrived.
    pub fn pv_big(&mut self, id: u64, img: Image) {
        if self.pv.id != Some(id) {
            return;
        }
        if let Some(r) = self.renderer.as_mut() {
            match r.upload_thumb(big_key(id), &img) {
                Ok(()) => {
                    self.pv.big_ready = true;
                    nv_win::invalidate(self.hwnd);
                }
                // The card is gone, not the picture: ask for the sharper one again once it is back.
                Err(_) if r.is_lost() => self.pv.big_asked = false,
                Err(_) => {}
            }
        }
    }

    /// Ask the render thread for the model at the box's size from where it is looked at now (it answers with `MeshFrame`).
    fn pv_render_mesh(&mut self) {
        let (Some(w), Some((rect, _))) = (self.pv.mesh_worker.as_ref(), self.preview_visible()) else { return };
        let (bw, bh) = (((rect[2] - rect[0]) as u32).clamp(64, 640), ((rect[3] - rect[1]) as u32).clamp(64, 640));
        w.ask(self.pv.orbit, bw, bh);
    }

    /// Ask for a sharper decode of the focused picture (once, the first time it is zoomed in).
    fn pv_ask_big(&mut self) {
        let (Some(id), false) = (self.pv.id, self.pv.big_asked) else { return };
        let Some(e) = self.listing.iter().find(|e| e.id == id) else { return };
        if !e.has_thumb() || e.kind == Kind::Model {
            return;
        }
        self.pv.big_asked = true;
        let (path, tx, wake) = (e.path.clone(), self.tx.clone(), self.wake.clone());
        std::thread::spawn(move || {
            if let Ok(img) = info::frame_decode(&path, BIG_EDGE) {
                let _ = tx.send(Msg::BigPreview { id, img });
                wake();
            }
        });
    }

    /// The animation timer: next frame.
    pub fn pv_tick(&mut self) {
        if let Some(m) = &self.pv.media {
            // A sound has no frames to wake us: the time shown moves with this.
            if m.player.as_ref().is_some_and(|p| p.is_playing()) {
                nv_win::invalidate(self.hwnd);
            } else {
                nv_win::kill_timer(self.hwnd, TIMER_PREVIEW);
            }
            return;
        }
        let Some(a) = self.pv.anim.as_mut() else {
            nv_win::kill_timer(self.hwnd, TIMER_PREVIEW);
            return;
        };
        if !a.playing || a.keys.is_empty() {
            nv_win::kill_timer(self.hwnd, TIMER_PREVIEW);
            return;
        }
        if let Some(want) = a.resume {
            if a.keys.len() <= want {
                // The frames are still coming back after a loss: show the newest one there is and look again
                // shortly (never a blank box, never keys[want] out of range).
                a.index = a.keys.len() - 1;
                nv_win::set_timer(self.hwnd, TIMER_PREVIEW, 50);
                nv_win::invalidate(self.hwnd);
                return;
            }
            a.index = want;
            a.resume = None;
        }
        a.index = (a.index + 1) % a.keys.len();
        let wait = a.delays.get(a.index).copied().unwrap_or(40).max(20);
        nv_win::set_timer(self.hwnd, TIMER_PREVIEW, wait);
        nv_win::invalidate(self.hwnd);
    }

    // ---- the mouse ---------------------------------------------------------------------------------------------

    /// Wheel over the preview: zoom a picture around the pointer, zoom a model. True if used.
    pub fn preview_wheel(&mut self, delta: i32, x: i32, y: i32) -> bool {
        let Some((rect, vis)) = self.preview_visible() else { return false };
        let (fx, fy) = (x as f32, y as f32);
        if !contains(vis, fx, fy) || self.pv.id.is_none() || self.pv.id != self.info_for {
            return false;
        }
        let notches = delta as f32 / 120.0;
        if let Some(m) = self.pv.media.as_mut() {
            // The wheel is the volume.
            m.volume = (m.volume + notches * 0.05).clamp(0.0, 1.0);
            m.muted = m.volume <= 0.001;
            if let Some(p) = &m.player {
                p.set_volume(m.volume);
            }
            nv_win::invalidate(self.hwnd);
            return true;
        }
        if self.pv.mesh.is_some() {
            self.pv.orbit.zoom_by(notches);
            self.pv_render_mesh();
            return true;
        }
        if self.sel.cursor.and_then(|c| self.listing.get(c)).map(|e| e.is_dir()).unwrap_or(true) {
            return false;
        }
        // Zoom about the pointer: the point of the picture under it stays under it.
        let old = self.pv.zoom;
        let new = (old * 1.25f32.powf(notches)).clamp(1.0, ZOOM_MAX);
        if (new - old).abs() < 1e-4 {
            return true;
        }
        let centre = ((rect[0] + rect[2]) / 2.0, (rect[1] + rect[3]) / 2.0);
        let (ox, oy) = (fx - centre.0 - self.pv.pan.0, fy - centre.1 - self.pv.pan.1);
        let k = new / old;
        self.pv.pan = (self.pv.pan.0 - ox * (k - 1.0), self.pv.pan.1 - oy * (k - 1.0));
        self.pv.zoom = new;
        if new <= 1.0 + 1e-4 {
            self.pv.pan = (0.0, 0.0);
        }
        if new > 1.3 {
            self.pv_ask_big();
        }
        nv_win::invalidate(self.hwnd);
        true
    }

    /// A left press in the right panel's preview box. True if it belonged to the preview.
    pub fn preview_press(&mut self, x: f32, y: f32, double: bool) -> bool {
        let Some((rect, vis)) = self.preview_visible() else { return false };
        if !contains(vis, x, y) || self.pv.id.is_none() || self.pv.id != self.info_for {
            return false;
        }
        let d = self.dpi;
        // A video or sound: the bar, or a click on the picture to play and pause.
        if self.pv.media.is_some() {
            let bar = media_bar(rect, d);
            let hwnd = self.hwnd;
            let Some(m) = self.pv.media.as_mut() else { return true };
            if contains(bar.vol, x, y) {
                m.muted = !m.muted;
                if m.volume <= 0.01 {
                    m.volume = 0.8;
                    m.muted = false;
                }
                if let Some(p) = &m.player {
                    p.set_volume(if m.muted { 0.0 } else { m.volume });
                }
            } else if contains([bar.track[0] - 4.0 * d, bar.strip[1], bar.track[2] + 4.0 * d, bar.strip[3]], x, y) {
                self.pv.scrubbing = true;
                self.pv_scrub(x, rect);
            } else if let Some(p) = m.player.as_ref().filter(|_| !contains(bar.strip, x, y) || contains(bar.play, x, y)) {
                if p.is_playing() {
                    p.pause();
                    nv_win::kill_timer(hwnd, TIMER_PREVIEW);
                } else {
                    p.play();
                    nv_win::set_timer(hwnd, TIMER_PREVIEW, 150);
                }
            }
            if self.test_mode {
                self.update_title();
            }
            nv_win::invalidate(self.hwnd);
            return true;
        }
        // The animation bar.
        if let Some(a) = self.pv.anim.as_mut() {
            let bar = anim_bar(rect, d);
            if contains(bar.strip, x, y) {
                if contains(bar.play, x, y) {
                    a.playing = !a.playing;
                    if a.playing {
                        nv_win::set_timer(self.hwnd, TIMER_PREVIEW, a.delays.get(a.index).copied().unwrap_or(40).max(20));
                    } else {
                        nv_win::kill_timer(self.hwnd, TIMER_PREVIEW);
                    }
                } else if contains(bar.prev, x, y) || contains(bar.next, x, y) {
                    a.playing = false;
                    a.resume = None; // the user chose a frame: stop holding for the one from before the loss
                    nv_win::kill_timer(self.hwnd, TIMER_PREVIEW);
                    let n = a.keys.len().max(1);
                    a.index = if contains(bar.prev, x, y) { (a.index + n - 1) % n } else { (a.index + 1) % n };
                } else if contains([bar.track[0] - 4.0 * d, bar.strip[1], bar.track[2] + 4.0 * d, bar.strip[3]], x, y) {
                    a.playing = false;
                    nv_win::kill_timer(self.hwnd, TIMER_PREVIEW);
                    self.pv.scrubbing = true;
                    self.pv_scrub(x, rect);
                }
                nv_win::invalidate(self.hwnd);
                return true;
            }
        }
        if self.pv.mesh.is_some() {
            if double {
                self.pv.orbit = Orbit::default();
                self.pv_render_mesh();
            } else {
                self.pv.drag = Some(((x, y), (self.pv.orbit.yaw, self.pv.orbit.pitch)));
            }
            return true;
        }
        if self.sel.cursor.and_then(|c| self.listing.get(c)).map(|e| e.is_dir()).unwrap_or(true) {
            return true;
        }
        if double {
            // Fit <-> 3x about the click.
            if self.pv.zoom > 1.01 {
                self.pv.zoom = 1.0;
                self.pv.pan = (0.0, 0.0);
            } else {
                let centre = ((rect[0] + rect[2]) / 2.0, (rect[1] + rect[3]) / 2.0);
                self.pv.zoom = 3.0;
                self.pv.pan = (-(x - centre.0) * 2.0, -(y - centre.1) * 2.0);
                self.pv_ask_big();
            }
            nv_win::invalidate(self.hwnd);
            return true;
        }
        self.pv.drag = Some(((x, y), self.pv.pan));
        true
    }

    fn pv_scrub(&mut self, x: f32, rect: [f32; 4]) {
        if let Some(m) = self.pv.media.as_ref() {
            let bar = media_bar(rect, self.dpi);
            let t = ((x - bar.track[0]) / (bar.track[2] - bar.track[0]).max(1.0)).clamp(0.0, 1.0);
            if let Some(p) = &m.player {
                p.seek((t * m.duration as f32) as u64);
            }
            return;
        }
        let bar = anim_bar(rect, self.dpi);
        if let Some(a) = self.pv.anim.as_mut() {
            let t = ((x - bar.track[0]) / (bar.track[2] - bar.track[0]).max(1.0)).clamp(0.0, 1.0);
            a.resume = None; // the user chose a frame: stop holding for the one from before the loss
            a.index = (t * (a.keys.len().saturating_sub(1)) as f32).round() as usize;
        }
    }

    /// The pointer moved with the left button down: pan, turn the model, or scrub.
    pub fn preview_drag(&mut self, x: i32, y: i32) -> bool {
        let Some((rect, _)) = self.preview_visible() else { return false };
        let (fx, fy) = (x as f32, y as f32);
        if self.pv.scrubbing {
            self.pv_scrub(fx, rect);
            nv_win::invalidate(self.hwnd);
            return true;
        }
        let Some(((sx, sy), (a, b))) = self.pv.drag else { return false };
        if self.pv.mesh.is_some() {
            self.pv.orbit.yaw = a - (fx - sx) * 0.012;
            self.pv.orbit.pitch = (b + (fy - sy) * 0.012).clamp(-1.52, 1.52);
            self.pv_render_mesh();
        } else {
            self.pv.pan = (a + (fx - sx), b + (fy - sy));
            nv_win::invalidate(self.hwnd);
        }
        true
    }

    pub fn preview_release(&mut self) {
        self.pv.drag = None;
        self.pv.scrubbing = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_fits_the_box_and_zooms_about_its_centre() {
        let r = [0.0, 0.0, 200.0, 100.0];
        let fit = picture_rect(r, 400, 400, 1.0, (0.0, 0.0));
        assert_eq!(fit, [50.0, 0.0, 150.0, 100.0], "a square picture in a wide box: height-bound, centred");
        let z = picture_rect(r, 400, 400, 2.0, (0.0, 0.0));
        assert_eq!((z[2] - z[0], z[3] - z[1]), (200.0, 200.0));
    }

    #[test]
    fn panning_stops_at_the_picture_edges() {
        let r = [0.0, 0.0, 200.0, 100.0];
        // At fit the picture is narrower than the box: it can't be moved sideways at all.
        let fit = picture_rect(r, 400, 400, 1.0, (500.0, 0.0));
        assert_eq!(fit[0], 50.0);
        // Zoomed to 3x it is 300 wide in a 200 box: it can move 50 either way.
        let z = picture_rect(r, 400, 400, 3.0, (500.0, 0.0));
        assert_eq!((z[0], z[2]), (0.0, 300.0));
        let z = picture_rect(r, 400, 400, 3.0, (-500.0, 0.0));
        assert_eq!((z[0], z[2]), (-100.0, 200.0));
    }

    #[test]
    fn the_animation_bar_fits_inside_the_box_in_order() {
        let r = [10.0, 20.0, 330.0, 240.0];
        for d in [1.0, 1.5, 2.0] {
            let b = anim_bar(r, d);
            assert!(b.strip[0] >= r[0] && b.strip[2] <= r[2] && b.strip[3] <= r[3]);
            assert!(b.prev[2] <= b.play[0] && b.play[2] <= b.next[0] && b.next[2] <= b.track[0] && b.track[0] < b.track[2]);
        }
    }

    #[test]
    fn frame_keys_differ_per_frame_and_per_item() {
        assert_ne!(frame_key(1, 0), frame_key(1, 1));
        assert_ne!(frame_key(1, 0), frame_key(2, 0));
        assert_ne!(frame_key(1, 0), info::preview_key(1));
        assert_ne!(mesh_key(1), big_key(1));
    }
}

#[allow(dead_code)]
fn _unused(_: Duration, _: Instant) {}
