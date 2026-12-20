//! Hover tooltips and the F1 help page.

use super::*;
use super::types::*;

impl App {
    // ---------------------------------------------------------------------------------------------- tooltips

    /// The pointer moved: forget a hint that no longer fits, and wait for the pointer to rest on
    /// whatever is under it now (the gallery's hints work the same way).
    pub(super) fn tip_move(&mut self, x: i32, y: i32) {
        let key = self.tip_at(x, y).map(|t| t.0).unwrap_or(0);
        if key != 0 && self.tip.as_ref().map(|t| t.key) == Some(key) {
            return;
        }
        self.tip_hide();
        self.tip_wait = key;
        if key != 0 {
            nv_win::set_timer(self.hwnd, TIMER_TIP, TIP_DELAY_MS);
        }
    }

    pub(super) fn tip_hide(&mut self) {
        nv_win::kill_timer(self.hwnd, TIMER_TIP);
        self.tip_wait = 0;
        if self.tip.take().is_some() {
            invalidate(self.hwnd);
        }
    }

    /// The pointer has rested: show the hint of what is under it.
    pub(super) fn tip_tick(&mut self) {
        nv_win::kill_timer(self.hwnd, TIMER_TIP);
        let (x, y) = self.last_mouse;
        if let Some((key, lines)) = self.tip_at(x, y) {
            if key == self.tip_wait {
                self.tip = Some(Tip { key, lines, at: (x as f32, y as f32) });
                invalidate(self.hwnd);
            }
        }
    }

    /// What the pointer is on, if it has a hint: a stable key and the lines to show.
    pub(super) fn tip_at(&self, x: i32, y: i32) -> Option<(u64, Vec<String>)> {
        if self.show_help {
            return None;
        }
        let l = self.layout();
        let (fx, fy) = (x as f32, y as f32);
        // A film-strip slot: the picture's name and its facts (its hit would say the same, but the
        // fingerprinted lines are the useful part).
        if let Some((idx, _)) = l.film_slots.iter().find(|(_, r)| gfx::contains(*r, fx, fy)) {
            if let Some(it) = self.session.get(*idx) {
                let mut facts = it.source.name().to_string();
                if it.width > 0 && it.height > 0 {
                    facts = format!("{} · {}x{}", facts, it.width, it.height);
                }
                facts = format!("{} · {}", facts, it.time);
                let lines = vec![it.label.clone(), facts];
                return Some((key_of(&["film", &it.label]), lines));
            }
        }
        if self.active_tab == SrcTab::Drive && gfx::contains(l.src_field, fx, fy) {
            let lines = vec![nv_text::t("transfer.src_folder").to_string(), self.src_ti.text()];
            return Some((key_of(&["src"]), lines));
        }
        match self.hit_at(x, y) {
            Some(hit) => {
                let lines = self.tip_for_hit(hit);
                if lines.is_empty() {
                    None
                } else {
                    Some((key_of(&[&format!("{hit:?}")]), lines))
                }
            }
            None => {
                if self.active_tab != SrcTab::Drive && gfx::contains(l.preview, fx, fy) {
                    let key = if self.live_active() { "prev-live" } else { "prev-still" };
                    let txt = if self.live_active() { "importer.tip_preview_live" } else { "importer.tip_preview_still" };
                    Some((key_of(&[key]), vec![nv_text::t(txt).to_string()]))
                } else {
                    None
                }
            }
        }
    }

    /// The tooltip lines for one hit target: its name (or what it does) and, where it has one, its key.
    pub(super) fn tip_for_hit(&self, hit: Hit) -> Vec<String> {
        use nv_core::keys::ImporterAction as IA;
        let t = nv_text::t;
        let mut v: Vec<String> = Vec::new();
        macro_rules! line {
            ($first:expr, $key:expr) => {{
                v = vec![$first.to_string()];
                if !$key.is_empty() {
                    v.push($key.to_string());
                }
            }};
        }
        match hit {
            Hit::Back => line!(t("importer.back"), ""),
            Hit::Close => line!(t("importer.close"), "Esc"),
            Hit::Tab(i) => {
                let tabs = [IA::TabScreen, IA::TabClipboard, IA::TabFiles, IA::TabDrive, IA::TabCamera];
                let h = self.keys.hint(tabs[i.min(4)]);
                line!(t(TAB_KEYS[i.min(4)]), &h)
            }
            Hit::ShotRegion => line!(t("importer.shot_region"), &self.keys.hint(IA::ShotRegion)),
            Hit::ShotFull => line!(t("importer.shot_full"), &self.keys.hint(IA::ShotFull)),
            Hit::ClipBtn => line!(t("importer.clipboard"), &self.keys.hint(IA::ImportClipboard)),
            Hit::StageSave => line!(t("importer.stage_save"), ""),
            Hit::StageSaveClear => line!(t("importer.stage_save_clear"), ""),
            Hit::StageNameMode => line!(t(if self.stage_name_original { "importer.stage_name_original" } else { "importer.stage_name_pattern" }), ""),
            Hit::StageClear => line!(t("importer.stage_clear"), ""),
            Hit::FileBtn => line!(t("importer.from_file"), &self.keys.hint(IA::ImportFile)),
            Hit::FolderBtn => line!(t("importer.from_folder"), ""),
            Hit::ScannerBtn => line!(t("importer.scanner"), ""),
            Hit::DriveRow(i) => {
                if let Some(d) = self.drives.get(i) {
                    let mut facts = t(d.kind_key()).to_string();
                    if let Some(g) = d.free_gb {
                        facts = format!("{} · {}", facts, nv_text::tf("importer.drive_free", &[&format!("{g:.0}")]));
                    }
                    facts = format!("{} · {}", facts, nv_text::tf("importer.drive_pictures", &[&d.pics]));
                    v = vec![d.root.display().to_string(), facts];
                }
            }
            Hit::DriveRefresh => line!(t("importer.drive_refresh"), ""),
            Hit::SrcBrowse | Hit::DestBrowse(_) | Hit::BrowseFolder | Hit::BrowseTether => line!(t("importer.browse"), ""),
            Hit::DriveAddDest => line!(t("transfer.add_location"), ""),
            Hit::DriveOrderCycle => {
                let k = match self.transfer_order {
                    importer::TransferOrder::Card => "transfer.order_card",
                    importer::TransferOrder::Name => "transfer.order_name",
                    importer::TransferOrder::Size => "transfer.order_size",
                    importer::TransferOrder::Type => "transfer.order_type",
                };
                line!(&nv_text::tf("transfer.order_label", &[&t(k)]), "");
            }
            Hit::DriveModeCycle => line!(&nv_text::tf("transfer.mode_label", &[&t(self.transfer_mode.key())]), ""),
            Hit::DriveBuild => line!(t("transfer.build"), &self.keys.hint(IA::PrimaryEnter)),
            Hit::DriveStart => line!(t(if self.plan.is_some() { "transfer.resume" } else { "transfer.start" }), &self.keys.hint(IA::PrimaryEnter)),
            Hit::DrivePause => line!(t("transfer.pause"), ""),
            Hit::DriveCancel => line!(t("transfer.cancel"), ""),
            Hit::DriveExport => line!(t("transfer.export"), ""),
            Hit::DriveOpenLogs => line!(t("transfer.open_logs"), ""),
            Hit::DriveOverwrite => line!(t(if self.overwrite { "transfer.overwrite_on" } else { "transfer.overwrite_off" }), ""),
            Hit::ChecklistFilter => {
                let names = ["transfer.rows_all", "transfer.rows_problem", "transfer.state_pending", "transfer.state_done", "transfer.rows_current"];
                line!(t(names[self.checklist_filter.min(4)]), "");
            }
            Hit::DestDrag(i) => v = vec![t("importer.tip_dest_grip").to_string(), nv_text::tf("transfer.dest_n", &[&(i + 1)])],
            Hit::DestExplorer(i) => {
                v = vec![t("importer.tip_dest_explorer").to_string()];
                if let Some(d) = self.dests.get(i) {
                    v.push(d.root().display().to_string());
                }
            }
            Hit::DestRemove(_) => line!(t("importer.tip_dest_remove"), ""),
            Hit::DestFilter(i) => {
                if let Some(d) = self.dests.get(i) {
                    line!(&nv_text::tf("importer.tip_dest_filter", &[&t(d.filter.key())]), "");
                }
            }
            Hit::DestToggle(_) => line!(t("importer.tip_dest_toggle"), ""),
            Hit::CamShoot => line!(t("importer.cam_shoot"), &self.keys.hint(IA::Shutter)),
            Hit::CamWatch => line!(t(if self.watch.is_some() { "importer.cam_stop" } else { "importer.cam_watch" }), ""),
            Hit::TetherField => v = vec![t("importer.tip_tether").to_string(), self.tether_ti.text()],
            Hit::FolderField => v = vec![t("importer.tip_folder_field").to_string(), self.folder_ti.text()],
            Hit::NameField => line!(t("importer.names_hint"), ""),
            Hit::QualityField => line!(t("importer.quality"), ""),
            Hit::After(i) => line!(t(AFTER_KEYS[i.min(2)]), ""),
            Hit::FormatCycle => {
                let label = importer::FORMATS[self.format_idx.min(importer::FORMATS.len() - 1)].1;
                v = vec![t("importer.format").to_string(), label.to_string()];
            }
            Hit::ToggleEdit => line!(t("importer.open_editor"), ""),
            Hit::ToggleRaw => line!(t("importer.raw_look"), ""),
            Hit::ShowFolder => line!(t("importer.show_folder"), ""),
            Hit::ToggleLeft => line!(t("importer.tip_panel_left"), &self.keys.hint(IA::ToggleLeftPanel)),
            Hit::ToggleRight => line!(t("importer.tip_panel_right"), &self.keys.hint(IA::ToggleRightPanel)),
            Hit::LiveBadge => line!(t("importer.back_live"), ""),
            Hit::FloatShutter | Hit::ShutterCard => {
                if self.folder_only() {
                    line!(t("importer.live_shoot_at_camera"), "")
                } else {
                    line!(t("importer.cam_shoot"), &self.keys.hint(IA::Shutter))
                }
            }
            Hit::CardHead(i) => v = vec![t(CARD_TITLES[i.min(9)]).to_string(), t("importer.tip_showhide").to_string()],
            Hit::ScopeBtn(i) => line!(t("importer.tip_scope"), ["HIST", "WAVE", "RGB", "VEC"].get(i).copied().unwrap_or("")),
            Hit::VcBtn(i) => {
                let keys = [
                    "importer.tip_vc_live",
                    "importer.tip_vc_rotl",
                    "importer.tip_vc_rotr",
                    "importer.tip_vc_fliph",
                    "importer.tip_vc_flipv",
                    "importer.tip_vc_fbigin",
                    "importer.tip_vc_fsmallin",
                    "importer.tip_vc_af",
                    "importer.tip_vc_fsmallout",
                    "importer.tip_vc_fbigout",
                    "importer.tip_vc_overlay",
                    "importer.tip_vc_shoot",
                ];
                let hint = match i {
                    0 => self.keys.hint(IA::LiveToggle),
                    5 => self.keys.hint(IA::FocusNearBig),
                    6 => self.keys.hint(IA::FocusNearSmall),
                    7 => self.keys.hint(IA::CentreAf),
                    8 => self.keys.hint(IA::FocusFarSmall),
                    9 => self.keys.hint(IA::FocusFarBig),
                    10 => self.keys.hint(IA::OverlayCycle),
                    11 => self.keys.hint(IA::Shutter),
                    _ => String::new(),
                };
                if i < keys.len() {
                    line!(t(keys[i]), &hint);
                }
            }
            Hit::CamCycle(_) => {
                v = vec![t("importer.tip_cam_cycle").to_string()];
                if let Some(n) = self.cam_names.get(self.cam_index) {
                    v.push(n.clone());
                }
            }
            Hit::CfgBtn(row, _) => {
                v = vec![t(CFG_ROWS[row.min(5)].1).to_string()];
                let cur = CFG_ROWS[row.min(5)].0;
                let val = self.cam_cfg.get(cur).map(|(c, _)| c.clone()).filter(|s| !s.is_empty()).unwrap_or_else(|| "\u{2014}".to_string());
                v.push(format!("{}: {}", t("importer.tip_cfg"), val));
            }
            Hit::ShootBtn(idx) => {
                let labels = ["importer.shoot_timer", "importer.shoot_burst", "importer.shoot_brackets", "importer.shoot_brstep", "importer.shoot_dest"];
                let vals = [self.timer_secs.to_string(), self.burst_count.to_string(), self.bracket_count.to_string(), self.bracket_step.to_string(), nv_text::t(self.cap_dest.key()).to_string()];
                let row = (idx / 2).min(4);
                v = vec![t(labels[row]).to_string(), format!("{}: {}", t("importer.tip_shoot_step"), vals[row])];
            }
            Hit::WinUsbBtn => v = vec![t("importer.winusb_driver").to_string(), t("importer.winusb_hint").to_string()],
            Hit::LeftHead(i) => v = vec![t(["importer.meta_editor", "importer.keywords", "importer.image_info"][i.min(2)]).to_string(), t("importer.tip_showhide").to_string()],
            Hit::MetaField(i) => {
                let labels = ["importer.meta_title", "importer.meta_desc", "importer.meta_creator", "importer.meta_copyright", "importer.keywords_ph"];
                v = vec![t(labels[i.min(4)]).to_string()];
            }
            Hit::MetaFromCam => line!(t("importer.from_camera"), ""),
            Hit::VideoCard => {
                if self.recording {
                    line!(t("importer.tip_video_stop"), &self.keys.hint(IA::RecordVideo))
                } else if self.uvc_active || self.gp_tool {
                    line!(t("importer.tip_video"), &self.keys.hint(IA::RecordVideo))
                } else {
                    v = vec![t("importer.tip_video").to_string(), t("importer.video_none").to_string()];
                }
            }
            Hit::FocusBtn(i) => {
                let keys = ["importer.tip_vc_fbigin", "importer.tip_vc_fsmallin", "importer.tip_vc_fsmallout", "importer.tip_vc_fbigout"];
                let acts = [IA::FocusNearBig, IA::FocusNearSmall, IA::FocusFarSmall, IA::FocusFarBig];
                let h = self.keys.hint(acts[i.min(3)]);
                line!(t(keys[i.min(3)]), &h);
            }
            Hit::GuideCycle => {
                let h = self.keys.hint(IA::GuideCycle);
                v = vec![t(self.guide.key()).to_string(), t("importer.guide_cycle_tip").to_string()];
                if !h.is_empty() {
                    v.push(h);
                }
            }
            Hit::GuideFlipH => line!(t("importer.guide_fliph"), &self.keys.hint(IA::GuideFlipH)),
            Hit::GuideFlipV => line!(t("importer.guide_flipv"), &self.keys.hint(IA::GuideFlipV)),
            Hit::ToggleUvc => line!(t("importer.tip_live_switch"), ""),
            Hit::UvcNext => {
                v = vec![t("importer.tip_uvc_next").to_string()];
                if let Some(n) = self.uvc_device.clone() {
                    v.push(n);
                }
            }
            Hit::ZoomOut => line!(t("importer.tip_zoom_out"), &self.keys.hint(IA::ZoomOut)),
            Hit::ZoomPct => line!(t("importer.tip_zoom_fit"), &self.keys.hint(IA::ZoomFit)),
            Hit::ZoomIn => line!(t("importer.tip_zoom_in"), &self.keys.hint(IA::ZoomIn)),
            Hit::Film(_) => {}
        }
        v
    }

    /// Draw the tooltip (the last thing in the frame, before the text flush). An associated
    /// function over disjoint fields, so `draw` can call it while holding the renderer borrow.
    pub(super) fn draw_tip_box(r: &mut Renderer, text: &mut Text, tip: &Tip, w: f32, h: f32, d: f32) {
        let font = (12.0 * d).round() as i32;
        let lh = gfx::line_h(font);
        let tw = tip.lines.iter().map(|l| text.width(l, font)).max().unwrap_or(0) as f32 + 20.0 * d;
        let th = tip.lines.len() as f32 * lh + 12.0 * d;
        let mut x = tip.at.0 + 14.0 * d;
        let mut y = tip.at.1 + 20.0 * d;
        if x + tw > w - 4.0 * d {
            x = (w - tw - 4.0 * d).max(4.0 * d);
        }
        if y + th > h - 4.0 * d {
            y = (tip.at.1 - th - 8.0 * d).max(4.0 * d);
        }
        let rect = [x, y, x + tw, y + th];
        let _ = r.fill_rect([rect[0] + 2.0 * d, rect[1] + 3.0 * d, rect[2] + 2.0 * d, rect[3] + 3.0 * d], rgb(0x000000, 0.35));
        widgets::outline_rounded(r, rect, 7.0 * d, (1.0 * d).max(1.0), widgets::col(0x3A3A40), widgets::col(0x161618));
        for (i, l) in tip.lines.iter().enumerate() {
            let c = if i == 0 { widgets::col(widgets::TEXT_MAIN) } else { widgets::col(widgets::TEXT_DIM) };
            text.draw(r, l, font, rect[0] + 10.0 * d, rect[1] + 6.0 * d + i as f32 * lh, c);
        }
    }

    /// The F1 page's lines, wrapped to the window width.
    pub(super) fn help_lines(text: &mut Text, w: f32, d: f32) -> Vec<String> {
        let font = (12.0 * d).round() as i32;
        let max_w = ((w * 0.72) as i32).min((640.0 * d) as i32).max((240.0 * d) as i32);
        let mut lines: Vec<String> = Vec::new();
        for seg in nv_text::t("importer.help").split('\n') {
            if seg.trim().is_empty() {
                lines.push(String::new());
            } else {
                lines.extend(wrap_all(text, seg, font, max_w));
            }
        }
        lines
    }

    /// The F1 page: the shortcuts, over the middle of the window (any key or click puts it away).
    pub(super) fn draw_help_box(r: &mut Renderer, text: &mut Text, lines: &[String], w: f32, h: f32, d: f32) {
        let font = (12.0 * d).round() as i32;
        let lh = gfx::line_h(font);
        let tw = lines.iter().map(|l| text.width(l, font)).max().unwrap_or(0) as f32 + 32.0 * d;
        let th = lines.len() as f32 * lh + 28.0 * d;
        let x = ((w - tw) / 2.0).max(4.0 * d);
        let y = ((h - th) / 2.0).max(4.0 * d);
        let rect = [x, y, x + tw.min(w - 8.0 * d), y + th.min(h - 8.0 * d)];
        let _ = r.fill_rect([0.0, 0.0, w, h], rgb(0x000000, 0.45));
        let _ = r.fill_rect([rect[0] + 3.0 * d, rect[1] + 4.0 * d, rect[2] + 3.0 * d, rect[3] + 4.0 * d], rgb(0x000000, 0.4));
        widgets::outline_rounded(r, rect, 10.0 * d, (1.0 * d).max(1.0), widgets::col(0x3A3A40), widgets::col(0x141416));
        for (i, l) in lines.iter().enumerate() {
            let c = if i == 0 { widgets::col(widgets::TEXT_MAIN) } else { widgets::col(widgets::TEXT_DIM) };
            text.draw(r, l, font, rect[0] + 16.0 * d, rect[1] + 14.0 * d + i as f32 * lh, c);
        }
    }
}
