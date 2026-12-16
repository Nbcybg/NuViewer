//! The batch dialogs (rename, convert, change time stamp, remove metadata): plain Win32 forms from `nv_win::ui`, opened for
//! the selected files. They only collect the choices; the work is `nv_core::batch`, `nv_editor::convert` and
//! `nv_codecs::metastrip`, run as a job where it takes a while.

use crate::app::{App, JobResult};
use crate::model::Shot;
use crate::ops::{self, ConvertSpec, parse_distance, size_mode_from};
use nv_core::convert::{AlphaPolicy, ConvertFormat};
use nv_core::power::AfterAction;
use nv_core::batch::{self, CaseMode, PlanItem, RenameSpec, Source, TimeRule, WhichTimes};
use nv_editor::convert::Out;
use nv_editor::resample::Algo;
use nv_win::ui::{Form, ID_CANCEL, ID_OK};
use std::path::PathBuf;

/// The number in an edit box, or `default` when it is empty or not a number.
pub fn number(text: &str, default: i64) -> i64 {
    text.trim().parse().unwrap_or(default)
}

/// Days, hours, minutes and seconds (each may be negative) as one number of seconds.
pub fn shift_seconds(days: i64, hours: i64, minutes: i64, seconds: i64) -> i64 {
    days * 86_400 + hours * 3600 + minutes * 60 + seconds
}

/// "old name  →  new name" lines of a plan for the preview list (a problem is shown instead of the new name).
pub fn preview_lines(plan: &[PlanItem], limit: usize) -> Vec<String> {
    let name = |p: &std::path::Path| p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let mut v: Vec<String> = plan
        .iter()
        .take(limit)
        .map(|p| match (&p.error, p.unchanged) {
            (Some(e), _) => format!("{}   ✗ {e}", name(&p.from)),
            (None, true) => format!("{}   (unchanged)", name(&p.from)),
            (None, false) => format!("{}   →   {}", name(&p.from), name(&p.to)),
        })
        .collect();
    if plan.len() > limit {
        v.push(format!("… and {} more", plan.len() - limit));
    }
    v
}

/// Give every file of `shots` the time `rule` says. The files of one shot share its place in the list (a step in time is a
/// step per picture), and a RAW without a date taken of its own gets its JPG's. Returns how many files there are, and
/// (changed, left for want of a date, the first failure). `progress` returns false to stop.
fn set_times(shots: &[Shot], rule: TimeRule, which: WhichTimes, offset: i32, progress: &dyn Fn(String) -> bool) -> (usize, (usize, usize, Option<String>)) {
    let total: usize = shots.iter().map(|s| s.files().count()).sum();
    let date_taken = |p: &PathBuf| if rule == TimeRule::FromTaken { nv_codecs::metadata::date_taken(p).and_then(|s| batch::parse_local_datetime(&s, offset)) } else { None };
    let (mut done, mut skipped, mut failed, mut at) = (0, 0, None, 0);
    'all: for (i, shot) in shots.iter().enumerate() {
        let of_front = date_taken(&shot.front);
        for p in shot.files() {
            at += 1;
            if !progress(format!("{at} / {total}")) {
                break 'all;
            }
            let current = batch::read_file_times(p).map(|t| t.1).unwrap_or(0);
            let taken = if *p == shot.front { of_front } else { date_taken(p).or(of_front) };
            match batch::target_time(rule, i, current, taken) {
                None => skipped += 1,
                Some(t) => match batch::set_file_times(p, t, which) {
                    Ok(()) => done += 1,
                    Err(e) => {
                        failed.get_or_insert(e);
                    }
                },
            }
        }
    }
    (total, (done, skipped, failed))
}

fn spec_from(form: &Form) -> RenameSpec {
    let mut spec = RenameSpec {
        template: form.text(10),
        find: form.text(11),
        replace: form.text(12),
        case: CaseMode::ALL.get(form.combo_index(13)).copied().unwrap_or_default(),
        start: number(&form.text(14), 1).clamp(0, 99_999_999) as u32,
        step: number(&form.text(15), 1).clamp(0, 1_000_000) as u32,
        ext_lower: form.is_checked(16),
    };
    if spec.template.trim().is_empty() {
        spec.template = "{name}".into();
    }
    spec
}

/// The format combo's index → the format to write (§4.6): 0..=6 are the builtin formats in their
/// long-standing order, 7..=9 the ffmpeg ones. `quality` is shared (JPEG/AVIF/WebP-lossy),
/// `distance` is only for JPEG XL. None for an index the combo cannot produce.
fn spec_format(index: usize, quality: u8, distance: f32) -> Option<ConvertFormat> {
    let builtin = [Out::Jpeg(quality), Out::Png, Out::Webp, Out::Bmp, Out::Tiff, Out::Tga, Out::Qoi];
    match index {
        0..=6 => builtin.get(index).map(|o| ConvertFormat::Builtin(*o)),
        7 => Some(ConvertFormat::Avif { quality }),
        8 => Some(ConvertFormat::Jxl { distance }),
        9 => Some(ConvertFormat::WebpLossy { quality }),
        _ => None,
    }
}

impl App {
    /// What the selected tiles stand for (folders are left out): see `Listing::shots`. `missing` names the key of the toast that
    /// says what to select first (the same wording for every dialog).
    fn batch_shots(&mut self, missing: &str) -> Option<Vec<Shot>> {
        let v: Vec<Shot> = self.sel.entries(&self.listing).into_iter().filter(|e| !e.is_dir()).flat_map(|e| self.listing.shots(e)).collect();
        if v.is_empty() {
            self.toast(nv_text::t(missing));
            return None;
        }
        Some(v)
    }

    fn sources_for(&self, paths: &[PathBuf], need_taken: bool) -> Vec<Source> {
        let offset = nv_win::utc_offset_minutes();
        paths
            .iter()
            .map(|p| Source {
                path: p.clone(),
                modified: batch::read_file_times(p).map(|t| t.1).unwrap_or(0),
                taken: if need_taken { nv_codecs::metadata::date_taken(p).and_then(|s| batch::parse_local_datetime(&s, offset)) } else { None },
            })
            .collect()
    }

    pub fn batch_rename(&mut self) {
        let Some(shots) = self.batch_shots("batch.select_rename") else { return };
        let offset = nv_win::utc_offset_minutes();
        // The RAW of a grouped pair follows its JPG's new name and takes no number of its own.
        let fronts: Vec<PathBuf> = shots.iter().map(|s| s.front.clone()).collect();
        let raws: Vec<Vec<PathBuf>> = shots.iter().map(|s| s.raws.clone()).collect();
        let count: usize = shots.iter().map(|s| s.files().count()).sum();
        let Ok(form) = Form::new(&nv_text::tf("batch.rename_title", &[&count]), 560, 470) else { return };
        form.label(14, 14, 120, 18, "Name pattern");
        form.edit(10, 134, 12, 410, 24, "{name}");
        form.label(134, 40, 410, 34, nv_text::t("batch.template_legend"));
        form.label(14, 84, 120, 18, "Find");
        form.edit(11, 134, 82, 190, 24, "");
        form.label(334, 84, 70, 18, "Replace with");
        form.edit(12, 410, 82, 134, 24, "");
        form.label(14, 120, 120, 18, "Letters");
        form.combo(13, 134, 116, 190, 200, &CaseMode::ALL.iter().map(|c| c.label()).collect::<Vec<_>>(), 0);
        form.check(16, 334, 118, 210, 20, "Make the extension lower case", false);
        form.label(14, 156, 120, 18, "Numbers start at");
        form.edit(14, 134, 152, 70, 24, "1");
        form.label(220, 156, 40, 18, "step");
        form.edit(15, 262, 152, 62, 24, "1");
        form.label(14, 192, 520, 18, "Preview (the files are numbered in the order they are shown)");
        form.list(17, 14, 214, 530, 200);
        form.button(18, 14, 424, 110, 28, "Update preview", false);
        form.button(ID_OK, 360, 424, 90, 28, "Rename", true);
        form.button(ID_CANCEL, 456, 424, 88, 28, "Cancel", false);
        let mut outcome: Option<(Vec<(PathBuf, PathBuf)>, Vec<Result<PathBuf, String>>)> = None;
        // Reading the date taken opens every picture (hundreds of RAW files on a cold disk), and most patterns never use it:
        // it is read the first time a preview actually asks for `{taken}`, not when the window opens.
        let sources = std::cell::RefCell::new(self.sources_for(&fronts, false));
        let taken_read = std::cell::Cell::new(false);
        let ensure_taken = || {
            if !taken_read.get() {
                let offset = offset;
                for s in sources.borrow_mut().iter_mut() {
                    s.taken = nv_codecs::metadata::date_taken(&s.path).and_then(|t| batch::parse_local_datetime(&t, offset));
                }
                taken_read.set(true);
            }
        };
        // The preview is there as soon as the window opens, and follows the pattern and the boxes while they are typed in.
        let preview = |f: &Form| {
            let spec = spec_from(f);
            if spec.template.contains("{taken}") {
                ensure_taken();
            }
            let plan = batch::plan_rename_pairs(&spec, &sources.borrow(), &raws, offset);
            f.list_set(17, &preview_lines(&plan, 60), None);
        };
        preview(&form);
        form.run(&mut |f: &Form, id: u16| {
            match id {
                18 => {
                    preview(f);
                    false
                }
                // One of the pattern / find / replace / number boxes was changed.
                id if id & nv_win::ui::EDIT_CHANGED != 0 && matches!(id & !nv_win::ui::EDIT_CHANGED, 10..=15) => {
                    preview(f);
                    false
                }
                ID_OK => {
                    let spec = spec_from(f);
                    if spec.template.contains("{taken}") {
                        ensure_taken();
                    }
                    let plan = batch::plan_rename_pairs(&spec, &sources.borrow(), &raws, offset);
                    let problems = plan.iter().filter(|p| p.error.is_some()).count();
                    if problems > 0 {
                        f.list_set(17, &preview_lines(&plan, 60), None);
                        nv_win::shell::message(&format!("{problems} of the new names can't be used — see the lines marked ✗ in the preview. Change the pattern and try again."));
                        return false;
                    }
                    if plan.iter().all(|p| p.unchanged) {
                        nv_win::shell::message("These settings leave every name as it is.");
                        return false;
                    }
                    let results = batch::apply_rename(&plan);
                    outcome = Some((batch::renamed_pairs(&plan, &results), results));
                    true
                }
                ID_CANCEL => true,
                _ => false,
            }
        });
        if let Some((renamed, results)) = outcome {
            let ok: Vec<PathBuf> = results.iter().filter_map(|r| r.as_ref().ok().cloned()).collect();
            let failed = results.iter().filter(|r| r.is_err()).count();
            let first_err = results.iter().find_map(|r| r.as_ref().err().cloned());
            let mut msg = format!("Renamed {} file{}", renamed.len(), if renamed.len() == 1 { "" } else { "s" });
            if failed > 0 {
                msg += &format!(" — {failed} failed ({})", first_err.unwrap_or_default());
            }
            if !renamed.is_empty() {
                msg += " — Ctrl+Z to undo";
            }
            // The whole batch is one step.
            self.push_undo(crate::undo::Step::Moved(renamed));
            self.toast(msg);
            self.refresh(ok);
        }
    }

    pub fn batch_convert(&mut self) {
        let paths = self.picked_pictures();
        if paths.is_empty() {
            self.toast("Select the pictures to convert first");
            return;
        }
        // The ffmpeg formats (AVIF / JPEG XL / lossy WebP, combo entries 7..=9) need ffmpeg (§4.6):
        // without it they stay listed but cannot be picked — the selection snaps back to JPEG and
        // this hint (control 30) says why. New controls from 27 up (27 size kind, 28 size value,
        // 29 alpha, 30 ffmpeg hint, 31 JXL distance, 32 write log, 33 after, 34 even on failure);
        // the format combo (10) and the shared quality box (11) keep their ids.
        let ffmpeg_missing = nv_core::ffmpeg::find().is_none();
        let ffmpeg_hint = if ffmpeg_missing { nv_text::tf("convert.ffmpeg_missing_encoders", &[&"AVIF / JPEG XL / WebP (lossy)"]) } else { String::new() };
        let Ok(form) = Form::new(&nv_text::tf("batch.convert_title", &[&paths.len()]), 500, 780) else { return };
        form.label(14, 18, 100, 18, nv_text::t("convert.format"));
        form.combo(10, 124, 14, 200, 200, &["JPEG", "PNG", "WebP (lossless)", "BMP", "TIFF", "TGA", "QOI", "AVIF", "JPEG XL", "WebP (lossy)"], 0);
        form.label(14, 52, 100, 18, "JPEG quality");
        form.edit(11, 124, 48, 60, 24, "90");
        form.label(192, 52, 200, 18, "1 - 100 (90 is a good start)");
        form.label(14, 86, 100, 18, nv_text::t("convert.size_mode"));
        form.combo(27, 124, 82, 180, 200, &["off (original size)", "by percent", "to a long edge", "to a width", "to a height"], 0);
        form.edit(28, 312, 82, 70, 24, "");
        form.label(14, 120, 100, 18, "Alpha");
        form.combo(29, 124, 116, 320, 200, &[nv_text::t("convert.alpha_keep"), nv_text::t("convert.alpha_flatten_white"), nv_text::t("convert.alpha_flatten_black")], 0);
        form.label(14, 154, 100, 18, "JPEG XL distance");
        form.edit(31, 124, 150, 60, 24, "1.0");
        form.label(192, 154, 290, 18, nv_text::t("convert.jxl_lossless_hint"));
        form.label(14, 188, 100, 18, "Save in");
        form.edit(13, 124, 184, 280, 24, "");
        form.button(19, 410, 182, 76, 26, "Browse…", false);
        form.label(124, 214, 360, 18, "(empty: next to each original)");
        form.label(14, 244, 100, 18, "Add to the name");
        form.edit(14, 124, 240, 120, 24, "");
        form.check(15, 14, 276, 470, 20, "Send the originals to the Recycle Bin afterwards", false);
        form.label(14, 310, 100, 18, "Resize with");
        let algos: Vec<&str> = Algo::ALL.iter().map(|a| a.label()).collect();
        form.combo(20, 124, 306, 300, 200, &algos, 0);
        form.check(21, 14, 340, 470, 20, "Apply the edits made in NuEditor (each picture's .nuedit pair file)", false);
        form.label(14, 370, 100, 18, "Preset look");
        let presets = nv_editor::preset::list();
        let mut preset_names = vec!["(none)".to_string()];
        preset_names.extend(presets.iter().map(|p| p.name.clone()));
        let preset_refs: Vec<&str> = preset_names.iter().map(|s| s.as_str()).collect();
        form.combo(22, 124, 366, 300, 200, &preset_refs, 0);
        form.label(14, 404, 100, 18, "Reduce colours");
        form.edit(23, 124, 400, 60, 24, "");
        form.label(192, 404, 290, 18, "2 - 256 (empty: all colours)");
        form.label(14, 438, 100, 18, "File size at most");
        form.edit(24, 124, 434, 60, 24, "");
        form.label(192, 438, 290, 18, "KB (empty: no limit; JPEG quality or size gives)");
        form.label(14, 472, 100, 18, "Watermark");
        form.edit(25, 124, 468, 280, 24, "");
        form.label(124, 498, 360, 18, "(text in the bottom right corner; empty: none)");
        form.label(14, 528, 100, 18, "Remove background");
        form.edit(26, 124, 524, 60, 24, "");
        form.label(192, 528, 290, 18, "0 - 100 tolerance (plain backgrounds; use PNG / WebP)");
        form.check(32, 14, 562, 210, 20, nv_text::t("convert.write_log"), true);
        form.check(35, 240, 562, 244, 20, nv_text::t("convert.skip_existing"), false);
        form.label(14, 596, 100, 18, nv_text::t("convert.after"));
        form.combo(33, 124, 592, 200, 200, &["Nothing", "Shutdown", "Restart", "Sleep"], 0);
        form.check(34, 14, 626, 470, 20, nv_text::t("convert.after_even_fail"), false);
        form.label_id(30, 14, 654, 470, 36, &ffmpeg_hint);
        form.label(14, 696, 470, 36, "Pictures that are already in the chosen format are written as a new file too; nothing is ever overwritten.");
        form.button(ID_OK, 300, 740, 90, 28, "Convert", true);
        form.button(ID_CANCEL, 396, 740, 90, 28, "Cancel", false);
        let mut spec: Option<ConvertSpec> = None;
        let hwnd = self.hwnd;
        form.run(&mut |f: &Form, id: u16| match id {
            id if id == 10 | nv_win::ui::SELECTION_CHANGED => {
                // No ffmpeg: the ffmpeg formats cannot be picked (§4.6).
                if ffmpeg_missing && matches!(f.combo_index(10), 7..=9) {
                    f.combo_set(10, 0);
                    f.set_text(30, &ffmpeg_hint);
                }
                false
            }
            19 => {
                if let Some(d) = nv_win::shell::pick_folder(f.hwnd, "Save the converted pictures in", None) {
                    f.set_text(13, &d.display().to_string());
                }
                false
            }
            ID_OK => {
                if ffmpeg_missing && matches!(f.combo_index(10), 7..=9) {
                    nv_win::shell::message(&ffmpeg_hint);
                    return false;
                }
                let quality = number(&f.text(11), 90).clamp(1, 100) as u8;
                let distance = parse_distance(&f.text(31));
                let Some(format) = spec_format(f.combo_index(10), quality, distance) else { return false };
                let base_out = match format {
                    ConvertFormat::Builtin(o) => o,
                    _ => Out::Jpeg(quality),
                };
                let dest = f.text(13).trim().trim_matches('"').to_string();
                let dest = (!dest.is_empty()).then(|| PathBuf::from(dest));
                if let Some(d) = &dest {
                    if !d.is_dir() {
                        let _ = hwnd;
                        nv_win::shell::message("The folder to save in doesn't exist.");
                        return false;
                    }
                }
                let mut s = ConvertSpec::simple(base_out, None, dest, f.text(14), f.is_checked(15));
                s.format = format;
                s.size_mode = size_mode_from(f.combo_index(27), &f.text(28));
                s.alpha = match f.combo_index(29) {
                    1 => AlphaPolicy::Flatten([255, 255, 255]),
                    2 => AlphaPolicy::Flatten([0, 0, 0]),
                    _ => AlphaPolicy::KeepOrPng,
                };
                s.write_log = f.is_checked(32);
                s.skip_existing = f.is_checked(35);
                s.after = match f.combo_index(33) {
                    1 => AfterAction::Shutdown,
                    2 => AfterAction::Restart,
                    3 => AfterAction::Sleep,
                    _ => AfterAction::Nothing,
                };
                s.after_even_on_failure = f.is_checked(34);
                s.after_delay_s = 60;
                s.algo = Algo::ALL.get(f.combo_index(20)).copied().unwrap_or(Algo::Lanczos);
                s.apply_edits = f.is_checked(21);
                s.preset = f.combo_index(22).checked_sub(1).and_then(|i| presets.get(i)).map(|p| p.path.clone());
                let colours = number(&f.text(23), 0);
                s.colours = (colours >= 2).then_some(colours.min(256) as u32);
                let kb = number(&f.text(24), 0);
                s.target_kb = (kb >= 1).then_some(kb.min(1_000_000) as u32);
                let mark = f.text(25);
                s.watermark = (!mark.trim().is_empty()).then(|| mark.trim().to_string());
                let bg = number(&f.text(26), 0);
                s.remove_bg = (bg >= 1).then_some(bg.min(100) as f32);
                spec = Some(s);
                true
            }
            ID_CANCEL => true,
            _ => false,
        });
        if let Some(spec) = spec {
            self.convert_selected(spec);
        }
    }
    /// Tools "Convert video…": the separate video dialog (plan §6 — the stills form above is
    /// not overloaded). `trim_ms` is the viewer marks range `(start, end)` in ms when opened
    /// from the viewer; the gallery passes None. Auto shows `convert_plan::auto_plan`'s plan
    /// and notes for the first file before anything starts (the job replans each file from its
    /// own probe); Manual takes codec/container/size/fps/audio verbatim with the §6 preflight
    /// warnings shown live. Submission goes through `ops::convert_video_selected`, the same
    /// runner as stills. The gallery menus call it with `None`; a viewer entry point can pass
    /// the viewer's marks range (Wave 3 wiring: the gallery menus land it).
    pub fn batch_convert_video(&mut self, trim_ms: Option<(u64, u64)>) {
        use nv_core::convert_plan::{auto_plan, Priority, UpMethod, VideoTarget};
        let paths = self.picked_pictures();
        if paths.is_empty() {
            self.toast("Select the videos to convert first");
            return;
        }
        // Every video path is ffmpeg file-to-file (§6): without it the job can only say so,
        // so the dialog opens with the reason showing and Convert disabled.
        let ffmpeg_missing = nv_core::ffmpeg::find().is_none();
        let ffmpeg_hint = if ffmpeg_missing {
            nv_text::tf("convert.ffmpeg_missing_encoders", &[&"libx264 / libx265 / libvpx-vp9 / libsvtav1"])
        } else {
            String::new()
        };
        // The plan/preflight preview is computed for the first file; a batch replans per file.
        let first_probe: Option<nv_core::ffmpeg::Probe> = if ffmpeg_missing { None } else { paths.first().and_then(|p| nv_core::ffmpeg::probe(p).ok()) };
        let first_name = paths.first().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let trim_label = trim_ms.map(|(s, e)| nv_text::tf("convert.trim_label", &[&format!("{}.{:03}s", s / 1000, s % 1000), &format!("{}.{:03}s", e / 1000, e % 1000)])).unwrap_or_default();
        let Ok(form) = Form::new(&nv_text::tf("convert.video_title", &[&paths.len().to_string()]), 560, 905) else { return };
        form.label(14, 18, 110, 18, "Mode");
        form.combo(40, 130, 14, 220, 200, &[nv_text::t("convert.mode_auto"), nv_text::t("convert.mode_manual")], 0);
        form.label(14, 52, 110, 18, "Priority");
        form.combo(41, 130, 48, 220, 200, &[nv_text::t("convert.priority_compat"), nv_text::t("convert.priority_quality")], 0);
        form.label(350, 52, 200, 18, "(Auto mode only)");
        form.label(14, 86, 110, 18, nv_text::t("convert.target_mb"));
        form.edit(42, 130, 82, 90, 24, "");
        form.label(230, 86, 320, 18, "(empty: no limit)");
        form.label(14, 120, 110, 18, nv_text::t("convert.fps"));
        form.edit(43, 130, 116, 90, 24, "");
        form.label(230, 120, 320, 18, "(empty: source fps; Manual only)");
        form.label_id(70, 14, 154, 110, 18, "");
        form.combo(44, 130, 150, 280, 200, &["Duplicate frames", "Blend frames", "Motion interpolate (slow)"], 0);
        form.label(14, 188, 110, 18, "Video codec");
        form.combo(45, 130, 184, 200, 200, &["libx264", "libx265", "libvpx-vp9", "libsvtav1"], 0);
        form.label(14, 222, 110, 18, "Container");
        form.combo(46, 130, 218, 200, 200, &["mp4", "mkv", "webm", "mov"], 0);
        form.label(14, 256, 110, 18, "Width x height");
        form.edit(47, 130, 252, 80, 24, "");
        form.label(214, 256, 20, 18, "x");
        form.edit(48, 224, 252, 80, 24, "");
        form.label(314, 256, 240, 18, "(empty: keep source)");
        form.label(14, 290, 110, 18, "Quality");
        form.edit(49, 130, 286, 60, 24, "80");
        form.label(200, 290, 350, 18, "(1-100; Manual without a size target)");
        form.label(14, 324, 110, 18, "Audio codec");
        form.combo(50, 130, 320, 200, 200, &["aac", "libopus", "libmp3lame", "(no audio)"], 0);
        form.label(14, 358, 110, 18, "Audio bitrate");
        form.edit(51, 130, 354, 80, 24, "");
        form.label(220, 358, 330, 18, "(kbit/s; empty: 128)");
        form.label(14, 392, 110, 18, "Audio channels");
        form.edit(52, 130, 388, 60, 24, "");
        form.label(200, 392, 350, 18, nv_text::t("convert.audio_channels_hint"));
        form.label(14, 426, 110, 18, "Save in");
        form.edit(53, 130, 422, 320, 24, "");
        form.button(54, 456, 420, 84, 26, "Browse…", false);
        form.label(14, 460, 110, 18, "Add to the name");
        form.edit(55, 130, 456, 160, 24, "_converted");
        form.check(56, 14, 492, 470, 20, "Send the originals to the Recycle Bin afterwards", false);
        form.check(57, 14, 522, 470, 20, nv_text::t("convert.write_log"), true);
        form.label(14, 556, 110, 18, nv_text::t("convert.after"));
        form.combo(58, 130, 552, 200, 200, &["Nothing", "Shutdown", "Restart", "Sleep"], 0);
        form.check(59, 14, 586, 470, 20, nv_text::t("convert.after_even_fail"), false);
        form.label_id(71, 14, 616, 532, 18, &trim_label);
        form.label_id(72, 14, 640, 532, 36, &ffmpeg_hint);
        form.label(14, 682, 200, 18, "Plan");
        form.list(60, 14, 704, 532, 150);
        form.button(ID_OK, 350, 864, 90, 28, "Convert", true);
        form.button(ID_CANCEL, 446, 864, 90, 28, "Cancel", false);

        // The Manual fields, verbatim (§6): every read is from the form, so the preview below
        // and the OK handler build exactly the same target.
        let manual_target = |f: &Form| -> VideoTarget {
            const ENCODERS: [&str; 4] = ["libx264", "libx265", "libvpx-vp9", "libsvtav1"];
            const CONTAINERS: [&str; 4] = ["mp4", "mkv", "webm", "mov"];
            const AUDIO: [&str; 4] = ["aac", "libopus", "libmp3lame", ""];
            let audio_codec = AUDIO[f.combo_index(50).min(3)].to_string();
            let audio_bps = if audio_codec.is_empty() {
                0
            } else {
                match f.text(51).trim().parse::<i64>() {
                    Ok(kbps) if kbps > 0 => (kbps.min(4096) as u64) * 1000,
                    _ => 128_000,
                }
            };
            VideoTarget {
                container: CONTAINERS[f.combo_index(46).min(3)].to_string(),
                video_encoder: ENCODERS[f.combo_index(45).min(3)].to_string(),
                width: number(&f.text(47), 0).max(0) as u32,
                height: number(&f.text(48), 0).max(0) as u32,
                fps: f.text(43).trim().parse::<f64>().ok().filter(|v| v.is_finite() && *v > 0.0),
                fps_up: match f.combo_index(44) {
                    1 => UpMethod::Blend,
                    2 => UpMethod::Motion,
                    _ => UpMethod::Duplicate,
                },
                target_bytes: ops::parse_target_mb(&f.text(42)),
                audio_codec,
                audio_bps,
                audio_channels: number(&f.text(52), 0).clamp(0, 8) as u32,
                quality: number(&f.text(49), 80).clamp(1, 100) as u8,
            }
        };
        // Refresh the enables and the plan list: Auto recomputes `auto_plan` from the first
        // file's (trimmed) probe, Manual re-runs the §6 preflight. The fps-up combo and its
        // label appear only when the manual target fps is above the source fps.
        let refresh = |f: &Form| {
            let manual = f.combo_index(40) == 1;
            f.enable(41, !manual && !ffmpeg_missing);
            for id in [43_u16, 45, 46, 47, 48, 49, 50, 51, 52] {
                f.enable(id, manual && !ffmpeg_missing);
            }
            let target_fps = f.text(43).trim().parse::<f64>().ok().filter(|v| v.is_finite() && *v > 0.0);
            let src_fps = first_probe.as_ref().map(|p| p.fps as f64).unwrap_or(0.0);
            let up_applies = manual && matches!(target_fps, Some(tf) if tf > src_fps);
            f.enable(44, up_applies && !ffmpeg_missing);
            f.set_text(70, if up_applies { nv_text::t("convert.fps_up_method") } else { "" });
            let mut hint = ffmpeg_hint.clone();
            if up_applies && f.combo_index(44) == 2 {
                if !hint.is_empty() {
                    hint.push(' ');
                }
                hint.push_str(if nv_core::ffmpeg::has_filter("minterpolate") {
                    "Motion interpolation is slow (Blend/Duplicate are much faster)."
                } else {
                    "This ffmpeg has no minterpolate filter: Motion interpolation is not available."
                });
            }
            f.set_text(72, &hint);
            let mut lines: Vec<String> = Vec::new();
            if ffmpeg_missing {
                lines.push(ffmpeg_hint.clone());
            } else if let Some(probe) = &first_probe {
                let mut shown_probe = probe.clone();
                let spanned = match trim_ms {
                    Some(t) => {
                        let duration_ms = if probe.duration_s > 0.0 { (probe.duration_s * 1000.0).round() as u64 } else { 0 };
                        match ops::trim_span_ms(duration_ms, t) {
                            Ok((s, e)) => {
                                shown_probe.duration_s = (e - s) as f64 / 1000.0;
                                Ok(())
                            }
                            Err(e) => Err(e),
                        }
                    }
                    None => Ok(()),
                };
                match spanned {
                    Err(e) => lines.push(e),
                    Ok(()) => {
                        if manual {
                            let t = manual_target(f);
                            let (w, h) = ops::resolve_video_dims(&t, probe);
                            lines.push(format!(
                                "Manual for {first_name}: {} in .{} {w}x{h} at {} fps, audio {} {} bps {} ch{}",
                                t.video_encoder,
                                t.container,
                                t.fps.map(|v| format!("{v}")).unwrap_or_else(|| "source".into()),
                                if t.audio_codec.is_empty() { "no audio".to_string() } else { t.audio_codec.clone() },
                                t.audio_bps,
                                t.audio_channels,
                                t.target_bytes.map(|b| format!(", at most {b} bytes")).unwrap_or_default()
                            ));
                            if !nv_core::ffmpeg::has_encoder(&t.video_encoder) {
                                lines.push(nv_text::tf("convert.ffmpeg_missing_encoders", &[&t.video_encoder]));
                            }
                            for w in ops::video_preflight(&t, probe, shown_probe.duration_s) {
                                lines.push(format!("Warning: {w}"));
                            }
                        } else {
                            let priority = if f.combo_index(41) == 1 { Priority::Quality } else { Priority::Compatible };
                            let target_bytes = ops::parse_target_mb(&f.text(42)).unwrap_or(0);
                            let (t, notes) = auto_plan(&shown_probe, target_bytes, priority);
                            lines.push(format!(
                                "Auto plan for {first_name}: {} in .{} {}x{} at {} fps, audio {} {} bps {} ch{}",
                                t.video_encoder,
                                t.container,
                                t.width,
                                t.height,
                                t.fps.map(|v| format!("{v}")).unwrap_or_else(|| "source".into()),
                                if t.audio_codec.is_empty() { "no audio".to_string() } else { t.audio_codec.clone() },
                                t.audio_bps,
                                t.audio_channels,
                                t.target_bytes.map(|b| format!(", at most {b} bytes")).unwrap_or_default()
                            ));
                            if paths.len() > 1 {
                                lines.push(format!("… each of the {} files is planned from its own probe when the job runs", paths.len()));
                            }
                            if !nv_core::ffmpeg::has_encoder(&t.video_encoder) {
                                lines.push(nv_text::tf("convert.ffmpeg_missing_encoders", &[&t.video_encoder]));
                            }
                            lines.extend(notes);
                        }
                    }
                }
            } else {
                lines.push("ffprobe could not read the first file, so no plan can be shown; the job will report the file's own error.".into());
            }
            f.list_set(60, &lines, None);
        };
        refresh(&form);
        form.enable(ID_OK, !ffmpeg_missing);
        let mut spec: Option<ops::VideoConvertSpec> = None;
        form.run(&mut |f: &Form, id: u16| {
            let base = id & !nv_win::ui::EDIT_CHANGED & !nv_win::ui::SELECTION_CHANGED;
            match base {
                54 => {
                    if let Some(d) = nv_win::shell::pick_folder(f.hwnd, "Save the converted videos in", None) {
                        f.set_text(53, &d.display().to_string());
                    }
                    false
                }
                40..=52 => {
                    refresh(f);
                    false
                }
                ID_OK => {
                    if ffmpeg_missing {
                        nv_win::shell::message(&ffmpeg_hint);
                        return false;
                    }
                    let target_text = f.text(42);
                    let target_bytes = ops::parse_target_mb(&target_text);
                    if !target_text.trim().is_empty() && target_bytes.is_none() {
                        nv_win::shell::message("Could not read the file-size target: write a number of megabytes, or leave it empty for no limit.");
                        return false;
                    }
                    let dest = f.text(53).trim().trim_matches('"').to_string();
                    let dest = (!dest.is_empty()).then(|| PathBuf::from(dest));
                    if let Some(d) = &dest {
                        if !d.is_dir() {
                            nv_win::shell::message("The folder to save in doesn't exist.");
                            return false;
                        }
                    }
                    let (manual, priority) = if f.combo_index(40) == 1 {
                        let t = manual_target(f);
                        if !nv_core::ffmpeg::has_encoder(&t.video_encoder) {
                            nv_win::shell::message(&nv_text::tf("convert.ffmpeg_missing_encoders", &[&t.video_encoder]));
                            return false;
                        }
                        if !ops::codec_container_ok(&t.video_encoder, &t.container) {
                            nv_win::shell::message(&format!(
                                "{} cannot go into a .{} file (VP9 needs WebM, AV1 needs MP4/MKV/WebM, x264/x265 need MP4/MKV). Choose a matching container.",
                                t.video_encoder,
                                t.container.trim().trim_start_matches('.')
                            ));
                            return false;
                        }
                        if t.fps_up == UpMethod::Motion {
                            if let (Some(tf), Some(probe)) = (t.fps, &first_probe) {
                                if tf > probe.fps as f64 && !nv_core::ffmpeg::has_filter("minterpolate") {
                                    f.combo_set(44, 0);
                                    refresh(f);
                                    nv_win::shell::message("This ffmpeg has no minterpolate filter, so Motion interpolation is not available. Duplicate or Blend frames instead.");
                                    return false;
                                }
                            }
                        }
                        (Some(t), Priority::Compatible)
                    } else {
                        (None, if f.combo_index(41) == 1 { Priority::Quality } else { Priority::Compatible })
                    };
                    spec = Some(ops::VideoConvertSpec {
                        manual_target: manual,
                        priority,
                        target_bytes,
                        dest,
                        suffix: f.text(55),
                        delete_originals: f.is_checked(56),
                        write_log: f.is_checked(57),
                        after: match f.combo_index(58) {
                            1 => AfterAction::Shutdown,
                            2 => AfterAction::Restart,
                            3 => AfterAction::Sleep,
                            _ => AfterAction::Nothing,
                        },
                        after_even_on_failure: f.is_checked(59),
                        after_delay_s: 60,
                        trim_ms,
                    });
                    true
                }
                ID_CANCEL => true,
                _ => false,
            }
        });
        if let Some(spec) = spec {
            self.convert_video_selected(spec);
        }
    }

    pub fn batch_times(&mut self) {
        let Some(shots) = self.batch_shots("batch.select_times") else { return };
        let paths: Vec<PathBuf> = shots.iter().flat_map(|s| s.files().cloned()).collect();
        let offset = nv_win::utc_offset_minutes();
        let now = batch::format_local(batch::unix_of(std::time::SystemTime::now()), offset);
        let Ok(form) = Form::new(&nv_text::tf("batch.times_title", &[&paths.len()]), 500, 360) else { return };
        form.label(14, 16, 460, 18, "What the new time is");
        form.combo(10, 14, 38, 470, 200, &["Set every file to a date and time", "Move the time of every file earlier or later", "Take it from the picture (EXIF date taken)"], 0);
        form.label(14, 78, 120, 18, "Date and time");
        form.edit(11, 134, 74, 200, 24, &now);
        form.label(344, 78, 140, 18, "year-month-day h:m:s");
        form.label(14, 110, 460, 18, "Each file after the first gets this many seconds more (0: all the same)");
        form.edit(12, 14, 132, 80, 24, "0");
        form.label(14, 168, 460, 18, nv_text::t("batch.time_shift_hint"));
        form.label(14, 194, 40, 18, "days");
        form.edit(13, 54, 190, 56, 24, "0");
        form.label(120, 194, 40, 18, "hours");
        form.edit(14, 164, 190, 56, 24, "0");
        form.label(230, 194, 50, 18, "minutes");
        form.edit(15, 284, 190, 56, 24, "0");
        form.label(14, 232, 100, 18, "Change");
        form.check(16, 90, 230, 110, 20, "Modified", true);
        form.check(17, 206, 230, 110, 20, "Created", true);
        form.check(18, 320, 230, 130, 20, "Last opened", false);
        form.button(ID_OK, 300, 308, 90, 28, "Apply", true);
        form.button(ID_CANCEL, 396, 308, 90, 28, "Cancel", false);
        let mut chosen: Option<(TimeRule, WhichTimes)> = None;
        form.run(&mut |f: &Form, id: u16| match id {
            ID_OK => {
                let which = WhichTimes { modified: f.is_checked(16), created: f.is_checked(17), accessed: f.is_checked(18) };
                if !(which.modified || which.created || which.accessed) {
                    nv_win::shell::message("Tick at least one of Modified, Created, Last opened.");
                    return false;
                }
                let rule = match f.combo_index(10) {
                    0 => match batch::parse_local_datetime(&f.text(11), offset) {
                        Some(unix) => TimeRule::Set { unix, step: number(&f.text(12), 0) },
                        None => {
                            nv_win::shell::message("That date isn't a real date and time. Write it like 2025-06-01 14:30:00.");
                            return false;
                        }
                    },
                    1 => TimeRule::Shift(shift_seconds(number(&f.text(13), 0), number(&f.text(14), 0), number(&f.text(15), 0), 0)),
                    _ => TimeRule::FromTaken,
                };
                chosen = Some((rule, which));
                true
            }
            ID_CANCEL => true,
            _ => false,
        });
        if let Some((rule, which)) = chosen {
            self.spawn_job("Changing time stamps", move |progress, _cancel| {
                let (total, changed) = set_times(&shots, rule, which, offset, progress);
                let (done, skipped, failed) = changed;
                let mut message = format!("Time stamp changed on {done} of {total} files");
                if skipped > 0 {
                    message += &format!(" ({skipped} have no date taken)");
                }
                if let Some(e) = failed {
                    message += &format!(" — {e}");
                }
                JobResult { message, refresh: true, select: paths.clone() }
            });
        }
    }

    pub fn batch_strip(&mut self) {
        let Some(shots) = self.batch_shots("batch.select_strip") else { return };
        // The RAW files too: they can't be cleaned, and the message at the end has to say so.
        let paths: Vec<PathBuf> = shots.iter().flat_map(|s| s.files().cloned()).collect();
        let Ok(form) = Form::new(&nv_text::tf("batch.strip_title", &[&paths.len()]), 480, 250) else { return };
        form.label(14, 14, 450, 70, "Removes EXIF (camera, date, GPS position), XMP, IPTC and text comments from JPEG, PNG and WebP files. The picture itself is not touched or re-compressed, and the colour profile stays.");
        form.check(10, 14, 96, 450, 20, "Keep the orientation, so rotated photos stay upright", true);
        form.label(14, 126, 450, 36, "The original of every changed file is kept in NuViewer's undo folder for 7 days. Other formats are skipped.");
        form.button(ID_OK, 270, 196, 100, 28, "Remove", true);
        form.button(ID_CANCEL, 376, 196, 90, 28, "Cancel", false);
        let mut keep: Option<bool> = None;
        form.run(&mut |f: &Form, id: u16| match id {
            ID_OK => {
                keep = Some(f.is_checked(10));
                true
            }
            ID_CANCEL => true,
            _ => false,
        });
        if let Some(keep_orientation) = keep {
            let pending = self.undo_pending.clone();
            self.spawn_job("Removing metadata", move |progress, _cancel| {
                let total = paths.len();
                let (mut changed, mut clean, mut skipped, mut first_err) = (0, 0, 0, None);
                let mut undo = Vec::new();
                for (i, p) in paths.iter().enumerate() {
                    if !progress(format!("{} / {total}", i + 1)) {
                        break;
                    }
                    match ops::strip_one(p, keep_orientation) {
                        Ok(Some(pair)) => {
                            changed += 1;
                            undo.push(pair);
                        }
                        Ok(None) => clean += 1,
                        Err(e) => {
                            skipped += 1;
                            first_err.get_or_insert(e);
                        }
                    }
                }
                // Ctrl+Z restores every changed file from the backups the job made.
                if !undo.is_empty() {
                    if let Ok(mut q) = pending.lock() {
                        q.push(crate::undo::Step::Stripped(undo));
                    }
                }
                let mut message = format!("Metadata removed from {changed} file{}", if changed == 1 { "" } else { "s" });
                if clean > 0 {
                    message += &format!(", {clean} had none");
                }
                if skipped > 0 {
                    message += &format!(", {skipped} skipped ({})", first_err.unwrap_or_default());
                }
                JobResult { message, refresh: true, select: paths.clone() }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_fall_back_to_the_default() {
        assert_eq!(number(" 42 ", 1), 42);
        assert_eq!(number("", 7), 7);
        assert_eq!(number("abc", 7), 7);
        assert_eq!(number("-3", 0), -3);
    }

    #[test]
    fn format_combo_indexes_map_to_formats() {
        assert_eq!(spec_format(0, 90, 1.0), Some(ConvertFormat::Builtin(Out::Jpeg(90))));
        assert_eq!(spec_format(1, 90, 1.0), Some(ConvertFormat::Builtin(Out::Png)));
        assert_eq!(spec_format(2, 90, 1.0), Some(ConvertFormat::Builtin(Out::Webp)));
        assert_eq!(spec_format(3, 90, 1.0), Some(ConvertFormat::Builtin(Out::Bmp)));
        assert_eq!(spec_format(6, 90, 1.0), Some(ConvertFormat::Builtin(Out::Qoi)));
        assert_eq!(spec_format(7, 80, 1.0), Some(ConvertFormat::Avif { quality: 80 }));
        assert_eq!(spec_format(8, 80, 2.5), Some(ConvertFormat::Jxl { distance: 2.5 }));
        assert_eq!(spec_format(9, 75, 1.0), Some(ConvertFormat::WebpLossy { quality: 75 }));
        assert_eq!(spec_format(10, 90, 1.0), None);
    }

    #[test]
    fn the_files_of_one_shot_get_one_time() {
        let d = std::env::temp_dir().join(format!("nv_gal_times_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let file = |n: &str| {
            std::fs::write(d.join(n), b"x").unwrap();
            d.join(n)
        };
        let shots = vec![Shot { front: file("a.jpg"), raws: vec![file("a.cr3")] }, Shot { front: file("b.jpg"), raws: Vec::new() }];
        let which = WhichTimes { created: false, modified: true, accessed: false };
        let (total, (done, skipped, failed)) = set_times(&shots, TimeRule::Set { unix: 1_600_000_000, step: 10 }, which, 0, &|_| true);
        assert_eq!((total, done, skipped, failed), (3, 3, 0, None));
        let at = |n: &str| batch::read_file_times(&d.join(n)).unwrap().1;
        assert_eq!((at("a.jpg"), at("a.cr3"), at("b.jpg")), (1_600_000_000, 1_600_000_000, 1_600_000_010), "a step per picture, not per file");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn shifts_add_up() {
        assert_eq!(shift_seconds(1, 2, 3, 4), 86_400 + 7200 + 180 + 4);
        assert_eq!(shift_seconds(0, -1, 0, 0), -3600);
    }

    #[test]
    fn the_preview_shows_changes_problems_and_how_many_more() {
        let plan = vec![
            PlanItem { from: "C:\\a\\x.jpg".into(), to: "C:\\a\\y.jpg".into(), unchanged: false, error: None },
            PlanItem { from: "C:\\a\\z.jpg".into(), to: "C:\\a\\z.jpg".into(), unchanged: true, error: None },
            PlanItem { from: "C:\\a\\w.jpg".into(), to: "C:\\a\\w?.jpg".into(), unchanged: false, error: Some("bad".into()) },
            PlanItem { from: "C:\\a\\v.jpg".into(), to: "C:\\a\\v2.jpg".into(), unchanged: false, error: None },
        ];
        let lines = preview_lines(&plan, 3);
        assert_eq!(lines[0], "x.jpg   →   y.jpg");
        assert!(lines[1].contains("unchanged") && lines[2].contains("✗ bad"));
        assert_eq!(lines[3], "… and 1 more");
    }
}
