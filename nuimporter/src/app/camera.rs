//! The Camera tab's window state and controls: WIA / UVC / gphoto2 connections, live view, focus, shutter and recording.

use super::*;
use super::types::*;
use super::camera_tools::{blend_pixels, crop_pixels, parse_cam_props};
use super::camera_worker::gphoto_worker;

/// Commands for the gphoto2 worker thread, which alone talks to the camera (one claim at a
/// time): live preview on/off, focus drive steps, autofocus, spot autofocus, captures with
/// burst/timer, and config reads/writes for the Camera Control card.
#[derive(Clone, Debug)]
pub(super) enum GpCmd {
    Live(bool),
    /// Manual focus drive: -2 big in, -1 small in, +1 small out, +2 big out.
    FocusStep(i32),
    AutoFocus,
    /// Spot autofocus at preview fractions (0..1); bodies without an AF-point setting fall
    /// back to centre autofocus in the worker.
    SpotAf(f32, f32),
    /// Capture burst frames (with an optional pre-shot timer delay in ms); with `bracket`
    /// (count, step in tenths of a stop) it instead shoots exposure brackets by stepping the
    /// shutter speed in Manual mode.
    Shoot { burst: u32, delay_ms: u32, bracket: Option<(u32, i32)>, dest: importer::CaptureSaveTo },
    /// Record the live-view stream (`gphoto2 --capture-movie`) to this MP4 path until the shared
    /// stop flag is set (checked between frames); the worker answers with
    /// `RecordingDone` / `RecordingFailed` like the UVC thread does.
    MovieStart(PathBuf),
    SetConfig(String, String),
    GetConfig(String),
    Quit,
}

/// Where shutter captures are saved (Shoot Mode card): downloaded to this PC only (the long-time
/// behaviour), kept on the camera's card only, or both. Session state like the other shoot-mode
/// values; the UVC frame grab and the folder watch have no card side to offer.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum CapDest {
    Host,
    Card,
    Both,
}

impl CapDest {
    pub(super) fn key(self) -> &'static str {
        match self {
            CapDest::Host => "importer.dest_host",
            CapDest::Card => "importer.dest_card",
            CapDest::Both => "importer.dest_both",
        }
    }
    pub(super) fn cycle(self, dir: i32) -> CapDest {
        let all = [CapDest::Host, CapDest::Card, CapDest::Both];
        let i = all.iter().position(|d| *d == self).unwrap_or(0) as i32;
        all[(i + dir).rem_euclid(3) as usize]
    }
    pub(super) fn to_core(self) -> importer::CaptureSaveTo {
        match self {
            CapDest::Host => importer::CaptureSaveTo::Host,
            CapDest::Card => importer::CaptureSaveTo::Card,
            CapDest::Both => importer::CaptureSaveTo::Both,
        }
    }
}

/// Exposure values a WIA camera reported about itself (each `None` until the device says so).
#[derive(Clone, Default, Debug, PartialEq)]
pub struct CamValues {
    pub(super) mode: Option<String>,
    pub(super) shutter: Option<String>,
    pub(super) aperture: Option<String>,
    pub(super) iso: Option<String>,
    pub(super) ev: Option<String>,
    pub(super) wb: Option<String>,
    pub(super) format: Option<String>,
}

impl CamValues {
    pub(super) fn any(&self) -> bool {
        self.mode.is_some() || self.shutter.is_some() || self.aperture.is_some() || self.iso.is_some() || self.ev.is_some() || self.wb.is_some() || self.format.is_some()
    }
}

/// Focus control state shared with the capture thread: whether the device reported a manual
/// focus range, and the nudge (in hardware steps) the buttons asked for.
#[derive(Clone, Default)]
pub(super) struct FocusShared {
    pub(super) supported: bool,
    pub(super) min: i32,
    pub(super) max: i32,
    pub(super) step: i32,
    pub(super) delta: i32,
}

/// One focus nudge: `steps` hardware steps from `current`, clamped to the device range.
pub(super) fn focus_relative(current: i32, steps: i32, step: i32, min: i32, max: i32) -> i32 {
    let step = if step == 0 { 1 } else { step };
    (current.saturating_add(steps.saturating_mul(step))).clamp(min, max)
}

/// Recording intent shared with the capture thread: the UI asks, the thread (which owns the
/// sink writer) starts/finalises and answers with `RecordingDone` / `RecordingFailed`.
#[derive(Default)]
pub(super) struct RecShared {
    pub(super) wanted: bool,
    pub(super) path: Option<String>,
}

impl App {
    /// Stop a gphoto2 movie recording (the worker checks the shared flag between frames and then
    /// finalises the file, answering with `RecordingDone` / `RecordingFailed`).
    pub(super) fn stop_gp_recording(&self) {
        if self.rec_is_gp {
            self.gp_rec_stop.store(true, Ordering::Relaxed);
        }
    }
}

impl App {
    /// The video button (Camera card) and the V key: start/stop recording the live stream to an
    /// MP4 in the output folder — the UVC stream for a webcam, the gphoto2 worker's movie stream
    /// for a cable camera. The finished clip joins the film strip like a picture.
    pub(super) fn toggle_video(&mut self) {
        if self.recording {
            if self.rec_is_gp {
                self.stop_gp_recording();
            } else if let Ok(mut g) = self.uvc_rec.lock() {
                g.wanted = false;
            }
            self.set_status(nv_text::t("importer.recording_now"));
            return;
        }
        if self.uvc_active {
            let prefs = self.prefs_of();
            let dir = importer::folder_for(&prefs, self.pictures.clone());
            let _ = std::fs::create_dir_all(&dir);
            let unix = nv_core::batch::unix_of(std::time::SystemTime::now());
            let name = importer::file_name(&prefs.import_name, Source::Camera.name(), unix, utc(), 1, "mp4");
            let path = nv_core::fileops::unique_path(&dir, std::ffi::OsStr::new(&name));
            if let Ok(mut g) = self.uvc_rec.lock() {
                g.wanted = true;
                g.path = Some(path.display().to_string());
            }
            self.recording = true;
            self.rec_is_gp = false;
            self.set_status(nv_text::t("importer.recording_now"));
            return;
        }
        if self.gp_tool {
            let prefs = self.prefs_of();
            let dir = importer::folder_for(&prefs, self.pictures.clone());
            let _ = std::fs::create_dir_all(&dir);
            let unix = nv_core::batch::unix_of(std::time::SystemTime::now());
            let name = importer::file_name(&prefs.import_name, Source::Camera.name(), unix, utc(), 1, "mp4");
            let path = nv_core::fileops::unique_path(&dir, std::ffi::OsStr::new(&name));
            self.gp_rec_stop.store(false, Ordering::Relaxed);
            if self.gp_send(GpCmd::MovieStart(path)) {
                self.recording = true;
                self.rec_is_gp = true;
                self.set_status(nv_text::t("importer.recording_now"));
            }
            return;
        }
        let s = nv_text::t("importer.video_none").to_string();
        self.fail(9007, &s);
    }
}

impl App {
    /// Enumerate the cameras on a thread (WIA via `wia_list_script`, one `camera|name` line per
    /// camera, plus libgphoto2's `--auto-detect` when a gphoto2 tool is available — under a
    /// WinUSB driver WIA sees nothing while gphoto2 still enumerates the camera), so opening
    /// the Camera tab never waits. A finished empty result is retried on the next entry (a
    /// camera may have been plugged in meanwhile); a non-empty one is kept for the session.
    pub(super) fn ensure_cameras(&mut self) {
        if self.cam_loading || (self.cam_loaded && !self.cam_names.is_empty()) {
            return;
        }
        self.cam_loading = true;
        self.cam_loaded = false;
        let (tx, wake) = (self.tx.clone(), self.wake.clone());
        std::thread::spawn(move || {
            use std::os::windows::process::CommandExt;
            let out = std::process::Command::new("powershell.exe")
                .args(["-NoProfile", "-STA", "-ExecutionPolicy", "Bypass", "-Command", importer::wia_list_script()])
                .creation_flags(0x0800_0000)
                .output()
                .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
                .unwrap_or_default();
            let mut names: Vec<(String, Option<String>)> = out
                .lines()
                .filter_map(|l| l.trim().split_once('|').filter(|(kind, _)| *kind == "camera").map(|(_, name)| (name.trim().to_string(), None)))
                .filter(|(n, _)| !n.is_empty())
                .collect();
            if let Some((exe, root)) = Self::gphoto2_exe() {
                let det = Self::gphoto2_cmd(&exe, &root, &["--auto-detect"], None).output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned() + &String::from_utf8_lossy(&o.stderr)).unwrap_or_default();
                for (n, p) in importer::parse_gphoto2_detect_ports(&det) {
                    if let Some(e) = names.iter_mut().find(|(x, _)| x.eq_ignore_ascii_case(&n)) {
                        if e.1.is_none() {
                            e.1 = Some(p);
                        }
                    } else {
                        names.push((n, Some(p)));
                    }
                }
            }
            let _ = tx.send(Msg::Cameras(names));
            wake();
        });
    }

    /// The newest picture a LIVE preview follows: in the Camera tab only camera pictures count
    /// (the watched folder's latest frame); elsewhere simply the newest arrival.
    pub(super) fn live_index(&self) -> Option<usize> {
        if self.active_tab == SrcTab::Camera {
            self.session.iter().rposition(|it| it.source == Source::Camera)
        } else {
            self.session.len().checked_sub(1)
        }
    }

    pub(super) fn is_live(&self) -> bool {
        self.active_tab == SrcTab::Camera && self.preview_pin.is_none()
    }

    pub(super) fn is_still(&self) -> bool {
        self.active_tab == SrcTab::Camera && self.preview_pin.is_some()
    }
}

impl App {
    /// Ask the first WIA camera what it reports about exposure, on a thread. Retried on a later
    /// visit to the Camera tab while it still said nothing (a camera may have appeared meanwhile).
    pub(super) fn ensure_cam_props(&mut self) {
        if self.cam_props_loading || self.cam_values.any() {
            return;
        }
        self.cam_props_loading = true;
        let (tx, wake) = (self.tx.clone(), self.wake.clone());
        std::thread::spawn(move || {
            use std::os::windows::process::CommandExt;
            let script = "$ErrorActionPreference='SilentlyContinue'\n$mgr = New-Object -ComObject WIA.DeviceManager\n$info = $mgr.DeviceInfos | Where-Object { $_.Type -eq 2 } | Select-Object -First 1\nif ($info -eq $null) { exit 0 }\n$dev = $info.Connect()\nforeach ($p in $dev.Properties) { Write-Output ($p.Name + '|' + $p.Value) }\nforeach ($it in $dev.Items) { foreach ($p in $it.Properties) { Write-Output ('item:' + $p.Name + '|' + $p.Value) } }\n";
            let out = std::process::Command::new("powershell.exe")
                .args(["-NoProfile", "-STA", "-ExecutionPolicy", "Bypass", "-Command", script])
                .creation_flags(0x0800_0000)
                .output()
                .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
                .unwrap_or_default();
            let _ = tx.send(Msg::CamProps(parse_cam_props(&out)));
            wake();
        });
    }
}

impl App {
    /// Labels for the camera view control bar (between the preview and the film strip):
    /// live view, rotate -/+90, flips, focus steps, autofocus, overlay cycle, shoot.
    pub(super) fn vc_labels(&self) -> Vec<String> {
        let ovl = match self.overlay {
            Some((m, c)) => format!("{}x{}", m.label(), c),
            None => "OVL".to_string(),
        };
        vec![
            "LIVE".to_string(),
            "-90".to_string(),
            "+90".to_string(),
            "FH".to_string(),
            "FV".to_string(),
            "\u{00AB}\u{00AB}".to_string(),
            "\u{00AB}".to_string(),
            "AF".to_string(),
            "\u{00BB}".to_string(),
            "\u{00BB}\u{00BB}".to_string(),
            ovl,
            "SHOOT".to_string(),
        ]
    }

    /// A view transform changed: the still preview must be re-uploaded through the new transform.
    pub(super) fn transforms_changed(&mut self) {
        self.preview_uploaded = None;
        self.preview_ready = None;
        self.preview_gen += 1;
        self.scope_cache = None;
        invalidate(self.hwnd);
    }

    /// One camera view control bar button.
    pub(super) fn vc_press(&mut self, i: usize) {
        match i {
            0 => {
                self.gp_live_req = !self.gp_live_req;
                if self.gp_live_req {
                    if self.gp_send(GpCmd::Live(true)) {
                        self.gp_ready = false;
                        self.refresh_cam_cfg();
                    } else {
                        self.gp_live_req = false;
                    }
                } else {
                    self.gp_send(GpCmd::Live(false));
                    self.gp_ready = false;
                }
                invalidate(self.hwnd);
            }
            1 => {
                self.view_rot = (self.view_rot + 3) % 4;
                self.transforms_changed();
            }
            2 => {
                self.view_rot = (self.view_rot + 1) % 4;
                self.transforms_changed();
            }
            3 => {
                self.view_fliph = !self.view_fliph;
                self.transforms_changed();
            }
            4 => {
                self.view_flipv = !self.view_flipv;
                self.transforms_changed();
            }
            5 => {
                self.gp_send(GpCmd::FocusStep(-2));
            }
            6 => {
                self.gp_send(GpCmd::FocusStep(-1));
            }
            7 => {
                self.gp_send(GpCmd::AutoFocus);
            }
            8 => {
                self.gp_send(GpCmd::FocusStep(1));
            }
            9 => {
                self.gp_send(GpCmd::FocusStep(2));
            }
            10 => {
                self.overlay = match self.overlay {
                    None => Some(OverlayMode::CYCLE[0]),
                    Some(cur) => {
                        let idx = OverlayMode::CYCLE.iter().position(|x| *x == cur).unwrap_or(OverlayMode::CYCLE.len() - 1);
                        if idx + 1 < OverlayMode::CYCLE.len() { Some(OverlayMode::CYCLE[idx + 1]) } else { None }
                    }
                };
                if self.overlay.is_some() && self.overlay_still.is_none() {
                    self.overlay_still = self.live_index().or(self.selected);
                }
                invalidate(self.hwnd);
            }
            11 => self.press_shutter(),
            _ => {}
        }
    }

    /// The shutter (the Camera tab's shoot button, the card's big circle, and the floating one when
    /// the right panel is collapsed): with a UVC stream up it grabs the latest frame as a still into
    /// the strip; a WIA camera shoots as before; folder-only it cannot be pressed from here, and
    /// says so instead of failing silently.
    pub(super) fn press_shutter(&mut self) {
        if self.gp_live_req {
            // Live view (gphoto2) is up: shoot through the worker (burst/timer applied there).
            let bracket = if self.bracket_count >= 3 { Some((self.bracket_count, self.bracket_step)) } else { None };
            if self.gp_send(GpCmd::Shoot { burst: self.burst_count, delay_ms: self.timer_secs.saturating_mul(1000), bracket, dest: self.cap_dest.to_core() }) {
                self.set_status(nv_text::t("importer.cam_working"));
            }
            return;
        }
        if self.uvc_active {
            let shot = self.uvc_latest.lock().ok().and_then(|g| g.as_ref().map(|s| Shot { width: s.width, height: s.height, rgba: s.rgba.clone() }));
            return match shot {
                Some(s) => self.deliver(Source::Camera, vec![Incoming::Pixels(s)]),
                None => self.set_status(nv_text::t("importer.cam_working")),
            };
        }
        if self.folder_only() {
            self.set_status(nv_text::t("importer.live_shoot_at_camera"));
            return;
        }
        self.scan(true);
    }
}

impl App {
    /// Example of the next saved file's name (Naming card): the current pattern at the current time,
    /// de-duplicated in the output folder exactly as the saver would. Cached per (pattern, format,
    /// folder, minute) so a frame never re-derives it.
    pub(super) fn next_name_example(&mut self) -> String {
        let prefs = self.prefs_of();
        let dir = importer::folder_for(&prefs, self.pictures.clone());
        let ext = if prefs.import_format == "same" { "png".to_string() } else { prefs.import_format.clone() };
        let unix = nv_core::batch::unix_of(std::time::SystemTime::now());
        let key = format!("{}|{}|{}|{}", prefs.import_name, ext, dir.display(), unix / 60);
        if let Some((k, v)) = &self.next_name_cache {
            if *k == key {
                return v.clone();
            }
        }
        let name = importer::file_name(&prefs.import_name, Source::Camera.name(), unix, utc(), 1, &ext);
        let unique = nv_core::fileops::unique_path(&dir, std::ffi::OsStr::new(&name));
        let value = unique.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or(name);
        self.next_name_cache = Some((key, value.clone()));
        value
    }

    /// Free space on the output folder's drive, in GB (Location card), cached per folder. A drive
    /// that cannot be asked shows the dash, never a guessed number.
    pub(super) fn free_space_line(&mut self) -> String {
        let folder = self.folder_ti.text();
        if let Some((k, v)) = &self.free_cache {
            if *k == folder {
                return v.clone();
            }
        }
        let value = match nv_codecs::resources::free_disk(Path::new(folder.trim())) {
            Some(bytes) => nv_text::tf("importer.free_space", &[&format!("{:.1}", bytes as f64 / 1_000_000_000.0)]),
            None => "\u{2014}".to_string(),
        };
        self.free_cache = Some((folder, value.clone()));
        value
    }
}

impl App {
    /// Point the gphoto2 worker at the selected camera's port (if it has one).
    pub(super) fn apply_cam_port(&self) {
        let p = self.cam_ports.get(self.cam_index).cloned().flatten();
        if let Ok(mut g) = self.gp_port.lock() {
            *g = p;
        }
    }

    /// Start the gphoto2 worker thread on first use. Nothing happens without a gphoto2 tool.
    pub(super) fn ensure_gp_worker(&mut self) -> bool {
        if self.gp_tx.is_some() {
            return true;
        }
        let Some((exe, root)) = Self::gphoto2_exe() else { return false };
        self.apply_cam_port();
        let port = self.gp_port.clone();
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let (tx, wake) = (self.tx.clone(), self.wake.clone());
        let rec_stop = self.gp_rec_stop.clone();
        std::thread::spawn(move || gphoto_worker(exe, root, port, rec_stop, cmd_rx, tx, wake));
        self.gp_tx = Some(cmd_tx);
        true
    }

    pub(super) fn gp_send(&mut self, cmd: GpCmd) -> bool {
        if !self.ensure_gp_worker() {
            let s = nv_text::tf("importer.nothing_acquired", &[&"gphoto2".to_string()]);
            self.fail(9003, &s);
            return false;
        }
        match self.gp_tx.as_ref().unwrap().send(cmd) {
            Ok(()) => true,
            Err(_) => {
                self.gp_tx = None;
                false
            }
        }
    }

    /// Ask the worker for the camera-control and status widget values (shown in the Camera
    /// Control card and the double-click info bar). Serialised by the worker like everything.
    pub(super) fn refresh_cam_cfg(&mut self) {
        for k in CFG_KEYS {
            self.gp_send(GpCmd::GetConfig((*k).to_string()));
        }
    }

    /// The view control bar's rotate/flip transforms on a pixel buffer.
    pub(super) fn apply_view_transform(&self, px: Pixels) -> Pixels {
        let mut p = px;
        if self.view_rot != 0 {
            p = nv_editor::raster::rotate(&p, (self.view_rot * 90) as f32);
        }
        if self.view_fliph {
            p = nv_editor::raster::flip_horizontal(&p);
        }
        if self.view_flipv {
            p = nv_editor::raster::flip_vertical(&p);
        }
        p
    }

    /// A still chosen for overlaying, decoded (and cached) at a capped size.
    pub(super) fn overlay_pixels(&mut self, idx: usize, tw: u32, th: u32) -> Option<Pixels> {
        if let Some(c) = self.overlay_cache.get(&idx).cloned() {
            return Some(if c.w == tw && c.h == th { c } else { resize(&c, tw, th, Algo::Area) });
        }
        let item = self.session.get(idx)?;
        let px = match &item.thumb {
            Thumb::Path(p) => {
                let img = nv_codecs::decode_file_first_frame(p).ok()?.finish_for_cpu();
                Pixels::new(img.width, img.height, img.rgba)
            }
            Thumb::Pixels(p) => (**p).clone(),
        };
        let long = px.w.max(px.h);
        let capped = if long > 1024 && long > 0 {
            let s = 1024.0 / long as f32;
            resize(&px, ((px.w as f32 * s).round() as u32).max(1), ((px.h as f32 * s).round() as u32).max(1), Algo::Area)
        } else {
            px
        };
        self.overlay_cache.insert(idx, capped.clone());
        Some(if capped.w == tw && capped.h == th { capped } else { resize(&capped, tw, th, Algo::Area) })
    }

    /// Blend the overlay still(s) over a live frame (stop-motion onion skinning).
    pub(super) fn blend_overlay(&mut self, live: Pixels, mode: OverlayMode, count: u32) -> Pixels {
        let Some(sel) = self.overlay_still else { return live };
        let mut idxs = vec![sel];
        if count >= 3 {
            if sel > 0 {
                idxs.insert(0, sel - 1);
            }
            if sel + 1 < self.session.len() {
                idxs.push(sel + 1);
            }
        }
        let mut out = live;
        for idx in idxs {
            if let Some(still) = self.overlay_pixels(idx, out.w, out.h) {
                out = blend_pixels(&out, &still, mode);
            }
        }
        out
    }

    /// One live frame (UVC or gphoto2) onto the preview: digital zoom crop, view transforms,
    /// overlay blend, then upload. The histogram/scope source is the picture as shown.
    /// One live frame onto the preview. Returns whether it reached the card (false while the device is
    /// lost: the caller then does not claim the live picture is ready).
    pub(super) fn present_live_frame(&mut self, img: nv_codecs::Image) -> bool {
        let mut px = Pixels::new(img.width, img.height, img.rgba.clone());
        if self.live_zoom > 1.01 {
            px = crop_pixels(&px, self.live_zoom, self.live_pan);
        }
        px = self.apply_view_transform(px);
        if let Some((mode, count)) = self.overlay {
            px = self.blend_overlay(px, mode, count);
        }
        self.scope_src = Some(px.clone());
        self.scope_src_gen += 1;
        let mut shown = false;
        if let Some(r) = self.renderer.as_mut() {
            let hist = nv_editor::scopes::histogram(&px);
            if r.upload_live(ID_LIVE, px.w, px.h, &px.rgba).is_ok() {
                self.live_hist = Some(hist);
                shown = true;
            }
        }
        invalidate(self.hwnd);
        shown
    }

    pub(super) fn upload_preview(&mut self, idx: usize, mut img: nv_codecs::Image) {
        if self.renderer.is_none() {
            self.preview_ready = Some((idx, img));
            return;
        }
        // To sRGB first (the Exposure card measures the picture as shown), then to the output
        // profile; orientation stays on the Image for the shader, as in the viewer.
        img.apply_icc_assumed();
        if self.view_rot != 0 || self.view_fliph || self.view_flipv {
            let tpx = self.apply_view_transform(Pixels::new(img.width, img.height, img.rgba.clone()));
            img = nv_codecs::Image::new(tpx.w, tpx.h, tpx.rgba);
        }
        let Some(r) = self.renderer.as_mut() else {
            self.preview_ready = Some((idx, img));
            return;
        };
        let hist = nv_editor::scopes::histogram(&Pixels::new(img.width, img.height, img.rgba.clone()));
        {
            let small = nv_codecs::downscale(&img, 640);
            self.scope_src = Some(Pixels::new(small.width, small.height, small.rgba.clone()));
            self.scope_src_gen += 1;
            self.scope_cache = None;
        }
        img.srgb_to_output();
        match r.upload(ID_PREVIEW, &img) {
            Ok(()) => {
                self.preview_uploaded = Some(idx);
                self.preview_failed = None;
                self.hist = Some((idx, hist));
            }
            // The card is gone, not the picture: keep the decoded image (ensure_preview uploads it again).
            Err(_) if r.is_lost() => self.preview_ready = Some((idx, img)),
            Err(_) => {
                self.preview_failed = Some(idx);
                invalidate(self.hwnd);
            }
        }
    }
}
