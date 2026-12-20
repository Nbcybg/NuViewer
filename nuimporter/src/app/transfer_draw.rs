//! Drawing the SD / External tab's centre: the destination cards over the checklist.

use super::*;
use super::types::*;
use super::transfer::*;

impl App {
    // ---------------------------------------------------------------------------------------------- drawing

    /// The SD / External centre: destination cards (folder, filter, progress) over the
    /// checklist. There is deliberately no picture preview in this tab — it is a copy job.
    pub(super) fn draw_transfer_centre(r: &mut Renderer, l: &Layout, text: &mut Text, dests: &[DestCfg], plan: &Option<TransferPlan>, plan_building: bool, focus: Option<Field>, hot: Option<Hit>, checklist_scroll: &mut f32, dest_drag: Option<(usize, f32, f32)>, checklist_filter: usize, d: f32) {
        let px = |n: f32| (n * d).round() as i32;
        let hair_t = (1.0 * d).max(1.0);
        let inset = 12.0 * d;
        let area = [l.preview[0] + inset, l.preview[1] + inset, l.preview[2] - inset, l.preview[3] - inset];
        widgets::outline_rect(r, area, hair_t, widgets::col(widgets::RAISED));
        // Destination cards.
        for (i, card) in l.dest_cards.iter().enumerate() {
            let Some(dest) = dests.get(i) else { continue };
            // While this card is being drag-reordered it follows the pointer vertically.
            let dy = match dest_drag {
                Some((di, sy, cy)) if di == i => cy - sy,
                _ => 0.0,
            };
            let off = |r: [f32; 4]| [r[0], r[1] + dy, r[2], r[3] + dy];
            let rect = off(card.card);
            widgets::box_rounded(r, rect, 10.0 * d, widgets::CARD);
            // On/off toggle.
            let tog = off(card.toggle);
            if dest.enabled {
                widgets::fill_rounded(r, tog, 6.0 * d, widgets::col(widgets::ACCENT));
                text.draw_centered(r, "\u{2713}", px(13.0), (tog[0] + tog[2]) / 2.0, tog[1] + ((tog[3] - tog[1]) - gfx::line_h(px(13.0))) / 2.0, widgets::col(0xFFFFFF));
            } else {
                widgets::outline_rounded(r, tog, 6.0 * d, 1.5 * d, widgets::col(0x4A4A50), widgets::col(widgets::FIELD));
            }
            // Title: location number + run state (from the plan) / ready.
            let (state_word, done_n, total_n) = match &plan {
                Some(p) if i < p.dests.len() => (
                    nv_text::t(if dest.enabled { p.run_states[i].key() } else { "transfer.state_pending" }).to_string(),
                    p.dest_done(i),
                    p.dest_total(i),
                ),
                _ => (nv_text::t("transfer.state_idle").to_string(), 0, 0),
            };
            let title = format!("{} · {}", nv_text::tf("transfer.dest_n", &[&(i + 1)]), state_word);
            let title_c = if dest.enabled { widgets::TEXT_MAIN } else { widgets::TEXT_FAINT };
            // Drag grip (⠿ dots; the title row is the handle — drag to reorder locations).
            let grip = off(card.grip);
            let grip_c = if dest_drag.is_some_and(|(di, _, _)| di == i) { widgets::ACCENT } else { widgets::TEXT_FAINT };
            for row in 0..3 {
                for col in 0..2 {
                    let gx = grip[0] + 3.0 * d + col as f32 * 5.0 * d;
                    let gy = grip[1] + 3.0 * d + row as f32 * 5.0 * d;
                    widgets::fill_rounded(r, [gx, gy, gx + 2.5 * d, gy + 2.5 * d], 1.25 * d, widgets::col(grip_c));
                }
            }
            let title_x = grip[2] + 6.0 * d;
            let fitted = text.fit(&title, px(13.0), ((off(card.explorer)[0] - title_x) - 8.0 * d).max(8.0) as i32);
            text.draw(r, &fitted, px(13.0), title_x, rect[1] + 5.0 * d + ((16.0 * d - gfx::line_h(px(13.0))) / 2.0), widgets::col(title_c));
            // Show in Explorer (folder icon) + Remove (✕).
            let exp = off(card.explorer);
            if hot == Some(Hit::DestExplorer(i)) {
                widgets::fill_rounded(r, exp, 6.0 * d, widgets::col(widgets::RAISED_HOT));
            }
            widgets::draw_icon(r, Icon::Folder, (exp[0] + exp[2]) / 2.0, (exp[1] + exp[3]) / 2.0, 14.0 * d, widgets::col(if hot == Some(Hit::DestExplorer(i)) { widgets::TEXT_MAIN } else { widgets::TEXT_DIM }));
            let rem = off(card.remove);
            if hot == Some(Hit::DestRemove(i)) {
                widgets::fill_rounded(r, rem, 6.0 * d, widgets::col(widgets::RAISED_HOT));
            }
            text.draw_centered(r, "\u{2715}", px(12.0), (rem[0] + rem[2]) / 2.0, rem[1] + ((rem[3] - rem[1]) - gfx::line_h(px(12.0))) / 2.0, widgets::col(widgets::TEXT_DIM));
            // Folder path + Browse.
            widgets::draw_textbox(r, &mut *text, off(card.path), &dest.path_ti, focus == Some(Field::DestPath(i)), false, d);
            r.set_clip(Some(l.preview));
            widgets::draw_button(r, &mut *text, off(card.browse), nv_text::t("importer.browse"), BtnKind::Secondary, hot == Some(Hit::DestBrowse(i)), d);
            // Filter cycle (+ extension field for the custom filters).
            let fr = off(card.filter_btn);
            widgets::fill_rounded(r, fr, 8.0 * d, widgets::col(if hot == Some(Hit::DestFilter(i)) { widgets::RAISED_HOT } else { widgets::RAISED }));
            let fitted = text.fit(nv_text::t(dest.filter.key()), px(12.0), ((fr[2] - fr[0]) - 36.0 * d).max(8.0) as i32);
            let fcy = (fr[1] + fr[3]) / 2.0;
            text.draw(r, &fitted, px(12.0), fr[0] + 10.0 * d, fcy - gfx::line_h(px(12.0)) / 2.0, widgets::col(widgets::TEXT_MAIN));
            text.draw_right(r, "\u{203A}", px(15.0), fr[2] - 10.0 * d, fcy - gfx::line_h(px(15.0)) / 2.0, widgets::col(widgets::TEXT_DIM));
            let ext_r = off(card.ext_field);
            if ext_r[2] > ext_r[0] {
                widgets::draw_textbox(r, &mut *text, ext_r, &dest.ext_ti, focus == Some(Field::DestExt(i)), false, d);
                r.set_clip(Some(l.preview));
                if dest.ext_ti.text().is_empty() && focus != Some(Field::DestExt(i)) {
                    let fitted = text.fit(nv_text::t("transfer.ext_hint"), px(12.0), ((ext_r[2] - ext_r[0]) - 20.0 * d).max(8.0) as i32);
                    text.draw(r, &fitted, px(12.0), ext_r[0] + 10.0 * d, ext_r[1] + ((ext_r[3] - ext_r[1]) - gfx::line_h(px(12.0))) / 2.0, widgets::col(widgets::TEXT_FAINT));
                }
            }
            // Progress: bar + done/total + this location's elapsed / remaining / average rate.
            let bar_y = rect[3] - 22.0 * d;
            let info = if plan.is_some() && dest.enabled {
                let pct = if total_n > 0 { done_n * 100 / total_n } else { 100 };
                let mut s = format!("{done_n}/{total_n} · {pct}%");
                if let Some(p) = plan {
                    if let Some(el) = p.dest_elapsed(i, std::time::Instant::now()) {
                        let eta = eta_for(p.dest_done_bytes(i), p.dest_bytes(i), el);
                        s.push_str(&format!(
                            " · {} · -{}",
                            fmt_duration(el),
                            eta.map(fmt_duration).unwrap_or_else(|| "--:--".to_string())
                        ));
                        if el.as_secs() >= 1 && p.dest_done_bytes(i) > 0 {
                            s.push_str(&format!(" · {:.0} MB/s", p.dest_done_bytes(i) as f64 / el.as_secs_f64() / 1_000_000.0));
                        }
                    }
                    let n_conf = p.states.get(i).map(|r| r.iter().filter(|x| **x == CheckState::Conflict).count()).unwrap_or(0);
                    if n_conf > 0 {
                        s.push_str(&format!(" · \u{26A0}{n_conf}"));
                    }
                }
                s
            } else if dest.enabled {
                nv_text::t("transfer.state_idle").to_string()
            } else {
                nv_text::t("transfer.state_pending").to_string()
            };
            let info_w = text.width(&info, px(11.0)) as f32;
            let bar = [rect[0] + 8.0 * d, bar_y + 3.0 * d, rect[2] - 16.0 * d - info_w, bar_y + 11.0 * d];
            widgets::fill_rounded(r, bar, (bar[3] - bar[1]) / 2.0, widgets::col(widgets::RAISED));
            if total_n > 0 && done_n > 0 {
                let fw = (bar[2] - bar[0]) * (done_n as f32 / total_n as f32);
                let fill = [bar[0], bar[1], bar[0] + fw.max(bar[3] - bar[1]), bar[3]];
                widgets::fill_rounded(r, fill, (bar[3] - bar[1]) / 2.0, widgets::col(widgets::ACCENT));
            }
            text.draw_right(r, &info, px(11.0), rect[2] - 8.0 * d, bar_y, widgets::col(widgets::TEXT_DIM));
        }
        if dests.is_empty() {
            let msg = nv_text::t("transfer.no_dest");
            let fitted = text.fit(&msg, px(12.0), ((area[2] - area[0]) - 32.0 * d).max(8.0) as i32);
            text.draw_centered(r, &fitted, px(12.0), (area[0] + area[2]) / 2.0, area[1] + 16.0 * d, widgets::col(widgets::TEXT_FAINT));
        }
        // Checklist heading + rows.
        let head_label = nv_text::tf("transfer.checklist_head", &[&plan.as_ref().map(|p| p.entries.len()).unwrap_or(0)]).to_uppercase();
        let head_w = if l.btn_checklist_filter[2] > l.btn_checklist_filter[0] {
            ((l.btn_checklist_filter[0] - l.checklist_head[0]) - 10.0 * d).max(8.0) as i32
        } else {
            ((l.checklist_head[2] - l.checklist_head[0])) as i32
        };
        let fitted = text.fit(&head_label, px(11.0), head_w);
        text.draw(r, &fitted, px(11.0), l.checklist_head[0], l.checklist_head[1] + ((l.checklist_head[3] - l.checklist_head[1]) - gfx::line_h(px(11.0))) / 2.0, widgets::col(widgets::TEXT_FAINT));
        // Row filter: all / problems / pending / done / copying now (display only).
        if l.btn_checklist_filter[2] > l.btn_checklist_filter[0] {
            let fr = l.btn_checklist_filter;
            let fkeys = ["transfer.rows_all", "transfer.rows_problem", "transfer.state_pending", "transfer.state_done", "transfer.rows_current"];
            widgets::fill_rounded(r, fr, 6.0 * d, widgets::col(if hot == Some(Hit::ChecklistFilter) { widgets::RAISED_HOT } else { widgets::RAISED }));
            let flabel = nv_text::t(fkeys[checklist_filter.min(4)]);
            let fitted = text.fit(flabel, px(11.0), ((fr[2] - fr[0]) - 24.0 * d).max(8.0) as i32);
            let fcy = (fr[1] + fr[3]) / 2.0;
            text.draw(r, &fitted, px(11.0), fr[0] + 8.0 * d, fcy - gfx::line_h(px(11.0)) / 2.0, widgets::col(widgets::TEXT_MAIN));
            text.draw_right(r, "\u{203A}", px(14.0), fr[2] - 8.0 * d, fcy - gfx::line_h(px(14.0)) / 2.0, widgets::col(widgets::TEXT_DIM));
        }
        let cr = l.checklist_rect;
        if cr[2] > cr[0] && cr[3] > cr[1] {
            widgets::box_rounded(r, cr, 8.0 * d, widgets::FIELD);
            match &plan {
                None => {
                    let msg = if plan_building {
                        nv_text::t("transfer.building").to_string()
                    } else if dests.iter().any(|x| x.enabled && !x.path_ti.text().trim().is_empty()) {
                        nv_text::t("transfer.config_changed").to_string()
                    } else {
                        nv_text::t("transfer.no_dest").to_string()
                    };
                    let lines = wrap_all(&mut *text, &msg, px(12.0), ((cr[2] - cr[0]) - 32.0 * d).max(8.0) as i32);
                    for (j, line) in lines.iter().take(3).enumerate() {
                        text.draw_centered(r, line, px(12.0), (cr[0] + cr[2]) / 2.0, cr[1] + 14.0 * d + j as f32 * gfx::line_h(px(12.0)), widgets::col(widgets::TEXT_DIM));
                    }
                }
                Some(plan) => {
                    let lh = gfx::line_h(px(11.0));
                    // Display rows after the filter: folders first (all-rows view only),
                    // then the files the filter keeps.
                    let mut disp_rows: Vec<(bool, usize)> = Vec::new();
                    if checklist_filter == 0 {
                        for fi in 0..plan.folders.len() {
                            disp_rows.push((true, fi));
                        }
                    }
                    for ei in 0..plan.entries.len() {
                        let e = &plan.entries[ei];
                        let show = match checklist_filter {
                            1 => (0..plan.dests.len()).any(|di| {
                                plan.dests[di].enabled
                                    && dest_takes(&plan.dests[di], e)
                                    && matches!(plan.states[di][ei], CheckState::Failed | CheckState::Conflict)
                            }),
                            2 => (0..plan.dests.len()).any(|di| {
                                plan.dests[di].enabled && dest_takes(&plan.dests[di], e) && plan.states[di][ei] == CheckState::Pending
                            }),
                            3 => {
                                let mut any = false;
                                let mut all_done = true;
                                for di in 0..plan.dests.len() {
                                    if plan.dests[di].enabled && dest_takes(&plan.dests[di], e) {
                                        any = true;
                                        if plan.states[di][ei] != CheckState::Done {
                                            all_done = false;
                                        }
                                    }
                                }
                                any && all_done
                            }
                            4 => plan.current.iter().any(|c| c.as_deref() == Some(e.rel.as_str())),
                            _ => true,
                        };
                        if show {
                            disp_rows.push((false, ei));
                        }
                    }
                    let total_rows = disp_rows.len();
                    let max_scroll = ((total_rows as f32 * lh + 18.0 * d) - (cr[3] - cr[1])).max(0.0);
                    *checklist_scroll = (*checklist_scroll).clamp(0.0, max_scroll);
                    let start = (*checklist_scroll / lh).floor() as usize;
                    let skip_px = *checklist_scroll - start as f32 * lh;
                    let ndest = plan.dests.len().min(4).max(1);
                    let cell_w = 26.0 * d;
                    // Columns left→right: file | size | % | destination 1..n | start→finish.
                    let time_w = 118.0 * d;
                    let pct_w = 42.0 * d;
                    let cells_x = cr[2] - 10.0 * d - time_w - ndest as f32 * cell_w;
                    let pct_end = cells_x - 8.0 * d;
                    let size_end = pct_end - pct_w - 4.0 * d;
                    let size_w = 76.0 * d;
                    let rel_x = cr[0] + 24.0 * d;
                    let rel_w = (size_end - size_w - rel_x - 6.0 * d).max(8.0) as i32;
                    let rows_top = cr[1] + 18.0 * d;
                    r.set_clip(Some(cr));
                    // Column header: file / size / % / one column per destination (numbered
                    // as its card, left to right) / start→finish — every tick says whose.
                    {
                        let fitted = text.fit(nv_text::t("transfer.col_file"), px(10.0), rel_w);
                        text.draw(r, &fitted, px(10.0), rel_x, cr[1] + 3.0 * d, widgets::col(widgets::TEXT_FAINT));
                        text.draw_right(r, nv_text::t("transfer.col_size"), px(10.0), size_end, cr[1] + 3.0 * d, widgets::col(widgets::TEXT_FAINT));
                        text.draw_right(r, nv_text::t("transfer.col_pct"), px(10.0), pct_end, cr[1] + 3.0 * d, widgets::col(widgets::TEXT_FAINT));
                        for di in 0..ndest {
                            let cx = cells_x + di as f32 * cell_w + cell_w / 2.0;
                            text.draw_centered(r, &format!("{}", di + 1), px(10.0), cx, cr[1] + 3.0 * d, widgets::col(widgets::TEXT_DIM));
                        }
                        text.draw_right(r, nv_text::t("transfer.col_time"), px(10.0), cr[2] - 10.0 * d, cr[1] + 3.0 * d, widgets::col(widgets::TEXT_FAINT));
                    }
                    let visible = (((cr[3] - rows_top) / lh).ceil() as usize) + 1;
                    for (vi, row_ref) in disp_rows.iter().enumerate().skip(start).take(visible) {
                        let (is_folder, idx) = *row_ref;
                        let y = rows_top + vi as f32 * lh - skip_px;
                        if y + lh < rows_top || y > cr[3] {
                            continue;
                        }
                        // Folder rows first: ▸ path/ — accent dot when the folder is new at
                        // a destination, faint when it was already there at build time.
                        if is_folder {
                            let f = &plan.folders[idx];
                            let all_ex = f.existed.iter().all(|b| *b);
                            let any_ex = f.existed.iter().any(|b| *b);
                            let (dot, dot_c) = if all_ex {
                                ("\u{00B7}", widgets::TEXT_FAINT)
                            } else if any_ex {
                                ("\u{25CF}", 0xE8A23B)
                            } else {
                                ("\u{25CF}", widgets::ACCENT)
                            };
                            text.draw_centered(r, dot, px(10.0), cr[0] + 16.0 * d, y, widgets::col(dot_c));
                            let label = format!("\u{25B8} {}/", f.rel);
                            let fitted = text.fit(&label, px(11.0), rel_w);
                            text.draw(r, &fitted, px(11.0), rel_x, y, widgets::col(if all_ex { widgets::TEXT_FAINT } else { widgets::TEXT_MAIN }));
                            for di in 0..ndest {
                                let cx = cells_x + di as f32 * cell_w + cell_w / 2.0;
                                let (glyph, hex) = match plan.dests.get(di) {
                                    Some(dest) if !dest.enabled => ("\u{2014}", widgets::TEXT_FAINT),
                                    _ => {
                                        if f.existed.get(di).copied().unwrap_or(false) {
                                            ("\u{2713}", widgets::GREEN)
                                        } else {
                                            ("\u{25CF}", widgets::ACCENT)
                                        }
                                    }
                                };
                                text.draw_centered(r, glyph, px(11.0), cx, y, widgets::col(hex));
                            }
                            continue;
                        }
                        let ei = idx;
                        let e = &plan.entries[ei];
                        let all_done = (0..plan.dests.len()).all(|di| !plan.dests[di].enabled || plan.states[di][ei] == CheckState::Done);
                        let rel_c = if all_done { widgets::TEXT_FAINT } else { widgets::TEXT_MAIN };
                        // New/old dot: accent = new at a destination, amber = different file
                        // already there, faint = already identical there at build time.
                        let (dot, dot_c) = {
                            let (mut any_take, mut any_new, mut any_diff) = (false, false, false);
                            for di in 0..plan.dests.len() {
                                if plan.dests[di].enabled && dest_takes(&plan.dests[di], e) {
                                    any_take = true;
                                    match plan.origin.get(di).and_then(|r| r.get(ei)).copied().unwrap_or(0) {
                                        2 => any_diff = true,
                                        0 => any_new = true,
                                        _ => {}
                                    }
                                }
                            }
                            if !any_take {
                                ("\u{00B7}", widgets::TEXT_FAINT)
                            } else if any_diff {
                                ("\u{25CF}", 0xE8A23B)
                            } else if any_new {
                                ("\u{25CF}", widgets::ACCENT)
                            } else {
                                ("\u{00B7}", widgets::TEXT_FAINT)
                            }
                        };
                        text.draw_centered(r, dot, px(10.0), cr[0] + 16.0 * d, y, widgets::col(dot_c));
                        let fitted = text.fit(&e.rel, px(11.0), rel_w);
                        text.draw(r, &fitted, px(11.0), rel_x, y, widgets::col(rel_c));
                        let size_s = fmt_bytes(e.size);
                        text.draw_right(r, &size_s, px(11.0), size_end, y, widgets::col(widgets::TEXT_DIM));
                        // Percent column: live percent of the file being copied right now
                        // (bytes landed at its destination), else done-copies / its copies.
                        let cur_di = plan.current.iter().position(|c| c.as_deref() == Some(e.rel.as_str()));
                        let pct_s: String = if let Some(di) = cur_di {
                            let landed = std::fs::metadata(plan.dests[di].root.join(&e.rel)).map(|m| m.len()).unwrap_or(0);
                            if e.size == 0 {
                                "100%".to_string()
                            } else {
                                format!("{}%", ((landed * 100) / e.size).min(100))
                            }
                        } else {
                            let (mut takes, mut dones) = (0u32, 0u32);
                            for di in 0..plan.dests.len() {
                                if plan.dests[di].enabled && dest_takes(&plan.dests[di], e) {
                                    takes += 1;
                                    if plan.states[di][ei] == CheckState::Done {
                                        dones += 1;
                                    }
                                }
                            }
                            if takes == 0 {
                                "\u{2014}".to_string()
                            } else {
                                format!("{}%", dones * 100 / takes)
                            }
                        };
                        text.draw_right(r, &pct_s, px(11.0), pct_end, y, widgets::col(if cur_di.is_some() { widgets::ACCENT } else { widgets::TEXT_DIM }));
                        // Start → finish (earliest start, latest finish across destinations;
                        // start stamps come from ROBOCOPY's own log lines).
                        let (mut t_start, mut t_finish): (Option<String>, Option<String>) = (None, None);
                        for di in 0..plan.dests.len() {
                            if !plan.dests[di].enabled || !dest_takes(&plan.dests[di], e) {
                                continue;
                            }
                            if let Some(s) = &plan.file_start[di][ei] {
                                if t_start.as_deref().map_or(true, |cur| s.as_str() < cur) {
                                    t_start = Some(s.clone());
                                }
                            }
                            if let Some(s) = &plan.file_finish[di][ei] {
                                if t_finish.as_deref().map_or(true, |cur| s.as_str() > cur) {
                                    t_finish = Some(s.clone());
                                }
                            }
                        }
                        if let Some(st) = t_start {
                            let time_s = format!("{} \u{2192} {}", st, t_finish.as_deref().unwrap_or("\u{2026}"));
                            let fitted = text.fit(&time_s, px(10.0), (time_w - 4.0 * d).max(8.0) as i32);
                            text.draw_right(r, &fitted, px(10.0), cr[2] - 10.0 * d, y, widgets::col(widgets::TEXT_DIM));
                        }
                        for di in 0..ndest {
                            let cx = cells_x + di as f32 * cell_w + cell_w / 2.0;
                            let (glyph, hex) = match plan.dests.get(di) {
                                Some(dest) if !dest.enabled => ("\u{2014}", widgets::TEXT_FAINT),
                                Some(dest) if !dest_takes(dest, e) => ("\u{2014}", widgets::TEXT_FAINT),
                                _ => match plan.states[di][ei] {
                                    CheckState::Done => ("\u{2713}", widgets::GREEN),
                                    CheckState::Failed => ("\u{2717}", 0xE5484D),
                                    CheckState::Conflict => ("\u{26A0}", 0xE8A23B),
                                    CheckState::Pending => {
                                        if plan.run_states[di] == DestRunState::Running {
                                            ("\u{2026}", widgets::ACCENT)
                                        } else {
                                            ("\u{25CB}", widgets::TEXT_FAINT)
                                        }
                                    }
                                },
                            };
                            text.draw_centered(r, glyph, px(12.0), cx, y, widgets::col(hex));
                        }
                    }
                    r.set_clip(None);
                }
            }
        }
    }
}
