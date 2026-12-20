//! Camera and scanner acquisition helpers: gphoto2 / WIA capture, the tether watch, and the small maths the live view uses.

use super::*;
use super::types::*;
use super::camera::CapDest;
use super::layout::winusb_offered;
use super::sources::incoming_from_paths;

/// Map `name|value` property lines (device properties first, then item properties) onto the
/// Camera card's fields by property name. The first value for a field wins (device over item);
/// a purely numeric "format" is a WIA intent code and a `{...}` format is a WIA format GUID:
/// neither is a name a person can read, so both are skipped.
pub(super) fn parse_cam_props(out: &str) -> CamValues {
    let mut v = CamValues::default();
    for line in out.lines() {
        let Some((raw_name, raw_val)) = line.split_once('|') else { continue };
        let name = raw_name.strip_prefix("item:").unwrap_or(raw_name).trim().to_lowercase();
        let val = raw_val.trim();
        if val.is_empty() {
            continue;
        }
        let set = |slot: &mut Option<String>| {
            if slot.is_none() {
                *slot = Some(val.to_string());
            }
        };
        if name.contains("exposure compensation") || name == "ev" {
            set(&mut v.ev);
        } else if name.contains("iso") {
            set(&mut v.iso);
        } else if name.contains("white balance") {
            set(&mut v.wb);
        } else if name.contains("f-number") || name.contains("fnumber") || name.contains("aperture") {
            set(&mut v.aperture);
        } else if name.contains("exposure time") || name.contains("shutter") {
            set(&mut v.shutter);
        } else if name.contains("capture mode") || name == "mode" {
            set(&mut v.mode);
        } else if name.contains("format") && val.chars().any(|c| c.is_alphabetic()) && !val.starts_with('{') {
            set(&mut v.format);
        }
    }
    v
}

impl App {
    /// The libgphoto2 command-line tool (`gphoto2.exe`), the brand-independent PTP capture
    /// path, as (exe, bundled root): `NUIMPORTER_GPHOTO2` first, then the bundled runtime in
    /// a `gphoto2` folder next to this program (with its `lib/` camera/IO libraries — the
    /// caller then points CAMLIBS/IOLIBS/PATH at it, because an installed darktable sets those
    /// variables globally and would shadow this build), then beside this program, then PATH.
    /// None of these present = no gphoto2 attempt (like the optional ffmpeg / 7-Zip tools).
    pub(super) fn gphoto2_exe() -> Option<(PathBuf, Option<PathBuf>)> {
        let want = |p: PathBuf| if p.is_file() { Some(p) } else { None };
        if let Some(p) = std::env::var_os("NUIMPORTER_GPHOTO2").map(PathBuf::from).and_then(want) {
            return Some((p, None));
        }
        if let Ok(me) = std::env::current_exe() {
            if let Some(dir) = me.parent() {
                let bundled = dir.join("gphoto2");
                if let Some(p) = want(bundled.join("gphoto2.exe")) {
                    return Some((p, Some(bundled)));
                }
                if let Some(p) = want(dir.join("gphoto2.exe")) {
                    return Some((p, None));
                }
            }
        }
        let path = std::env::var_os("PATH")?;
        std::env::split_paths(&path).filter_map(|d| want(d.join("gphoto2.exe"))).next().map(|p| (p, None))
    }

    /// A gphoto2 command: plain for an external tool, but for the bundled runtime it points
    /// CAMLIBS/IOLIBS at the bundled libraries and prepends the bundled folder to PATH (an
    /// installed darktable sets those variables globally and would shadow this build).
    pub(super) fn gphoto2_cmd(exe: &Path, bundled_root: &Option<PathBuf>, args: &[&str], dir: Option<&Path>) -> std::process::Command {
        use std::os::windows::process::CommandExt;
        let mut cmd = std::process::Command::new(exe);
        cmd.args(args).creation_flags(0x0800_0000);
        if let Some(d) = dir {
            cmd.current_dir(d);
        }
        if let Some(root) = bundled_root {
            let first_subdir = |p: &Path| -> Option<PathBuf> {
                let mut v: Vec<PathBuf> = std::fs::read_dir(p).ok()?.flatten().map(|e| e.path()).filter(|x| x.is_dir()).collect();
                v.sort();
                v.into_iter().next()
            };
            if let Some(cl) = first_subdir(&root.join("lib/libgphoto2")) {
                cmd.env("CAMLIBS", cl);
            }
            if let Some(il) = first_subdir(&root.join("lib/libgphoto2_port")) {
                cmd.env("IOLIBS", il);
            }
            let old_path = std::env::var_os("PATH").unwrap_or_default();
            cmd.env("PATH", std::env::join_paths([root.clone(), PathBuf::from(&old_path)]).unwrap_or(old_path));
        }
        cmd
    }

    /// "Install WinUSB driver": launch Zadig elevated (bundled beside the programs, or
    /// downloaded and signature-checked on first use — see `nv_win::shell::open_zadig`) so
    /// the user can put the selected camera on the WinUSB driver libgphoto2 capture needs.
    /// Windows shows the UAC prompt; the swap is per camera and rolled back from Device
    /// Manager when no longer wanted.
    pub(super) fn install_winusb(&mut self) {
        if nv_win::package::is_packaged() {
            // Zadig may be neither carried nor downloaded in the Store version (Store policy 10.1.5 / 10.2.4):
            // direct capture of some cameras needs the version from the website instead.
            self.set_status(nv_text::t("store.zadig"));
            return;
        }
        match nv_win::shell::open_zadig(self.hwnd) {
            Ok(()) => self.set_status(nv_text::t("importer.winusb_hint")),
            Err(e) => self.set_status(&nv_codecs::errors::tag(2004, &e)),
        }
    }

    /// The scanner's / camera's own Windows dialog (or a direct "take a picture" for a camera).
    pub(super) fn scan(&mut self, camera: bool) {
        let out = std::env::temp_dir().join(format!("nuviewer-wia-{}-{}.png", std::process::id(), self.temp_seq));
        self.temp_seq += 1;
        let _ = std::fs::remove_file(&out);
        self.set_status(nv_text::t(if camera { "importer.cam_working" } else { "importer.scan_working" }));
        let run_ps = |exe: &str, script: &str| -> Option<String> {
            use std::os::windows::process::CommandExt;
            let o = std::process::Command::new(exe).args(["-NoProfile", "-STA", "-ExecutionPolicy", "Bypass", "-Command", script]).creation_flags(0x0800_0000).output().ok()?;
            Some(String::from_utf8_lossy(&o.stdout).into_owned() + &String::from_utf8_lossy(&o.stderr))
        };
        let try_script = |script: String| -> Option<String> { run_ps("powershell.exe", &script) };
        let mut said = None;
        let mut claim_blocked = false;
        if camera {
            // Universal PTP capture through libgphoto2: only when a gphoto2 tool is installed
            // somewhere we look.
            if let Some((exe, bundled_root)) = Self::gphoto2_exe() {
                let dir = std::env::temp_dir().join(format!("nuviewer-gphoto-{}-{}", std::process::id(), self.temp_seq));
                self.temp_seq += 1;
                let _ = std::fs::create_dir_all(&dir);
                let run_gp = |args: &[&str]| -> Option<String> {
                    let o = Self::gphoto2_cmd(&exe, &bundled_root, args, Some(&dir)).output().ok()?;
                    Some(String::from_utf8_lossy(&o.stdout).into_owned() + &String::from_utf8_lossy(&o.stderr))
                };
                let detected = run_gp(&["--auto-detect"]).unwrap_or_default();
                if !importer::parse_gphoto2_detect(&detected).is_empty() {
                    if self.cap_dest != CapDest::Host {
                        let _ = run_gp(&["--set-config", "/main/capturesettings/capturetarget=Card"]);
                    }
                    let cap_text = run_gp(&importer::gphoto2_capture_args(self.cap_dest.to_core())).unwrap_or_default();
                    said = Some(cap_text.clone());
                    // A camera on its maker's own driver is listed but cannot be claimed (libusb
                    // -53): say which driver to install instead of only passing libusb's line on.
                    claim_blocked = importer::gphoto2_claim_blocked(&cap_text);
                    if claim_blocked {
                        self.set_status(nv_text::t(claim_blocked_text(winusb_offered(nv_win::package::is_packaged()))));
                    }
                    if self.cap_dest == CapDest::Card {
                        let _ = std::fs::remove_dir_all(&dir);
                        if !claim_blocked {
                            if cap_text.contains("ERROR") || cap_text.contains("*** Error") {
                                let first = cap_text.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim().to_string();
                                self.set_status(&nv_codecs::errors::tag(9004, &first));
                            } else {
                                self.set_status(nv_text::t("importer.saved_on_card"));
                            }
                        }
                        return;
                    }
                    let mut names: Vec<PathBuf> = std::fs::read_dir(&dir)
                        .map(|rd| rd.flatten().map(|e| e.path()).filter(|p| p.is_file()).collect())
                        .unwrap_or_default();
                    names.sort();
                    let items: Vec<Incoming> = names
                        .iter()
                        .filter(|p| p.extension().is_some_and(|e| nv_codecs::is_supported_ext(&e.to_string_lossy()) && !nv_codecs::is_code_ext(&e.to_string_lossy())))
                        .filter_map(|p| std::fs::read(p).ok().map(|b| Incoming::File(p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "camera.jpg".into()), b)))
                        .collect();
                    let _ = std::fs::remove_dir_all(&dir);
                    if !items.is_empty() {
                        self.deliver(Source::Camera, items);
                        return;
                    }
                } else {
                    said = Some(detected).or(said);
                    let _ = std::fs::remove_dir_all(&dir);
                }
            }
            said = try_script(importer::wia_take_picture_script(&out)).or(said);
        }
        if !out.is_file() {
            said = try_script(importer::wia_script(&out, camera)).or(said);
        }
        match std::fs::read(&out) {
            Ok(bytes) => {
                let _ = std::fs::remove_file(&out);
                self.deliver(if camera { Source::Camera } else { Source::Scanner }, vec![Incoming::File("scan.png".into(), bytes)]);
            }
            Err(_) => {
                if claim_blocked {
                    self.fail(9002, nv_text::t(claim_blocked_text(winusb_offered(nv_win::package::is_packaged()))));
                } else {
                    let why = said.map(|s| s.lines().find(|l| !l.trim().is_empty()).unwrap_or("").to_string()).unwrap_or_default();
                    let s = nv_text::tf("importer.nothing_acquired", &[&why]);
                    self.fail(if camera { 9002 } else { 9001 }, &s);
                }
            }
        }
    }

    pub(super) fn toggle_watch(&mut self) {
        if self.watch.is_some() {
            self.stop_watch();
            self.status_top = nv_text::t("importer.ready_short").to_string();
            self.set_status(nv_text::t("importer.watch_stopped"));
            invalidate(self.hwnd);
            return;
        }
        let configured = Settings::load().more.tether_dir;
        let start = if configured.trim().is_empty() { None } else { Some(PathBuf::from(configured.trim())) };
        // The folder to watch, in order: NUIMPORTER_TETHER_DIR (stands in for the dialog in tests),
        // the folder typed/picked in the Camera tab's field, then the saved one as the dialog's start.
        let typed = self.tether_ti.text();
        let chosen = std::env::var_os("NUIMPORTER_TETHER_DIR").map(PathBuf::from).or_else(|| {
            if typed.trim().is_empty() {
                nv_win::shell::pick_folder(self.hwnd, nv_text::t("importer.pick_tether"), start.as_deref())
            } else {
                Some(PathBuf::from(typed.trim()))
            }
        });
        let Some(dir) = chosen else { return };
        self.tether_ti = TextInput::new(&dir.display().to_string());
        let _ = Settings::change(|s| s.more.tether_dir = dir.display().to_string());
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let tx = self.tx.clone();
        let wake = self.wake.clone();
        std::thread::spawn(move || {
            while !flag.load(Ordering::Relaxed) {
                std::thread::sleep(std::time::Duration::from_millis(600));
                if tx.send(Msg::Tick).is_err() {
                    break;
                }
                wake();
            }
        });
        self.watch = Some((dir.clone(), importer::Watch::new(&dir), stop));
        self.status_top = nv_text::tf("importer.watching_folder", &[&dir.display()]);
        self.set_status(&nv_text::tf("importer.watching", &[&dir.display()]));
        invalidate(self.hwnd);
    }

    pub(super) fn stop_watch(&mut self) {
        if let Some((_, _, stop)) = self.watch.take() {
            stop.store(true, Ordering::Relaxed);
        }
    }

    pub(super) fn tick(&mut self) {
        let ready = {
            let Some((dir, watch, _)) = self.watch.as_mut() else { return };
            watch.poll(dir)
        };
        if ready.is_empty() {
            return;
        }
        let items = incoming_from_paths(&ready);
        let before = self.session.len();
        self.deliver(Source::Camera, items);
        if self.session.len() == before {
            // Nothing arrived (a file still being written reads as a broken picture, say): let the
            // watch report it again if it changes size, instead of losing it for the whole session.
            if let Some((_, watch, _)) = self.watch.as_mut() {
                watch.note_failed(&ready);
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------------- UVC live capture
//
// Written without a capture device on the development machine to test against (the enumeration
// returns MF_E_NOT_FOUND here): every Media Foundation call is checked and any failure simply ends
// the thread, which the window hears as `Msg::UvcStopped` and falls back to the folder/session
// live picture. No frame is ever synthesised: what is shown is what the device sends.

/// Names of the Media Foundation video capture devices on this machine (empty when there are none).
/// The centre (plus pan fraction) of `src` at `zoom`, resampled back to the frame size.
pub(super) fn crop_pixels(src: &Pixels, zoom: f32, pan: (f32, f32)) -> Pixels {
    let cw = ((src.w as f32 / zoom).round() as i64).clamp(1, src.w as i64);
    let ch = ((src.h as f32 / zoom).round() as i64).clamp(1, src.h as i64);
    let max_x = (src.w as i64 - cw).max(0) as f32;
    let max_y = (src.h as i64 - ch).max(0) as f32;
    let x0 = (((src.w as f32 - cw as f32) / 2.0 + pan.0 * src.w as f32).round()).clamp(0.0, max_x) as i64;
    let y0 = (((src.h as f32 - ch as f32) / 2.0 + pan.1 * src.h as f32).round()).clamp(0.0, max_y) as i64;
    let mut rgba = vec![0u8; (src.w * src.h * 4) as usize];
    for y in 0..src.h as i64 {
        let sy = y0 + (y * ch / src.h.max(1) as i64).min(ch - 1);
        for x in 0..src.w as i64 {
            let sx = x0 + (x * cw / src.w.max(1) as i64).min(cw - 1);
            let si = ((sy * src.w as i64 + sx) * 4) as usize;
            let di = ((y * src.w as i64 + x) * 4) as usize;
            rgba[di..di + 4].copy_from_slice(&src.rgba[si..si + 4]);
        }
    }
    Pixels::new(src.w, src.h, rgba)
}

/// Blend a still over a live frame for stop-motion onion skinning, per channel.
pub(super) fn blend_pixels(live: &Pixels, still: &Pixels, mode: OverlayMode) -> Pixels {
    let mut rgba = live.rgba.clone();
    if still.w != live.w || still.h != live.h {
        return Pixels::new(live.w, live.h, rgba);
    }
    for (l, s) in rgba.chunks_exact_mut(4).zip(still.rgba.chunks_exact(4)) {
        for c in 0..3 {
            let (a, b) = (l[c] as u32, s[c] as u32);
            let v = match mode {
                OverlayMode::Xor => (a + (a ^ b)) / 2,
                OverlayMode::Add => (a + b / 2).min(255),
                OverlayMode::Screen => 255 - (255 - a) * (255 - b / 2) / 255,
                OverlayMode::Multiply => (a + a * b / 255) / 2,
                OverlayMode::Normal => (a + b) / 2,
            };
            l[c] = v.min(255) as u8;
        }
        l[3] = 255;
    }
    Pixels::new(live.w, live.h, rgba)
}

/// Parse `gphoto2 --get-config <key>` output into (current value, choice labels).
pub(super) fn parse_gp_config(out: &str) -> (String, Vec<String>) {
    let (mut cur, mut choices) = (String::new(), Vec::new());
    for line in out.lines() {
        let line = line.trim();
        if let Some(v) = line.strip_prefix("Current:") {
            cur = v.trim().to_string();
        } else if let Some(v) = line.strip_prefix("Choice:") {
            let rest = v.trim();
            let label = rest.split_once(' ').map(|(_, l)| l.trim().to_string()).unwrap_or_else(|| rest.to_string());
            if !label.is_empty() {
                choices.push(label);
            }
        }
    }
    (cur, choices)
}

/// Which AF-point setting a body was found to have (probed from its libgphoto2 config tree):
/// Nikon's `changeafarea` takes live-view pixel coordinates, Canon's FlexiZone takes abstract
/// units over `eoszoomposition` (see `canon_af_xy`).
#[derive(Clone, Copy, PartialEq)]
pub(super) enum AfKind {
    NikonArea,
    CanonFlexiZone,
}

/// Nikon `changeafarea` coordinates: fractions of the live-view frame the worker last decoded,
/// in that frame's pixels ("WxH" text for the widget).
pub(super) fn nikon_af_xy(fx: f32, fy: f32, frame_w: u32, frame_h: u32) -> (u32, u32) {
    let x = (fx.clamp(0.0, 1.0) * frame_w.max(1) as f32).round() as u32;
    let y = (fy.clamp(0.0, 1.0) * frame_h.max(1) as f32).round() as u32;
    (x, y)
}

/// Canon FlexiZone (`eoszoomposition`) coordinates: abstract units, 1..=3900 by 1..=2500 on the
/// bodies that report the range (others accept a similar span and clamp or ignore past their
/// own — the setting is best-effort there, which the status line says when it was applied).
pub(super) fn canon_af_xy(fx: f32, fy: f32) -> (u32, u32) {
    const MAX_X: f32 = 3900.0;
    const MAX_Y: f32 = 2500.0;
    let x = (1.0 + fx.clamp(0.0, 1.0) * (MAX_X - 1.0)).round() as u32;
    let y = (1.0 + fy.clamp(0.0, 1.0) * (MAX_Y - 1.0)).round() as u32;
    (x.min(3900), y.min(2500))
}

/// Undo `present_live_frame`'s view transforms on a displayed fraction: flips first (they are
/// applied last), then the quarter turns (`raster::rotate_quarter`: q=1 maps (u,v) to
/// (1-v, u)), then the digital-zoom crop window (centred, `live_pan` fractions, clamped as
/// `crop_pixels` clamps it). The result is a fraction of the camera's own frame.
pub(super) fn displayed_to_camera(u: f32, v: f32, flip_h: bool, flip_v: bool, rot: i32, zoom: f32, pan: (f32, f32)) -> (f32, f32) {
    let (mut cu, mut cv) = (u, v);
    if flip_v {
        cv = 1.0 - cv;
    }
    if flip_h {
        cu = 1.0 - cu;
    }
    match rot.rem_euclid(4) {
        1 => {
            let (a, b) = (cv, 1.0 - cu);
            cu = a;
            cv = b;
        }
        2 => {
            cu = 1.0 - cu;
            cv = 1.0 - cv;
        }
        3 => {
            let (a, b) = (1.0 - cv, cu);
            cu = a;
            cv = b;
        }
        _ => {}
    }
    if zoom > 1.01 {
        let span = 1.0 / zoom;
        let lim = (1.0 - span).max(0.0);
        let x0 = ((1.0 - span) / 2.0 + pan.0).clamp(0.0, lim);
        let y0 = ((1.0 - span) / 2.0 + pan.1).clamp(0.0, lim);
        cu = x0 + cu * span;
        cv = y0 + cv * span;
    }
    (cu.clamp(0.0, 1.0), cv.clamp(0.0, 1.0))
}

/// Pull every complete JPEG (SOI..EOI) out of a `--capture-movie --stdout` stream buffer:
/// bytes before the first SOI are dropped (progress text), a trailing half-marker is kept for
/// the next read. Entropy data cannot hold a raw FF D8 / FF D9 (0xFF bytes are stuffed), so
/// marker splitting is safe here.
pub(super) fn drain_jpegs(buf: &mut Vec<u8>, out: &mut Vec<Vec<u8>>) {
    fn find2(hay: &[u8]) -> Option<usize> {
        hay.windows(2).position(|w| w == [0xFF, 0xD8])
    }
    fn find2e(hay: &[u8]) -> Option<usize> {
        hay.windows(2).position(|w| w == [0xFF, 0xD9])
    }
    loop {
        let Some(soi) = find2(buf) else {
            // No frame start: keep only a trailing 0xFF (a marker split across reads).
            let keep = buf.last() == Some(&0xFF);
            let last = if keep { buf[buf.len() - 1] } else { 0 };
            buf.clear();
            if keep {
                buf.push(last);
            }
            return;
        };
        let Some(eoi) = find2e(&buf[soi + 2..]) else {
            if soi > 0 {
                buf.drain(..soi);
            }
            return;
        };
        let end = soi + 2 + eoi + 2;
        out.push(buf[soi..end].to_vec());
        buf.drain(..end);
    }
}

/// Pick the manual-focus-drive choice for a step (-2 big in, -1 small in, +1 small out, +2 big out)
/// by what the choice names say (near/far, big/small); falls back to the middle of the list.
pub(super) fn pick_focus_choice(choices: &[String], step: i32) -> Option<String> {
    if choices.is_empty() {
        return None;
    }
    let want_dir = step.signum();
    let want_size = if step.abs() >= 2 { 2 } else { 0 };
    let score = |c: &str| -> (i32, i32) {
        let l = c.to_lowercase();
        let dir = if l.contains("far") || l.contains("out") {
            1
        } else if l.contains("near") || l.contains("close") || l.contains("in") {
            -1
        } else {
            0
        };
        let size = if l.contains("big") || l.contains("large") || l.contains('3') {
            2
        } else if l.contains("small") || l.contains('1') {
            0
        } else {
            1
        };
        (dir, size)
    };
    choices
        .iter()
        .min_by_key(|c| {
            let (d, s) = score(c);
            (d - want_dir).abs() * 10 + (s - want_size).abs()
        })
        .cloned()
}

/// The status text for a camera that is listed but whose USB interface another driver holds:
/// with the WinUSB button on screen it points at it; in a Store package (no Zadig, so no button)
/// it says the driver has to be installed by the user.
pub(super) fn claim_blocked_text(offered: bool) -> &'static str {
    if offered {
        "importer.cam_needs_winusb"
    } else {
        "importer.cam_needs_winusb_store"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_blocked_camera_is_told_which_driver_to_install() {
        assert_eq!(claim_blocked_text(true), "importer.cam_needs_winusb", "the button is on screen: point at it");
        assert_eq!(claim_blocked_text(false), "importer.cam_needs_winusb_store", "a Store package has no button: the user installs it");
    }
}
