//! The window layout (every rectangle of one frame) and hit-testing against it.

use super::*;
use super::types::*;

impl App {
    // ---------------------------------------------------------------------------------------------- layout

    pub(super) fn layout(&self) -> Layout {
        let d = self.dpi;
        let (w, h) = (self.size.0 as f32, self.size.1 as f32);
        let wd = w / d;
        let (top_h, bot_h) = (48.0 * d, 28.0 * d);
        let left_w = (if wd < 760.0 { 176.0 } else { 236.0 }) * d;
        let right_w = (if wd < 760.0 { 196.0 } else { 248.0 }) * d;
        let top = [0.0, 0.0, w, top_h];
        let bottom = [0.0, h - bot_h, w, h];
        // The source tab bar under the title bar, full width, ~54 dip tall (icon over label per tab).
        let tab_h = 54.0 * d;
        let tab_bar = [0.0, top_h, w, top_h + tab_h];
        let content_top = top_h + tab_h;
        let tab_w = w / 5.0;
        let mut tab_btns = Vec::new();
        for i in 0..5 {
            tab_btns.push([i as f32 * tab_w, top_h, (i as f32 + 1.0) * tab_w, top_h + tab_h]);
        }
        // A collapsed panel keeps only its 12-dip grab edge; the centre takes the rest.
        let left_eff = if self.left_collapsed { 12.0 * d } else { left_w };
        let right_eff = if self.right_collapsed { 12.0 * d } else { right_w };
        let left = [0.0, content_top, left_eff, h - bot_h];
        let right = [w - right_eff, content_top, w, h - bot_h];
        let mid_y = (content_top + (h - bot_h)) / 2.0;
        let toggle_left_btn = [(left_eff - 13.0 * d).max(0.0), mid_y - 17.0 * d, left_eff + 13.0 * d, mid_y + 17.0 * d];
        let toggle_right_btn = [w - right_eff - 13.0 * d, mid_y - 17.0 * d, (w - right_eff + 13.0 * d).min(w), mid_y + 17.0 * d];

        // The side panels have fixed content of their own, so a short window (a small size, or a large DPI
        // where 800 physical px are fewer dip) squeezes them: four tiers by the window's dip height --
        // micro (<470), mini (<540), compact (<680) and normal -- chosen here, used by every row below.
        let hd = h / d;
        let tier = if hd < 470.0 { 0 } else if hd < 540.0 { 1 } else if hd < 680.0 { 2 } else { 3 };
        let head_h = [11.0, 12.0, 14.0, 16.0][tier];
        let prim_h = [30.0, 34.0, 38.0, 44.0][tier];
        let src_h = [22.0, 26.0, 28.0, 32.0][tier];
        let src_step = [23.0, 28.0, 31.0, 35.0][tier];
        let count_h = [26.0, 30.0, 34.0, 38.0][tier];
        let field_h = [24.0, 26.0, 28.0, 30.0][tier];
        let hint_h = [11.0, 12.0, 13.0, 14.0][tier];

        // Left panel: the active tab's sources first (inactive tabs' rects stay empty, so neither
        // hit-testing nor drawing sees them), then OUTPUT and ACTIVITY below, on every tab.
        let pad = 14.0 * d;
        let ix = pad;
        let iw = left_w - 2.0 * pad;
        let empty = [0.0, 0.0, 0.0, 0.0];
        let (mut btn_shot_region, mut btn_shot_full, mut screen_hint, mut btn_clipboard, mut clip_status_rect) =
            (empty, empty, empty, empty, empty);
        let (mut stage_info_rect, mut btn_stage_save, mut btn_stage_save_clear, mut btn_stage_name, mut btn_stage_clear) =
            (empty, empty, empty, empty, empty);
        let (mut btn_file, mut btn_folder, mut btn_scanner, mut btn_cam_shoot, mut btn_watch) = (empty, empty, empty, empty, empty);
        let (mut tether_label, mut tether_field, mut browse_tether_btn, mut cam_head, mut cam_list) =
            (empty, empty, empty, empty, empty);
        let (mut drive_head, mut btn_drive_refresh, mut drive_list, mut btn_drive_add_dest, mut btn_drive_order, mut btn_drive_mode, mut btn_drive_build, mut btn_drive_start, mut btn_drive_pause, mut btn_drive_cancel, mut btn_drive_export, mut btn_drive_open_logs, mut drive_hint) =
            (empty, empty, empty, empty, empty, empty, empty, empty, empty, empty, empty, empty, empty);
        let (mut src_field, mut btn_src_browse) = (empty, empty);
        let mut drive_rows: Vec<(usize, [f32; 4])> = Vec::new();
        let browse_w = 72.0 * d;
        let mut y = content_top + [4.0, 6.0, 8.0, 10.0][tier] * d;
        match self.active_tab {
            SrcTab::Screen => {
                btn_shot_region = [ix, y, ix + iw, y + prim_h * d];
                y += (prim_h + 6.0) * d;
                btn_shot_full = [ix, y, ix + iw, y + src_h * d];
                y += (src_h + 8.0) * d;
                let hint_area_h = [40.0, 48.0, 58.0, 70.0][tier];
                screen_hint = [ix, y, ix + iw, y + hint_area_h * d];
                y += (hint_area_h + 6.0) * d;
            }
            SrcTab::Clipboard => {
                btn_clipboard = [ix, y, ix + iw, y + prim_h * d];
                y += (prim_h + 6.0) * d;
                let status_h = [28.0, 30.0, 32.0, 36.0][tier];
                clip_status_rect = [ix, y, ix + iw, y + status_h * d];
                y += (status_h + 4.0) * d;
                stage_info_rect = [ix, y, ix + iw, y + hint_h * d];
                y += (hint_h + 6.0) * d;
                btn_stage_save = [ix, y, ix + iw, y + src_h * d];
                y += src_step * d;
                btn_stage_save_clear = [ix, y, ix + iw, y + src_h * d];
                y += src_step * d;
                btn_stage_name = [ix, y, ix + iw, y + src_h * d];
                y += src_step * d;
                btn_stage_clear = [ix, y, ix + iw, y + src_h * d];
                y += (src_h + 6.0) * d;
            }
            SrcTab::File => {
                btn_file = [ix, y, ix + iw, y + src_h * d];
                y += src_step * d;
                btn_folder = [ix, y, ix + iw, y + src_h * d];
                y += src_step * d;
                btn_scanner = [ix, y, ix + iw, y + src_h * d];
                y += (src_step + 2.0) * d;
            }
            SrcTab::Drive => {
                // Heading + Refresh, the source drives (compact rows, at most four laid out),
                // then the transfer controls: add a location, file order, strategy, build the
                // checklist, start / pause / cancel, export + logs, and the ROBOCOPY hint.
                // The destinations themselves are edited on their cards in the centre.
                drive_head = [ix, y, ix + iw - 76.0 * d, y + head_h * d];
                btn_drive_refresh = [ix + iw - 72.0 * d, y - 3.0 * d, ix + iw, y + head_h * d + 3.0 * d];
                y += (head_h + 6.0) * d;
                // The source itself: any folder (typed or browsed) — the drive rows below are
                // shortcuts that fill this field with a drive root.
                src_field = [ix, y, ix + iw - browse_w - 6.0 * d, y + field_h * d];
                btn_src_browse = [ix + iw - browse_w, y, ix + iw, y + field_h * d];
                y += (field_h + 6.0) * d;
                let row_h = [30.0, 34.0, 38.0, 42.0][tier];
                let shown = self.drives.len().min(3).max(1);
                drive_list = [ix, y, ix + iw, y + shown as f32 * (row_h + 5.0) * d];
                for i in 0..self.drives.len().min(3) {
                    let ry = y + i as f32 * (row_h + 5.0) * d;
                    drive_rows.push((i, [ix, ry, ix + iw, ry + row_h * d]));
                }
                y += (shown as f32 * (row_h + 5.0) + 4.0) * d;
                btn_drive_add_dest = [ix, y, ix + iw, y + src_h * d];
                y += src_step * d;
                btn_drive_order = [ix, y, ix + iw, y + src_h * d];
                y += src_step * d;
                btn_drive_mode = [ix, y, ix + iw, y + src_h * d];
                y += (src_step + 2.0) * d;
                btn_drive_build = [ix, y, ix + iw, y + src_h * d];
                y += src_step * d;
                btn_drive_start = [ix, y, ix + iw, y + (src_h + 6.0) * d];
                y += (src_h + 12.0) * d;
                let half_w = (iw - 6.0 * d) / 2.0;
                btn_drive_pause = [ix, y, ix + half_w, y + src_h * d];
                btn_drive_cancel = [ix + half_w + 6.0 * d, y, ix + iw, y + src_h * d];
                y += src_step * d;
                btn_drive_export = [ix, y, ix + iw, y + src_h * d];
                y += src_step * d;
                btn_drive_open_logs = [ix, y, ix + iw, y + src_h * d];
                y += (src_h + 6.0) * d;
                let hint_h2 = [40.0, 48.0, 56.0, 64.0][tier];
                drive_hint = [ix, y, ix + iw, y + hint_h2 * d];
                y += (hint_h2 + 6.0) * d;
            }
            SrcTab::Camera => {
                btn_cam_shoot = [ix, y, ix + iw, y + src_h * d];
                y += src_step * d;
                btn_watch = [ix, y, ix + iw, y + src_h * d];
                y += (src_h + 8.0) * d;
                tether_label = [ix, y, ix + iw, y + head_h * d];
                y += (head_h + 4.0) * d;
                tether_field = [ix, y, ix + iw - browse_w - 6.0 * d, y + field_h * d];
                browse_tether_btn = [ix + iw - browse_w, y, ix + iw, y + field_h * d];
                y += (field_h + 8.0) * d;
                cam_head = [ix, y, ix + iw, y + head_h * d];
                y += (head_h + 4.0) * d;
                let list_h = [40.0, 48.0, 60.0, 76.0][tier];
                cam_list = [ix, y, ix + iw, y + list_h * d];
                y += (list_h + 6.0) * d;
            }
        }
        y += [1.0, 2.0, 4.0, 7.0][tier] * d;
        let (mut count_rect, mut head_output, mut folder_field, mut browse_btn, mut name_field, mut name_hint, mut head_activity) =
            (empty, empty, empty, empty, empty, empty, empty);
        let (mut meta_head, mut meta_cam_btn, mut kw_head, mut kw_field, mut info_head, mut info_rect) =
            (empty, empty, empty, empty, empty, empty);
        let mut meta_fields: Vec<[f32; 4]> = Vec::new();
        // The SD / External tab has no picture-import output/naming, metadata or activity
        // sections (they belong to the picture sources) — its panel ends at the ROBOCOPY hint.
        if !self.left_collapsed {
          if self.active_tab != SrcTab::Drive {
            // On the Camera tab the output naming sits directly under the tether folder (one
            // group: where pictures come from and where they go); elsewhere the count leads.
            let output_block = |y: &mut f32, head_output: &mut [f32; 4], folder_field: &mut [f32; 4], browse_btn: &mut [f32; 4], name_field: &mut [f32; 4], name_hint: &mut [f32; 4]| {
                *head_output = [ix, *y, ix + iw, *y + head_h * d];
                *y += (head_h + 4.0) * d;
                *folder_field = [ix, *y, ix + iw - browse_w - 6.0 * d, *y + field_h * d];
                *browse_btn = [ix + iw - browse_w, *y, ix + iw, *y + field_h * d];
                *y += (field_h + 4.0) * d;
                *name_field = [ix, *y, ix + iw, *y + field_h * d];
                *y += (field_h + 3.0) * d;
                *name_hint = [ix, *y, ix + iw, *y + hint_h * d];
                *y += (hint_h + [4.0, 5.0, 5.0, 6.0][tier]) * d;
            };
            if self.active_tab == SrcTab::Camera {
                output_block(&mut y, &mut head_output, &mut folder_field, &mut browse_btn, &mut name_field, &mut name_hint);
                count_rect = [ix, y, ix + iw, y + count_h * d];
                y += (count_h + [3.0, 4.0, 6.0, 6.0][tier]) * d;
            } else {
                count_rect = [ix, y, ix + iw, y + count_h * d];
                y += (count_h + [3.0, 4.0, 6.0, 6.0][tier]) * d;
                output_block(&mut y, &mut head_output, &mut folder_field, &mut browse_btn, &mut name_field, &mut name_hint);
            }
            // Metadata editor (written into saved files), tag keywords, image information.
            // Not on the Clipboard tab: a staged item has no destination file to write them
            // into yet, and the tab stays about paste / temp / bulk-save only.
            if self.active_tab != SrcTab::Clipboard {
                meta_head = [ix, y, ix + iw, y + head_h * d];
                y += (head_h + 4.0) * d;
                if self.meta_open {
                    meta_cam_btn = [ix + iw - 72.0 * d, meta_head[1], ix + iw, meta_head[3]];
                    for _ in 0..4 {
                        meta_fields.push([ix, y, ix + iw, y + field_h * d]);
                        y += (field_h + 3.0) * d;
                    }
                    y += 2.0 * d;
                }
                kw_head = [ix, y, ix + iw, y + head_h * d];
                y += (head_h + 4.0) * d;
                if self.tags_open {
                    kw_field = [ix, y, ix + iw, y + field_h * d];
                    y += (field_h + 5.0) * d;
                }
                info_head = [ix, y, ix + iw, y + head_h * d];
                y += (head_h + 4.0) * d;
                if self.info_open {
                    info_rect = [ix, y, ix + iw, y + 120.0 * d];
                    y += 124.0 * d;
                }
            }
            head_activity = [ix, y, ix + iw, y + head_h * d];
          }
        } else {
            // Collapsed to its grab edge: none of the panel's rows exist for hitting or drawing.
            btn_shot_region = empty;
            btn_shot_full = empty;
            screen_hint = empty;
            btn_clipboard = empty;
            clip_status_rect = empty;
            stage_info_rect = empty;
            btn_stage_save = empty;
            btn_stage_save_clear = empty;
            btn_stage_name = empty;
            btn_stage_clear = empty;
            btn_file = empty;
            btn_folder = empty;
            btn_scanner = empty;
            btn_cam_shoot = empty;
            btn_watch = empty;
            drive_head = empty;
            btn_drive_refresh = empty;
            src_field = empty;
            btn_src_browse = empty;
            drive_list = empty;
            drive_rows = Vec::new();
            btn_drive_add_dest = empty;
            btn_drive_order = empty;
            btn_drive_mode = empty;
            btn_drive_build = empty;
            btn_drive_start = empty;
            btn_drive_pause = empty;
            btn_drive_cancel = empty;
            btn_drive_export = empty;
            btn_drive_open_logs = empty;
            drive_hint = empty;
            tether_label = empty;
            tether_field = empty;
            browse_tether_btn = empty;
            cam_head = empty;
            cam_list = empty;
        }

        // Right panel. In the Camera tab it is the camera cards (scrollable, each collapsible);
        // in the other tabs it stays the "when a picture arrives" choices. Format and quality are
        // the same state in both.
        let after_h = [34.0, 38.0, 44.0, 52.0][tier];
        let after_step = [38.0, 42.0, 48.0, 58.0][tier];
        let format_h = [28.0, 30.0, 32.0, 36.0][tier];
        let quality_h = [26.0, 28.0, 30.0, 32.0][tier];
        let toggle_h = [30.0, 32.0, 36.0, 42.0][tier];
        let toggle_step = [34.0, 36.0, 40.0, 48.0][tier];
        let show_h = [32.0, 34.0, 36.0, 40.0][tier];
        let rix = w - right_eff + pad;
        let riw = right_eff - 2.0 * pad;
        let (mut head_after, mut head_format, mut format_btn, mut quality_label, mut quality_field, mut toggle_edit, mut toggle_raw, mut show_folder_btn) =
            (empty, empty, empty, empty, empty, empty, empty, empty);
        let mut after_btns = Vec::new();
        let (mut right_max_scroll, mut card_rects, mut card_heads, mut card_bodies) = (0.0f32, Vec::new(), Vec::new(), Vec::new());
        let (mut hist_rect, mut btn_shutter_card, mut btn_video_card, mut quality_field_adj, mut guide_btn, mut guide_fliph_btn, mut guide_flipv_btn, mut toggle_uvc, mut uvc_cycle_btn) =
            (empty, empty, empty, empty, empty, empty, empty, empty, empty);
        let mut scope_btns: Vec<[f32; 4]> = Vec::new();
        let mut cfg_btns: Vec<[f32; 4]> = Vec::new();
        let mut shoot_btns: Vec<[f32; 4]> = Vec::new();
        let mut cam_cycle_btns: Vec<[f32; 4]> = Vec::new();
        let mut winusb_btn = empty;
        let mut focus_btns = Vec::new();
        let (mut drive_summary, mut btn_drive_overwrite, mut drive_log) = (empty, empty, empty);
        if !self.right_collapsed && self.active_tab == SrcTab::Drive {
            // Right panel of the transfer tab: the overall summary on top, the overwrite
            // switch under it, then the log tail (the picture-arrival choices of the other
            // tabs do not belong here).
            let sy = content_top + [6.0, 8.0, 10.0, 12.0][tier] * d;
            let sh = [188.0, 200.0, 212.0, 224.0][tier] * d;
            drive_summary = [rix, sy, rix + riw, sy + sh];
            btn_drive_overwrite = [rix, sy + sh + 10.0 * d, rix + riw, sy + sh + 10.0 * d + src_h * d];
            drive_log = [rix, sy + sh + 16.0 * d + src_h * d, rix + riw, h - bot_h - 12.0 * d];
        } else if !self.right_collapsed && self.active_tab == SrcTab::Camera {
            show_folder_btn = [rix, h - bot_h - 14.0 * d - show_h * d, rix + riw, h - bot_h - 14.0 * d];
            // Card body heights in dip (see the drawing for the rows inside each).
            let hist_h = [72.0, 80.0, 88.0, 96.0][tier];
            let settings_h = 63.0 + 30.0 + if self.uvc_devices.len() > 1 { 21.0 } else { 0.0 };
            let body_hs: [f32; 10] = [
                hist_h + 92.0,
                226.0,
                72.0,
                settings_h,
                format_h + quality_h + 32.0,
                40.0,
                quality_h + toggle_h + 8.0,
                64.0,
                128.0,
                176.0,
            ];
            let card_head_h = head_h + 14.0;
            let card_gap = 8.0;
            let total_h: f32 = body_hs.iter().zip(self.card_open.iter()).map(|(bh, open)| card_head_h + if *open { 4.0 + bh } else { 0.0 } + card_gap).sum();
            let view_bottom = h - bot_h - 14.0 * d - show_h * d - 8.0 * d;
            let view_h = (view_bottom - content_top).max(0.0);
            right_max_scroll = (total_h * d - view_h).max(0.0);
            let scroll = self.right_scroll.clamp(0.0, right_max_scroll);
            let bx = rix + 12.0 * d;
            let bw = riw - 24.0 * d;
            let mut cy = content_top + 8.0 * d - scroll;
            for i in 0..10 {
                let header = [rix, cy, rix + riw, cy + card_head_h * d];
                card_heads.push(header);
                let mut body = empty;
                if self.card_open[i] {
                    let by = cy + (card_head_h + 4.0) * d;
                    body = [bx, by, bx + bw, by + body_hs[i] * d];
                    match i {
                        0 => {
                            // Scope selector row (HIST/WAVE/RGB/VEC), then the scope itself.
                            let sbw = (bw - 3.0 * 4.0 * d) / 4.0;
                            for k in 0..4 {
                                let sx = bx + k as f32 * (sbw + 4.0 * d);
                                scope_btns.push([sx, by, sx + sbw, by + 20.0 * d]);
                            }
                            hist_rect = [bx, by + 24.0 * d, bx + bw, by + 24.0 * d + hist_h * d];
                        }
                        1 => {
                            if self.cam_names.len() > 1 {
                                cam_cycle_btns.push([bx + bw - 38.0 * d, by + 1.0 * d, bx + bw - 20.0 * d, by + 20.0 * d]);
                                cam_cycle_btns.push([bx + bw - 18.0 * d, by + 1.0 * d, bx + bw, by + 20.0 * d]);
                            }
                            let footer_y = by + 168.0 * d;
                            if winusb_offered(nv_win::package::is_packaged()) {
                                winusb_btn = [bx, footer_y + 10.0 * d, bx + 150.0 * d, footer_y + 38.0 * d];
                            }
                            btn_shutter_card = [bx + bw - 52.0 * d, footer_y + 3.0 * d, bx + bw, footer_y + 55.0 * d];
                            btn_video_card = [bx + bw - 96.0 * d, footer_y + 12.0 * d, bx + bw - 62.0 * d, footer_y + 46.0 * d];
                        }
                        8 => {
                            for row in 0..5 {
                                let ry = by + row as f32 * 24.0 * d;
                                shoot_btns.push([bx + bw - 46.0 * d, ry + 2.0 * d, bx + bw - 24.0 * d, ry + 22.0 * d]);
                                shoot_btns.push([bx + bw - 22.0 * d, ry + 2.0 * d, bx + bw, ry + 22.0 * d]);
                            }
                        }
                        9 => {
                            for row in 0..7 {
                                let ry = by + row as f32 * 24.0 * d;
                                cfg_btns.push([bx + bw - 46.0 * d, ry + 2.0 * d, bx + bw - 24.0 * d, ry + 22.0 * d]);
                                cfg_btns.push([bx + bw - 22.0 * d, ry + 2.0 * d, bx + bw, ry + 22.0 * d]);
                            }
                        }
                        2 => {
                            let fy = by + 40.0 * d;
                            let fw = (bw - 3.0 * 8.0 * d) / 4.0;
                            for k in 0..4 {
                                let fx = bx + k as f32 * (fw + 8.0 * d);
                                focus_btns.push([fx, fy, fx + fw, fy + 32.0 * d]);
                            }
                        }
                        4 => {
                            format_btn = [bx, by, bx + bw, by + format_h * d];
                            let qy = by + (format_h + 8.0) * d;
                            quality_label = [bx, qy, bx + bw - 78.0 * d, qy + quality_h * d];
                            quality_field = [bx + bw - 72.0 * d, qy, bx + bw, qy + quality_h * d];
                        }
                        6 => {
                            quality_field_adj = [bx + bw - 72.0 * d, by, bx + bw, by + quality_h * d];
                            toggle_raw = [bx, by + (quality_h + 8.0) * d, bx + bw, by + (quality_h + 8.0 + toggle_h) * d];
                        }
                        3 => {
                            toggle_uvc = [bx + bw - 44.0 * d, by + 67.0 * d, bx + bw, by + 89.0 * d];
                            if self.uvc_devices.len() > 1 {
                                uvc_cycle_btn = [bx, by + 93.0 * d, bx + bw, by + 114.0 * d];
                            }
                        }
                        7 => {
                            guide_btn = [bx, by + 2.0 * d, bx + bw, by + 28.0 * d];
                            let half = (bw - 6.0 * d) / 2.0;
                            guide_fliph_btn = [bx, by + 32.0 * d, bx + half, by + 58.0 * d];
                            guide_flipv_btn = [bx + half + 6.0 * d, by + 32.0 * d, bx + bw, by + 58.0 * d];
                        }
                        _ => {}
                    }
                    cy = body[3];
                }
                card_bodies.push(body);
                card_rects.push([rix, header[1], rix + riw, if self.card_open[i] { cy } else { header[3] }]);
                cy += card_gap * d;
            }
        } else if !self.right_collapsed {
            let mut y = content_top + [6.0, 8.0, 10.0, 12.0][tier] * d;
            // Not on the Clipboard tab: a paste stages into the temp session instead of
            // delivering anywhere, so "when a picture arrives" does not apply there. The
            // format/quality below still govern bulk-saving the staged items.
            if self.active_tab != SrcTab::Clipboard {
                head_after = [rix, y, rix + riw, y + head_h * d];
                y += (head_h + 8.0) * d;
                for _ in 0..3 {
                    after_btns.push([rix, y, rix + riw, y + after_h * d]);
                    y += after_step * d;
                }
                y += [3.0, 4.0, 6.0, 8.0][tier] * d;
            }
            head_format = [rix, y, rix + riw, y + head_h * d];
            y += (head_h + 6.0) * d;
            format_btn = [rix, y, rix + riw, y + format_h * d];
            y += (format_h + [6.0, 8.0, 10.0, 10.0][tier]) * d;
            quality_label = [rix, y, rix + riw - 78.0 * d, y + quality_h * d];
            quality_field = [rix + riw - 72.0 * d, y, rix + riw, y + quality_h * d];
            y += (quality_h + [6.0, 8.0, 16.0, 16.0][tier]) * d;
            toggle_edit = [rix, y, rix + riw, y + toggle_h * d];
            y += toggle_step * d;
            toggle_raw = [rix, y, rix + riw, y + toggle_h * d];
            show_folder_btn = [rix, h - bot_h - 14.0 * d - show_h * d, rix + riw, h - bot_h - 14.0 * d];
        }

        // Centre. Collapsing a panel widens it; the film strip and the status bar never collapse.
        let cx0 = left_eff;
        let cx1 = w - right_eff;
        // Two rows: the picture's details, and under them the faint right-click hint.
        // Between the info bar and the film strip sits the camera view control bar — Camera
        // tab only (its LIVE/shutter/focus/overlay buttons mean nothing on a still picture
        // from another source); elsewhere its height goes to the preview.
        let info_h = 46.0 * d;
        let vc_h = if self.active_tab == SrcTab::Camera { 36.0 * d } else { 0.0 };
        let film_h = 116.0 * d;
        let film_y = (h - bot_h - film_h).max(content_top);
        let vc_y = (film_y - vc_h).max(content_top);
        let info_y = (vc_y - info_h).max(content_top);
        // In the SD / External tab the workspace (destination cards + checklist) takes the
        // whole centre down to the status bar: no picture preview, info bar or film strip there.
        let preview = [cx0, content_top, cx1, if self.active_tab == SrcTab::Drive { h - bot_h } else { info_y }];
        let info_bar = [cx0, info_y, cx1, info_y + info_h];
        let vc_bar = if vc_h > 0.0 { [cx0, vc_y, cx1, vc_y + vc_h] } else { empty };
        let vc_btns: Vec<[f32; 4]> = if self.active_tab != SrcTab::Camera {
            Vec::new()
        } else {
            let n = 12.0f32;
            let g2 = 6.0 * d;
            let m2 = 12.0 * d;
            let bw = (((cx1 - cx0) - 2.0 * m2 - (n - 1.0) * g2) / n).max(10.0);
            (0..12).map(|i| { let x = cx0 + m2 + i as f32 * (bw + g2); [x, vc_y + 5.0 * d, x + bw, vc_y + vc_h - 5.0 * d] }).collect()
        };
        // Zoom controls on the info bar's second row (left; the right-click hint stays at the right).
        let zoom_y = info_y + 25.0 * d;
        let (zoom_out_btn, zoom_pct_btn, zoom_in_btn) = if self.active_tab == SrcTab::Drive {
            (empty, empty, empty)
        } else {
            (
                [cx0 + 12.0 * d, zoom_y, cx0 + 40.0 * d, zoom_y + 16.0 * d],
                [cx0 + 44.0 * d, zoom_y, cx0 + 92.0 * d, zoom_y + 16.0 * d],
                [cx0 + 96.0 * d, zoom_y, cx0 + 124.0 * d, zoom_y + 16.0 * d],
            )
        };
        let gap = 8.0 * d;
        // The LIVE badge (Camera tab only), top-left of the preview; the floating shutter replaces
        // the right panel's controls when that panel is collapsed in Camera mode.
        let live_badge = if self.active_tab == SrcTab::Camera {
            [preview[0] + 10.0 * d, preview[1] + 10.0 * d, (preview[0] + 310.0 * d).min(preview[2]), preview[1] + 32.0 * d]
        } else {
            empty
        };
        let float_shutter = if self.right_collapsed && self.active_tab == SrcTab::Camera {
            let s = 56.0 * d;
            [preview[2] - 18.0 * d - s, preview[3] - 18.0 * d - s, preview[2] - 18.0 * d, preview[3] - 18.0 * d]
        } else {
            empty
        };
        let film_strip = [cx0, film_y, cx1, h - bot_h];
        let slot = 88.0 * d;
        let fpad = 12.0 * d;
        let n = self.session.len();
        let content_w = if n == 0 { 0.0 } else { n as f32 * slot + (n - 1) as f32 * gap };
        let film_max_scroll = (content_w + 2.0 * fpad - (cx1 - cx0)).max(0.0);
        let film_scroll = if self.follow_strip { film_max_scroll } else { self.strip_scroll.clamp(0.0, film_max_scroll) };
        let mut film_slots = Vec::new();
        for i in 0..(if self.active_tab == SrcTab::Drive { 0 } else { n }) {
            let sx = cx0 + fpad + i as f32 * (slot + gap) - film_scroll;
            let rect = [sx, film_y + 14.0 * d, sx + slot, film_y + 14.0 * d + slot];
            if rect[2] > cx0 && rect[0] < cx1 {
                film_slots.push((i, rect));
            }
        }

        // SD / External centre (no picture preview there): the destination cards across the
        // top of the preview area, the checklist heading and rows below them. At most four
        // cards are laid out; the checklist takes what is left of the preview height.
        let (mut dest_cards, mut checklist_rect, mut checklist_head, mut checklist_max_scroll, mut btn_checklist_filter) = (Vec::new(), empty, empty, 0.0f32, empty);
        if self.active_tab == SrcTab::Drive {
            let dx = preview[0] + 12.0 * d;
            let dw = (preview[2] - preview[0]) - 24.0 * d;
            let card_h = (16.0 + 5.0 + field_h + 5.0 + field_h + 5.0 + head_h + 8.0) * d;
            let mut cy = preview[1] + 10.0 * d;
            for dest in self.dests.iter().take(4) {
                let card = [dx, cy, dx + dw, cy + card_h];
                let toggle = [dx + 8.0 * d, cy + 5.0 * d, dx + 24.0 * d, cy + 5.0 * d + 16.0 * d];
                let remove = [dx + dw - 30.0 * d, cy + 5.0 * d, dx + dw - 8.0 * d, cy + 21.0 * d];
                let explorer = [dx + dw - 62.0 * d, cy + 5.0 * d, dx + dw - 38.0 * d, cy + 21.0 * d];
                let grip = [toggle[2] + 4.0 * d, cy + 5.0 * d, explorer[0] - 6.0 * d, cy + 21.0 * d];
                let py = cy + (16.0 + 10.0) * d;
                let path = [dx + 8.0 * d, py, dx + dw - 8.0 * d - browse_w - 6.0 * d, py + field_h * d];
                let browse = [dx + dw - 8.0 * d - browse_w, py, dx + dw - 8.0 * d, py + field_h * d];
                let fy = py + (field_h + 5.0) * d;
                let (filter_btn, ext_field) = if dest.filter.uses_exts() {
                    let fw = dw * 0.42;
                    (
                        [dx + 8.0 * d, fy, dx + 8.0 * d + fw, fy + field_h * d],
                        [dx + 14.0 * d + fw, fy, dx + dw - 8.0 * d, fy + field_h * d],
                    )
                } else {
                    ([dx + 8.0 * d, fy, dx + dw - 8.0 * d, fy + field_h * d], empty)
                };
                dest_cards.push(DestCardLayout { card, toggle, grip, explorer, remove, path, browse, filter_btn, ext_field });
                cy += card_h + 8.0 * d;
            }
            checklist_head = [dx, cy, dx + dw, cy + head_h * d];
            btn_checklist_filter = [dx + dw - 150.0 * d, cy, dx + dw, cy + head_h * d];
            cy += (head_h + 4.0) * d;
            checklist_rect = [dx, cy, dx + dw, preview[3] - 10.0 * d];
            let lh = gfx::line_h((11.0 * d).round() as i32) as f32;
            let rows = self.plan.as_ref().map(|p| p.entries.len() + p.folders.len()).unwrap_or(0);
            checklist_max_scroll = ((rows as f32 * lh + 18.0 * d) - (checklist_rect[3] - checklist_rect[1])).max(0.0);
        }

        Layout {
            top,
            bottom,
            tab_bar,
            tab_btns,
            left,
            right,
            back_btn: [8.0 * d, (top_h - 32.0 * d) / 2.0, 8.0 * d + 112.0 * d, (top_h + 32.0 * d) / 2.0],
            close_btn: [w - 40.0 * d, (top_h - 32.0 * d) / 2.0, w - 8.0 * d, (top_h + 32.0 * d) / 2.0],
            btn_shot_region,
            btn_shot_full,
            screen_hint,
            btn_clipboard,
            clip_status: clip_status_rect,
            stage_info: stage_info_rect,
            btn_stage_save,
            btn_stage_save_clear,
            btn_stage_name,
            btn_stage_clear,
            btn_file,
            btn_folder,
            btn_scanner,
            drive_head,
            btn_drive_refresh,
            src_field,
            btn_src_browse,
            drive_list,
            drive_rows,
            btn_drive_add_dest,
            btn_drive_order,
            btn_drive_mode,
            btn_drive_build,
            btn_drive_start,
            btn_drive_pause,
            btn_drive_cancel,
            btn_drive_export,
            btn_drive_open_logs,
            drive_hint,
            dest_cards,
            btn_checklist_filter,
            drive_summary,
            btn_drive_overwrite,
            drive_log,
            checklist_rect,
            checklist_head,
            checklist_max_scroll,
            btn_cam_shoot,
            btn_watch,
            tether_label,
            tether_field,
            browse_tether_btn,
            cam_head,
            cam_list,
            folder_field,
            browse_btn,
            name_field,
            quality_field,
            after_btns,
            format_btn,
            toggle_edit,
            toggle_raw,
            show_folder_btn,
            preview,
            info_bar,
            vc_bar,
            vc_btns,
            zoom_out_btn,
            zoom_pct_btn,
            zoom_in_btn,
            right_max_scroll,
            card_rects,
            card_heads,
            card_bodies,
            hist_rect,
            scope_btns,
            cfg_btns,
            shoot_btns,
            cam_cycle_btns,
            winusb_btn,
            btn_shutter_card,
            btn_video_card,
            focus_btns,
            quality_field_adj,
            guide_btn,
            guide_fliph_btn,
            guide_flipv_btn,
            toggle_uvc,
            uvc_cycle_btn,
            toggle_left_btn,
            toggle_right_btn,
            live_badge,
            float_shutter,
            film_strip,
            film_slots,
            film_scroll,
            film_max_scroll,
            count_rect,
            head_output,
            meta_head,
            meta_fields,
            meta_cam_btn,
            kw_head,
            kw_field,
            info_head,
            info_rect,
            name_hint,
            head_activity,
            head_after,
            head_format,
            quality_label,
        }
    }
}

impl App {
    pub(super) fn hit_at(&self, x: i32, y: i32) -> Option<Hit> {
        let l = self.layout();
        let (fx, fy) = (x as f32, y as f32);
        let has = |r: [f32; 4]| gfx::contains(r, fx, fy);
        if has(l.close_btn) {
            return Some(Hit::Close);
        }
        if has(l.back_btn) {
            return Some(Hit::Back);
        }
        if let Some(i) = l.tab_btns.iter().position(|r| has(*r)) {
            return Some(Hit::Tab(i));
        }
        if has(l.toggle_left_btn) {
            return Some(Hit::ToggleLeft);
        }
        if has(l.toggle_right_btn) {
            return Some(Hit::ToggleRight);
        }
        if has(l.live_badge) {
            return Some(Hit::LiveBadge);
        }
        if has(l.float_shutter) {
            return Some(Hit::FloatShutter);
        }
        // The active tab's buttons and fields (the others are empty rects and never match).
        for (rect, hit) in [
            (l.btn_shot_region, Hit::ShotRegion),
            (l.btn_shot_full, Hit::ShotFull),
            (l.btn_clipboard, Hit::ClipBtn),
            (l.btn_stage_save, Hit::StageSave),
            (l.btn_stage_save_clear, Hit::StageSaveClear),
            (l.btn_stage_name, Hit::StageNameMode),
            (l.btn_stage_clear, Hit::StageClear),
            (l.btn_file, Hit::FileBtn),
            (l.btn_folder, Hit::FolderBtn),
            (l.btn_scanner, Hit::ScannerBtn),
            (l.btn_cam_shoot, Hit::CamShoot),
            (l.btn_watch, Hit::CamWatch),
            (l.browse_tether_btn, Hit::BrowseTether),
            (l.tether_field, Hit::TetherField),
        ] {
            if has(rect) {
                return Some(hit);
            }
        }
        if let Some((i, _)) = l.drive_rows.iter().find(|(_, r)| has(*r)) {
            return Some(Hit::DriveRow(*i));
        }
        for (rect, hit) in [
            (l.btn_drive_refresh, Hit::DriveRefresh),
            (l.btn_src_browse, Hit::SrcBrowse),
            (l.btn_drive_add_dest, Hit::DriveAddDest),
            (l.btn_drive_order, Hit::DriveOrderCycle),
            (l.btn_drive_mode, Hit::DriveModeCycle),
            (l.btn_drive_build, Hit::DriveBuild),
            (l.btn_drive_start, Hit::DriveStart),
            (l.btn_drive_pause, Hit::DrivePause),
            (l.btn_drive_cancel, Hit::DriveCancel),
            (l.btn_drive_export, Hit::DriveExport),
            (l.btn_drive_open_logs, Hit::DriveOpenLogs),
            (l.btn_drive_overwrite, Hit::DriveOverwrite),
            (l.btn_checklist_filter, Hit::ChecklistFilter),
        ] {
            if has(rect) {
                return Some(hit);
            }
        }
        for (i, card) in l.dest_cards.iter().enumerate() {
            if has(card.grip) {
                return Some(Hit::DestDrag(i));
            }
            if has(card.explorer) {
                return Some(Hit::DestExplorer(i));
            }
            if has(card.browse) {
                return Some(Hit::DestBrowse(i));
            }
            if has(card.remove) {
                return Some(Hit::DestRemove(i));
            }
            if has(card.filter_btn) {
                return Some(Hit::DestFilter(i));
            }
            if has(card.toggle) {
                return Some(Hit::DestToggle(i));
            }
        }
        if has(l.browse_btn) {
            return Some(Hit::BrowseFolder);
        }
        if has(l.folder_field) {
            return Some(Hit::FolderField);
        }
        if has(l.name_field) {
            return Some(Hit::NameField);
        }
        if has(l.quality_field) || has(l.quality_field_adj) {
            return Some(Hit::QualityField);
        }
        if has(l.meta_cam_btn) {
            return Some(Hit::MetaFromCam);
        }
        if has(l.meta_head) {
            return Some(Hit::LeftHead(0));
        }
        if has(l.kw_head) {
            return Some(Hit::LeftHead(1));
        }
        if has(l.info_head) {
            return Some(Hit::LeftHead(2));
        }
        if let Some(i) = l.meta_fields.iter().position(|r| has(*r)) {
            return Some(Hit::MetaField(i));
        }
        if has(l.kw_field) {
            return Some(Hit::MetaField(4));
        }
        if let Some(i) = l.card_heads.iter().position(|r| has(*r)) {
            return Some(Hit::CardHead(i));
        }
        if has(l.winusb_btn) {
            return Some(Hit::WinUsbBtn);
        }
        if has(l.btn_shutter_card) {
            return Some(Hit::ShutterCard);
        }
        if has(l.btn_video_card) {
            return Some(Hit::VideoCard);
        }
        if let Some(i) = l.focus_btns.iter().position(|r| has(*r)) {
            return Some(Hit::FocusBtn(i));
        }
        if let Some(i) = l.scope_btns.iter().position(|r| has(*r)) {
            return Some(Hit::ScopeBtn(i));
        }
        if let Some(i) = l.vc_btns.iter().position(|r| has(*r)) {
            return Some(Hit::VcBtn(i));
        }
        if let Some(i) = l.cfg_btns.iter().position(|r| has(*r)) {
            return Some(Hit::CfgBtn(i / 2, if i % 2 == 0 { -1 } else { 1 }));
        }
        if let Some(i) = l.shoot_btns.iter().position(|r| has(*r)) {
            return Some(Hit::ShootBtn(i));
        }
        if let Some(i) = l.cam_cycle_btns.iter().position(|r| has(*r)) {
            return Some(Hit::CamCycle(if i == 0 { -1 } else { 1 }));
        }
        if has(l.guide_btn) {
            return Some(Hit::GuideCycle);
        }
        if has(l.guide_fliph_btn) {
            return Some(Hit::GuideFlipH);
        }
        if has(l.guide_flipv_btn) {
            return Some(Hit::GuideFlipV);
        }
        if has(l.toggle_uvc) {
            return Some(Hit::ToggleUvc);
        }
        if has(l.uvc_cycle_btn) {
            return Some(Hit::UvcNext);
        }
        if let Some(i) = l.after_btns.iter().position(|r| has(*r)) {
            return Some(Hit::After(i));
        }
        if has(l.format_btn) {
            return Some(Hit::FormatCycle);
        }
        if has(l.toggle_edit) {
            return Some(Hit::ToggleEdit);
        }
        if has(l.toggle_raw) {
            return Some(Hit::ToggleRaw);
        }
        if has(l.show_folder_btn) {
            return Some(Hit::ShowFolder);
        }
        if has(l.zoom_out_btn) {
            return Some(Hit::ZoomOut);
        }
        if has(l.zoom_pct_btn) {
            return Some(Hit::ZoomPct);
        }
        if has(l.zoom_in_btn) {
            return Some(Hit::ZoomIn);
        }
        if let Some((i, _)) = l.film_slots.iter().find(|(_, r)| has(*r)) {
            return Some(Hit::Film(*i));
        }
        None
    }
}

/// Is the "Install WinUSB driver" button offered? Not in a Microsoft Store package: Zadig may be
/// neither carried nor downloaded there (Store policy 10.1.5 / 10.2.4), and the camera's own
/// Windows dialog still works. The layout leaves the rectangle empty when it is false, which
/// hides it from drawing, hit-testing (clicks, hover tips) and so from any focus.
pub(super) fn winusb_offered(packaged: bool) -> bool {
    !packaged
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_winusb_button_is_not_offered_in_a_package() {
        assert!(winusb_offered(false), "an ordinary copy keeps the button");
        assert!(!winusb_offered(true), "a Store package has no Zadig");
    }
}
