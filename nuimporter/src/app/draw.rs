//! Drawing one frame of the importer window: top bar, tabs, sources, preview, choices, strip and overlays.

use super::*;
use super::types::*;
use super::transfer::{eta_for, fmt_bytes, fmt_duration, time_only};

impl App {
    pub(super) fn draw(&mut self) {
        self.recover_device(); // a loss noticed since the last frame gets its new device here
        if self.renderer.is_none() {
            return;
        }
        if self.active_tab == SrcTab::Clipboard {
            self.refresh_clip_status(false);
        }
        self.ensure_preview();
        let l = self.layout();
        self.ensure_thumbs(&l.film_slots);
        self.ensure_scope(l.hist_rect);
        let d = self.dpi;
        let px = |n: f32| (n * d).round() as i32;
        let hair = rgb(0xFFFFFF, 0.08);
        let hair_t = (1.0 * d).max(1.0);
        // The selected picture's details for the info bar, worked out before the renderer is borrowed.
        let (info_left, info_center, info_right, has_item, preview_ready, preview_failed) = {
            let item = self.selected.and_then(|i| self.session.get(i));
            let left = item.map(|it| format!("{} · {}", it.source.name(), it.time)).unwrap_or_else(|| "\u{2014}".to_string());
            let center = item
                .map(|it| it.saved_path.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| it.label.clone()))
                .unwrap_or_else(|| "\u{2014}".to_string());
            let right = match (item, self.selected) {
                (Some(it), Some(i)) => {
                    let seq = format!("{} / {}", i + 1, self.session.len());
                    if it.width > 0 && it.height > 0 { format!("{}x{} · {}", it.width, it.height, seq) } else { seq }
                }
                _ => "0 / 0".to_string(),
            };
            (
                left,
                center,
                right,
                item.is_some(),
                self.selected.is_some() && self.preview_uploaded == self.selected,
                self.selected.is_some() && self.preview_failed == self.selected,
            )
        };
        let activity_lines: Vec<String> = self.session.iter().rev().take(5).map(|it| format!("{}  {}", it.time, it.label)).collect();
        let info_rows = self.image_info_rows();
        let clip_line = self.clip_status_line();
        let stage_line = if self.active_tab == SrcTab::Clipboard { self.ram_info_line() } else { String::new() };
        let folder_only = self.folder_only();
        let focus_live = self.uvc_active && self.uvc_focus.lock().map(|g| g.supported).unwrap_or(false);
        // Camera-card readouts, worked out before the renderer is borrowed. Anything the device
        // did not report stays a dash: no camera values are ever invented here.
        let dash = "\u{2014}".to_string();
        let uvc_live_now = self.live_active();
        let device_name = match &self.uvc_device {
            Some(n) => n.clone(),
            None => self.cam_names.get(self.cam_index).or_else(|| self.cam_names.first()).cloned().unwrap_or_else(|| dash.clone()),
        };
        let device_type = if self.uvc_device.is_some() {
            "UVC".to_string()
        } else if self.watch.is_some() {
            nv_text::t("import.tether_folder").trim_end_matches(':').to_string()
        } else if !self.cam_names.is_empty() {
            "WIA".to_string()
        } else {
            dash.clone()
        };
        let watch_folder_str = match &self.watch {
            Some((dir, _, _)) => dir.display().to_string(),
            None => dash.clone(),
        };
        let cam_rows: Vec<(String, String)> = [
            (nv_text::tr("Name").into_owned(), device_name.clone()),
            (nv_text::t("importer.cam_mode").to_string(), self.cam_values.mode.clone().unwrap_or_else(|| dash.clone())),
            (nv_text::t("importer.cam_shutter").to_string(), self.cam_values.shutter.clone().unwrap_or_else(|| dash.clone())),
            (nv_text::t("importer.cam_aperture").to_string(), self.cam_values.aperture.clone().unwrap_or_else(|| dash.clone())),
            (nv_text::t("importer.cam_iso").to_string(), self.cam_values.iso.clone().unwrap_or_else(|| dash.clone())),
            (nv_text::t("importer.cam_ev").to_string(), self.cam_values.ev.clone().unwrap_or_else(|| dash.clone())),
            (nv_text::t("importer.cam_wb").to_string(), self.cam_values.wb.clone().unwrap_or_else(|| dash.clone())),
            (nv_text::t("importer.cam_format").to_string(), self.cam_values.format.clone().unwrap_or_else(|| dash.clone())),
        ]
        .into_iter()
        .collect();
        let hist_now: Option<nv_editor::scopes::Hist> = if uvc_live_now {
            self.live_hist.clone()
        } else {
            match &self.hist {
                Some((i, h)) if Some(*i) == self.selected => Some(h.clone()),
                _ => None,
            }
        };
        let clip_line_card = match &hist_now {
            Some(h) => {
                let (lo, hi) = h.clipped();
                nv_text::tf("importer.clip_stats", &[&format!("{:.1}", lo * 100.0), &format!("{:.1}", hi * 100.0)])
            }
            None => dash.clone(),
        };
        let next_name_str = self.next_name_example();
        let free_line = self.free_space_line();
        let folder_str = self.folder_ti.text();
        // Transfer summary for the SD / External right panel, worked out before the borrow:
        // overall counts/bytes/elapsed/left + average rate, and the source drive's live
        // disk read/write throughput while a transfer runs.
        self.refresh_log_tail();
        if self.active_tab == SrcTab::Drive {
            if let Some(src) = self.transfer_source() {
                nv_win::diskstat::watch(&src);
            }
        }
        let summary_now = std::time::Instant::now();
        let (summary_pct, summary_lines): (u32, Vec<String>) = match &self.plan {
            Some(p) => {
                let total_c = p.total_to_copy().max(1);
                let done_c = p.total_done();
                let pct = (done_c * 100 / total_c) as u32;
                let elapsed = p.overall_elapsed(summary_now);
                let eta = elapsed.and_then(|e| eta_for(p.total_done_bytes(), p.total_bytes(), e));
                let src_bytes: u64 = p.entries.iter().map(|e| e.size).sum();
                let failed_c = p.states.iter().flat_map(|r| r.iter()).filter(|s| **s == CheckState::Failed).count();
                let conflict_c = p.states.iter().flat_map(|r| r.iter()).filter(|s| **s == CheckState::Conflict).count();
                let mut lines = vec![
                    format!("{}: {}", nv_text::t("transfer.source_label"), p.source.display()),
                    nv_text::tf("transfer.copied", &[&format!("{} / {}", fmt_bytes(p.total_done_bytes()), fmt_bytes(p.total_bytes()))]),
                    format!(
                        "{} · {} · {}",
                        nv_text::tf("transfer.n_files", &[&p.entries.len()]),
                        nv_text::tf("transfer.n_folders", &[&p.folders.len()]),
                        nv_text::tf("transfer.total_size", &[&fmt_bytes(src_bytes)])
                    ),
                    format!(
                        "{} {} · {} {}",
                        nv_text::t("transfer.elapsed"),
                        elapsed.map(fmt_duration).unwrap_or_else(|| "0:00".to_string()),
                        nv_text::t("transfer.remaining"),
                        eta.map(fmt_duration).unwrap_or_else(|| "--:--".to_string())
                    ),
                ];
                if failed_c > 0 || conflict_c > 0 || p.skipped_at_start > 0 {
                    lines.push(format!(
                        "{} {} · {} {} · {} {}",
                        failed_c,
                        nv_text::t("transfer.state_failed"),
                        p.skipped_at_start,
                        nv_text::t("transfer.state_skipped"),
                        conflict_c,
                        nv_text::t("transfer.state_conflict")
                    ));
                }
                if p.dests.iter().filter(|d| d.enabled).count() > 1 {
                    if let Some(w) = &p.started_wall {
                        lines.push(format!(
                            "{} → {}",
                            time_only(w),
                            p.finished_wall.as_deref().map(time_only).unwrap_or_else(|| "…".to_string())
                        ));
                    }
                }
                for (i, d) in p.dests.iter().enumerate() {
                    if d.enabled {
                        if let Some(sw) = &p.dest_started_wall[i] {
                            lines.push(format!(
                                "{}: {} → {}",
                                i + 1,
                                time_only(sw),
                                p.dest_finished_wall[i].as_deref().map(time_only).unwrap_or_else(|| "…".to_string())
                            ));
                        }
                    }
                }
                if let Some(e) = elapsed {
                    if e.as_secs() >= 1 && p.total_done_bytes() > 0 {
                        lines.push(format!("{:.0} MB/s", p.total_done_bytes() as f64 / e.as_secs_f64() / 1_000_000.0));
                    }
                }
                if self.transfer_running {
                    if let Some(ds) = nv_win::diskstat::stats() {
                        lines.push(format!(
                            "{}: {} {:.0} MB/s · {} {:.0} MB/s · {} {:.0}%",
                            ds.drive,
                            nv_text::t("transfer.read"),
                            ds.read_bps / 1_000_000.0,
                            nv_text::t("transfer.write"),
                            ds.write_bps / 1_000_000.0,
                            nv_text::t("transfer.busy"),
                            ds.busy_pct
                        ));
                    }
                }
                (pct, lines)
            }
            None => (0, vec![nv_text::t("transfer.state_idle").to_string()]),
        };
        // Centre text when no picture is shown, and the Camera badge's label (the live source: the
        // watched folder, else the first WIA camera, else the live picture's own source name).
        let centre_msg: Option<String> = if preview_failed && !uvc_live_now {
            Some(nv_text::t("importer.cant_read").to_string())
        } else if ((self.uvc_active && !self.uvc_ready) || (self.gp_live_req && !self.gp_ready)) && self.is_live() {
            Some(nv_text::t("importer.cam_working").to_string())
        } else if self.is_live() && self.live_index().is_none() && !uvc_live_now {
            match &self.watch {
                Some((dir, _, _)) => Some(nv_text::tf("importer.watching", &[&dir.display()])),
                None => Some(nv_text::t("importer.live_none").to_string()),
            }
        } else if !has_item {
            Some(nv_text::t("importer.ready").to_string())
        } else {
            None // a saved picture is still being decoded for the preview
        };
        let badge_live = self.is_live();
        let badge_label: String = if self.active_tab != SrcTab::Camera {
            String::new()
        } else if self.is_still() {
            nv_text::t("importer.back_live").to_string()
        } else {
            let src = match &self.uvc_device {
                Some(n) if self.uvc_active => n.clone(),
                _ => match &self.watch {
                    Some((dir, _, _)) => dir.display().to_string(),
                    None => match self.cam_names.first() {
                        Some(n) => n.clone(),
                        None => self.live_index().and_then(|i| self.session.get(i)).map(|it| it.source.name().to_string()).unwrap_or_default(),
                    },
                },
            };
            let live = nv_text::t("importer.live");
            if src.is_empty() { live.to_string() } else { format!("{live} · {src}") }
        };
        let vc_labels = self.vc_labels();
        // Transfer state for the SD / External buttons (worked out before the renderer is borrowed).
        let transfer_paused = self.transfer_shared.as_ref().is_some_and(|s| s.pause.load(Ordering::Relaxed));
        let transfer_has_plan = self.plan.is_some();
        let transfer_started = self.plan.as_ref().is_some_and(|p| p.started.is_some());
        let transfer_complete = self.plan.as_ref().is_some_and(|p| p.is_complete());
        if self.transfer_running {
            if let Some(p) = &self.plan {
                let total = p.total_to_copy().max(1);
                let pct = p.total_done() * 100 / total;
                self.status_top = nv_text::tf("transfer.running", &[&pct, &p.total_done(), &p.total_to_copy()]);
            }
        }
        let Some(r) = self.renderer.as_mut() else { return };
        if !r.begin(widgets::col(widgets::BG)) {
            return;
        }
        self.text.begin_frame();

        // Top bar.
        widgets::fill(r, l.top, widgets::PANEL);
        widgets::h_line(r, 0.0, l.top[2], l.top[3] - hair_t, hair_t, hair);
        widgets::draw_button(r, &mut self.text, l.back_btn, nv_text::t("importer.back"), BtnKind::Quiet, self.hot == Some(Hit::Back), d);
        let title = nv_text::t("importer.title");
        let title_y = l.top[1] + ((l.top[3] - l.top[1]) - gfx::line_h(px(14.0))) / 2.0;
        self.text.draw(r, title, px(14.0), l.back_btn[2] + 12.0 * d, title_y, widgets::col(widgets::TEXT_MAIN));
        {
            let fitted = self.text.fit(&self.status_top.clone(), px(12.0), ((l.close_btn[0] - 150.0 * d) - (l.back_btn[2] + 120.0 * d)).max(40.0) as i32);
            let dot = 8.0 * d;
            let text_w = self.text.width(&fitted, px(12.0)) as f32;
            let sx = l.close_btn[0] - 12.0 * d - text_w - dot - 10.0 * d;
            let cy = (l.top[1] + l.top[3]) / 2.0;
            widgets::fill_rounded(r, [sx, cy - dot / 2.0, sx + dot, cy + dot / 2.0], dot / 2.0, widgets::col(widgets::GREEN));
            self.text.draw(r, &fitted, px(12.0), sx + dot + 10.0 * d, cy - gfx::line_h(px(12.0)) / 2.0, widgets::col(widgets::TEXT_DIM));
        }
        if self.hot == Some(Hit::Close) {
            widgets::box_rounded(r, l.close_btn, 8.0 * d, 0x8C2F26);
        }
        self.text.draw_centered(r, "\u{2715}", px(13.0), (l.close_btn[0] + l.close_btn[2]) / 2.0, l.top[1] + ((l.top[3] - l.top[1]) - gfx::line_h(px(13.0))) / 2.0, widgets::col(widgets::TEXT_MAIN));

        // Source tab bar: one tab per source group, icon over label; the chosen tab carries an accent
        // underline and accent icon/label, the others stay dim (brightening a little under the pointer).
        widgets::fill(r, l.tab_bar, widgets::PANEL);
        widgets::h_line(r, 0.0, l.top[2], l.tab_bar[3] - hair_t, hair_t, hair);
        for (i, rect) in l.tab_btns.iter().enumerate() {
            let selected = (i == 0 && self.active_tab == SrcTab::Screen)
                || (i == 1 && self.active_tab == SrcTab::Clipboard)
                || (i == 2 && self.active_tab == SrcTab::File)
                || (i == 3 && self.active_tab == SrcTab::Drive)
                || (i == 4 && self.active_tab == SrcTab::Camera);
            let hot = self.hot == Some(Hit::Tab(i));
            let cx = (rect[0] + rect[2]) / 2.0;
            let icon_cy = rect[1] + 18.0 * d;
            let colour = if selected {
                widgets::col(widgets::ACCENT)
            } else if hot {
                widgets::col(widgets::TEXT_MAIN)
            } else {
                widgets::col(widgets::TEXT_DIM)
            };
            widgets::draw_icon(r, TAB_ICONS[i], cx, icon_cy, 20.0 * d, colour);
            let fitted = self.text.fit(nv_text::t(TAB_KEYS[i]), px(11.0), ((rect[2] - rect[0]) - 16.0 * d).max(8.0) as i32);
            self.text.draw_centered(r, &fitted, px(11.0), cx, rect[1] + 32.0 * d, colour);
            if selected {
                let t = (2.5 * d).max(1.0);
                let _ = r.fill_rect([rect[0] + 12.0 * d, rect[3] - t, rect[2] - 12.0 * d, rect[3]], widgets::col(widgets::ACCENT));
            }
        }

        // Left panel: sources. Clipped to the panel, so a short window truncates the panel instead of
        // painting over the centre or the status bar.
        widgets::fill(r, l.left, widgets::PANEL);
        widgets::v_line(r, l.left[1], l.left[3], l.left[2] - hair_t, hair_t, hair);
        r.set_clip(Some(l.left));
        let head_y = |rect: [f32; 4]| rect[1] + ((rect[3] - rect[1]) - gfx::line_h(px(11.0))) / 2.0;
        // (The secondary source rows are drawn by the free `src_row` below.)
        if !self.left_collapsed {
        match self.active_tab {
            SrcTab::Screen => {
                widgets::draw_button(r, &mut self.text, l.btn_shot_region, nv_text::t("importer.shot_region"), BtnKind::Primary, self.hot == Some(Hit::ShotRegion), d);
                src_row(r, &mut self.text, d, l.btn_shot_full, Icon::Full, nv_text::t("importer.shot_full"), self.hot == Some(Hit::ShotFull), false);
                let lines = wrap_all(&mut self.text, nv_text::t("import.keys"), px(11.0), ((l.screen_hint[2] - l.screen_hint[0])) as i32);
                let lh = gfx::line_h(px(11.0));
                let max_lines = (((l.screen_hint[3] - l.screen_hint[1]) / lh).floor() as usize).max(1);
                for (j, line) in lines.iter().take(max_lines).enumerate() {
                    self.text.draw(r, line, px(11.0), l.screen_hint[0], l.screen_hint[1] + j as f32 * lh, widgets::col(widgets::TEXT_FAINT));
                }
            }
            SrcTab::Clipboard => {
                widgets::draw_button(r, &mut self.text, l.btn_clipboard, nv_text::t("importer.clipboard"), BtnKind::Primary, self.hot == Some(Hit::ClipBtn), d);
                let lines = wrap_all(&mut self.text, &clip_line, px(11.0), ((l.clip_status[2] - l.clip_status[0])) as i32);
                let lh = gfx::line_h(px(11.0));
                let max_lines = (((l.clip_status[3] - l.clip_status[1]) / lh).floor() as usize).max(1);
                for (j, line) in lines.iter().take(max_lines).enumerate() {
                    self.text.draw(r, line, px(11.0), l.clip_status[0], l.clip_status[1] + j as f32 * lh, widgets::col(widgets::TEXT_DIM));
                }
                if l.stage_info[2] > l.stage_info[0] {
                    let fitted = self.text.fit(&stage_line, px(11.0), ((l.stage_info[2] - l.stage_info[0])) as i32);
                    self.text.draw(r, &fitted, px(11.0), l.stage_info[0], l.stage_info[1], widgets::col(widgets::TEXT_FAINT));
                }
                widgets::draw_button(r, &mut self.text, l.btn_stage_save, nv_text::t("importer.stage_save"), BtnKind::Secondary, self.hot == Some(Hit::StageSave), d);
                widgets::draw_button(r, &mut self.text, l.btn_stage_save_clear, nv_text::t("importer.stage_save_clear"), BtnKind::Secondary, self.hot == Some(Hit::StageSaveClear), d);
                let name_label = nv_text::t(if self.stage_name_original { "importer.stage_name_original" } else { "importer.stage_name_pattern" });
                widgets::draw_button(r, &mut self.text, l.btn_stage_name, name_label, BtnKind::Secondary, self.hot == Some(Hit::StageNameMode), d);
                widgets::draw_button(r, &mut self.text, l.btn_stage_clear, nv_text::t("importer.stage_clear"), BtnKind::Secondary, self.hot == Some(Hit::StageClear), d);
            }
            SrcTab::File => {
                src_row(r, &mut self.text, d, l.btn_file, Icon::File, nv_text::t("importer.from_file"), self.hot == Some(Hit::FileBtn), false);
                src_row(r, &mut self.text, d, l.btn_folder, Icon::Folder, nv_text::t("importer.from_folder"), self.hot == Some(Hit::FolderBtn), false);
                src_row(r, &mut self.text, d, l.btn_scanner, Icon::Scanner, nv_text::t("importer.scanner"), self.hot == Some(Hit::ScannerBtn), false);
            }
            SrcTab::Drive => {
                // The heading is fitted to the space left of Refresh (in some languages it is
                // longer than that space; `heading` would paint over the button).
                let drive_head_label = nv_text::t("importer.drive_head").to_uppercase();
                let fitted = self.text.fit(&drive_head_label, px(11.0), ((l.drive_head[2] - l.drive_head[0])) as i32);
                self.text.draw(r, &fitted, px(11.0), l.drive_head[0], head_y(l.drive_head), widgets::col(widgets::TEXT_FAINT));
                widgets::draw_button(r, &mut self.text, l.btn_drive_refresh, nv_text::t("importer.drive_refresh"), BtnKind::Secondary, self.hot == Some(Hit::DriveRefresh), d);
                widgets::draw_textbox(r, &mut self.text, l.src_field, &self.src_ti, self.focus == Some(Field::SrcFolder), false, d);
                r.set_clip(Some(l.left));
                widgets::draw_button(r, &mut self.text, l.btn_src_browse, nv_text::t("importer.browse"), BtnKind::Secondary, self.hot == Some(Hit::SrcBrowse), d);
                if self.src_ti.text().trim().is_empty() && self.focus != Some(Field::SrcFolder) {
                    let fitted = self.text.fit(nv_text::t("transfer.src_folder"), px(12.0), ((l.src_field[2] - l.src_field[0]) - 20.0 * d).max(8.0) as i32);
                    self.text.draw(r, &fitted, px(12.0), l.src_field[0] + 10.0 * d, l.src_field[1] + ((l.src_field[3] - l.src_field[1]) - gfx::line_h(px(12.0))) / 2.0, widgets::col(widgets::TEXT_FAINT));
                }
                if self.drives_loading && self.drives.is_empty() {
                    let fitted = self.text.fit(nv_text::t("importer.drive_scanning"), px(11.0), ((l.drive_list[2] - l.drive_list[0])) as i32);
                    self.text.draw(r, &fitted, px(11.0), l.drive_list[0], l.drive_list[1] + 4.0 * d, widgets::col(widgets::TEXT_FAINT));
                } else if self.drives.is_empty() {
                    let lines = wrap_all(&mut self.text, nv_text::t("importer.drive_none_hint"), px(11.0), ((l.drive_list[2] - l.drive_list[0])) as i32);
                    let lh = gfx::line_h(px(11.0));
                    for (j, line) in lines.iter().take(4).enumerate() {
                        self.text.draw(r, line, px(11.0), l.drive_list[0], l.drive_list[1] + 4.0 * d + j as f32 * lh, widgets::col(widgets::TEXT_FAINT));
                    }
                } else {
                    // One card per drive: letter and label, then kind / free space / how many
                    // pictures an import would take. The selected card is outlined in accent.
                    let rows: Vec<(usize, [f32; 4])> = l.drive_rows.clone();
                    for (i, rect) in rows {
                        let Some(drv) = self.drives.get(i) else { continue };
                        let selected = self.drive_sel == Some(i);
                        let hot = self.hot == Some(Hit::DriveRow(i));
                        let fill_c = if selected { widgets::RAISED_HOT } else if hot { widgets::CARD } else { widgets::FIELD };
                        if selected {
                            widgets::outline_rounded(r, rect, 8.0 * d, 1.5 * d, widgets::col(widgets::ACCENT), widgets::col(fill_c));
                        } else {
                            widgets::box_rounded(r, rect, 8.0 * d, fill_c);
                        }
                        let removable = drv.kind == nv_win::files::DriveKind::Removable;
                        // The renderer colour is a plain u32 hex packed by `col`/`rgb` callers:
                        // reuse the accent for removable (card/USB) drives, dim for the rest.
                        let icon_c = if !drv.readable {
                            widgets::col(widgets::TEXT_FAINT)
                        } else if removable || selected {
                            widgets::col(widgets::ACCENT)
                        } else {
                            widgets::col(widgets::TEXT_DIM)
                        };
                        let cy = (rect[1] + rect[3]) / 2.0;
                        widgets::draw_icon(r, Icon::Drive, rect[0] + 21.0 * d, cy, 22.0 * d, icon_c);
                        let tx = rect[0] + 38.0 * d;
                        let tw = ((rect[2] - tx) - 8.0 * d).max(8.0) as i32;
                        let title = match &drv.label {
                            Some(label) if !label.trim().is_empty() => format!("{} · {}", drv.root.display(), label),
                            _ => drv.root.display().to_string(),
                        };
                        let fitted = self.text.fit(&title, px(13.0), tw);
                        self.text.draw(r, &fitted, px(13.0), tx, rect[1] + 4.0 * d, widgets::col(widgets::TEXT_MAIN));
                        let sub = if !drv.readable {
                            nv_text::t("importer.drive_unreadable").to_string()
                        } else {
                            let mut parts = vec![nv_text::t(drv.kind_key()).to_string()];
                            if let Some(free) = drv.free_gb {
                                parts.push(nv_text::tf("importer.drive_free", &[&format!("{free:.0}")]));
                            }
                            parts.push(nv_text::tf("importer.drive_pictures", &[&drv.pics]));
                            parts.join(" · ")
                        };
                        let fitted = self.text.fit(&sub, px(11.0), tw);
                        let sub_y = rect[3] - gfx::line_h(px(11.0)) - 4.0 * d;
                        self.text.draw(r, &fitted, px(11.0), tx, sub_y, widgets::col(widgets::TEXT_DIM));
                    }
                }
                // Transfer controls: locations are added/edited on their centre cards; here sit
                // the order + strategy cycles, build, start/pause/cancel and the log actions.
                let btn_kind = |on: bool| -> BtnKind { if on { BtnKind::Secondary } else { BtnKind::Disabled } };
                widgets::draw_button(r, &mut self.text, l.btn_drive_add_dest, nv_text::t("transfer.add_location"), btn_kind(!self.transfer_running && self.dests.len() < 4), self.hot == Some(Hit::DriveAddDest), d);
                let order_key = match self.transfer_order {
                    importer::TransferOrder::Card => "transfer.order_card",
                    importer::TransferOrder::Name => "transfer.order_name",
                    importer::TransferOrder::Size => "transfer.order_size",
                    importer::TransferOrder::Type => "transfer.order_type",
                };
                widgets::draw_button(r, &mut self.text, l.btn_drive_order, &nv_text::tf("transfer.order_label", &[&nv_text::t(order_key)]), btn_kind(!self.transfer_running), self.hot == Some(Hit::DriveOrderCycle), d);
                widgets::draw_button(r, &mut self.text, l.btn_drive_mode, &nv_text::tf("transfer.mode_label", &[&nv_text::t(self.transfer_mode.key())]), btn_kind(!self.transfer_running), self.hot == Some(Hit::DriveModeCycle), d);
                widgets::draw_button(
                    r,
                    &mut self.text,
                    l.btn_drive_build,
                    nv_text::t(if self.plan_building { "transfer.building" } else { "transfer.build" }),
                    btn_kind(!self.transfer_running && !self.plan_building),
                    self.hot == Some(Hit::DriveBuild),
                    d,
                );
                let (start_label, start_kind) = if self.transfer_running && transfer_paused {
                    (nv_text::t("transfer.resume").to_string(), BtnKind::Primary)
                } else if self.transfer_running {
                    (nv_text::t("transfer.state_running").to_string(), BtnKind::Disabled)
                } else if transfer_complete {
                    (nv_text::t("transfer.state_done").to_string(), BtnKind::Disabled)
                } else if transfer_started {
                    (nv_text::t("transfer.resume").to_string(), BtnKind::Primary)
                } else if transfer_has_plan {
                    (nv_text::t("transfer.start").to_string(), BtnKind::Primary)
                } else {
                    (nv_text::t("transfer.start").to_string(), BtnKind::Secondary)
                };
                widgets::draw_button(r, &mut self.text, l.btn_drive_start, &start_label, start_kind, self.hot == Some(Hit::DriveStart), d);
                widgets::draw_button(r, &mut self.text, l.btn_drive_pause, nv_text::t(if transfer_paused { "transfer.resume" } else { "transfer.pause" }), btn_kind(self.transfer_running), self.hot == Some(Hit::DrivePause), d);
                widgets::draw_button(r, &mut self.text, l.btn_drive_cancel, nv_text::t("transfer.cancel"), btn_kind(self.transfer_running), self.hot == Some(Hit::DriveCancel), d);
                widgets::draw_button(r, &mut self.text, l.btn_drive_export, nv_text::t("transfer.export"), BtnKind::Secondary, self.hot == Some(Hit::DriveExport), d);
                widgets::draw_button(r, &mut self.text, l.btn_drive_open_logs, nv_text::t("transfer.open_logs"), BtnKind::Secondary, self.hot == Some(Hit::DriveOpenLogs), d);
                let lines = wrap_all(&mut self.text, nv_text::t("transfer.robocopy_hint"), px(11.0), ((l.drive_hint[2] - l.drive_hint[0])) as i32);
                let lh = gfx::line_h(px(11.0));
                let max_lines = (((l.drive_hint[3] - l.drive_hint[1]) / lh).floor() as usize).max(1);
                for (j, line) in lines.iter().take(max_lines).enumerate() {
                    self.text.draw(r, line, px(11.0), l.drive_hint[0], l.drive_hint[1] + j as f32 * lh, widgets::col(widgets::TEXT_FAINT));
                }
            }
            SrcTab::Camera => {
                src_row(r, &mut self.text, d, l.btn_cam_shoot, Icon::Camera, nv_text::t("importer.cam_shoot"), self.hot == Some(Hit::CamShoot), folder_only);
                let watch_key = if self.watch.is_some() { "importer.cam_stop" } else { "importer.cam_watch" };
                src_row(r, &mut self.text, d, l.btn_watch, Icon::Watch, nv_text::t(watch_key), self.hot == Some(Hit::CamWatch), false);
                widgets::heading(nv_text::t("import.tether_folder"), px(11.0), l.tether_label[0], head_y(l.tether_label), r, &mut self.text);
                widgets::draw_textbox(r, &mut self.text, l.tether_field, &self.tether_ti, self.focus == Some(Field::Tether), self.hot == Some(Hit::TetherField), d);
                r.set_clip(Some(l.left));
                widgets::draw_button(r, &mut self.text, l.browse_tether_btn, nv_text::t("importer.browse"), BtnKind::Secondary, self.hot == Some(Hit::BrowseTether), d);
                widgets::heading(nv_text::t("importer.cam_found"), px(11.0), l.cam_head[0], head_y(l.cam_head), r, &mut self.text);
                let lh = gfx::line_h(px(11.0));
                let max_lines = (((l.cam_list[3] - l.cam_list[1]) / lh).floor() as usize).max(1);
                if self.cam_loading && self.cam_names.is_empty() {
                    let fitted = self.text.fit(nv_text::t("importer.cam_working"), px(11.0), ((l.cam_list[2] - l.cam_list[0])) as i32);
                    self.text.draw(r, &fitted, px(11.0), l.cam_list[0], l.cam_list[1], widgets::col(widgets::TEXT_FAINT));
                } else if self.cam_names.is_empty() {
                    let fitted = self.text.fit(nv_text::t("importer.cam_none"), px(11.0), ((l.cam_list[2] - l.cam_list[0])) as i32);
                    self.text.draw(r, &fitted, px(11.0), l.cam_list[0], l.cam_list[1], widgets::col(widgets::TEXT_FAINT));
                } else {
                    for (j, name) in self.cam_names.iter().take(max_lines).enumerate() {
                        let fitted = self.text.fit(name, px(11.0), ((l.cam_list[2] - l.cam_list[0])) as i32);
                        self.text.draw(r, &fitted, px(11.0), l.cam_list[0], l.cam_list[1] + j as f32 * lh, widgets::col(widgets::TEXT_DIM));
                    }
                }
            }
        }

        // Left panel: session count, output & naming, activity.
        let count_text = self.session.len().to_string();
        let count_w = self.text.width(&count_text, px(28.0)) as f32;
        self.text.draw(r, &count_text, px(28.0), l.count_rect[0], l.count_rect[1] + 1.0 * d, widgets::col(widgets::TEXT_MAIN));
        self.text.draw(r, nv_text::t("importer.session_count"), px(11.0), l.count_rect[0] + count_w + 12.0 * d, l.count_rect[1] + ((l.count_rect[3] - l.count_rect[1]) - gfx::line_h(px(11.0))) / 2.0, widgets::col(widgets::TEXT_DIM));
        widgets::heading(nv_text::t("importer.output_naming"), px(11.0), l.head_output[0], head_y(l.head_output), r, &mut self.text);
        widgets::draw_textbox(r, &mut self.text, l.folder_field, &self.folder_ti, self.focus == Some(Field::Folder), self.hot == Some(Hit::FolderField), d);
        r.set_clip(Some(l.left));
        widgets::draw_button(r, &mut self.text, l.browse_btn, nv_text::t("importer.browse"), BtnKind::Secondary, self.hot == Some(Hit::BrowseFolder), d);
        widgets::draw_textbox(r, &mut self.text, l.name_field, &self.name_ti, self.focus == Some(Field::Name), self.hot == Some(Hit::NameField), d);
        r.set_clip(Some(l.left));
        {
            let fitted = self.text.fit(nv_text::t("importer.names_hint"), px(11.0), ((l.name_hint[2] - l.name_hint[0])) as i32);
            self.text.draw(r, &fitted, px(11.0), l.name_hint[0], l.name_hint[1], widgets::col(widgets::TEXT_FAINT));
        }
        // Metadata editor, tag keywords and image information (collapsible left-panel sections).
        if l.meta_head[2] > l.meta_head[0] {
            r.set_clip(Some(l.left));
            let glyph = if self.meta_open { "\u{25BE}" } else { "\u{25B8}" };
            widgets::heading(&format!("{glyph} {}", nv_text::t("importer.meta_editor")), px(11.0), l.meta_head[0], head_y(l.meta_head), r, &mut self.text);
            if self.meta_open {
                if l.meta_cam_btn[2] > l.meta_cam_btn[0] {
                    widgets::draw_button(r, &mut self.text, l.meta_cam_btn, nv_text::t("importer.from_camera"), BtnKind::Secondary, self.hot == Some(Hit::MetaFromCam), d);
                }
                let tis: [&TextInput; 4] = [&self.meta_title_ti, &self.meta_desc_ti, &self.meta_creator_ti, &self.meta_copyright_ti];
                let fields = [Field::MetaTitle, Field::MetaDesc, Field::MetaCreator, Field::MetaCopyright];
                let ph_keys = ["importer.meta_title", "importer.meta_desc", "importer.meta_creator", "importer.meta_copyright"];
                for (i, rect) in l.meta_fields.iter().enumerate() {
                    widgets::draw_textbox(r, &mut self.text, *rect, tis[i], self.focus == Some(fields[i]), self.hot == Some(Hit::MetaField(i)), d);
                    if tis[i].text().is_empty() && self.focus != Some(fields[i]) {
                        let fitted = self.text.fit(nv_text::t(ph_keys[i]), px(12.0), ((rect[2] - rect[0]) - 20.0 * d).max(8.0) as i32);
                        self.text.draw(r, &fitted, px(12.0), rect[0] + 10.0 * d, rect[1] + ((rect[3] - rect[1]) - gfx::line_h(px(12.0))) / 2.0, widgets::col(widgets::TEXT_FAINT));
                    }
                }
            }
            let glyph = if self.tags_open { "\u{25BE}" } else { "\u{25B8}" };
            widgets::heading(&format!("{glyph} {}", nv_text::t("importer.keywords")), px(11.0), l.kw_head[0], head_y(l.kw_head), r, &mut self.text);
            if self.tags_open && l.kw_field[2] > l.kw_field[0] {
                widgets::draw_textbox(r, &mut self.text, l.kw_field, &self.keywords_ti, self.focus == Some(Field::Keywords), self.hot == Some(Hit::MetaField(4)), d);
                if self.keywords_ti.text().is_empty() && self.focus != Some(Field::Keywords) {
                    let fitted = self.text.fit(nv_text::t("importer.keywords_ph"), px(12.0), ((l.kw_field[2] - l.kw_field[0]) - 20.0 * d).max(8.0) as i32);
                    self.text.draw(r, &fitted, px(12.0), l.kw_field[0] + 10.0 * d, l.kw_field[1] + ((l.kw_field[3] - l.kw_field[1]) - gfx::line_h(px(12.0))) / 2.0, widgets::col(widgets::TEXT_FAINT));
                }
            }
            let glyph = if self.info_open { "\u{25BE}" } else { "\u{25B8}" };
            widgets::heading(&format!("{glyph} {}", nv_text::t("importer.image_info")), px(11.0), l.info_head[0], head_y(l.info_head), r, &mut self.text);
            if self.info_open && l.info_rect[2] > l.info_rect[0] {
                r.set_clip(Some(l.info_rect));
                let lh = gfx::line_h(px(11.0));
                let lw = 78.0 * d;
                for (j, (label, value)) in info_rows.iter().enumerate() {
                    let y = l.info_rect[1] + j as f32 * lh;
                    if y > l.info_rect[3] {
                        break;
                    }
                    let fl = self.text.fit(label, px(11.0), (lw - 8.0 * d).max(8.0) as i32);
                    self.text.draw(r, &fl, px(11.0), l.info_rect[0], y, widgets::col(widgets::TEXT_DIM));
                    let fv = self.text.fit(value, px(11.0), ((l.info_rect[2] - l.info_rect[0]) - lw).max(8.0) as i32);
                    self.text.draw(r, &fv, px(11.0), l.info_rect[0] + lw, y, widgets::col(widgets::TEXT_MAIN));
                }
                r.set_clip(None);
            }
            r.set_clip(None);
        }
        if l.head_activity[2] > l.head_activity[0] {
            widgets::heading(nv_text::t("importer.activity"), px(11.0), l.head_activity[0], head_y(l.head_activity), r, &mut self.text);
            // The latest arrivals first, five lines at most, clipped to what the panel has room for.
            let area = [l.head_activity[0], l.head_activity[3] + 4.0 * d, l.head_activity[2], l.left[3] - 8.0 * d];
            if area[3] > area[1] {
                r.set_clip(Some(area));
                let lh = gfx::line_h(px(11.0));
                for (j, line) in activity_lines.iter().enumerate() {
                    let fitted = self.text.fit(line, px(11.0), (area[2] - area[0]) as i32);
                    self.text.draw(r, &fitted, px(11.0), area[0], area[1] + j as f32 * lh, widgets::col(widgets::TEXT_DIM));
                }
                r.set_clip(None);
            }
        }
        }

        r.set_clip(None);

        // Right panel: what happens when a picture arrives (likewise clipped to the panel).
        widgets::fill(r, l.right, widgets::PANEL);
        widgets::v_line(r, l.right[1], l.right[3], l.right[0], hair_t, hair);
        r.set_clip(Some(l.right));
        if !self.right_collapsed && self.active_tab == SrcTab::Drive {
            // Transfer summary (overall percent, copied bytes, elapsed/left, average rate,
            // the source drive's live read/write) over the latest log lines.
            let sr = l.drive_summary;
            if sr[2] > sr[0] {
                widgets::heading(nv_text::t("transfer.summary_head"), px(11.0), sr[0], sr[1], r, &mut self.text);
                let pct_s = format!("{summary_pct}%");
                let mut y = sr[1] + (16.0 + 6.0) * d;
                self.text.draw(r, &pct_s, px(28.0), sr[0], y, widgets::col(widgets::TEXT_MAIN));
                let pw = self.text.width(&pct_s, px(28.0)) as f32;
                let overall_w = self.text.width(nv_text::t("transfer.overall"), px(12.0)) as f32;
                self.text.draw(r, nv_text::t("transfer.overall"), px(12.0), sr[0] + pw + 10.0 * d, y + ((gfx::line_h(px(28.0)) - gfx::line_h(px(12.0))) / 2.0).max(0.0), widgets::col(widgets::TEXT_DIM));
                let _ = overall_w;
                y += (gfx::line_h(px(28.0)) + 8.0) * d;
                let bar = [sr[0], y, sr[2], y + 10.0 * d];
                widgets::fill_rounded(r, bar, 5.0 * d, widgets::col(widgets::RAISED));
                if summary_pct > 0 {
                    let fw = (bar[2] - bar[0]) * summary_pct as f32 / 100.0;
                    widgets::fill_rounded(r, [bar[0], bar[1], bar[0] + fw.max(10.0 * d), bar[3]], 5.0 * d, widgets::col(widgets::ACCENT));
                }
                y += 18.0 * d;
                for line in &summary_lines {
                    if y + gfx::line_h(px(12.0)) > sr[3] {
                        break;
                    }
                    let fitted = self.text.fit(line, px(12.0), ((sr[2] - sr[0])) as i32);
                    self.text.draw(r, &fitted, px(12.0), sr[0], y, widgets::col(widgets::TEXT_DIM));
                    y += gfx::line_h(px(12.0)) + 2.0 * d;
                }
            }
            if l.btn_drive_overwrite[2] > l.btn_drive_overwrite[0] {
                widgets::draw_button(
                    r,
                    &mut self.text,
                    l.btn_drive_overwrite,
                    nv_text::t(if self.overwrite { "transfer.overwrite_on" } else { "transfer.overwrite_off" }),
                    if self.overwrite { BtnKind::Primary } else { BtnKind::Secondary },
                    self.hot == Some(Hit::DriveOverwrite),
                    d,
                );
            }
            let lr = l.drive_log;
            if lr[2] > lr[0] {
                widgets::heading(nv_text::t("transfer.log_tail_head"), px(11.0), lr[0], lr[1], r, &mut self.text);
                let area = [lr[0], lr[1] + (18.0) * d, lr[2], lr[3]];
                if area[3] > area[1] {
                    r.set_clip(Some(area));
                    let lh = gfx::line_h(px(10.0));
                    let from_bottom = (((area[3] - area[1]) / lh).floor() as usize).max(1);
                    let skip = self.log_tail.len().saturating_sub(from_bottom);
                    for (j, line) in self.log_tail.iter().skip(skip).enumerate() {
                        let fitted = self.text.fit(line, px(10.0), ((area[2] - area[0])) as i32);
                        self.text.draw(r, &fitted, px(10.0), area[0], area[1] + j as f32 * lh, widgets::col(widgets::TEXT_FAINT));
                    }
                    r.set_clip(None);
                }
            }
        } else if !self.right_collapsed && self.active_tab == SrcTab::Camera {
            // The camera cards: Exposure, Camera, Focus, Settings, Naming, Location, Adjustments,
            // Overlay. Scrollable as one stack clipped to the viewport above the Show-folder button;
            // each card collapses from its header. Values the device did not report stay dashes.
            let view_bottom = if l.show_folder_btn[2] > l.show_folder_btn[0] { l.show_folder_btn[1] - 8.0 * d } else { l.right[3] };
            r.set_clip(Some([l.right[0], l.right[1], l.right[2], view_bottom]));
            let card_titles = CARD_TITLES;
            let dash_str = "\u{2014}";
            for i in 0..10 {
                let card = l.card_rects[i];
                let header = l.card_heads[i];
                widgets::fill_rounded(r, card, 10.0 * d, widgets::col(widgets::CARD));
                let open = self.card_open[i];
                let title_c = if open { widgets::TEXT_MAIN } else { widgets::TEXT_DIM };
                let fitted = self.text.fit(nv_text::t(card_titles[i]), px(12.0), ((header[2] - header[0]) - 44.0 * d).max(8.0) as i32);
                let thy = header[1] + ((header[3] - header[1]) - gfx::line_h(px(12.0))) / 2.0;
                self.text.draw(r, &fitted, px(12.0), header[0] + 12.0 * d, thy, widgets::col(title_c));
                draw_disclosure(r, header[2] - 16.0 * d, (header[1] + header[3]) / 2.0, 10.0 * d, open, widgets::col(widgets::TEXT_DIM));
                if !open {
                    continue;
                }
                let body = l.card_bodies[i];
                match i {
                    0 => {
                        // Exposure Evaluation: switchable measuring display (histogram / waveform /
                        // RGB parade / vector scope) of the previewed picture (live or still), the
                        // -2..+2 zone scale, and how much is clipped at both ends.
                        for (i, rect) in l.scope_btns.iter().enumerate() {
                            let mode = ScopeMode::from_index(i);
                            let sel = mode == self.scope_mode;
                            let hot = self.hot == Some(Hit::ScopeBtn(i));
                            let bg = if sel { widgets::ACCENT } else if hot { widgets::RAISED_HOT } else { widgets::RAISED };
                            widgets::fill_rounded(r, *rect, 4.0 * d, widgets::col(bg));
                            let ty = rect[1] + ((rect[3] - rect[1]) - gfx::line_h(px(10.0))) / 2.0;
                            self.text.draw_centered(r, mode.label(), px(10.0), (rect[0] + rect[2]) / 2.0, ty, widgets::col(if sel { 0xFFFFFF } else { widgets::TEXT_DIM }));
                        }
                        let hr = l.hist_rect;
                        widgets::fill(r, hr, 0x0D0D0F);
                        if self.scope_mode != ScopeMode::Hist {
                            if self.scope_cache == Some((self.scope_src_gen, self.scope_mode)) {
                                let _ = r.draw_image(ID_SCOPE, hr, false);
                            }
                        } else if let Some(h) = &hist_now {
                            let maxv = (1..255).map(|k| h.r[k].max(h.g[k]).max(h.b[k]).max(h.luma[k])).max().unwrap_or(1).max(1) as f32;
                            let wp = (hr[2] - hr[0]).max(1.0);
                            let cols = (wp.ceil() as usize).max(1);
                            let bw = wp / cols as f32;
                            for cx in 0..cols {
                                let bin = (cx * 256 / cols).min(255);
                                let x = hr[0] + cx as f32 * bw;
                                for (arr, hex) in [(&h.r, 0xE5484Du32), (&h.g, 0x35C759u32), (&h.b, 0x3B82F6u32)] {
                                    let v = ((arr[bin] as f32 / maxv).min(1.0).sqrt()) * (hr[3] - hr[1] - 2.0);
                                    if v >= 1.0 {
                                        let _ = r.fill_rect([x, hr[3] - v, x + bw.max(1.0), hr[3]], rgb(hex, 0.55));
                                    }
                                }
                            }
                            for q in 1..4 {
                                let x = hr[0] + (hr[2] - hr[0]) * q as f32 / 4.0;
                                let _ = r.fill_rect([x, hr[1], x + hair_t, hr[3]], widgets::col(0x2A2A30));
                            }
                            let (lo, hi) = h.clipped();
                            if lo > 0.001 {
                                let _ = r.fill_rect([hr[0], hr[1], hr[0] + 3.0 * d, hr[1] + 6.0 * d], widgets::col(0xE5484D));
                            }
                            if hi > 0.001 {
                                let _ = r.fill_rect([hr[2] - 3.0 * d, hr[1], hr[2], hr[1] + 6.0 * d], widgets::col(0xE5484D));
                            }
                        }
                        let zy = hr[3] + 8.0 * d;
                        let segs = 24;
                        let sw = (body[2] - body[0]) / segs as f32;
                        for s in 0..segs {
                            let t = (s as f32 + 0.5) / segs as f32;
                            let hex = if t < 0.5 {
                                mix_hex(0x2FA84F, 0xE8C93B, t * 2.0)
                            } else {
                                mix_hex(0xE8C93B, 0xD64541, (t - 0.5) * 2.0)
                            };
                            let _ = r.fill_rect([body[0] + s as f32 * sw, zy, body[0] + (s as f32 + 1.0) * sw + 1.0, zy + 10.0 * d], rgb(hex, 0.9));
                        }
                        let ly = zy + 12.0 * d;
                        self.text.draw(r, "-2", px(10.0), body[0], ly, widgets::col(widgets::TEXT_FAINT));
                        self.text.draw_centered(r, "0", px(10.0), (body[0] + body[2]) / 2.0, ly, widgets::col(widgets::TEXT_FAINT));
                        self.text.draw_right(r, "+2", px(10.0), body[2], ly, widgets::col(widgets::TEXT_FAINT));
                        let cy2 = ly + gfx::line_h(px(10.0)) + 2.0 * d;
                        let cc = if hist_now.is_some() { widgets::TEXT_DIM } else { widgets::TEXT_FAINT };
                        let lines = wrap_all(&mut self.text, &clip_line_card, px(11.0), ((body[2] - body[0])) as i32);
                        for (j, line) in lines.iter().take(2).enumerate() {
                            self.text.draw(r, line, px(11.0), body[0], cy2 + j as f32 * gfx::line_h(px(11.0)), widgets::col(cc));
                        }
                    }
                    1 => {
                        // Camera: name and read-only values (dashes where nothing was reported),
                        // the big shutter circle and the small video circle at the card's foot.
                        for (j, (label, value)) in cam_rows.iter().enumerate() {
                            let ry = body[1] + j as f32 * 21.0 * d;
                            let lh = gfx::line_h(px(11.0));
                            let ty = ry + (21.0 * d - lh) / 2.0;
                            let fitted = self.text.fit(label, px(11.0), ((body[2] - body[0]) - 84.0 * d).max(8.0) as i32);
                            self.text.draw(r, &fitted, px(11.0), body[0], ty, widgets::col(widgets::TEXT_DIM));
                            let is_dash = value == dash_str;
                            let vc = if is_dash { widgets::TEXT_FAINT } else { widgets::TEXT_MAIN };
                            let vw = if j == 0 && !l.cam_cycle_btns.is_empty() { 44.0 * d } else { 80.0 * d };
                            let fitted = self.text.fit(value, px(12.0), vw as i32);
                            self.text.draw_right(r, &fitted, px(12.0), body[2], ry + (21.0 * d - gfx::line_h(px(12.0))) / 2.0, widgets::col(vc));
                        }
                        for (i, rect) in l.cam_cycle_btns.iter().enumerate() {
                            let hot = self.hot == Some(Hit::CamCycle(if i == 0 { -1 } else { 1 }));
                            widgets::fill_rounded(r, *rect, 4.0 * d, widgets::col(if hot { widgets::RAISED_HOT } else { widgets::RAISED }));
                            let glyph = if i == 0 { "\u{2039}" } else { "\u{203A}" };
                            self.text.draw_centered(r, glyph, px(13.0), (rect[0] + rect[2]) / 2.0, rect[1] + ((rect[3] - rect[1]) - gfx::line_h(px(13.0))) / 2.0, widgets::col(widgets::TEXT_MAIN));
                        }
                        if l.winusb_btn[2] > l.winusb_btn[0] {
                            widgets::draw_button(r, &mut self.text, l.winusb_btn, nv_text::t("importer.winusb_driver"), BtnKind::Secondary, self.hot == Some(Hit::WinUsbBtn), d);
                        }
                        let vrect = l.btn_video_card;
                        if vrect[2] > vrect[0] {
                            let vhot = self.hot == Some(Hit::VideoCard);
                            let rad = (vrect[2] - vrect[0]) / 2.0;
                            let (vcx, vcy) = ((vrect[0] + vrect[2]) / 2.0, (vrect[1] + vrect[3]) / 2.0);
                            if self.recording {
                                widgets::fill_rounded(r, vrect, rad, widgets::col(0xD64541));
                                let sq = 10.0 * d;
                                let _ = r.fill_rect([vcx - sq / 2.0, vcy - sq / 2.0, vcx + sq / 2.0, vcy + sq / 2.0], widgets::col(0xFFFFFF));
                            } else {
                                widgets::fill_rounded(r, vrect, rad, widgets::col(if vhot { widgets::RAISED_HOT } else { widgets::RAISED }));
                                let ic = if self.uvc_active || self.gp_tool { widgets::TEXT_DIM } else { widgets::TEXT_FAINT };
                                widgets::draw_icon(r, Icon::Video, vcx, vcy, 18.0 * d, widgets::col(ic));
                            }
                        }
                        let srect = l.btn_shutter_card;
                        if srect[2] > srect[0] {
                            let (cx, cy) = ((srect[0] + srect[2]) / 2.0, (srect[1] + srect[3]) / 2.0);
                            let rad = (srect[2] - srect[0]) / 2.0;
                            let outer = if folder_only {
                                widgets::CARD
                            } else if self.hot == Some(Hit::ShutterCard) {
                                widgets::WHITE_BTN_HOT
                            } else {
                                widgets::WHITE_BTN
                            };
                            widgets::fill_rounded(r, srect, rad, widgets::col(outer));
                            if folder_only {
                                widgets::outline_rounded(r, srect, rad, hair_t, widgets::col(0x3A3A40), widgets::col(widgets::CARD));
                            }
                            let inner = rad * 0.62;
                            let inner_c = if folder_only { widgets::TEXT_FAINT } else { 0x3A3A40 };
                            widgets::fill_rounded(r, [cx - inner / 2.0, cy - inner / 2.0, cx + inner / 2.0, cy + inner / 2.0], inner / 2.0, widgets::col(inner_c));
                        }
                    }
                    2 => {
                        // Camera Focus: a Near-Far scale (no position is reported, so none is drawn)
                        // and four dimmed nudge buttons; pressing one explains itself in the status bar.
                        let bar = [body[0], body[1], body[2], body[1] + 16.0 * d];
                        widgets::fill_rounded(r, bar, 8.0 * d, widgets::col(widgets::RAISED));
                        let bcx = (bar[0] + bar[2]) / 2.0;
                        let _ = r.fill_rect([bcx - hair_t, bar[1], bcx + hair_t, bar[3]], widgets::col(widgets::TEXT_DIM));
                        let ly = bar[3] + 4.0 * d;
                        self.text.draw(r, nv_text::t("importer.near"), px(11.0), body[0], ly, widgets::col(widgets::TEXT_FAINT));
                        self.text.draw_right(r, nv_text::t("importer.far"), px(11.0), body[2], ly, widgets::col(widgets::TEXT_FAINT));
                        for (k, rect) in l.focus_btns.iter().enumerate() {
                            let glyph = ["\u{00AB}", "\u{2039}", "\u{203A}", "\u{00BB}"][k];
                            let kind = if focus_live { BtnKind::Secondary } else { BtnKind::Disabled };
                            widgets::draw_button(r, &mut self.text, *rect, glyph, kind, focus_live && self.hot == Some(Hit::FocusBtn(k)), d);
                        }
                    }
                    3 => {
                        // Camera Settings: what this connection is, read-only.
                        let rows = [
                            (nv_text::tr("Name").into_owned(), device_name.clone()),
                            (nv_text::tr("Type").into_owned(), device_type.clone()),
                            (nv_text::t("import.tether_folder").to_string(), watch_folder_str.clone()),
                        ];
                        for (j, (label, value)) in rows.iter().enumerate() {
                            let ry = body[1] + j as f32 * 21.0 * d;
                            let fitted = self.text.fit(label, px(11.0), ((body[2] - body[0]) - 84.0 * d).max(8.0) as i32);
                            self.text.draw(r, &fitted, px(11.0), body[0], ry + (21.0 * d - gfx::line_h(px(11.0))) / 2.0, widgets::col(widgets::TEXT_DIM));
                            let is_dash = value == dash_str;
                            let vc = if is_dash { widgets::TEXT_FAINT } else { widgets::TEXT_MAIN };
                            let fitted = self.text.fit(value, px(11.0), (80.0 * d) as i32);
                            self.text.draw_right(r, &fitted, px(11.0), body[2], ry + (21.0 * d - gfx::line_h(px(11.0))) / 2.0, widgets::col(vc));
                        }
                        // Live view on/off, and (with several cameras) the next one.
                        let srect = l.toggle_uvc;
                        if srect[2] > srect[0] {
                            let ly = (srect[1] + srect[3]) / 2.0 - gfx::line_h(px(12.0)) / 2.0;
                            self.text.draw(r, nv_text::t("importer.live_view"), px(12.0), body[0], ly, widgets::col(widgets::TEXT_MAIN));
                            widgets::draw_switch(r, srect, self.uvc_enabled);
                        }
                        let crect = l.uvc_cycle_btn;
                        if crect[2] > crect[0] {
                            let cy = (crect[1] + crect[3]) / 2.0;
                            let hot = self.hot == Some(Hit::UvcNext);
                            if hot {
                                widgets::fill_rounded(r, crect, 6.0 * d, widgets::col(widgets::RAISED));
                            }
                            self.text.draw(r, nv_text::t("importer.tab_camera"), px(11.0), crect[0], cy - gfx::line_h(px(11.0)) / 2.0, widgets::col(widgets::TEXT_DIM));
                            let fitted = self.text.fit(&device_name, px(11.0), ((crect[2] - crect[0]) - 110.0 * d).max(8.0) as i32);
                            self.text.draw_right(r, &fitted, px(11.0), crect[2] - 16.0 * d, cy - gfx::line_h(px(11.0)) / 2.0, widgets::col(widgets::TEXT_MAIN));
                            self.text.draw_right(r, "\u{203A}", px(14.0), crect[2], cy - gfx::line_h(px(14.0)) / 2.0, widgets::col(widgets::TEXT_DIM));
                        }
                    }
                    4 => {
                        // Next Capture Naming: the same format cycle and quality field as the other tabs.
                        let rect = l.format_btn;
                        widgets::fill_rounded(r, rect, 8.0 * d, widgets::col(if self.hot == Some(Hit::FormatCycle) { widgets::RAISED_HOT } else { widgets::RAISED }));
                        let fitted = self.text.fit(importer::FORMATS[self.format_idx.min(importer::FORMATS.len() - 1)].1, px(13.0), ((rect[2] - rect[0]) - 40.0 * d).max(8.0) as i32);
                        let cy = (rect[1] + rect[3]) / 2.0;
                        self.text.draw(r, &fitted, px(13.0), rect[0] + 12.0 * d, cy - gfx::line_h(px(13.0)) / 2.0, widgets::col(widgets::TEXT_MAIN));
                        self.text.draw_right(r, "\u{203A}", px(16.0), rect[2] - 12.0 * d, cy - gfx::line_h(px(16.0)) / 2.0, widgets::col(widgets::TEXT_DIM));
                        {
                            let fitted = self.text.fit(nv_text::t("importer.quality"), px(12.0), ((l.quality_label[2] - l.quality_label[0])).max(8.0) as i32);
                            self.text.draw(r, &fitted, px(12.0), l.quality_label[0], l.quality_label[1] + ((l.quality_label[3] - l.quality_label[1]) - gfx::line_h(px(12.0))) / 2.0, widgets::col(widgets::TEXT_DIM));
                        }
                        let qfocused = self.focus == Some(Field::Quality) && self.quality_focus_rect == l.quality_field;
                        // A textbox sets its own clip, so one straddling the viewport bottom would
                        // paint over the Show-folder button; draw it only when fully inside.
                        if l.quality_field[3] <= view_bottom {
                            widgets::draw_textbox(r, &mut self.text, l.quality_field, &self.quality_ti, qfocused, self.hot == Some(Hit::QualityField) && !qfocused, d);
                        }
                        r.set_clip(Some([l.right[0], l.right[1], l.right[2], view_bottom]));
                        let ey = l.quality_field[3] + 6.0 * d;
                        self.text.draw(r, nv_text::t("importer.next_name"), px(11.0), body[0], ey, widgets::col(widgets::TEXT_FAINT));
                        let fitted = self.text.fit(&next_name_str, px(11.0), ((body[2] - body[0]) - 92.0 * d).max(8.0) as i32);
                        self.text.draw_right(r, &fitted, px(11.0), body[2], ey, widgets::col(widgets::TEXT_DIM));
                    }
                    5 => {
                        // Next Capture Location: the output folder (edited in the left panel) and the
                        // free space on its drive.
                        self.text.draw(r, nv_text::t("importer.folder"), px(11.0), body[0], body[1] + 2.0 * d, widgets::col(widgets::TEXT_DIM));
                        let fitted = self.text.fit(&folder_str, px(11.0), ((body[2] - body[0]) - 76.0 * d).max(8.0) as i32);
                        self.text.draw_right(r, &fitted, px(11.0), body[2], body[1] + 2.0 * d, widgets::col(widgets::TEXT_MAIN));
                        let fitted = self.text.fit(&free_line, px(11.0), ((body[2] - body[0])) as i32);
                        self.text.draw(r, &fitted, px(11.0), body[0], body[1] + 22.0 * d, widgets::col(widgets::TEXT_DIM));
                    }
                    6 => {
                        // Next Capture Adjustments: the same quality field and RAW look switch as elsewhere.
                        let adj = l.quality_field_adj;
                        let qh = adj[3] - adj[1];
                        let fitted = self.text.fit(nv_text::t("importer.quality"), px(12.0), ((body[2] - body[0]) - 78.0 * d).max(8.0) as i32);
                        self.text.draw(r, &fitted, px(12.0), body[0], body[1] + (qh - gfx::line_h(px(12.0))) / 2.0, widgets::col(widgets::TEXT_DIM));
                        let qfocused = self.focus == Some(Field::Quality) && self.quality_focus_rect == adj;
                        if adj[3] <= view_bottom {
                            widgets::draw_textbox(r, &mut self.text, adj, &self.quality_ti, qfocused, self.hot == Some(Hit::QualityField) && !qfocused, d);
                        }
                        r.set_clip(Some([l.right[0], l.right[1], l.right[2], view_bottom]));
                        let rect = l.toggle_raw;
                        if self.hot == Some(Hit::ToggleRaw) {
                            widgets::fill_rounded(r, [rect[0] - 6.0 * d, rect[1] + 2.0 * d, rect[2] + 6.0 * d, rect[3] - 2.0 * d], 8.0 * d, widgets::col(0x1B1B1E));
                        }
                        let sw = [rect[2] - 44.0 * d, (rect[1] + rect[3]) / 2.0 - 11.0 * d, rect[2] - 4.0 * d, (rect[1] + rect[3]) / 2.0 + 11.0 * d];
                        let label = String::from(nv_text::t("importer.raw_look"));
                        let lines = wrap_label(&mut self.text, &label, px(12.0), ((sw[0] - rect[0]) - 12.0 * d).max(8.0) as i32);
                        let shown: Vec<String> = lines.into_iter().take(2).collect();
                        let total = gfx::line_h(px(12.0)) * shown.len() as f32;
                        for (j, line) in shown.iter().enumerate() {
                            self.text.draw(r, line, px(12.0), rect[0], (rect[1] + rect[3]) / 2.0 - total / 2.0 + j as f32 * gfx::line_h(px(12.0)), widgets::col(widgets::TEXT_MAIN));
                        }
                        widgets::draw_switch(r, sw, self.raw_look);
                    }
                    7 => {
                        // Composition guide: the cycle button names the current guide; the two
                        // flip buttons mirror it left-right / top-bottom.
                        widgets::draw_button(r, &mut self.text, l.guide_btn, nv_text::t(self.guide.key()), BtnKind::Secondary, self.hot == Some(Hit::GuideCycle), d);
                        widgets::draw_button(r, &mut self.text, l.guide_fliph_btn, nv_text::t("importer.guide_fliph"), BtnKind::Secondary, self.hot == Some(Hit::GuideFlipH), d);
                        widgets::draw_button(r, &mut self.text, l.guide_flipv_btn, nv_text::t("importer.guide_flipv"), BtnKind::Secondary, self.hot == Some(Hit::GuideFlipV), d);
                    }
                    8 => {
                        // Shoot Mode: timer countdown, burst count, bracket count and step, save destination.
                        let rows: [(&str, String); 5] = [
                            (nv_text::t("importer.shoot_timer"), if self.timer_secs == 0 { "Off".to_string() } else { format!("{}s", self.timer_secs) }),
                            (nv_text::t("importer.shoot_burst"), self.burst_count.to_string()),
                            (nv_text::t("importer.shoot_brackets"), self.bracket_count.to_string()),
                            (nv_text::t("importer.shoot_brstep"), format!("{:+.1} EV", self.bracket_step as f32 / 10.0)),
                            (nv_text::t("importer.shoot_dest"), nv_text::t(self.cap_dest.key()).to_string()),
                        ];
                        for (j, (label, value)) in rows.iter().enumerate() {
                            let ry = body[1] + j as f32 * 24.0 * d;
                            let lh = gfx::line_h(px(11.0));
                            let ty = ry + (24.0 * d - lh) / 2.0;
                            let fitted = self.text.fit(label, px(11.0), ((body[2] - body[0]) - 110.0 * d).max(8.0) as i32);
                            self.text.draw(r, &fitted, px(11.0), body[0], ty, widgets::col(widgets::TEXT_DIM));
                            let fitted = self.text.fit(value, px(12.0), (58.0 * d) as i32);
                            self.text.draw_right(r, &fitted, px(12.0), body[2] - 48.0 * d, ry + (24.0 * d - gfx::line_h(px(12.0))) / 2.0, widgets::col(widgets::TEXT_MAIN));
                            for k in 0..2 {
                                let rect = l.shoot_btns[j * 2 + k];
                                let hot = self.hot == Some(Hit::ShootBtn(j * 2 + k));
                                widgets::fill_rounded(r, rect, 4.0 * d, widgets::col(if hot { widgets::RAISED_HOT } else { widgets::RAISED }));
                                let glyph = if k == 0 { "\u{2039}" } else { "\u{203A}" };
                                self.text.draw_centered(r, glyph, px(13.0), (rect[0] + rect[2]) / 2.0, rect[1] + ((rect[3] - rect[1]) - gfx::line_h(px(13.0))) / 2.0, widgets::col(widgets::TEXT_MAIN));
                            }
                        }
                    }
                    9 => {
                        // Camera Control: cycle the camera's own choices (aperture, shutter, ISO,
                        // white balance, focus mode, AE mode) plus the Kelvin temperature.
                        let mut rows: Vec<(String, String)> = CFG_ROWS
                            .iter()
                            .map(|(k, lk)| (nv_text::t(lk).to_string(), self.cam_cfg.get(*k).map(|(c, _)| c.clone()).unwrap_or_else(|| dash_str.to_string())))
                            .collect();
                        rows.push((nv_text::t("importer.kelvin").to_string(), self.cam_cfg.get("/main/imgsettings/colortemperature").map(|(c, _)| c.clone()).unwrap_or_else(|| dash_str.to_string())));
                        for (j, (label, value)) in rows.iter().enumerate() {
                            let ry = body[1] + j as f32 * 24.0 * d;
                            let lh = gfx::line_h(px(11.0));
                            let ty = ry + (24.0 * d - lh) / 2.0;
                            let fitted = self.text.fit(label, px(11.0), ((body[2] - body[0]) - 110.0 * d).max(8.0) as i32);
                            self.text.draw(r, &fitted, px(11.0), body[0], ty, widgets::col(widgets::TEXT_DIM));
                            let fitted = self.text.fit(value, px(12.0), (58.0 * d) as i32);
                            self.text.draw_right(r, &fitted, px(12.0), body[2] - 48.0 * d, ry + (24.0 * d - gfx::line_h(px(12.0))) / 2.0, widgets::col(widgets::TEXT_MAIN));
                            for k in 0..2 {
                                let rect = l.cfg_btns[j * 2 + k];
                                let hot = self.hot == Some(Hit::CfgBtn(j, if k == 0 { -1 } else { 1 }));
                                widgets::fill_rounded(r, rect, 4.0 * d, widgets::col(if hot { widgets::RAISED_HOT } else { widgets::RAISED }));
                                let glyph = if k == 0 { "\u{2039}" } else { "\u{203A}" };
                                self.text.draw_centered(r, glyph, px(13.0), (rect[0] + rect[2]) / 2.0, rect[1] + ((rect[3] - rect[1]) - gfx::line_h(px(13.0))) / 2.0, widgets::col(widgets::TEXT_MAIN));
                            }
                        }
                    }
                    _ => {}
                }
            }
            r.set_clip(Some(l.right));
            if l.show_folder_btn[2] > l.show_folder_btn[0] {
                widgets::draw_button(r, &mut self.text, l.show_folder_btn, nv_text::t("importer.show_folder"), BtnKind::Primary, self.hot == Some(Hit::ShowFolder), d);
            }
        } else if !self.right_collapsed {
        if l.head_after[2] > l.head_after[0] {
            widgets::heading(nv_text::t("importer.group_after"), px(11.0), l.head_after[0], head_y(l.head_after), r, &mut self.text);
        }
        for (i, rect) in l.after_btns.iter().enumerate() {
            let selected = i == self.after_idx;
            if selected {
                widgets::outline_rounded(r, *rect, 8.0 * d, 1.5 * d, widgets::col(widgets::ACCENT), widgets::col(widgets::CARD));
            } else {
                let hot = self.hot == Some(Hit::After(i));
                widgets::fill_rounded(r, *rect, 8.0 * d, widgets::col(if hot { widgets::RAISED_HOT } else { widgets::CARD }));
            }
            let cy = (rect[1] + rect[3]) / 2.0;
            widgets::draw_radio(r, rect[0] + 18.0 * d, cy, 16.0 * d, selected);
            let label = String::from(nv_text::t(AFTER_KEYS[i]));
            let lines = wrap_label(&mut self.text, &label, px(12.0), ((rect[2] - rect[0]) - 52.0 * d) as i32);
            let shown: Vec<String> = lines.into_iter().take(2).collect();
            let total = gfx::line_h(px(12.0)) * shown.len() as f32;
            for (j, line) in shown.iter().enumerate() {
                self.text.draw(r, line, px(12.0), rect[0] + 36.0 * d, cy - total / 2.0 + j as f32 * gfx::line_h(px(12.0)), widgets::col(widgets::TEXT_MAIN));
            }
        }
        widgets::heading(nv_text::t("importer.format"), px(11.0), l.head_format[0], head_y(l.head_format), r, &mut self.text);
        {
            let rect = l.format_btn;
            widgets::fill_rounded(r, rect, 8.0 * d, widgets::col(if self.hot == Some(Hit::FormatCycle) { widgets::RAISED_HOT } else { widgets::RAISED }));
            let fitted = self.text.fit(importer::FORMATS[self.format_idx.min(importer::FORMATS.len() - 1)].1, px(13.0), ((rect[2] - rect[0]) - 40.0 * d).max(8.0) as i32);
            let cy = (rect[1] + rect[3]) / 2.0;
            self.text.draw(r, &fitted, px(13.0), rect[0] + 12.0 * d, cy - gfx::line_h(px(13.0)) / 2.0, widgets::col(widgets::TEXT_MAIN));
            self.text.draw_right(r, "\u{203A}", px(16.0), rect[2] - 12.0 * d, cy - gfx::line_h(px(16.0)) / 2.0, widgets::col(widgets::TEXT_DIM));
        }
        {
            let fitted = self.text.fit(nv_text::t("importer.quality"), px(12.0), ((l.quality_label[2] - l.quality_label[0]) - 8.0 * d).max(8.0) as i32);
            self.text.draw(r, &fitted, px(12.0), l.quality_label[0], l.quality_label[1] + ((l.quality_label[3] - l.quality_label[1]) - gfx::line_h(px(12.0))) / 2.0, widgets::col(widgets::TEXT_DIM));
        }
        widgets::draw_textbox(r, &mut self.text, l.quality_field, &self.quality_ti, self.focus == Some(Field::Quality), self.hot == Some(Hit::QualityField), d);
        r.set_clip(Some(l.right));
        for (rect, label, on, hit) in [(l.toggle_edit, nv_text::t("importer.open_editor"), self.edit_after, Hit::ToggleEdit), (l.toggle_raw, nv_text::t("importer.raw_look"), self.raw_look, Hit::ToggleRaw)] {
            if self.hot == Some(hit) {
                widgets::fill_rounded(r, [rect[0] - 6.0 * d, rect[1] + 2.0 * d, rect[2] + 6.0 * d, rect[3] - 2.0 * d], 8.0 * d, widgets::col(0x1B1B1E));
            }
            let sw = [rect[2] - 44.0 * d, (rect[1] + rect[3]) / 2.0 - 11.0 * d, rect[2] - 4.0 * d, (rect[1] + rect[3]) / 2.0 + 11.0 * d];
            let lines = wrap_label(&mut self.text, label, px(12.0), ((sw[0] - rect[0]) - 12.0 * d).max(8.0) as i32);
            let shown: Vec<String> = lines.into_iter().take(2).collect();
            let total = gfx::line_h(px(12.0)) * shown.len() as f32;
            for (j, line) in shown.iter().enumerate() {
                self.text.draw(r, line, px(12.0), rect[0], (rect[1] + rect[3]) / 2.0 - total / 2.0 + j as f32 * gfx::line_h(px(12.0)), widgets::col(widgets::TEXT_MAIN));
            }
            widgets::draw_switch(r, sw, on);
        }
        widgets::draw_button(r, &mut self.text, l.show_folder_btn, nv_text::t("importer.show_folder"), BtnKind::Primary, self.hot == Some(Hit::ShowFolder), d);
        }
        r.set_clip(None);

        // Centre: in the SD / External tab there is no picture preview — the destination
        // cards and the checklist are the content. Everywhere else, the selected picture.
        if self.active_tab == SrcTab::Drive {
            Self::draw_transfer_centre(r, &l, &mut self.text, &self.dests, &self.plan, self.plan_building, self.focus, self.hot, &mut self.checklist_scroll, self.dest_drag, self.checklist_filter, d);
        } else {
        let pcx = (l.preview[0] + l.preview[2]) / 2.0;
        let pcy = (l.preview[1] + l.preview[3]) / 2.0;
        let inset = 12.0 * d;
        let area = [l.preview[0] + inset, l.preview[1] + inset, l.preview[2] - inset, l.preview[3] - inset];
        widgets::outline_rect(r, area, hair_t, widgets::col(widgets::RAISED));
        let mut drew_preview = false;
        let mut guide_rect = area;
        let tex_id = if uvc_live_now { ID_LIVE } else { ID_PREVIEW };
        if preview_ready || uvc_live_now {
            // `image_size_of` is the displayed (orientation-applied) size; the picture is fitted at
            // `zoom_pct` (100% = actual pixels) around the preview centre plus the pan offset.
            // In UVC live the texture is the capture thread's latest frame instead of the still's.
            if let Some((iw, ih)) = r.image_size_of(tex_id) {
                if iw > 0 && ih > 0 {
                    let fit = ((area[2] - area[0]) / iw as f32).min((area[3] - area[1]) / ih as f32);
                    let s = self.zoom_pct.map(|p| p / 100.0).unwrap_or(fit);
                    let (w, h) = (iw as f32 * s, ih as f32 * s);
                    let (cx2, cy2) = (pcx + self.pan.0, pcy + self.pan.1);
                    let dst = [cx2 - w / 2.0, cy2 - h / 2.0, cx2 + w / 2.0, cy2 + h / 2.0];
                    r.set_clip(Some(area));
                    let _ = r.draw_image(tex_id, dst, false);
                    r.set_clip(None);
                    drew_preview = true;
                    guide_rect = dst;
                    // The clicked autofocus spot, as corner brackets, while it is fresh.
                    if let Some((u, v, t)) = self.af_spot {
                        if t.elapsed().as_secs() < AF_SPOT_SECS {
                            let mx = dst[0] + u * (dst[2] - dst[0]);
                            let my = dst[1] + v * (dst[3] - dst[1]);
                            let hs = 24.0 * d;
                            let arm = 10.0 * d;
                            let th = (2.0 * d).max(1.0);
                            let ac = widgets::col(widgets::ACCENT);
                            for (sx, sy) in [(-1.0f32, -1.0f32), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                                let cx = mx + sx * hs;
                                let cy = my + sy * hs;
                                widgets::h_line(r, cx.min(cx - sx * arm), cx.max(cx - sx * arm), cy, th, ac);
                                widgets::v_line(r, cy.min(cy - sy * arm), cy.max(cy - sy * arm), cx, th, ac);
                            }
                        }
                    }
                }
            }
        }
        if !drew_preview {
            widgets::draw_icon(r, Icon::Picture, pcx, pcy - 26.0 * d, 34.0 * d, rgb(widgets::TEXT_FAINT, 0.55));
            if let Some(msg) = &centre_msg {
                let lines = wrap_all(&mut self.text, msg, px(13.0), ((l.preview[2] - l.preview[0]) - 48.0 * d).max(8.0) as i32);
                let shown: Vec<String> = lines.into_iter().take(2).collect();
                let total = gfx::line_h(px(13.0)) * shown.len() as f32;
                for (j, line) in shown.iter().enumerate() {
                    self.text.draw_centered(r, line, px(13.0), pcx, pcy + 12.0 * d - total / 2.0 + j as f32 * gfx::line_h(px(13.0)), widgets::col(widgets::TEXT_DIM));
                }
            }
        }
        // The Overlay card's composition guide over the fitted picture (the whole area while
        // no picture is up, so the guide is still there to compose against).
        if self.guide != Guide::Off {
            let gc = rgb(0xFFFFFF, 0.32);
            let (gw, gh) = ((guide_rect[2] - guide_rect[0]).max(1.0), (guide_rect[3] - guide_rect[1]).max(1.0));
            for (x1, y1, x2, y2) in guide_segments(self.guide, self.guide_flip_h, self.guide_flip_v) {
                draw_guide_line(r, guide_rect[0] + x1 * gw, guide_rect[1] + y1 * gh, guide_rect[0] + x2 * gw, guide_rect[1] + y2 * gh, hair_t, gc);
            }
        }
        // Double-click info bar over the live preview: camera model, battery, lens, flash, counters.
        if self.show_cam_info && self.active_tab == SrcTab::Camera {
            let get = |k: &str| self.cam_cfg.get(k).map(|(c, _)| c.clone()).filter(|s| !s.is_empty());
            let model = get("/main/status/cameramodel").unwrap_or_else(|| self.cam_names.get(self.cam_index).cloned().unwrap_or_default());
            let mut rows: Vec<String> = Vec::new();
            if !model.is_empty() {
                rows.push(format!("Model  {model}"));
            }
            for (label, key) in [
                ("Battery", "/main/status/batterylevel"),
                ("Lens", "/main/status/lensname"),
                ("Flash", "/main/settings/popupflash"),
                ("Shots left", "/main/status/availableshots"),
                ("Shutter count", "/main/status/shuttercounter"),
            ] {
                if let Some(v) = get(key) {
                    rows.push(format!("{label}  {v}"));
                }
            }
            if !rows.is_empty() {
                let lh = gfx::line_h(px(11.0));
                let bh = rows.len() as f32 * lh + 10.0 * d;
                let rect = [area[0], area[1], area[2], (area[1] + bh).min(area[3])];
                let _ = r.fill_rect(rect, rgb(0x000000, 0.62));
                for (j, row) in rows.iter().enumerate() {
                    self.text.draw(r, row, px(11.0), rect[0] + 10.0 * d, rect[1] + 5.0 * d + j as f32 * lh, widgets::col(widgets::TEXT_MAIN));
                }
            }
        }
        }
        // Camera mode: the LIVE badge top-left (in a still it reads "back to live view" and returns
        // there on click), and the floating shutter when the right panel is collapsed.
        if self.active_tab == SrcTab::Camera && l.live_badge[2] > l.live_badge[0] {
            let rect = l.live_badge;
            let fitted = self.text.fit(&badge_label, px(11.0), ((rect[2] - rect[0]) - 24.0 * d).max(8.0) as i32);
            let tw = self.text.width(&fitted, px(11.0)) as f32;
            let dot_w = if badge_live { 16.0 * d } else { 0.0 };
            let pill = [rect[0], rect[1], (rect[0] + tw + dot_w + 20.0 * d).min(rect[2]), rect[3]];
            let h = pill[3] - pill[1];
            widgets::fill_rounded(r, pill, h / 2.0, widgets::col(if badge_live { 0xB3372C } else if self.hot == Some(Hit::LiveBadge) { widgets::RAISED_HOT } else { widgets::RAISED }));
            let cy = (pill[1] + pill[3]) / 2.0;
            let mut tx = pill[0] + 10.0 * d;
            if badge_live {
                let ds = 6.0 * d;
                widgets::fill_rounded(r, [tx, cy - ds / 2.0, tx + ds, cy + ds / 2.0], ds / 2.0, widgets::col(0xFFFFFF));
                tx += 16.0 * d;
            }
            let tc = if badge_live { widgets::TEXT_MAIN } else { widgets::ACCENT };
            self.text.draw(r, &fitted, px(11.0), tx, cy - gfx::line_h(px(11.0)) / 2.0, widgets::col(tc));
        }
        if l.float_shutter[2] > l.float_shutter[0] {
            let rect = l.float_shutter;
            let (cx, cy) = ((rect[0] + rect[2]) / 2.0, (rect[1] + rect[3]) / 2.0);
            let rad = (rect[2] - rect[0]) / 2.0;
            let outer = if folder_only {
                widgets::CARD
            } else if self.hot == Some(Hit::FloatShutter) {
                widgets::WHITE_BTN_HOT
            } else {
                widgets::WHITE_BTN
            };
            widgets::fill_rounded(r, rect, rad, widgets::col(outer));
            let inner = rad * 0.62;
            let inner_c = if folder_only { widgets::TEXT_FAINT } else { 0x3A3A40 };
            widgets::fill_rounded(r, [cx - inner / 2.0, cy - inner / 2.0, cx + inner / 2.0, cy + inner / 2.0], inner / 2.0, widgets::col(inner_c));
        }
        // The picture info bar, camera view bar and film strip belong to the preview tabs;
        // the SD / External workspace takes their place.
        if self.active_tab != SrcTab::Drive {
        widgets::fill(r, l.info_bar, widgets::PANEL);
        widgets::h_line(r, l.info_bar[0], l.info_bar[2], l.info_bar[1], hair_t, hair);
        let iy = l.info_bar[1] + 5.0 * d;
        let bar_w = l.info_bar[2] - l.info_bar[0];
        let info_c = if has_item { widgets::col(widgets::TEXT_DIM) } else { widgets::col(widgets::TEXT_FAINT) };
        {
            // Three non-overlapping segments, so a narrow centre truncates instead of overlapping.
            let seg = bar_w / 3.0;
            let fitted = self.text.fit(&info_left, px(12.0), (seg - 20.0 * d).max(8.0) as i32);
            self.text.draw(r, &fitted, px(12.0), l.info_bar[0] + 14.0 * d, iy, info_c);
            let fitted = self.text.fit(&info_center, px(12.0), (seg - 16.0 * d).max(8.0) as i32);
            self.text.draw_centered(r, &fitted, px(12.0), l.info_bar[0] + seg * 1.5, iy, info_c);
            let fitted = self.text.fit(&info_right, px(12.0), (seg - 20.0 * d).max(8.0) as i32);
            self.text.draw_right(r, &fitted, px(12.0), l.info_bar[2] - 14.0 * d, iy, info_c);
        }
        {
            // The picture commands live in the right-click menu now; this faint hint says so.
            let fitted = self.text.fit(nv_text::t("importer.right_hint"), px(10.0), ((l.info_bar[2] - l.info_bar[0]) - 28.0 * d).max(8.0) as i32);
            self.text.draw_right(r, &fitted, px(10.0), l.info_bar[2] - 14.0 * d, l.info_bar[1] + 26.0 * d, widgets::col(widgets::TEXT_FAINT));
        }
        {
            // Zoom controls: [-] [FIT / %] [+]; the percent readout returns to fit when clicked.
            for (rect, hit) in [(l.zoom_out_btn, Hit::ZoomOut), (l.zoom_in_btn, Hit::ZoomIn)] {
                let hot = self.hot == Some(hit);
                widgets::fill_rounded(r, rect, 6.0 * d, widgets::col(if hot { widgets::RAISED_HOT } else { widgets::RAISED }));
                let glyph = if hit == Hit::ZoomOut { "\u{2212}" } else { "+" };
                let gy = rect[1] + ((rect[3] - rect[1]) - gfx::line_h(px(13.0))) / 2.0;
                self.text.draw_centered(r, glyph, px(13.0), (rect[0] + rect[2]) / 2.0, gy, widgets::col(widgets::TEXT_MAIN));
            }
            let rect = l.zoom_pct_btn;
            let hot = self.hot == Some(Hit::ZoomPct);
            widgets::fill_rounded(r, rect, 6.0 * d, widgets::col(if hot { widgets::RAISED_HOT } else { widgets::RAISED }));
            let pct_label = match self.zoom_pct {
                None => "FIT".to_string(),
                Some(p) => format!("{}%", p.round() as i32),
            };
            let fitted = self.text.fit(&pct_label, px(11.0), ((rect[2] - rect[0]) - 8.0 * d).max(8.0) as i32);
            let gy = rect[1] + ((rect[3] - rect[1]) - gfx::line_h(px(11.0))) / 2.0;
            self.text.draw_centered(r, &fitted, px(11.0), (rect[0] + rect[2]) / 2.0, gy, widgets::col(widgets::TEXT_DIM));
        }
        // Camera view control bar (between the preview/info bar and the film strip).
        if l.vc_bar[2] > l.vc_bar[0] {
            widgets::fill(r, l.vc_bar, widgets::PANEL);
            widgets::h_line(r, l.vc_bar[0], l.vc_bar[2], l.vc_bar[1], hair_t, hair);
            for (i, rect) in l.vc_btns.iter().enumerate() {
                let labels = &vc_labels;
                let on = (i == 0 && self.gp_live_req) || (i == 10 && self.overlay.is_some());
                let hot = self.hot == Some(Hit::VcBtn(i));
                let bg = if i == 11 {
                    if hot { 0xC0392B } else { 0x8E2F2F }
                } else if on {
                    widgets::ACCENT
                } else if hot {
                    widgets::RAISED_HOT
                } else {
                    widgets::RAISED
                };
                widgets::fill_rounded(r, *rect, 5.0 * d, widgets::col(bg));
                let fpx = px(if i == 11 { 9.0 } else { 10.0 });
                let fitted = self.text.fit(&labels[i], fpx, ((rect[2] - rect[0]) - 6.0 * d).max(8.0) as i32);
                let ty = rect[1] + ((rect[3] - rect[1]) - gfx::line_h(fpx)) / 2.0;
                self.text.draw_centered(r, &fitted, fpx, (rect[0] + rect[2]) / 2.0, ty, widgets::col(0xFFFFFF));
            }
        }
        widgets::fill(r, l.film_strip, widgets::PANEL);
        widgets::h_line(r, l.film_strip[0], l.film_strip[2], l.film_strip[1], hair_t, hair);
        if self.session.is_empty() {
            // Nothing has arrived yet: the empty slots the pictures will fill.
            let slot = 88.0 * d;
            let mut x = l.film_strip[0] + 12.0 * d;
            while x + slot <= l.film_strip[2] - 12.0 * d {
                widgets::outline_rounded(r, [x, l.film_strip[1] + 14.0 * d, x + slot, l.film_strip[1] + 14.0 * d + slot], 8.0 * d, hair_t, widgets::col(widgets::RAISED), widgets::col(widgets::CARD));
                x += slot + 8.0 * d;
            }
        }
        if !l.film_slots.is_empty() {
            r.set_clip(Some(l.film_strip));
            for (idx, rect) in &l.film_slots {
                let selected = self.selected == Some(*idx);
                let hot = self.hot == Some(Hit::Film(*idx));
                let img_rect = if selected {
                    let t = 1.5 * d;
                    widgets::outline_rounded(r, *rect, 8.0 * d, t, widgets::col(widgets::ACCENT), widgets::col(widgets::CARD));
                    [rect[0] + t, rect[1] + t, rect[2] - t, rect[3] - t]
                } else if hot {
                    let t = 1.0 * d;
                    widgets::outline_rounded(r, *rect, 8.0 * d, t, widgets::col(0x3A3A40), widgets::col(widgets::CARD));
                    [rect[0] + t, rect[1] + t, rect[2] - t, rect[3] - t]
                } else {
                    widgets::fill_rounded(r, *rect, 8.0 * d, widgets::col(widgets::CARD));
                    *rect
                };
                match r.thumb_size(Self::thumb_id(*idx)) {
                    Some((tw, th)) if tw > 0 && th > 0 => {
                        // Cover the square slot (centre-cropped), clipped to the slot.
                        let s = ((img_rect[2] - img_rect[0]) / tw as f32).max((img_rect[3] - img_rect[1]) / th as f32);
                        let (dw, dh) = (tw as f32 * s, th as f32 * s);
                        let cx = (img_rect[0] + img_rect[2]) / 2.0;
                        let cy = (img_rect[1] + img_rect[3]) / 2.0;
                        // Clip to the slot and to the strip, so a slot scrolling in/out never paints over a panel.
                        let clip = [img_rect[0].max(l.film_strip[0]), img_rect[1].max(l.film_strip[1]), img_rect[2].min(l.film_strip[2]), img_rect[3].min(l.film_strip[3])];
                        r.set_clip(Some(clip));
                        let _ = r.draw_thumb(Self::thumb_id(*idx), [cx - dw / 2.0, cy - dh / 2.0, cx + dw / 2.0, cy + dh / 2.0]);
                        r.set_clip(Some(l.film_strip));
                    }
                    _ => {
                        let cx = (img_rect[0] + img_rect[2]) / 2.0;
                        let cy = (img_rect[1] + img_rect[3]) / 2.0;
                        widgets::draw_icon(r, Icon::Picture, cx, cy, 26.0 * d, rgb(widgets::TEXT_FAINT, 0.55));
                    }
                }
                if selected {
                    let ds = 5.0 * d;
                    let (cx, cy) = (rect[2] - 11.0 * d, rect[1] + 11.0 * d);
                    widgets::fill_rounded(r, [cx - ds / 2.0, cy - ds / 2.0, cx + ds / 2.0, cy + ds / 2.0], ds / 2.0, widgets::col(0xFFFFFF));
                }
                // Kept (pinned against bulk-save + clear and Clear session): green dot, bottom
                // right, where the selected item's white dot is not.
                if self.session.get(*idx).is_some_and(|it| it.kept) {
                    let ds = 7.0 * d;
                    let (cx, cy) = (rect[2] - 11.0 * d, rect[3] - 11.0 * d);
                    widgets::fill_rounded(r, [cx - ds / 2.0, cy - ds / 2.0, cx + ds / 2.0, cy + ds / 2.0], ds / 2.0, widgets::col(widgets::GREEN));
                }
            }
            r.set_clip(None);
        }

        }
        // The panel collapse arrows straddle each divider (session state only; a collapsed panel is
        // its 12-dip edge with the arrow pointing back out).
        for (rect, glyph, hit) in [
            (l.toggle_left_btn, if self.left_collapsed { "\u{203A}" } else { "\u{2039}" }, Hit::ToggleLeft),
            (l.toggle_right_btn, if self.right_collapsed { "\u{2039}" } else { "\u{203A}" }, Hit::ToggleRight),
        ] {
            let hot = self.hot == Some(hit);
            widgets::fill_rounded(r, rect, (rect[2] - rect[0]) / 2.0, widgets::col(if hot { widgets::RAISED_HOT } else { widgets::RAISED }));
            self.text.draw_centered(r, glyph, px(15.0), (rect[0] + rect[2]) / 2.0, (rect[1] + rect[3]) / 2.0 - gfx::line_h(px(15.0)) / 2.0, widgets::col(if hot { widgets::TEXT_MAIN } else { widgets::TEXT_DIM }));
        }

        // Bottom status bar.
        widgets::fill(r, l.bottom, widgets::PANEL);
        widgets::h_line(r, l.bottom[0], l.bottom[2], l.bottom[1], hair_t, hair);
        {
            let fitted = self.text.fit(&self.status_bottom.clone(), px(12.0), ((l.bottom[2] - l.bottom[0]) - 24.0 * d).max(8.0) as i32);
            self.text.draw(r, &fitted, px(12.0), l.bottom[0] + 12.0 * d, l.bottom[1] + ((l.bottom[3] - l.bottom[1]) - gfx::line_h(px(12.0))) / 2.0, widgets::col(widgets::TEXT_DIM));
        }

        if let Some(tip) = self.tip.clone() {
            Self::draw_tip_box(r, &mut self.text, &tip, self.size.0 as f32, self.size.1 as f32, d);
        }
        if self.show_help {
            let lines = Self::help_lines(&mut self.text, self.size.0 as f32, d);
            Self::draw_help_box(r, &mut self.text, &lines, self.size.0 as f32, self.size.1 as f32, d);
        }
        self.text.end_frame(r);
        let _ = r.end();
    }
}

/// A disclosure triangle built from horizontal strips (down when the card is open, right when closed).
pub(super) fn draw_disclosure(r: &mut Renderer, cx: f32, cy: f32, size: f32, open: bool, color: [f32; 4]) {
    let n = 6usize;
    let step = size / n as f32;
    for i in 0..n {
        let f = i as f32 / n as f32;
        let w = size * (1.0 - f);
        if open {
            let _ = r.fill_rect([cx - w / 2.0, cy - size / 2.0 + i as f32 * step, cx + w / 2.0, cy - size / 2.0 + (i as f32 + 1.0) * step], color);
        } else {
            let _ = r.fill_rect([cx - size / 2.0 + i as f32 * step, cy - w / 2.0, cx - size / 2.0 + (i as f32 + 1.0) * step, cy + w / 2.0], color);
        }
    }
}

/// Linear interpolation between two sRGB hex colours (for the EV zone scale).
pub(super) fn mix_hex(a: u32, b: u32, t: f32) -> u32 {
    let ch = |x: u32, y: u32| -> u32 { ((x as f32) + ((y as f32) - (x as f32)) * t).round() as u32 };
    let (r, g, bl) = (ch((a >> 16) & 0xFF, (b >> 16) & 0xFF), ch((a >> 8) & 0xFF, (b >> 8) & 0xFF), ch(a & 0xFF, b & 0xFF));
    (r << 16) | (g << 8) | bl
}

/// A secondary source row in the left panel: card fill, its icon at the left, the label beside it.
/// `dim` greys the whole row (a control this source cannot use, e.g. the shutter when only a
/// watched folder feeds the preview).
pub(super) fn src_row(r: &mut Renderer, t: &mut Text, d: f32, rect: [f32; 4], icon: Icon, label: &str, hot: bool, dim: bool) {
    let px = (13.0 * d).round() as i32;
    widgets::fill_rounded(r, rect, 8.0 * d, widgets::col(if dim { widgets::CARD } else if hot { widgets::RAISED_HOT } else { widgets::CARD }));
    let cy = (rect[1] + rect[3]) / 2.0;
    let icon_c = if dim { widgets::TEXT_FAINT } else if hot { widgets::TEXT_MAIN } else { widgets::TEXT_DIM };
    widgets::draw_icon(r, icon, rect[0] + 20.0 * d, cy, 18.0 * d, widgets::col(icon_c));
    let fitted = t.fit(label, px, ((rect[2] - rect[0]) - 52.0 * d).max(8.0) as i32);
    let text_c = if dim { widgets::TEXT_FAINT } else { widgets::TEXT_MAIN };
    t.draw(r, &fitted, px, rect[0] + 44.0 * d, cy - gfx::line_h(px) / 2.0, widgets::col(text_c));
}
