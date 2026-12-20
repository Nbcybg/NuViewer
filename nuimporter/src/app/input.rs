//! Window events in: keys, mouse, wheel and drops; the press handler and the key commands.

use super::*;
use super::types::*;
use super::sources::{incoming_from_paths, open_in_editor, open_in_viewer};
use super::transfer::transfers_dir;

impl App {
    /// Run one bound key command (see `nv_core::keys::ImporterAction`): the one place the
    /// importer's keys turn into commands, so a remap in Settings needs no code change here.
    /// Only reached while no text field is focused and the help page is closed; the camera-only
    /// commands do nothing off the Camera tab.
    pub(super) fn run_importer(&mut self, a: nv_core::keys::ImporterAction) {
        use nv_core::keys::ImporterAction as Ia;
        let cam = self.active_tab == SrcTab::Camera;
        match a {
            Ia::TabScreen => self.select_tab(SrcTab::Screen),
            Ia::TabClipboard => self.select_tab(SrcTab::Clipboard),
            Ia::TabFiles => self.select_tab(SrcTab::File),
            Ia::TabDrive => self.select_tab(SrcTab::Drive),
            Ia::TabCamera => self.select_tab(SrcTab::Camera),
            Ia::Help => {
                self.show_help = !self.show_help;
                invalidate(self.hwnd);
            }
            Ia::ShotRegion => self.screenshot(true),
            Ia::ShotFull => self.screenshot(false),
            Ia::ImportFile => self.from_file(),
            Ia::ImportClipboard => self.from_clipboard(),
            Ia::EditSelected => match self.selected_saved_path() {
                Some(p) => open_in_editor(&p, None),
                None => self.set_status(nv_text::t("importer.no_file")),
            },
            Ia::PrimaryEnter => {
                if self.active_tab == SrcTab::Drive {
                    if self.plan.is_none() {
                        self.build_transfer_plan();
                    } else {
                        self.start_transfer();
                    }
                } else if let Some(p) = self.selected_saved_path() {
                    open_in_viewer(&p);
                } else if cam {
                    self.press_shutter();
                } else if self.selected.is_some() {
                    self.set_status(nv_text::t("importer.no_file"));
                }
            }
            Ia::ToggleLeftPanel => {
                self.left_collapsed = !self.left_collapsed;
                invalidate(self.hwnd);
            }
            Ia::ToggleRightPanel => {
                self.right_collapsed = !self.right_collapsed;
                invalidate(self.hwnd);
            }
            Ia::ZoomIn => self.zoom_step(1.25, None),
            Ia::ZoomOut => self.zoom_step(0.8, None),
            Ia::ZoomFit => {
                self.reset_zoom();
                invalidate(self.hwnd);
            }
            Ia::Prev | Ia::Next | Ia::First | Ia::Last => {
                if let Some(sel) = self.selected {
                    self.strip_scroll = self.layout().film_scroll;
                    match a {
                        Ia::Prev if sel > 0 => self.pin_to(sel - 1),
                        Ia::Next if sel + 1 < self.session.len() => self.pin_to(sel + 1),
                        Ia::First => self.pin_to(0),
                        Ia::Last => {
                            if cam {
                                self.back_to_live();
                            } else if !self.session.is_empty() {
                                let last = self.session.len() - 1;
                                self.pin_to(last);
                            }
                        }
                        _ => {}
                    }
                }
            }
            Ia::Shutter if cam => self.press_shutter(),
            Ia::RecordVideo if cam => self.toggle_video(),
            Ia::LiveToggle if cam => self.vc_press(0),
            Ia::CentreAf if cam => {
                self.gp_send(GpCmd::AutoFocus);
            }
            Ia::FocusNearSmall if cam => self.vc_press(6),
            Ia::FocusFarSmall if cam => self.vc_press(8),
            Ia::FocusNearBig if cam => self.vc_press(5),
            Ia::FocusFarBig if cam => self.vc_press(9),
            Ia::OverlayCycle if cam => self.vc_press(10),
            Ia::GuideCycle => {
                self.guide = self.guide.next();
                invalidate(self.hwnd);
            }
            Ia::GuideFlipH => {
                self.guide_flip_h = !self.guide_flip_h;
                invalidate(self.hwnd);
            }
            Ia::GuideFlipV => {
                self.guide_flip_v = !self.guide_flip_v;
                invalidate(self.hwnd);
            }
            _ => {}
        }
    }
}

impl App {
    /// Switch the source tab (session-only, never persisted). Entering the Camera tab starts the WIA
    /// enumeration (once, or again while nothing was found), re-reads nothing else, and is always LIVE:
    /// the preview follows the watched folder's newest frame. Entering another tab follows the newest
    /// arrival again. The Camera tab then stays put: delivering a picture never switches it back.
    pub(super) fn select_tab(&mut self, tab: SrcTab) {
        if self.active_tab == tab {
            if tab == SrcTab::Camera {
                self.ensure_cameras();
                self.ensure_cam_props();
                self.ensure_uvc();
                self.back_to_live();
            }
            return;
        }
        self.commit_field(true);
        self.active_tab = tab;
        if tab != SrcTab::Camera {
            self.stop_gp_recording();
            self.stop_uvc_stream();
        }
        self.preview_pin = None;
        self.follow_strip = true;
        let target = self.live_index();
        self.apply_selection(target);
        match tab {
            SrcTab::Clipboard => self.refresh_clip_status(true),
            SrcTab::Drive => self.ensure_drives(false),
            SrcTab::Camera => {
                self.ensure_cameras();
                self.ensure_cam_props();
                self.ensure_uvc();
                self.start_uvc_stream();
                self.refresh_cam_cfg();
            }
            _ => {}
        }
        invalidate(self.hwnd);
    }
}

impl App {
    pub(super) fn close_now(&mut self) {
        self.commit_field(false);
        self.persist();
        self.cancel_transfer();
        self.stop_watch();
        self.stop_gp_recording();
        self.stop_uvc_stream();
        if let Some(tx) = &self.gp_tx {
            let _ = tx.send(GpCmd::Live(false));
            let _ = tx.send(GpCmd::Quit);
        }
        nv_win::quit();
    }
}

impl App {
    // ---------------------------------------------------------------------------------------------- events

    pub fn handle(&mut self, ev: Event) {
        match ev {
            Event::Resize { width, height } => {
                self.size = (width, height);
                if let Some(r) = &mut self.renderer {
                    let _ = r.resize(width, height);
                }
                self.recover_device(); // the resize may have found the device gone
                self.draw();
            }
            Event::Paint => {
                self.draw();
                if let Some(region) = self.pending_shot.take() {
                    // Asked for at start (`--shot`): the first frame is up, so the screen can be taken at once.
                    self.screenshot(region);
                }
                if let Some(action) = self.pending_action.take() {
                    // The tab the action belongs to comes up with it (watch in particular must land on
                    // the Camera tab and start watching, as the e2e tether scenario drives it).
                    match action {
                        TestAction::Clipboard => {
                            self.select_tab(SrcTab::Clipboard);
                            self.from_clipboard();
                        }
                        TestAction::ClipboardSave => {
                            self.select_tab(SrcTab::Clipboard);
                            self.pending_clip_bulk = true;
                            self.from_clipboard();
                        }
                        TestAction::File => {
                            self.select_tab(SrcTab::File);
                            self.from_file();
                        }
                        TestAction::Watch => {
                            self.select_tab(SrcTab::Camera);
                            self.toggle_watch();
                        }
                        TestAction::Drive => {
                            self.select_tab(SrcTab::Drive);
                        }
                    }
                }
            }
            Event::User => self.poll(),
            Event::Dpi(d) => {
                self.dpi = d;
                invalidate(self.hwnd);
            }
            Event::Timer(id) if id == TIMER_LOST => self.recover_device(),
            Event::Timer(id) if id == TIMER_TIP => self.tip_tick(),
            Event::Timer(id) if id == TIMER_AF_SPOT => {
                // Repaint while the AF spot marker shows, so it clears itself when its time is up.
                if self.af_spot.is_none() {
                    nv_win::kill_timer(self.hwnd, TIMER_AF_SPOT);
                } else {
                    if self.af_spot.is_some_and(|(_, _, t)| t.elapsed().as_secs() >= AF_SPOT_SECS) {
                        self.af_spot = None;
                    }
                    invalidate(self.hwnd);
                }
            }
            // Test hook (only reachable through WM_NV_INJECT_KEY; no real key has this code): the graphics device is
            // lost as if the driver had restarted, so the recovery can be run.
            Event::Key(0xFF20) => {
                if let Some(r) = self.renderer.as_mut() {
                    r.simulate_loss();
                }
                self.recover_device();
            }
            Event::Key(vk) => {
                self.tip_hide();
                let m = nv_win::modifiers();
                let action = self.keys.lookup(vk, m.ctrl, m.shift, m.alt);
                if action == Some(nv_core::keys::ImporterAction::Help) {
                    // The keys page, from anywhere (also while a field is focused).
                    self.show_help = !self.show_help;
                    invalidate(self.hwnd);
                } else if self.show_help {
                    // Any other key puts the help page away (and is not also acted on).
                    self.show_help = false;
                    invalidate(self.hwnd);
                } else if self.focus.is_some() {
                    self.field_key(vk);
                } else if vk == 0x1B {
                    self.close_now();
                } else if let Some(a) = action {
                    self.run_importer(a);
                } else if vk == 0x2E {
                    // Delete: remove the selected history item from the strip (freeing its
                    // RAM). Only RAM-held items: a saved file is never deleted by this key.
                    if let Some(idx) = self.selected.filter(|&i| self.session.get(i).is_some_and(is_ram_item)) {
                        self.remove_session_item(idx);
                    }
                }
            }
            Event::Char(c) => {
                if self.focus.is_some() {
                    self.tip_hide();
                    self.field_ti_mut().insert(c);
                    invalidate(self.hwnd);
                }
            }
            Event::MouseDown { x, y, .. } => self.press(x, y),
            Event::MouseMove { x, y, left_down } => {
                if left_down {
                    if let Some((di, sy, _)) = self.dest_drag {
                        self.dest_drag = Some((di, sy, y as f32));
                        invalidate(self.hwnd);
                        return;
                    }
                }
                if left_down && self.field_drag {
                    if let Some(field) = self.focus {
                        let idx = self.index_at(field, x);
                        self.field_ti_mut().click_at(idx, true);
                        invalidate(self.hwnd);
                    }
                    return;
                }
                if left_down {
                    if let Some((lx, ly)) = self.pan_drag {
                        let l = self.layout();
                        if self.live_active() {
                            // Dragging in live view pans the digital-zoom window.
                            let pw = (l.preview[2] - l.preview[0]).max(1.0);
                            let ph = (l.preview[3] - l.preview[1]).max(1.0);
                            self.live_pan.0 = (self.live_pan.0 + (x as f32 - lx) / pw).clamp(-0.45, 0.45);
                            self.live_pan.1 = (self.live_pan.1 + (y as f32 - ly) / ph).clamp(-0.45, 0.45);
                            self.pan_drag = Some((x as f32, y as f32));
                            invalidate(self.hwnd);
                            return;
                        }
                        if let Some((disp, fit)) = self.preview_disp(&l) {
                            let s = self.zoom_pct.map(|p| p / 100.0).unwrap_or(fit);
                            self.pan.0 += x as f32 - lx;
                            self.pan.1 += y as f32 - ly;
                            self.clamp_pan(&l, disp, s);
                        }
                        self.pan_drag = Some((x as f32, y as f32));
                        invalidate(self.hwnd);
                        return;
                    }
                }
                self.last_mouse = (x, y);
                if !self.show_help {
                    self.tip_move(x, y);
                }
                let hot = self.hit_at(x, y);
                if hot != self.hot {
                    self.hot = hot;
                    invalidate(self.hwnd);
                }
            }
            Event::MouseUp => {
                self.field_drag = false;
                self.pan_drag = None;
                // Dropping a dragged destination card: its new place is where its centre
                // landed among the cards (one card height + gap per step).
                if let Some((di, sy, cy)) = self.dest_drag.take() {
                    if !self.transfer_running && di < self.dests.len() {
                        let l = self.layout();
                        if l.dest_cards.len() > 1 {
                            let step = l.dest_cards[1].card[1] - l.dest_cards[0].card[1];
                            if step > 1.0 {
                                let delta = ((cy - sy) / step).round() as i32;
                                let target = (di as i32 + delta).clamp(0, self.dests.len() as i32 - 1) as usize;
                                if target != di {
                                    let d = self.dests.remove(di);
                                    self.dests.insert(target, d);
                                    self.invalidate_plan();
                                    self.save_transfer_cfg();
                                }
                            }
                        }
                    }
                    invalidate(self.hwnd);
                }
            }
            Event::Wheel { delta, x, y, .. } => {
                self.tip_hide();
                let l = self.layout();
                if self.active_tab == SrcTab::Drive && gfx::contains(l.checklist_rect, x as f32, y as f32) {
                    // The checklist scrolls instead of the picture zooming (no preview here).
                    let step = 96.0 * self.dpi * (delta as f32 / 120.0);
                    self.checklist_scroll = (self.checklist_scroll - step).clamp(0.0, l.checklist_max_scroll);
                    invalidate(self.hwnd);
                } else if self.live_active() && gfx::contains(l.preview, x as f32, y as f32) {
                    // Live view: wheel is the digital zoom of the incoming frame.
                    let factor = 1.15f32.powf(delta as f32 / 120.0);
                    self.live_zoom = (self.live_zoom * factor).clamp(1.0, 5.0);
                    invalidate(self.hwnd);
                } else if gfx::contains(l.preview, x as f32, y as f32) && self.preview_uploaded.is_some() && self.preview_uploaded == self.selected {
                    // Zoom around the pointer.
                    let factor = 1.12f32.powf(delta as f32 / 120.0);
                    self.zoom_step(factor, Some((x as f32, y as f32)));
                } else if self.active_tab == SrcTab::Camera && gfx::contains(l.right, x as f32, y as f32) {
                    let step = 96.0 * self.dpi * (delta as f32 / 120.0);
                    self.right_scroll = (self.right_scroll - step).clamp(0.0, l.right_max_scroll);
                    invalidate(self.hwnd);
                } else if gfx::contains(l.film_strip, x as f32, y as f32) {
                    self.follow_strip = false;
                    let step = 96.0 * self.dpi * (delta as f32 / 120.0);
                    self.strip_scroll = (l.film_scroll - step).clamp(0.0, l.film_max_scroll);
                    invalidate(self.hwnd);
                }
            }
            Event::Drop { paths, x, y } => {
                // Diagnostic for the drop tests (NUIMPORTER_DROP_DEBUG=1): one line per drop.
                if std::env::var_os("NUIMPORTER_DROP_DEBUG").is_some() {
                    use std::io::Write;
                    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(std::env::temp_dir().join("nv-drop-debug.log")) {
                        let _ = writeln!(f, "drop tab={:?} x={x} y={y} paths={paths:?}", self.active_tab);
                    }
                }
                // Files/folders dragged from Explorer (or another program; the shared window
                // code registers the OLE drop target). In the SD / External tab the drop
                // *zone* decides: the source field / drive list sets the source, a
                // destination card sets that destination, anywhere else a dropped folder
                // becomes a new destination (a file sets the source to its folder).
                if !paths.is_empty() {
                    let dragged: Vec<PathBuf> = paths.iter().map(PathBuf::from).collect();
                    let folder_of = |p: &PathBuf| -> Option<PathBuf> {
                        if p.is_dir() {
                            Some(p.to_path_buf())
                        } else {
                            p.parent().map(|x| x.to_path_buf())
                        }
                    };
                    if self.active_tab == SrcTab::Drive {
                        if !self.transfer_running {
                            let l = self.layout();
                            let (fx, fy) = (x as f32, y as f32);
                            let in_source_zone = gfx::contains(l.src_field, fx, fy)
                                || gfx::contains(l.drive_list, fx, fy)
                                || (gfx::contains(l.left, fx, fy) && fy < l.btn_drive_add_dest[1]);
                            let dest_idx = l.dest_cards.iter().position(|c| gfx::contains(c.card, fx, fy));
                            if in_source_zone {
                                if let Some(f) = dragged.first().and_then(folder_of) {
                                    self.set_source_path(f);
                                }
                            } else if let Some(di) = dest_idx {
                                if let Some(f) = dragged.first().and_then(folder_of) {
                                    if let Some(d) = self.dests.get_mut(di) {
                                        d.path_ti = TextInput::new(&f.display().to_string());
                                    }
                                    self.invalidate_plan();
                                    self.save_transfer_cfg();
                                }
                            } else {
                                let mut added = false;
                                for p in &dragged {
                                    if p.is_dir() && self.dests.len() < 4 {
                                        self.dests.push(DestCfg::new(&p.display().to_string()));
                                        added = true;
                                    }
                                }
                                if added {
                                    self.invalidate_plan();
                                    self.save_transfer_cfg();
                                } else if let Some(f) = dragged.first().and_then(folder_of) {
                                    self.set_source_path(f);
                                }
                            }
                            invalidate(self.hwnd);
                        }
                    } else if self.active_tab == SrcTab::Clipboard {
                        // On the Clipboard tab a drop (from Explorer, a browser — the drop
                        // target already landed virtual files and bare pictures as real files
                        // in its incoming batch — or anywhere else) stages into the temp
                        // session like a paste, instead of delivering straight away.
                        let mut files: Vec<PathBuf> = Vec::new();
                        for p in &dragged {
                            if p.is_dir() {
                                let mut inside: Vec<PathBuf> = std::fs::read_dir(p).map(|rd| rd.flatten().map(|e| e.path()).filter(|f| f.is_file() && f.extension().is_some_and(|e| nv_codecs::is_supported_ext(&e.to_string_lossy()) && !nv_codecs::is_code_ext(&e.to_string_lossy()))).collect()).unwrap_or_default();
                                inside.sort();
                                files.extend(inside);
                            } else if importer::is_container(p) {
                                match importer::pictures_in(p, 500, &Settings::load().more.seven_zip) {
                                    Ok(v) => {
                                        for piece in v {
                                            self.add_ram_bytes(&piece.name, piece.bytes, 0);
                                        }
                                    }
                                    Err(e) => {
                                        let code = nv_codecs::errors::classify(&e, "");
                                        let s = nv_text::tf("importer.read_failed", &[&e]);
                                        self.fail(code, &s)
                                    }
                                }
                            } else if p.is_file() {
                                files.push(p.clone());
                            }
                        }
                        if !files.is_empty() {
                            self.add_ram_paths(&files);
                        }
                    } else {
                        // Picture tabs: dropped folders import like From a folder, dropped
                        // containers like From a file, dropped pictures like folder files.
                        let mut files: Vec<PathBuf> = Vec::new();
                        for p in &dragged {
                            if p.is_dir() {
                                self.import_folder_path(p, Source::Folder);
                            } else if importer::is_container(p) {
                                match importer::pictures_in(p, 500, &Settings::load().more.seven_zip) {
                                    Ok(v) if !v.is_empty() => {
                                        let items: Vec<Incoming> = v.into_iter().map(|piece| Incoming::File(piece.name, piece.bytes)).collect();
                                        self.deliver(Source::Archive, items);
                                    }
                                    Ok(_) => self.set_status(nv_text::t("importer.no_pictures")),
                                    Err(e) => {
                                        let code = nv_codecs::errors::classify(&e, "");
                                        let s = nv_text::tf("importer.read_failed", &[&e]);
                                        self.fail(code, &s)
                                    }
                                }
                            } else if p.is_file() {
                                files.push(p.clone());
                            }
                        }
                        if !files.is_empty() {
                            let items = incoming_from_paths(&files);
                            self.deliver(Source::Folder, items);
                        }
                    }
                }
            }
            Event::RightClick { x, y } => {
                let l = self.layout();
                if self.live_active() && gfx::contains(l.preview, x as f32, y as f32) {
                    // Right click in live view picks the autofocus spot: the click is mapped
                    // through the fitted image, the view transforms and the digital zoom back
                    // to camera-frame fractions (see `af_click`), marked on the picture, and
                    // sent to the worker — which sets the body's AF point when it has one.
                    if self.is_uvc_live() && !self.gp_ready {
                        // A webcam has no AF-point path here (its manual focus, when it has one,
                        // is the Focus card): say so instead of asking a gphoto2 worker that has
                        // no such camera.
                        let s = nv_text::t("importer.focus_none").to_string();
                        self.fail(9006, &s);
                    } else if let Some((disp, cam)) = self.af_click(x, y, &l) {
                        self.af_spot = Some((disp.0, disp.1, std::time::Instant::now()));
                        nv_win::set_timer(self.hwnd, TIMER_AF_SPOT, 300);
                        self.gp_send(GpCmd::SpotAf(cam.0, cam.1));
                        invalidate(self.hwnd);
                    } else {
                        // Outside the fitted picture (letterbox): the picture menu, as before.
                        self.context_menu(x, y);
                    }
                } else {
                    self.context_menu(x, y);
                }
            }
            Event::DoubleClick { x, y, .. } => {
                // A double click in the film strip opens that picture in NuViewer (straight spawn, when
                // it was saved as a file; without one it says so); in a text field it selects the word.
                match self.hit_at(x, y) {
                    Some(Hit::Film(idx)) => {
                        self.strip_scroll = self.layout().film_scroll;
                        if self.selected != Some(idx) {
                            self.pin_to(idx);
                        }
                        if let Some(p) = self.session.get(idx).and_then(|it| it.saved_path.clone()).filter(|p| p.is_file()) {
                            open_in_viewer(&p);
                        } else {
                            self.set_status(nv_text::t("importer.no_file"));
                        }
                    }
                    _ => {
                        // Double-click in the middle of the picture toggles fit <-> 100% (not on the
                        // LIVE badge or the floating shutter), around the clicked point.
                        let l = self.layout();
                        let on_badge = gfx::contains(l.live_badge, x as f32, y as f32) || gfx::contains(l.float_shutter, x as f32, y as f32);
                        if self.live_active() && gfx::contains(l.preview, x as f32, y as f32) && !on_badge {
                            // Double click in live view toggles the camera info bar.
                            self.show_cam_info = !self.show_cam_info;
                            if self.show_cam_info {
                                self.refresh_cam_cfg();
                            }
                            invalidate(self.hwnd);
                        } else if gfx::contains(l.preview, x as f32, y as f32) && !on_badge && self.preview_uploaded == self.selected && self.selected.is_some() {
                            if self.zoom_pct.is_some_and(|p| (p - 100.0).abs() < 0.6) {
                                self.reset_zoom();
                                invalidate(self.hwnd);
                            } else {
                                self.set_zoom_pct(100.0, Some((x as f32, y as f32)));
                            }
                        } else {
                            self.double_click_field(x, y);
                        }
                    }
                }
            }
            Event::Open { path, .. } => {
                nv_win::instance::bring_to_front(self.hwnd);
                if let Some(p) = path {
                    if let Some(rest) = p.strip_prefix(SHOT_FORWARD_PREFIX) {
                        let (mode, into) = rest.split_once('\n').unwrap_or((rest, ""));
                        if !into.is_empty() && Path::new(into).is_dir() {
                            self.start_dir = PathBuf::from(into);
                        }
                        self.screenshot(mode == "region");
                    } else if Path::new(&p).is_dir() {
                        self.start_dir = PathBuf::from(&p);
                    }
                }
            }
            Event::Close => {
                self.commit_field(false);
                self.persist();
                self.stop_watch();
                self.stop_gp_recording();
                self.stop_uvc_stream();
            }
            _ => {}
        }
    }
}

impl App {
    // ---------------------------------------------------------------------------------------------- presses

    pub(super) fn press(&mut self, x: i32, y: i32) {
        self.tip_hide();
        if self.show_help {
            // A click puts the help page away (and does nothing else).
            self.show_help = false;
            invalidate(self.hwnd);
            return;
        }
        if let Some(field) = self.hit_field(x, y) {
            self.focus_field_at(field, x, y);
            return;
        }
        self.commit_field(false);
        match self.hit_at(x, y) {
            Some(Hit::Back) => {
                self.persist();
                self.cancel_transfer();
                self.stop_watch();
                self.stop_uvc_stream();
                self.go_back();
                nv_win::quit();
            }
            Some(Hit::Close) => self.close_now(),
            Some(Hit::Tab(i)) => {
                let tab = match i {
                    0 => SrcTab::Screen,
                    1 => SrcTab::Clipboard,
                    2 => SrcTab::File,
                    3 => SrcTab::Drive,
                    _ => SrcTab::Camera,
                };
                self.select_tab(tab);
            }
            Some(Hit::ShotRegion) => self.screenshot(true),
            Some(Hit::ShotFull) => self.screenshot(false),
            Some(Hit::ClipBtn) => self.from_clipboard(),
            Some(Hit::StageSave) => self.bulk_save_staged(false),
            Some(Hit::StageSaveClear) => self.bulk_save_staged(true),
            Some(Hit::StageNameMode) => {
                self.stage_name_original = !self.stage_name_original;
                invalidate(self.hwnd);
            }
            Some(Hit::StageClear) => self.clear_staged(),
            Some(Hit::FileBtn) => self.from_file(),
            Some(Hit::FolderBtn) => self.from_folder(),
            Some(Hit::ScannerBtn) => self.scan(false),
            Some(Hit::DriveRow(i)) => {
                if !self.transfer_running && self.drive_sel != Some(i) {
                    self.drive_sel = Some(i);
                    if let Some(d) = self.drives.get(i) {
                        let root = d.root.clone();
                        self.set_source_path(root);
                    }
                }
                invalidate(self.hwnd);
            }
            Some(Hit::DriveRefresh) => self.ensure_drives(true),
            Some(Hit::SrcBrowse) => {
                if !self.transfer_running {
                    let current = self.src_ti.text();
                    let start = if Path::new(current.trim()).is_dir() {
                        Some(PathBuf::from(current.trim()))
                    } else {
                        self.selected_drive().map(|d| d.root)
                    };
                    if let Some(p) = nv_win::shell::pick_folder(self.hwnd, nv_text::t("transfer.src_folder_pick"), start.as_deref()) {
                        self.set_source_path(p);
                    }
                }
                invalidate(self.hwnd);
            }
            Some(Hit::DriveAddDest) => {
                if !self.transfer_running && self.dests.len() < 4 {
                    self.dests.push(DestCfg::new(""));
                    self.invalidate_plan();
                    self.save_transfer_cfg();
                }
                invalidate(self.hwnd);
            }
            Some(Hit::DriveOrderCycle) => {
                if !self.transfer_running {
                    self.transfer_order = match self.transfer_order {
                        importer::TransferOrder::Card => importer::TransferOrder::Name,
                        importer::TransferOrder::Name => importer::TransferOrder::Size,
                        importer::TransferOrder::Size => importer::TransferOrder::Type,
                        importer::TransferOrder::Type => importer::TransferOrder::Card,
                    };
                    self.invalidate_plan();
                    self.save_transfer_cfg();
                }
                invalidate(self.hwnd);
            }
            Some(Hit::DriveModeCycle) => {
                if !self.transfer_running {
                    self.transfer_mode = self.transfer_mode.next();
                    self.save_transfer_cfg();
                }
                invalidate(self.hwnd);
            }
            Some(Hit::DriveBuild) => self.build_transfer_plan(),
            Some(Hit::DriveStart) => self.start_transfer(),
            Some(Hit::DrivePause) => {
                if self.transfer_running {
                    self.toggle_pause_transfer();
                }
            }
            Some(Hit::DriveCancel) => {
                if self.transfer_running {
                    self.cancel_transfer();
                }
            }
            Some(Hit::DriveExport) => self.export_transfer(),
            Some(Hit::ChecklistFilter) => {
                self.checklist_filter = (self.checklist_filter + 1) % 5;
                self.checklist_scroll = 0.0;
                invalidate(self.hwnd);
            }
            Some(Hit::DriveOverwrite) => {
                // Applies from the next Start (a running worker keeps the snapshot it took);
                // conflicts already flagged stay flagged until then.
                self.overwrite = !self.overwrite;
                self.save_transfer_cfg();
                invalidate(self.hwnd);
            }
            Some(Hit::DriveOpenLogs) => {
                let _ = std::fs::create_dir_all(transfers_dir());
                nv_win::shell::reveal_in_explorer(&transfers_dir());
            }
            Some(Hit::DestDrag(i)) => {
                if !self.transfer_running {
                    self.dest_drag = Some((i, y as f32, y as f32));
                }
                invalidate(self.hwnd);
            }
            Some(Hit::DestExplorer(i)) => {
                if let Some(d) = self.dests.get(i) {
                    let root = d.root();
                    if root.is_dir() {
                        nv_win::shell::reveal_in_explorer(&root);
                    }
                }
            }
            Some(Hit::DestBrowse(i)) => {
                if !self.transfer_running {
                    if let Some(dest) = self.dests.get(i) {
                        let current = dest.path_ti.text();
                        let start = if current.trim().is_empty() {
                            self.transfer_source()
                        } else {
                            Some(PathBuf::from(current.trim()))
                        };
                        if let Some(p) = nv_win::shell::pick_folder(self.hwnd, nv_text::t("transfer.destinations"), start.as_deref()) {
                            if let Some(d) = self.dests.get_mut(i) {
                                d.path_ti = TextInput::new(&p.display().to_string());
                            }
                            self.invalidate_plan();
                            self.save_transfer_cfg();
                        }
                    }
                }
                invalidate(self.hwnd);
            }
            Some(Hit::DestRemove(i)) => {
                if !self.transfer_running && i < self.dests.len() {
                    self.dests.remove(i);
                    self.focus = None;
                    self.dest_text_before = None;
                    self.invalidate_plan();
                    self.save_transfer_cfg();
                }
                invalidate(self.hwnd);
            }
            Some(Hit::DestFilter(i)) => {
                if !self.transfer_running {
                    if let Some(d) = self.dests.get_mut(i) {
                        d.filter = d.filter.next();
                    }
                    self.invalidate_plan();
                    self.save_transfer_cfg();
                }
                invalidate(self.hwnd);
            }
            Some(Hit::DestToggle(i)) => {
                if !self.transfer_running {
                    if let Some(d) = self.dests.get_mut(i) {
                        d.enabled = !d.enabled;
                    }
                    self.invalidate_plan();
                    self.save_transfer_cfg();
                }
                invalidate(self.hwnd);
            }
            Some(Hit::CamShoot) => self.press_shutter(),
            Some(Hit::CamWatch) => self.toggle_watch(),
            Some(Hit::BrowseTether) => {
                let current = self.tether_ti.text();
                let start = if current.trim().is_empty() {
                    Settings::load().more.tether_dir.trim().to_string()
                } else {
                    current.trim().to_string()
                };
                if let Some(p) = nv_win::shell::pick_folder(self.hwnd, nv_text::t("importer.pick_tether"), Some(Path::new(&start))) {
                    self.tether_ti = TextInput::new(&p.display().to_string());
                    self.persist();
                }
            }
            Some(Hit::BrowseFolder) => {
                let current = self.folder_ti.text();
                if let Some(p) = nv_win::shell::pick_folder(self.hwnd, nv_text::t("importer.pick_folder"), Some(Path::new(current.trim()))) {
                    self.folder_ti = TextInput::new(&p.display().to_string());
                    self.persist();
                }
            }
            Some(Hit::After(i)) => {
                self.after_idx = i;
                self.persist();
                invalidate(self.hwnd);
            }
            Some(Hit::FormatCycle) => {
                self.format_idx = (self.format_idx + 1) % importer::FORMATS.len();
                self.persist();
                invalidate(self.hwnd);
            }
            Some(Hit::ToggleEdit) => {
                self.edit_after = !self.edit_after;
                self.persist();
                invalidate(self.hwnd);
            }
            Some(Hit::ToggleRaw) => {
                self.raw_look = !self.raw_look;
                // Camera look (the camera's own processing) or sensor data: shared with the other programs.
                let mode = if self.raw_look { nv_codecs::RawMode::Preview } else { nv_codecs::RawMode::Full };
                let _ = Settings::change(|s| s.raw_mode = mode);
                nv_codecs::set_raw_mode(mode);
                self.set_status(nv_text::t(if self.raw_look { "importer.raw_camera_look" } else { "importer.raw_sensor_data" }));
                invalidate(self.hwnd);
            }
            Some(Hit::ShowFolder) => {
                let dir = self.folder_ti.text();
                nv_win::shell::reveal_in_explorer(Path::new(dir.trim()));
            }
            Some(Hit::ToggleLeft) => {
                self.left_collapsed = !self.left_collapsed;
                invalidate(self.hwnd);
            }
            Some(Hit::ToggleRight) => {
                self.right_collapsed = !self.right_collapsed;
                invalidate(self.hwnd);
            }
            Some(Hit::LiveBadge) => self.back_to_live(),
            Some(Hit::FloatShutter) => self.press_shutter(),
            Some(Hit::CardHead(i)) => {
                if i < self.card_open.len() {
                    self.card_open[i] = !self.card_open[i];
                    if self.card_open[i] && i >= 8 {
                        self.refresh_cam_cfg();
                    }
                }
                invalidate(self.hwnd);
            }
            Some(Hit::CfgBtn(row, dir)) => {
                if row == 6 {
                    // Kelvin: step the colour temperature in 100 K steps.
                    let cur: i32 = self.cam_cfg.get("/main/imgsettings/colortemperature").and_then(|(c, _)| c.trim().parse().ok()).unwrap_or(5200);
                    let next = (cur + dir * 100).clamp(2500, 10000);
                    self.gp_send(GpCmd::SetConfig("/main/imgsettings/colortemperature".to_string(), next.to_string()));
                } else if let Some((key, _)) = CFG_ROWS.get(row) {
                    match self.cam_cfg.get(*key).cloned() {
                        Some((cur, choices)) if !choices.is_empty() => {
                            let idx = choices.iter().position(|c| c == &cur).unwrap_or(0) as i32;
                            let next_idx = (idx + dir).rem_euclid(choices.len() as i32) as usize;
                            self.gp_send(GpCmd::SetConfig((*key).to_string(), choices[next_idx].clone()));
                        }
                        _ => {
                            self.gp_send(GpCmd::GetConfig((*key).to_string()));
                        }
                    }
                }
                invalidate(self.hwnd);
            }
            Some(Hit::ShootBtn(idx)) => {
                let dir: i32 = if idx % 2 == 0 { -1 } else { 1 };
                match idx / 2 {
                    0 => self.timer_secs = (self.timer_secs as i32 + dir).clamp(0, 120) as u32,
                    1 => self.burst_count = (self.burst_count as i32 + dir).clamp(1, 20) as u32,
                    2 => self.bracket_count = (self.bracket_count as i32 + dir).clamp(1, 9) as u32,
                    3 => self.bracket_step = (self.bracket_step + dir).clamp(-30, 30),
                    _ => self.cap_dest = self.cap_dest.cycle(dir),
                }
                invalidate(self.hwnd);
            }
            Some(Hit::CamCycle(dir)) => {
                if self.cam_names.len() > 1 {
                    if self.gp_live_req {
                        self.gp_send(GpCmd::Live(false));
                    }
                    let n = self.cam_names.len() as i32;
                    self.cam_index = (self.cam_index as i32 + dir).rem_euclid(n) as usize;
                    self.apply_cam_port();
                    self.cam_cfg.clear();
                    self.refresh_cam_cfg();
                    if self.gp_live_req {
                        self.gp_send(GpCmd::Live(true));
                        self.gp_ready = false;
                    }
                    if let Some(name) = self.cam_names.get(self.cam_index).cloned() {
                        self.set_status(&name);
                    }
                }
                invalidate(self.hwnd);
            }
            Some(Hit::ShutterCard) => self.press_shutter(),
            Some(Hit::VideoCard) => self.toggle_video(),
            Some(Hit::WinUsbBtn) => self.install_winusb(),
            Some(Hit::ScopeBtn(i)) => {
                self.scope_mode = ScopeMode::from_index(i);
                invalidate(self.hwnd);
            }
            Some(Hit::LeftHead(i)) => {
                match i {
                    0 => self.meta_open = !self.meta_open,
                    1 => self.tags_open = !self.tags_open,
                    _ => self.info_open = !self.info_open,
                }
                invalidate(self.hwnd);
            }
            Some(Hit::MetaFromCam) => {
                // Fill the editor from the camera's own owner/artist/copyright settings.
                let from_cam = |k: &str| self.cam_cfg.get(k).map(|(c, _)| c.clone()).filter(|s| !s.is_empty());
                if let Some(v) = from_cam("/main/settings/ownername") {
                    self.meta_creator_ti = TextInput::new(&v);
                } else if let Some(v) = from_cam("/main/settings/artist") {
                    self.meta_creator_ti = TextInput::new(&v);
                }
                if let Some(v) = from_cam("/main/settings/copyright") {
                    self.meta_copyright_ti = TextInput::new(&v);
                }
                invalidate(self.hwnd);
            }
            Some(Hit::VcBtn(i)) => self.vc_press(i),
            Some(Hit::FocusBtn(i)) => {
                let supported = self.uvc_active && self.uvc_focus.lock().map(|g| g.supported).unwrap_or(false);
                if supported {
                    let delta = [-4, -1, 1, 4][i.min(3)];
                    if let Ok(mut g) = self.uvc_focus.lock() {
                        g.delta += delta;
                    }
                } else {
                    let s = nv_text::t("importer.focus_none").to_string();
                    self.fail(9006, &s);
                }
            }
            Some(Hit::GuideCycle) => {
                self.guide = self.guide.next();
                invalidate(self.hwnd);
            }
            Some(Hit::GuideFlipH) => {
                self.guide_flip_h = !self.guide_flip_h;
                invalidate(self.hwnd);
            }
            Some(Hit::GuideFlipV) => {
                self.guide_flip_v = !self.guide_flip_v;
                invalidate(self.hwnd);
            }
            Some(Hit::ToggleUvc) => {
                self.uvc_enabled = !self.uvc_enabled;
                if self.uvc_enabled {
                    self.start_uvc_stream();
                } else {
                    self.stop_uvc_stream();
                }
                invalidate(self.hwnd);
            }
            Some(Hit::UvcNext) => {
                if self.uvc_devices.len() > 1 {
                    self.stop_uvc_stream();
                    self.uvc_index = (self.uvc_index + 1) % self.uvc_devices.len();
                    self.start_uvc_stream();
                }
                invalidate(self.hwnd);
            }
            Some(Hit::Film(idx)) => {
                self.strip_scroll = self.layout().film_scroll;
                self.click_thumb(idx);
            }
            Some(Hit::ZoomOut) => self.zoom_step(1.0 / 1.25, None),
            Some(Hit::ZoomIn) => self.zoom_step(1.25, None),
            Some(Hit::ZoomPct) => {
                self.reset_zoom();
                invalidate(self.hwnd);
            }
            _ => {
                // No hit: dragging the picture pans it while zoomed past fit (in live view it
                // pans the digital-zoom window instead).
                let l = self.layout();
                if gfx::contains(l.preview, x as f32, y as f32) {
                    if self.live_active() {
                        self.pan_drag = Some((x as f32, y as f32));
                    } else if let Some((_, fit)) = self.preview_disp(&l) {
                        let s = self.zoom_pct.map(|p| p / 100.0).unwrap_or(fit);
                        if s > fit * 1.001 {
                            self.pan_drag = Some((x as f32, y as f32));
                        }
                    }
                }
            }
        }
        invalidate(self.hwnd);
    }
}
