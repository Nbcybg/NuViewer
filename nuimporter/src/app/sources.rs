//! The picture sources and what happens next: file / folder / container imports, delivery to the chosen action, screenshots and the back button.

use super::*;
use super::types::*;

impl App {
    pub(super) fn go_back(&self) {
        use nv_win::instance::{send_to, OpenRequest, Program};
        let dir = if self.start_dir.as_os_str().is_empty() { None } else { Some(self.start_dir.display().to_string()) };
        let req = OpenRequest { path: dir, gallery: true, from_gallery: false, enter: false };
        if !send_to(Program::Gallery, &req) {
            if let Some(exe) = std::env::current_exe().ok().map(|e| e.with_file_name("nugallery.exe")).filter(|p| p.is_file()) {
                let mut cmd = std::process::Command::new(exe);
                if let Some(d) = &req.path {
                    cmd.arg(d);
                }
                if let Ok(c) = cmd.spawn() {
                    nv_win::instance::allow_foreground(c.id());
                }
            }
        }
        let _ = self.from_gallery;
    }

    // ---------------------------------------------------------------------------------------------- the sources

    pub(super) fn screenshot(&mut self, region: bool) {
        // The window steps aside (and the desktop repaints) before the screen is taken.
        nv_win::set_visible(self.hwnd, false);
        std::thread::sleep(std::time::Duration::from_millis(350));
        let (left, top, _, _) = capture::virtual_screen();
        let result = match capture::capture_desktop() {
            Ok(full) => {
                if region {
                    match nv_win::regionpick::pick(&full, left, top) {
                        Some(r) => Some(nv_win::regionpick::crop(&full, r)),
                        None => None,
                    }
                } else {
                    Some(full)
                }
            }
            Err(e) => {
                nv_win::set_visible(self.hwnd, true);
                let s = nv_text::tf("importer.shot_failed", &[&e]);
                self.fail(9009, &s);
                invalidate(self.hwnd);
                return;
            }
        };
        nv_win::set_visible(self.hwnd, true);
        match result {
            Some(s) => self.deliver(Source::Screenshot, vec![Incoming::Pixels(s)]),
            None => self.set_status(nv_text::t("importer.cancelled")),
        }
        invalidate(self.hwnd);
    }
}

impl App {
    pub(super) fn from_file(&mut self) {
        let filter = "Pictures, Office files, zip and ISO\0*.pptx;*.docx;*.xlsx;*.odp;*.odt;*.zip;*.cbz;*.epub;*.iso;*.img;*.jpg;*.jpeg;*.png;*.webp;*.bmp;*.tif;*.tiff;*.gif;*.heic;*.avif;*.dng;*.cr2;*.nef;*.arw;*.raf\0All files\0*.*\0\0";
        // NUIMPORTER_FILE stands in for the file dialog (tests).
        let chosen = std::env::var_os("NUIMPORTER_FILE").map(PathBuf::from).or_else(|| nv_win::shell::open_dialog(self.hwnd, nv_text::t("importer.pick_file"), filter, None));
        let Some(p) = chosen else { return };
        if importer::is_container(&p) {
            self.set_status(&nv_text::tf("importer.reading", &[&p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()]));
            match importer::pictures_in(&p, 500, &Settings::load().more.seven_zip) {
                Ok(v) if !v.is_empty() => {
                    let items: Vec<Incoming> = v.into_iter().map(|piece| Incoming::File(piece.name, piece.bytes)).collect();
                    self.deliver(Source::Archive, items)
                }
                Ok(_) => self.set_status(nv_text::t("importer.no_pictures")),
                Err(e) => {
                                        let code = nv_codecs::errors::classify(&e, "");
                                        let s = nv_text::tf("importer.read_failed", &[&e]);
                                        self.fail(code, &s)
                                    }
            }
        } else {
            let items = incoming_from_paths(&[p]);
            self.deliver(Source::Folder, items);
        }
    }

    pub(super) fn from_folder(&mut self) {
        let start = if self.start_dir.as_os_str().is_empty() { None } else { Some(self.start_dir.clone()) };
        let Some(dir) = nv_win::shell::pick_folder(self.hwnd, nv_text::t("importer.pick_folder_from"), start.as_deref()) else { return };
        self.import_folder_path(&dir, Source::Folder);
    }

    /// Import the pictures loose in `dir` (top level only, like the folder picker has always
    /// done) as `source`: the folder source, or the drive source when browsing a card/drive.
    pub(super) fn import_folder_path(&mut self, dir: &Path, source: Source) {
        let mut files: Vec<PathBuf> = std::fs::read_dir(dir).map(|rd| rd.flatten().map(|e| e.path()).filter(|p| p.is_file() && p.extension().is_some_and(|e| nv_codecs::is_supported_ext(&e.to_string_lossy()) && !nv_codecs::is_code_ext(&e.to_string_lossy()))).collect()).unwrap_or_default();
        files.sort();
        if files.is_empty() {
            return self.set_status(nv_text::t("importer.no_pictures"));
        }
        let items = incoming_from_paths(&files);
        self.deliver(source, items);
    }

    // ---------------------------------------------------------------------------------------------- what happens next

    pub(super) fn deliver(&mut self, source: Source, items: Vec<Incoming>) {
        if items.is_empty() {
            return self.set_status(nv_text::t("importer.no_pictures"));
        }
        let prefs = self.prefs_of();
        self.persist();
        let mut after = After::from_id(&prefs.import_after);
        let n = items.len();
        // Opening dozens of pictures in the editor one after another helps nobody: with several, "ask first" asks once.
        if after == After::Confirm && n > 1 {
            let msg = nv_text::tf("importer.ask_many", &[&n, &importer::folder_for(&prefs, self.pictures.clone()).display()]);
            match nv_win::shell::ask3(self.hwnd, &msg) {
                nv_win::shell::Answer::Yes => after = After::Save,
                _ => return self.set_status(nv_text::t("importer.cancelled")),
            }
        }
        match after {
            After::Clipboard => {
                let Some(shot) = items.last().and_then(shot_of) else { return self.set_status(nv_text::t("importer.cant_read")) };
                match capture::clipboard_set_image(self.hwnd, &shot) {
                    Ok(()) => {
                        self.push_session(source, nv_text::tf("importer.log_clipboard", &[&source.name(), &shot.width, &shot.height]), shot.width, shot.height, None, Thumb::Pixels(small_pixels(&shot)));
                        self.set_status(nv_text::t("importer.on_clipboard"));
                    }
                    Err(e) => self.set_status(&nv_codecs::errors::tag(7006, &e)),
                }
            }
            After::Confirm => {
                let Some(item) = items.first() else { return };
                let Some(shot) = shot_of(item) else { return self.set_status(nv_text::t("importer.cant_read")) };
                let dir = std::env::temp_dir().join("NuViewer").join("import");
                let _ = std::fs::create_dir_all(&dir);
                let temp = dir.join(format!("{}-{}-{}.png", source.name(), std::process::id(), self.temp_seq));
                self.temp_seq += 1;
                let png = nv_editor::convert::encode(&nv_editor::raster::Pixels::new(shot.width, shot.height, shot.rgba.clone()), nv_editor::convert::Out::Png, [255; 3], None);
                match png.and_then(|b| std::fs::write(&temp, b).map_err(|e| e.to_string())) {
                    Ok(()) => {
                        open_in_editor(&temp, Some(source.name()));
                        self.push_session(source, nv_text::tf("importer.log_editing", &[&source.name(), &shot.width, &shot.height]), shot.width, shot.height, None, Thumb::Pixels(small_pixels(&shot)));
                        self.set_status(nv_text::t("importer.editing"));
                    }
                    Err(e) => self.set_status(&nv_codecs::errors::tag(9001, &e)),
                }
            }
            After::Save => {
                let (mut saved, mut failed, mut last) = (0, 0, None);
                for item in items {
                    let (r, dims) = match item {
                        Incoming::Pixels(s) => {
                            let dims = (s.width, s.height);
                            (importer::save_picture(&prefs, self.pictures.clone(), source, s.width, s.height, s.rgba, utc()), dims)
                        }
                        Incoming::File(name, bytes) => (importer::save_file(&prefs, self.pictures.clone(), source, &name, &bytes, utc()), (0, 0)),
                    };
                    match r {
                        Ok(p) => {
                            saved += 1;
                            self.push_session(source, nv_text::tf("importer.log_saved", &[&p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()]), dims.0, dims.1, Some(p.clone()), Thumb::Path(p.clone()));
                            self.apply_meta(&p);
                            last = Some(p);
                        }
                        Err(_) => failed += 1,
                    }
                }
                if failed == 0 {
                    self.set_status(&nv_text::tf("importer.saved_n", &[&saved]));
                } else {
                    let s = nv_text::tf("importer.saved_n_failed", &[&saved, &failed]);
                    self.fail(7004, &s);
                }
                if prefs.import_edit && saved == 1 {
                    if let Some(p) = last {
                        open_in_editor(&p, None);
                    }
                }
            }
        }
        invalidate(self.hwnd);
    }
}

pub(super) fn incoming_from_paths(paths: &[PathBuf]) -> Vec<Incoming> {
    paths.iter().filter_map(|p| std::fs::read(p).ok().map(|b| Incoming::File(p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "picture".into()), b))).collect()
}

pub(super) fn shot_of(item: &Incoming) -> Option<Shot> {
    match item {
        Incoming::Pixels(s) => Some(Shot { width: s.width, height: s.height, rgba: s.rgba.clone() }),
        Incoming::File(name, bytes) => {
            let ext = Path::new(name).extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
            let img = nv_codecs::decode_bytes_hint(bytes, &ext).ok()?.finish_for_cpu();
            Some(Shot { width: img.width, height: img.height, rgba: img.rgba })
        }
    }
}

/// Open a saved picture in NuViewer beside this program (a direct spawn, not through the gallery).
pub(super) fn open_in_viewer(path: &Path) {
    let Some(exe) = std::env::current_exe().ok().map(|e| e.with_file_name("nuviewer.exe")).filter(|p| p.is_file()) else {
        return nv_win::shell::message(nv_text::t("importer.no_viewer"));
    };
    let mut cmd = std::process::Command::new(exe);
    cmd.arg(path);
    if let Ok(child) = cmd.spawn() {
        nv_win::instance::allow_foreground(child.id());
    }
}

pub(super) fn open_in_editor(path: &Path, import_source: Option<&str>) {
    let Some(exe) = std::env::current_exe().ok().map(|e| e.with_file_name("nueditor.exe")).filter(|p| p.is_file()) else {
        return nv_win::shell::message(nv_text::t("importer.no_editor"));
    };
    let mut cmd = std::process::Command::new(exe);
    cmd.arg(path);
    if let Some(s) = import_source {
        cmd.arg("--import").arg(s);
    }
    if let Ok(child) = cmd.spawn() {
        nv_win::instance::allow_foreground(child.id());
    }
}
