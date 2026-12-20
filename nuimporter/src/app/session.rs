//! The session: what arrived, its film-strip thumbnails, and the commands that act on the selected picture.

use super::*;
use super::types::*;
use super::sources::{open_in_editor, open_in_viewer};

/// Bulk-save RAM-held clipboard-history items to the destination folder. Original-name mode
/// copies each item as it was; pattern mode runs it through `importer::save_file` with the
/// user's name pattern (with `{original}` replaced by the item's original stem). Sets each
/// saved item's `saved_path` and returns (saved, failed, saved indices).
pub(super) fn bulk_save_items(items: &mut [SessionItem], targets: &[usize], prefs: &nv_core::prefs::Prefs, pictures: Option<PathBuf>, original_names: bool, utc_off: i32) -> (usize, usize, Vec<usize>) {
    let (mut saved, mut failed, mut done) = (0usize, 0usize, Vec::new());
    for &i in targets {
        let Some(it) = items.get(i) else { continue };
        if !is_ram_item(it) {
            continue;
        }
        let orig = if it.orig_name.is_empty() {
            it.src_path.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "picture.png".into())
        } else {
            it.orig_name.clone()
        };
        let source = it.source;
        let Some(bytes) = item_bytes(it) else {
            failed += 1;
            continue;
        };
        let result = if original_names {
            let mut p = prefs.clone();
            p.import_format = "same".to_string();
            importer::save_file(&p, pictures.clone(), source, &orig, &bytes, utc_off)
        } else {
            let mut p = prefs.clone();
            let stem = Path::new(&orig).file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            p.import_name = p.import_name.replace("{original}", &stem);
            importer::save_file(&p, pictures.clone(), source, &orig, &bytes, utc_off)
        };
        match result {
            Ok(dst) => {
                items[i].saved_path = Some(dst);
                saved += 1;
                done.push(i);
            }
            Err(_) => failed += 1,
        }
    }
    (saved, failed, done)
}

impl App {
    /// Write the metadata editor's fields and keywords into a saved file (shell property
    /// system, so formats with a property handler carry them: JPEG/TIFF and a few more).
    pub(super) fn apply_meta(&self, path: &Path) {
        use nv_win::props::Field as Pf;
        for (f, v) in [
            (Pf::Title, self.meta_title_ti.text()),
            (Pf::Comment, self.meta_desc_ti.text()),
            (Pf::Author, self.meta_creator_ti.text()),
            (Pf::Copyright, self.meta_copyright_ti.text()),
        ] {
            let v = v.trim();
            if !v.is_empty() {
                let _ = nv_win::props::write(path, f, v);
            }
        }
        let kw = self.keywords_ti.text().replace(',', ";");
        let kw = kw.trim().trim_matches(';').trim();
        if !kw.is_empty() {
            let _ = nv_win::props::write(path, Pf::Keywords, kw);
        }
    }

    /// EXIF/file rows for the selected picture (Image information section), cached by file.
    pub(super) fn image_info_rows(&mut self) -> Vec<(String, String)> {
        let Some(path) = self.selected_saved_path() else { return Vec::new() };
        let meta = std::fs::metadata(&path).ok();
        let len = meta.as_ref().map(|m| m.len()).unwrap_or(0);
        let mtime = meta.and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::SystemTime::UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64).unwrap_or(0);
        if let Some((p, l, t, rows)) = &self.info_cache {
            if *p == path && *l == len && *t == mtime {
                return rows.clone();
            }
        }
        let rows = nv_codecs::metadata::describe(&path, utc());
        self.info_cache = Some((path, len, mtime, rows.clone()));
        rows
    }
}

impl App {
    pub(super) fn push_session(&mut self, source: Source, label: String, width: u32, height: u32, saved_path: Option<PathBuf>, thumb: Thumb) {
        self.session.push(SessionItem { source, label, time: now_time(), width, height, saved_path, thumb, ram_bytes: None, src_path: None, orig_name: String::new(), kept: false });
        if self.preview_pin.is_none() {
            // Following: in the Camera tab only a camera arrival becomes the new LIVE frame (the
            // preview tracks the watched folder at once); elsewhere every arrival is followed.
            self.follow_strip = true;
            if self.active_tab != SrcTab::Camera || source == Source::Camera {
                let idx = self.session.len() - 1;
                self.apply_selection(Some(idx));
            }
        }
    }

    pub(super) fn thumb_id(idx: usize) -> u64 {
        THUMB_ID_BASE + idx as u64
    }

    /// Thumbnails for the slots on screen, made on demand and kept only for the visible range (the GPU cache
    /// is bounded by what the strip shows): a saved file through `decode_for_thumbnail` shrunk to the slot,
    /// floating pixels from the small copy kept in the session. A picture that will not decode is remembered
    /// so it is not retried every frame.
    pub(super) fn ensure_thumbs(&mut self, slots: &[(usize, [f32; 4])]) {
        if self.renderer.is_none() {
            return;
        }
        let edge = slots.first().map(|(_, r)| (((r[2] - r[0]) * 2.0).ceil() as u32).max(96)).unwrap_or(220);
        let mut made: Vec<(usize, nv_codecs::Image)> = Vec::new();
        for &(idx, _) in slots {
            let has = self.renderer.as_ref().is_some_and(|r| r.has_thumb(Self::thumb_id(idx)));
            if has || self.thumb_failed.contains(&idx) {
                continue;
            }
            let Some(thumb) = self.session.get(idx).map(|it| it.thumb.clone()) else { continue };
            let img = match thumb {
                Thumb::Path(path) => nv_codecs::decode_for_thumbnail(&path).ok().map(|full| {
                    let mut small = nv_codecs::downscale(&full, edge).finish_for_thumb();
                    small.srgb_to_output();
                    small
                }),
                Thumb::Pixels(pixels) => {
                    let long = pixels.w.max(pixels.h);
                    let p = if long > edge && long > 0 {
                        let s = edge as f32 / long as f32;
                        let small = resize(&pixels, ((pixels.w as f32 * s).round() as u32).max(1), ((pixels.h as f32 * s).round() as u32).max(1), Algo::Area);
                        small
                    } else {
                        (*pixels).clone()
                    };
                    let mut img = nv_codecs::Image::new(p.w, p.h, p.rgba);
                    img.srgb_to_output();
                    Some(img)
                }
            };
            match img {
                Some(img) => made.push((idx, img)),
                None => {
                    self.thumb_failed.insert(idx);
                }
            }
        }
        if let Some(r) = self.renderer.as_mut() {
            for (idx, img) in &made {
                if r.upload_thumb(Self::thumb_id(*idx), img).is_err() && !r.is_lost() {
                    // Marked failed below, once the renderer borrow ends. A lost device is not the
                    // picture's fault: the strip asks again after the recovery.
                    self.thumb_failed.insert(*idx);
                }
            }
            match (slots.first(), slots.last()) {
                (Some((first, _)), Some((last, _))) => {
                    let (lo, hi) = (*first, *last);
                    r.retain_thumbs(|id| {
                        let i = id.wrapping_sub(THUMB_ID_BASE);
                        id >= THUMB_ID_BASE && (i as usize) >= lo && (i as usize) <= hi
                    });
                }
                _ => r.retain_thumbs(|_| false),
            }
        }
    }

    pub(super) fn selected_saved_path(&self) -> Option<PathBuf> {
        self.selected.and_then(|i| self.session.get(i)).and_then(item_file)
    }

    /// The files the picture commands work on: the selected picture's file, else every file saved this session.
    pub(super) fn action_files(&self) -> Vec<PathBuf> {
        if let Some(p) = self.selected_saved_path() {
            return vec![p];
        }
        self.session.iter().filter_map(item_file).collect()
    }

    /// What a right-click on picture `idx` (or on the preview, `None` = the selected one) acts on:
    /// that picture's file when it has one, else every file saved this session.
    pub(super) fn ctx_files(&self, idx: Option<usize>) -> Vec<PathBuf> {
        if let Some(p) = idx.and_then(|i| self.session.get(i)).and_then(item_file) {
            return vec![p];
        }
        if idx.is_none() {
            return self.action_files();
        }
        self.session.iter().filter_map(item_file).collect()
    }

    pub(super) fn extract_frames_of(&mut self, files: Vec<PathBuf>) {
        if files.is_empty() {
            return nv_win::shell::message(nv_text::t("importer.no_pictures"));
        }
        let opts = nv_core::frames::Options::from_prefs(&Settings::load().more);
        if let Some(results) = nv_win::progress::run(nv_text::t("importer.frames"), "", move |cancel, report| {
            nv_core::frames::extract_many(&files, &opts, cancel, &mut |i, n, name, done, total| {
                report.set(done, total);
                report.line(&if n > 1 { format!("{name}   ({} of {n})", i + 1) } else { name.to_string() });
            })
        }) {
            nv_win::shell::message(&nv_core::frames::summary_many(&results));
        }
    }

    /// Write a RAM-held item to a temp file when a command needs a real path (open, edit,
    /// share, show in Explorer): the only disk touch a history item ever gets before saving,
    /// and only on that command. The file then serves as the item's source path.
    pub(super) fn materialize(&mut self, idx: usize) -> Option<PathBuf> {
        if let Some(p) = self.session.get(idx).and_then(item_file).filter(|p| p.is_file()) {
            return Some(p);
        }
        let (bytes, name) = {
            let it = self.session.get(idx)?;
            (it.ram_bytes.clone()?, if it.orig_name.is_empty() { "picture.png".to_string() } else { it.orig_name.clone() })
        };
        let dir = std::env::temp_dir().join("NuViewer").join("importer-ram");
        std::fs::create_dir_all(&dir).ok()?;
        let dst = nv_core::fileops::unique_path(&dir, std::ffi::OsStr::new(&name));
        std::fs::write(&dst, &bytes).ok()?;
        if let Some(it) = self.session.get_mut(idx) {
            it.src_path = Some(dst.clone());
        }
        Some(dst)
    }

    /// Copy a picture to the clipboard: decoded from its file (saved destination or the real
    /// file it points at) when it has one, else from the bytes held in RAM, else the pixels
    /// it arrived as (the small copy kept for the preview).
    pub(super) fn copy_picture(&mut self, idx: usize) {
        let Some(item) = self.session.get(idx) else { return };
        let shot = if let Some(p) = item_file(item).filter(|p| p.is_file()) {
            match nv_codecs::decode_file_first_frame(&p).map(|im| im.finish_for_cpu()) {
                Ok(img) => Some(Shot { width: img.width, height: img.height, rgba: img.rgba }),
                Err(_) => None,
            }
        } else if let Some(bytes) = &item.ram_bytes {
            let ext = Path::new(&item.orig_name).extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_else(|| "png".into());
            nv_codecs::decode_bytes_hint(bytes, &ext).ok().map(|im| {
                let im = im.finish_for_cpu();
                Shot { width: im.width, height: im.height, rgba: im.rgba }
            })
        } else {
            match &item.thumb {
                Thumb::Pixels(p) => Some(Shot { width: p.w, height: p.h, rgba: p.rgba.clone() }),
                Thumb::Path(_) => None,
            }
        };
        match shot {
            Some(s) => match capture::clipboard_set_image(self.hwnd, &s) {
                Ok(()) => self.set_status(nv_text::t("importer.on_clipboard")),
                Err(e) => self.set_status(&nv_codecs::errors::tag(7006, &e)),
            },
            None => self.set_status(nv_text::t("importer.cant_read")),
        }
    }

    /// The right-click menu on a thumbnail or on the preview (client `x`, `y`): the same entries both
    /// ways, acting on the clicked picture (or the previewed one). Entries that cannot act on that
    /// picture are shown dimmed, never hidden.
    pub(super) fn context_menu(&mut self, x: i32, y: i32) {
        let l = self.layout();
        let (fx, fy) = (x as f32, y as f32);
        let ctx: Option<usize> = match l.film_slots.iter().find(|(_, r)| gfx::contains(*r, fx, fy)) {
            Some((i, _)) => Some(*i),
            None if gfx::contains(l.preview, fx, fy) => self.selected,
            None => return,
        };
        let item = ctx.and_then(|i| self.session.get(i));
        let has_file = item.is_some_and(|it| item_file(it).is_some_and(|p| p.is_file()) || it.ram_bytes.is_some());
        let files = self.ctx_files(ctx);
        let any_files = !files.is_empty();
        let has_pic = item.is_some();
        let is_ram = item.is_some_and(is_ram_item);
        let prev_ok = ctx.is_some_and(|i| i > 0);
        let next_ok = ctx.is_some_and(|i| i + 1 < self.session.len());
        let live_ok = self.is_still();
        use nv_win::menu::Entry as Item;
        let keep_label = if item.is_some_and(|it| it.kept) { nv_text::t("importer.stage_unkeep") } else { nv_text::t("importer.stage_keep") };
        let menu = vec![
            Item::item(1, nv_text::t("importer.open_viewer")).enabled(has_file),
            Item::item(2, "Edit in NuEditor").enabled(has_file),
            Item::item(3, nv_text::t("importer.share")).enabled(any_files),
            Item::item(4, nv_text::t("importer.frames")).enabled(any_files),
            Item::Separator,
            Item::item(5, "Copy picture").enabled(has_pic),
            Item::item(6, "Copy file path").enabled(has_file),
            Item::item(7, "Show in Explorer").enabled(has_file),
            Item::Separator,
            Item::item(11, keep_label).enabled(is_ram),
            Item::item(12, nv_text::t("importer.stage_remove")).enabled(has_pic),
            Item::Separator,
            Item::item(8, "Previous picture").enabled(prev_ok),
            Item::item(9, "Next picture").enabled(next_ok),
            Item::item(10, nv_text::t("importer.back_live")).enabled(live_ok),
        ];
        let Some(choice) = nv_win::menu::popup(self.hwnd, x, y, &menu) else { return };
        match choice {
            1 => match ctx.and_then(|i| self.materialize(i)).filter(|p| p.is_file()) {
                Some(p) => open_in_viewer(&p),
                None => self.set_status(nv_text::t("importer.no_file")),
            },
            2 => {
                if let Some(p) = ctx.and_then(|i| self.materialize(i).filter(|p| p.is_file())) {
                    open_in_editor(&p, None);
                }
            }
            3 => {
                if let Err(e) = nv_win::share::share_files(self.hwnd, &files) {
                    nv_win::shell::message(&e);
                }
            }
            4 => self.extract_frames_of(files),
            5 => {
                if let Some(i) = ctx {
                    self.copy_picture(i);
                }
            }
            6 => {
                if let Some(p) = ctx.and_then(|i| self.materialize(i).filter(|p| p.is_file())) {
                    match nv_win::shell::clipboard_copy_text(self.hwnd, &p.display().to_string()) {
                        Ok(()) => self.set_status(nv_text::t("importer.copied_path")),
                        Err(e) => self.set_status(&nv_codecs::errors::tag(7006, &e)),
                    }
                }
            }
            7 => {
                if let Some(p) = ctx.and_then(|i| self.materialize(i).filter(|p| p.is_file())) {
                    nv_win::shell::reveal_in_explorer(&p);
                }
            }
            8 => {
                if let Some(i) = ctx.filter(|_| prev_ok) {
                    self.strip_scroll = self.layout().film_scroll;
                    self.pin_to(i - 1);
                }
            }
            9 => {
                if let Some(i) = ctx.filter(|_| next_ok) {
                    self.strip_scroll = self.layout().film_scroll;
                    self.pin_to(i + 1);
                }
            }
            10 => self.back_to_live(),
            11 => {
                if let Some(i) = ctx {
                    self.toggle_keep(i);
                }
            }
            12 => {
                if let Some(i) = ctx {
                    self.remove_session_item(i);
                }
            }
            _ => {}
        }
        invalidate(self.hwnd);
    }
}
