//! The gphoto2 worker thread: the one place that talks to a PTP camera, one command at a time.

use super::*;
use super::camera_tools::{canon_af_xy, drain_jpegs, nikon_af_xy, parse_gp_config, pick_focus_choice, AfKind};
use super::uvc::{rec_even_frame, rec_start_writer, rec_write_frame};

/// The gphoto2 worker thread: the only place that talks to the camera through libgphoto2, one
/// command at a time (live preview frames between commands while live view is on). Full-size
/// captures land in fresh temp sub-folders and are reported back as files for the importer to
/// deliver (and then delete).
pub(super) fn gphoto_worker(exe: PathBuf, root: Option<PathBuf>, port: Arc<std::sync::Mutex<Option<String>>>, rec_stop: Arc<AtomicBool>, rx: mpsc::Receiver<GpCmd>, tx: mpsc::Sender<Msg>, wake: Arc<dyn Fn() + Send + Sync>) {
    let tmp = std::env::temp_dir().join(format!("nuviewer-live-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&tmp);
    let run = |args: &[&str], dir: Option<&Path>| -> Option<String> {
        let p = port.lock().ok().and_then(|g| g.clone());
        let mut all: Vec<String> = Vec::new();
        if let Some(p) = p {
            all.push("--port".to_string());
            all.push(p);
        }
        all.extend(args.iter().map(|s| s.to_string()));
        let refs: Vec<&str> = all.iter().map(|s| s.as_str()).collect();
        let o = App::gphoto2_cmd(&exe, &root, &refs, dir).output().ok()?;
        Some(String::from_utf8_lossy(&o.stdout).into_owned() + &String::from_utf8_lossy(&o.stderr))
    };
    let note = |s: &str| {
        let s = s.trim();
        if !s.is_empty() {
            let _ = tx.send(Msg::GpNote(s.to_string()));
            wake();
        }
    };
    // A note carrying its NV error code (see `nv_codecs::errors`): the status bar shows it as-is.
    let note_at = |code: u16, s: &str| {
        let s = s.trim();
        if !s.is_empty() {
            let _ = tx.send(Msg::GpNote(nv_codecs::errors::tag(code, s)));
            wake();
        }
    };
    let first_line = |s: &str| s.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim().to_string();
    let failed = |out: &str| out.contains("ERROR") || out.contains("*** Error");
    let mut live = false;
    let mut focus_choices: Vec<String> = Vec::new();
    // The AF-point kind this body (port) was probed to have, and the size of the last live
    // frame decoded (Nikon's AF coordinates are in that frame's pixels).
    let mut af_probe: Option<(Option<String>, Option<AfKind>)> = None;
    let mut last_frame: (u32, u32) = (0, 0);
    loop {
        let cmd = if live {
            rx.recv_timeout(std::time::Duration::from_millis(120)).ok()
        } else {
            match rx.recv() {
                Ok(c) => Some(c),
                Err(_) => break,
            }
        };
        match cmd {
            Some(GpCmd::Quit) => break,
            Some(GpCmd::Live(on)) => {
                let arg = format!("/main/actions/viewfinder={}", if on { 1 } else { 0 });
                let out = run(&["--set-config", &arg], None).unwrap_or_default();
                if on && failed(&out) {
                    note_at(9004, &first_line(&out));
                } else {
                    live = on;
                }
            }
            Some(GpCmd::FocusStep(step)) => {
                if focus_choices.is_empty() {
                    if let Some(out) = run(&["--get-config", "/main/actions/manualfocusdrive"], None) {
                        focus_choices = parse_gp_config(&out).1;
                    }
                }
                match pick_focus_choice(&focus_choices, step) {
                    Some(choice) => {
                        let arg = format!("/main/actions/manualfocusdrive={choice}");
                        let out = run(&["--set-config", &arg], None).unwrap_or_default();
                        if failed(&out) {
                            note_at(9004, &first_line(&out));
                        }
                    }
                    None => note_at(9006, nv_text::t("importer.focus_none")),
                }
            }
            Some(GpCmd::AutoFocus) => {
                let out = run(&["--set-config", "/main/actions/autofocusdrive=1"], None).unwrap_or_default();
                if failed(&out) {
                    note_at(9004, &first_line(&out));
                }
            }
            Some(GpCmd::SpotAf(fx, fy)) => {
                // Probe (once per body/port) whether this body exposes an AF-point setting in
                // libgphoto2: Nikon `changeafarea`, Canon FlexiZone `eoszoomposition`. Only a
                // body that actually offers one gets its point set; anything else honestly
                // focuses the centre instead of pretending the click landed.
                let cur_port = port.lock().ok().and_then(|g| g.clone());
                let kind = match &af_probe {
                    Some((p, k)) if *p == cur_port => *k,
                    _ => {
                        let present = |key: &str| run(&["--get-config", key], None).is_some_and(|o| !failed(&o) && o.contains("Current:"));
                        let k = if present("/main/actions/changeafarea") {
                            Some(AfKind::NikonArea)
                        } else if present("/main/actions/eoszoomposition") {
                            Some(AfKind::CanonFlexiZone)
                        } else {
                            None
                        };
                        af_probe = Some((cur_port, k));
                        k
                    }
                };
                let mut spot_set = false;
                match kind {
                    Some(AfKind::NikonArea) => {
                        let (x, y) = nikon_af_xy(fx, fy, last_frame.0, last_frame.1);
                        let arg = format!("/main/actions/changeafarea={x}x{y}");
                        let out = run(&["--set-config", &arg], None).unwrap_or_default();
                        if failed(&out) {
                            note_at(9004, &first_line(&out));
                        } else {
                            spot_set = true;
                        }
                    }
                    Some(AfKind::CanonFlexiZone) => {
                        let _ = run(&["--set-config", "/main/actions/cancelautofocus=1"], None);
                        let (x, y) = canon_af_xy(fx, fy);
                        let arg = format!("/main/actions/eoszoomposition={x},{y}");
                        let out = run(&["--set-config", &arg], None).unwrap_or_default();
                        if failed(&out) {
                            note_at(9004, &first_line(&out));
                        } else {
                            spot_set = true;
                        }
                    }
                    None => {}
                }
                let out = run(&["--set-config", "/main/actions/autofocusdrive=1"], None).unwrap_or_default();
                if failed(&out) {
                    note_at(9004, &first_line(&out));
                } else if spot_set {
                    note(nv_text::t("importer.spotaf_set"));
                } else if kind.is_none() {
                    note_at(9005, nv_text::t("importer.spotaf_centre"));
                }
            }
            Some(GpCmd::Shoot { burst, delay_ms, bracket, dest }) => {
                // Card/Both: ask the body to capture onto its card when it offers the choice
                // (best-effort — the widget and its labels vary by brand).
                if dest != importer::CaptureSaveTo::Host {
                    let _ = run(&["--set-config", "/main/capturesettings/capturetarget=Card"], None);
                }
                let cap_args = importer::gphoto2_capture_args(dest);
                let mut files: Vec<PathBuf> = Vec::new();
                let mut last_ok = true;
                let shoot_one = |idx: u32, files: &mut Vec<PathBuf>| -> bool {
                    let sub = tmp.join(format!("shoot{idx}"));
                    let _ = std::fs::create_dir_all(&sub);
                    if let Ok(rd) = std::fs::read_dir(&sub) {
                        for e in rd.flatten() {
                            let _ = std::fs::remove_file(e.path());
                        }
                    }
                    let out = run(&cap_args, Some(&sub)).unwrap_or_default();
                    let before = files.len();
                    if let Ok(rd) = std::fs::read_dir(&sub) {
                        for e in rd.flatten().map(|e| e.path()).filter(|p| p.is_file()) {
                            files.push(e);
                        }
                    }
                    !failed(&out) && (dest == importer::CaptureSaveTo::Card || files.len() > before)
                };
                let get_cfg = |key: &str| -> (String, Vec<String>) {
                    match run(&["--get-config", key], None) {
                        Some(out) => parse_gp_config(&out),
                        None => (String::new(), Vec::new()),
                    }
                };
                let mut bracket_done = false;
                if let Some((count, step10)) = bracket {
                    // Software bracketing by shutter speed (the body's own AEB does not engage
                    // through libgphoto2 on this body, and exposure compensation exposes only
                    // "0"): step the shutter around its current choice in Manual mode.
                    let (ae, _) = get_cfg("/main/capturesettings/autoexposuremode");
                    if ae != "Manual" {
                        note_at(9004, "bracketing needs Manual mode");
                    } else {
                        let (ss_cur, ss_choices) = get_cfg("/main/capturesettings/shutterspeed");
                        if ss_choices.is_empty() {
                            note_at(9004, "shutter speed unavailable");
                        } else {
                            let base = ss_choices.iter().position(|c| c == &ss_cur).unwrap_or(0) as i32;
                            let step_ev = step10 as f32 / 10.0;
                            for i in 0..count {
                                if i == 0 && delay_ms > 0 {
                                    std::thread::sleep(std::time::Duration::from_millis(delay_ms as u64));
                                }
                                let off_steps = ((i as f32 - (count - 1) as f32 / 2.0) * step_ev * 3.0).round() as i32;
                                let tidx = (base + off_steps).clamp(0, ss_choices.len() as i32 - 1) as usize;
                                let arg = format!("/main/capturesettings/shutterspeed={}", ss_choices[tidx]);
                                let _ = run(&["--set-config", &arg], None);
                                last_ok = shoot_one(i, &mut files) && last_ok;
                            }
                            let arg = format!("/main/capturesettings/shutterspeed={ss_cur}");
                            let _ = run(&["--set-config", &arg], None);
                            bracket_done = true;
                        }
                    }
                }
                if !bracket_done {
                    for i in 0..burst.max(1) {
                        if delay_ms > 0 {
                            std::thread::sleep(std::time::Duration::from_millis((if i == 0 { delay_ms } else { delay_ms.min(3000) }) as u64));
                        }
                        last_ok = shoot_one(i, &mut files) && last_ok;
                    }
                }
                files.sort();
                if files.is_empty() {
                    if dest == importer::CaptureSaveTo::Card && last_ok {
                        note(nv_text::t("importer.saved_on_card"));
                    } else {
                        note_at(9004, "capture failed");
                    }
                }
                let _ = tx.send(Msg::GphotoFiles(files));
                wake();
            }
            Some(GpCmd::MovieStart(path)) => {
                // Record the camera's live-view stream: one long-running
                // `gphoto2 --capture-movie --stdout` process (its preview loop in-process, no
                // per-frame respawn), frames decoded here and written to an MP4 with the same
                // Media Foundation sink writer the UVC path uses. This records the preview the
                // body sends over USB — not the body's own movie mode (which needs the camera
                // switched to movie recording and cannot be stopped gracefully through
                // libgphoto2 today). While recording this worker does nothing else; the stop
                // flag is checked between frames.
                use std::io::Read;
                let was_live = live;
                let vf = run(&["--set-config", "/main/actions/viewfinder=1"], None).unwrap_or_default();
                if failed(&vf) {
                    let _ = tx.send(Msg::RecordingFailed(first_line(&vf)));
                    wake();
                } else {
                    // The child's stderr goes to a file (a full pipe could stall it); its first
                    // line explains a failure when no frames arrived.
                    let err_path = tmp.join("movie-stderr.txt");
                    let err_file = std::fs::File::create(&err_path).ok();
                    let mut cmd = {
                        let p = port.lock().ok().and_then(|g| g.clone());
                        let mut all: Vec<String> = Vec::new();
                        if let Some(p) = p {
                            all.push("--port".to_string());
                            all.push(p);
                        }
                        all.push("--capture-movie".to_string());
                        all.push("--stdout".to_string());
                        let refs: Vec<&str> = all.iter().map(|s| s.as_str()).collect();
                        App::gphoto2_cmd(&exe, &root, &refs, Some(&tmp))
                    };
                    cmd.stdout(std::process::Stdio::piped()).stderr(err_file.map(std::process::Stdio::from).unwrap_or(std::process::Stdio::null()));
                    match cmd.spawn() {
                        Err(e) => {
                            let _ = tx.send(Msg::RecordingFailed(e.to_string()));
                            wake();
                        }
                        Ok(mut child) => {
                            let mut stdout = child.stdout.take().expect("stdout piped");
                            use windows::Win32::Media::MediaFoundation::{MFShutdown, MFStartup};
                            unsafe {
                                let _ = MFStartup(0x0002_0070, 0);
                            }
                            let mut writer: Option<(windows::Win32::Media::MediaFoundation::IMFSinkWriter, u32)> = None;
                            let mut dims: (u32, u32) = (0, 0);
                            let mut frames: u64 = 0;
                            let mut started: Option<std::time::Instant> = None;
                            let mut last_pts: i64 = 0;
                            let mut write_err: Option<String> = None;
                            let mut read_err: Option<String> = None;
                            let mut buf: Vec<u8> = Vec::new();
                            let mut chunk = [0u8; 32 * 1024];
                            'rec: loop {
                                if rec_stop.load(Ordering::Relaxed) {
                                    break;
                                }
                                match stdout.read(&mut chunk) {
                                    Ok(0) => break,
                                    Ok(n) => buf.extend_from_slice(&chunk[..n]),
                                    Err(e) => {
                                        read_err = Some(e.to_string());
                                        break;
                                    }
                                }
                                if buf.len() > 16 * 1024 * 1024 {
                                    buf.clear();
                                }
                                let mut jpegs: Vec<Vec<u8>> = Vec::new();
                                drain_jpegs(&mut buf, &mut jpegs);
                                for jpg in &jpegs {
                                    let Some(img) = nv_codecs::decode_bytes_hint(jpg, "jpg").ok().map(|i| i.finish_for_cpu()) else { continue };
                                    last_frame = (img.width, img.height);
                                    let preview = nv_codecs::Image::new(img.width, img.height, img.rgba.clone());
                                    if tx.send(Msg::GphotoFrame(preview)).is_err() {
                                        break 'rec;
                                    }
                                    wake();
                                    if write_err.is_some() {
                                        continue;
                                    }
                                    if writer.is_none() {
                                        let rec_img = rec_even_frame(&img, 1280);
                                        match rec_start_writer(&path.display().to_string(), &rec_img) {
                                            Ok(w) => {
                                                dims = (rec_img.width, rec_img.height);
                                                writer = Some(w);
                                            }
                                            Err(e) => write_err = Some(e),
                                        }
                                    }
                                    if let Some((wtr, stream)) = &writer {
                                        let rec_img = rec_even_frame(&img, 1280);
                                        let now = std::time::Instant::now();
                                        let first = *started.get_or_insert(now);
                                        let pts = (now.duration_since(first).as_nanos() / 100) as i64;
                                        let dur = (pts - last_pts).max(1);
                                        last_pts = pts;
                                        if let Err(e) = rec_write_frame(wtr, *stream, &rec_img, pts, dur) {
                                            write_err = Some(e);
                                        }
                                        frames += 1;
                                    }
                                }
                                if rec_stop.load(Ordering::Relaxed) {
                                    break;
                                }
                            }
                            let _ = child.kill();
                            let _ = child.wait();
                            if let Some((wtr, _)) = writer.take() {
                                unsafe {
                                    let _ = wtr.Finalize();
                                }
                            }
                            unsafe {
                                let _ = MFShutdown();
                            }
                            if !was_live {
                                let _ = run(&["--set-config", "/main/actions/viewfinder=0"], None);
                            }
                            if let Some(e) = write_err {
                                let _ = tx.send(Msg::RecordingFailed(e));
                            } else if frames > 0 {
                                let _ = tx.send(Msg::RecordingDone(path.clone(), dims.0, dims.1));
                            } else {
                                let from_file = std::fs::read_to_string(&err_path).ok().and_then(|s| s.lines().find(|l| !l.trim().is_empty()).map(|l| l.trim().to_string())).filter(|s| !s.is_empty());
                                let msg = read_err.or(from_file).unwrap_or_else(|| nv_text::t("importer.movie_no_frames").to_string());
                                let _ = tx.send(Msg::RecordingFailed(msg));
                            }
                            wake();
                        }
                    }
                }
            }
            Some(GpCmd::SetConfig(k, v)) => {
                let arg = format!("{k}={v}");
                let out = run(&["--set-config", &arg], None).unwrap_or_default();
                if failed(&out) {
                    note_at(9004, &first_line(&out));
                }
                if let Some(out2) = run(&["--get-config", &k], None) {
                    let (cur, choices) = parse_gp_config(&out2);
                    let _ = tx.send(Msg::GphotoConfig { key: k, current: cur, choices });
                    wake();
                }
            }
            Some(GpCmd::GetConfig(k)) => {
                if let Some(out) = run(&["--get-config", &k], None) {
                    let (cur, choices) = parse_gp_config(&out);
                    let _ = tx.send(Msg::GphotoConfig { key: k, current: cur, choices });
                    wake();
                }
            }
            None => {}
        }
        if live {
            // gphoto2 saves a preview capture as thumb_<name>.
            let frame_tmp = tmp.join("thumb_frame.tmp.jpg");
            let _ = std::fs::remove_file(&frame_tmp);
            let _ = std::fs::remove_file(tmp.join("frame.tmp.jpg"));
            if run(&["--capture-preview", "--filename=frame.tmp.jpg"], Some(&tmp)).is_some() {
                if let Ok(img) = nv_codecs::decode_file_first_frame(&frame_tmp) {
                    last_frame = (img.width, img.height);
                    if tx.send(Msg::GphotoFrame(img)).is_ok() {
                        wake();
                    }
                }
            }
        }
    }
    let _ = std::fs::remove_dir_all(&tmp);
}
