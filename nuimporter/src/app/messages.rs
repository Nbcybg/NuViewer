//! Worker messages: what arrives from the camera, transfer, clipboard and preview threads, and what the window does with it.

use super::*;
use super::types::*;
use super::transfer::{now_stamp, time_only, transfer_log_path, write_text_atomic};

impl App {
    pub(super) fn poll(&mut self) {
        self.recover_device(); // the device-removed wait wakes us here
        if self.renderer.is_none() {
            match self.gpu_rx.try_recv() {
                Ok(Ok(gpu)) => match Renderer::from_device(gpu, self.hwnd, self.size.0, self.size.1) {
                    Ok(mut r) => {
                        // The driver's "device removed" event wakes the window, so a loss is noticed without a frame being drawn.
                        r.watch_loss(self.wake.clone());
                        self.renderer = Some(r);
                    }
                    Err(e) => eprintln!("NuImporter renderer failed: {e}"),
                },
                Ok(Err(e)) => eprintln!("NuImporter GPU init failed: {e}"),
                Err(_) => {}
            }
        }
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                Msg::Tick => self.tick(),
                Msg::ClipHistory(result) => {
                    self.clip_fetching = false;
                    let added = match result {
                        Ok(items) => self.merge_history(items),
                        // History refused (denied/disabled): the current clipboard item is
                        // still takeable, in RAM like the history items.
                        Err(_) => self.merge_current_clipboard(),
                    };
                    self.clip_history_done(added);
                }
                Msg::Cameras(list) => {
                    self.cam_ports = list.iter().map(|(_, p)| p.clone()).collect();
                    self.cam_names = list.into_iter().map(|(n, _)| n).collect();
                    self.cam_loading = false;
                    self.cam_loaded = true;
                    if self.cam_index >= self.cam_names.len() {
                        self.cam_index = 0;
                    }
                    self.apply_cam_port();
                }
                Msg::CamProps(values) => {
                    self.cam_values = values;
                    self.cam_props_loading = false;
                }
                Msg::Drives(list) => {
                    self.drives = list;
                    self.drives_loading = false;
                    self.drives_loaded = true;
                    // The saved source if it is back, else the drive worth copying first:
                    // the first readable one with pictures, else the first readable one.
                    self.drive_sel = self
                        .transfer_src_pref
                        .as_ref()
                        .and_then(|pref| self.drives.iter().position(|d| &d.root == pref))
                        .or_else(|| self.drives.iter().position(|d| d.readable && d.pics > 0))
                        .or_else(|| self.drives.iter().position(|d| d.readable));
                    // The source field follows the drive selection only while it shows a
                    // drive (or nothing) — a hand-picked folder inside a drive stays put.
                    let cur = self.src_ti.text();
                    let cur_is_drive_root = self.drives.iter().any(|d| d.root.display().to_string() == cur.trim());
                    if cur.trim().is_empty() || cur_is_drive_root {
                        self.sync_src_field_from_selection();
                    }
                }
                Msg::TransferPlanBuilt { gen, source, dests, files, initial, folders } => {
                    if gen == self.plan_gen {
                        self.plan_building = false;
                        let mut states = if initial.len() == dests.len() && initial.iter().all(|r| r.len() == files.len()) {
                            initial
                        } else {
                            vec![vec![CheckState::Pending; files.len()]; dests.len()]
                        };
                        let run_states = dests.iter().map(|d| if d.enabled { DestRunState::Idle } else { DestRunState::Idle }).collect();
                        let nd = dests.len();
                        let origin: Vec<Vec<u8>> = states
                            .iter()
                            .map(|row| {
                                row.iter()
                                    .map(|s| match s {
                                        CheckState::Done => 1,
                                        CheckState::Conflict => 2,
                                        _ => 0,
                                    })
                                    .collect()
                            })
                            .collect();
                        let skipped_at_start = origin.iter().flat_map(|r| r.iter()).filter(|o| **o == 1).count();
                        let file_times_init = vec![vec![None; files.len()]; nd];
                        let plan = TransferPlan {
                            source: source.clone(),
                            dests,
                            entries: files,
                            folders,
                            states: std::mem::take(&mut states),
                            origin,
                            skipped_at_start,
                            file_start: file_times_init.clone(),
                            file_finish: file_times_init,
                            current: vec![None; nd],
                            started_wall: None,
                            finished_wall: None,
                            dest_started_wall: vec![None; nd],
                            dest_finished_wall: vec![None; nd],
                            run_states,
                            created: now_stamp(),
                            dest_started: vec![None; nd],
                            dest_paused_total: vec![std::time::Duration::ZERO; nd],
                            dest_pause_since: vec![None; nd],
                            dest_finished: vec![None; nd],
                            started: None,
                            paused_total: std::time::Duration::ZERO,
                            pause_since: None,
                            finished: None,
                        };
                        let ready = {
                            let total: usize = (0..plan.dests.len()).map(|d| plan.dest_total(d)).sum();
                            let bytes: u64 = (0..plan.dests.len()).map(|d| plan.dest_bytes(d)).sum();
                            let conflicts: usize = plan.states.iter().flat_map(|r| r.iter()).filter(|s| **s == CheckState::Conflict).count();
                            (plan.entries.len(), total, format!("{:.1}", bytes as f64 / 1_000_000_000.0), conflicts)
                        };
                        self.plan = Some(plan);
                        self.checklist_scroll = 0.0;
                        // A fresh plan starts a fresh log; the old one was archived when its
                        // run completed (or the user exported it).
                        let _ = write_text_atomic(&transfer_log_path(), &format!("NuViewer card transfer log\n=== checklist built {} from {}\n", now_stamp(), source.display()));
                        self.write_checklist(true);
                        if ready.3 > 0 {
                            self.set_status(&nv_text::tf("transfer.plan_conflicts", &[&ready.0, &ready.1, &ready.2, &ready.3]));
                        } else {
                            self.set_status(&nv_text::tf("transfer.plan_ready", &[&ready.0, &ready.1, &ready.2]));
                        }
                    }
                }
                Msg::TransferCurrent { gen, dest, rel } => {
                    if gen == self.transfer_gen {
                        if let Some(p) = self.plan.as_mut() {
                            if let Some(c) = p.current.get_mut(dest) {
                                *c = if rel.is_empty() { None } else { Some(rel.clone()) };
                            }
                            if !rel.is_empty() {
                                if let Some(ei) = p.entries.iter().position(|e| e.rel == rel) {
                                    if dest < p.file_start.len() && ei < p.file_start[dest].len() && p.file_start[dest][ei].is_none() {
                                        p.file_start[dest][ei] = Some(time_only(&now_stamp()));
                                    }
                                }
                            }
                        }
                        invalidate(self.hwnd);
                    }
                }
                Msg::TransferProgress { gen, dest, done, failed, conflicts } => {
                    if gen == self.transfer_gen {
                        if let Some(p) = self.plan.as_mut() {
                            for rel in &done {
                                p.mark(dest, rel, CheckState::Done);
                                if let Some(ei) = p.entries.iter().position(|e| &e.rel == rel) {
                                    if dest < p.file_finish.len() && ei < p.file_finish[dest].len() && p.file_finish[dest][ei].is_none() {
                                        p.file_finish[dest][ei] = Some(time_only(&now_stamp()));
                                    }
                                }
                                if p.current.get(dest).and_then(|c| c.as_deref()) == Some(rel.as_str()) {
                                    if let Some(c) = p.current.get_mut(dest) {
                                        *c = None;
                                    }
                                }
                            }
                            for rel in &failed {
                                p.mark(dest, rel, CheckState::Failed);
                                if let Some(ei) = p.entries.iter().position(|e| &e.rel == rel) {
                                    if dest < p.file_finish.len() && ei < p.file_finish[dest].len() && p.file_finish[dest][ei].is_none() {
                                        p.file_finish[dest][ei] = Some(time_only(&now_stamp()));
                                    }
                                }
                            }
                            for rel in &conflicts {
                                p.mark(dest, rel, CheckState::Conflict);
                            }
                        }
                        self.write_checklist(false);
                    }
                }
                Msg::TransferDestState { gen, dest, state } => {
                    if gen == self.transfer_gen {
                        let now = std::time::Instant::now();
                        if let Some(p) = self.plan.as_mut() {
                            if let Some(s) = p.run_states.get_mut(dest) {
                                *s = state;
                            }
                            if dest < p.dest_started.len() {
                                match state {
                                    DestRunState::Running => {
                                        if p.dest_started[dest].is_none() {
                                            p.dest_started[dest] = Some(now);
                                            if dest < p.dest_started_wall.len() && p.dest_started_wall[dest].is_none() {
                                                p.dest_started_wall[dest] = Some(now_stamp());
                                            }
                                        }
                                        if let Some(since) = p.dest_pause_since[dest].take() {
                                            p.dest_paused_total[dest] += now.saturating_duration_since(since);
                                        }
                                        p.dest_finished[dest] = None;
                                    }
                                    DestRunState::Paused => {
                                        if p.dest_pause_since[dest].is_none() {
                                            p.dest_pause_since[dest] = Some(now);
                                        }
                                    }
                                    DestRunState::Done | DestRunState::Failed | DestRunState::Cancelled => {
                                        p.dest_finished[dest] = Some(now);
                                        if dest < p.dest_finished_wall.len() {
                                            p.dest_finished_wall[dest] = Some(now_stamp());
                                        }
                                        if let Some(since) = p.dest_pause_since[dest].take() {
                                            p.dest_paused_total[dest] += now.saturating_duration_since(since);
                                        }
                                    }
                                    DestRunState::Idle => {}
                                }
                            }
                        }
                        self.write_checklist(true);
                    }
                }
                Msg::TransferTick { gen } => {
                    if gen == self.transfer_gen && self.transfer_running {
                        invalidate(self.hwnd);
                    }
                }
                Msg::TransferDone { gen, cancelled } => {
                    if gen == self.transfer_gen {
                        self.transfer_running = false;
                        self.transfer_shared = None;
                        if let Some(p) = self.plan.as_mut() {
                            if let Some(since) = p.pause_since.take() {
                                p.paused_total += std::time::Instant::now().saturating_duration_since(since);
                            }
                            p.finished = Some(std::time::Instant::now());
                            p.finished_wall = Some(now_stamp());
                        }
                        self.write_checklist(true);
                        let (complete, done_n, dest_n, failed_c, conflict_c) = match &self.plan {
                            Some(p) => (
                                p.is_complete(),
                                p.total_done(),
                                p.dests.iter().filter(|d| d.enabled).count(),
                                p.states.iter().flat_map(|r| r.iter()).filter(|s| **s == CheckState::Failed).count(),
                                p.states.iter().flat_map(|r| r.iter()).filter(|s| **s == CheckState::Conflict).count(),
                            ),
                            None => (false, 0, 0, 0, 0),
                        };
                        if complete {
                            self.archive_history();
                            self.status_top = nv_text::t("importer.ready_short").to_string();
                            self.set_status(&nv_text::tf("transfer.done_all", &[&done_n, &dest_n]));
                        } else if cancelled {
                            self.status_top = nv_text::t("importer.ready_short").to_string();
                            if let Some(p) = self.plan.as_mut() {
                                for s in p.run_states.iter_mut().filter(|s| **s == DestRunState::Running) {
                                    *s = DestRunState::Cancelled;
                                }
                            }
                            self.set_status(nv_text::t("transfer.cancelled_run"));
                        } else if failed_c > 0 || conflict_c > 0 {
                            // Not archived: the checklist stays current so Resume (or turning
                            // on Overwrite for the conflicts) picks up exactly here.
                            self.status_top = nv_text::t("transfer.state_failed").to_string();
                            self.set_status(&nv_text::tf("transfer.failed_summary", &[&failed_c, &conflict_c]));
                        }
                    }
                }
                Msg::UvcDevices(names) => {
                    self.uvc_devices = names;
                    self.uvc_loading = false;
                    self.uvc_enumerated = true;
                    if self.active_tab == SrcTab::Camera {
                        self.start_uvc_stream();
                    }
                }
                Msg::UvcFrame(img) => {
                    if self.uvc_active && self.present_live_frame(img) {
                        self.uvc_ready = true;
                    }
                }
                Msg::GphotoFrame(img) => {
                    if self.gp_live_req && self.present_live_frame(img) {
                        self.gp_ready = true;
                    }
                }
                Msg::GphotoFiles(files) => {
                    let mut parents: Vec<PathBuf> = Vec::new();
                    let items: Vec<Incoming> = files
                        .iter()
                        .filter_map(|p| {
                            if let Some(par) = p.parent() {
                                if !parents.contains(&par.to_path_buf()) {
                                    parents.push(par.to_path_buf());
                                }
                            }
                            std::fs::read(p).ok().map(|b| Incoming::File(p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "camera.jpg".into()), b))
                        })
                        .collect();
                    for par in parents {
                        let _ = std::fs::remove_dir_all(par);
                    }
                    if !items.is_empty() {
                        self.deliver(Source::Camera, items);
                    }
                }
                Msg::GphotoConfig { key, current, choices } => {
                    self.cam_cfg.insert(key, (current, choices));
                    invalidate(self.hwnd);
                }
                Msg::GpNote(s) => {
                    if !s.trim().is_empty() {
                        self.set_status(&s);
                    }
                }
                Msg::UvcStopped => {
                    self.uvc_active = false;
                    self.uvc_ready = false;
                    self.uvc_stop = None;
                    self.live_hist = None;
                    if !self.rec_is_gp {
                        self.recording = false;
                    }
                }
                Msg::RecordingDone(path, w, h) => {
                    self.recording = false;
                    self.rec_is_gp = false;
                    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    self.push_session(Source::Camera, nv_text::tf("importer.log_saved", &[&name]), w, h, Some(path.clone()), Thumb::Path(path));
                    self.set_status(&nv_text::tf("importer.video_saved", &[&name]));
                }
                Msg::RecordingFailed(e) => {
                    self.recording = false;
                    self.rec_is_gp = false;
                    let s = nv_text::tf("importer.video_failed", &[&e]);
                    self.fail(9008, &s);
                }
                Msg::Preview { gen, idx, dims, image } => {
                    if gen == self.preview_gen && self.selected == Some(idx) {
                        if matches!(self.preview_loading, Some((g, i)) if g == gen && i == idx) {
                            self.preview_loading = None;
                        }
                        match (dims, image) {
                            (Some((w, h)), Some(image)) => {
                                if let Some(it) = self.session.get_mut(idx) {
                                    if it.width == 0 {
                                        it.width = w;
                                        it.height = h;
                                    }
                                }
                                self.preview_ready = Some((idx, image));
                            }
                            _ => self.preview_failed = Some(idx),
                        }
                    }
                }
            }
        }
        invalidate(self.hwnd);
    }
}
