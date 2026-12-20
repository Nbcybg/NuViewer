//! User actions on files and on the window: rename, delete, move/copy, undo, clipboard, slideshow, fullscreen.

use super::*;
use nv_core::fileops;
use nv_win::shell;

const SLIDE_STEPS_S: [f32; 8] = [1.0, 2.0, 3.0, 5.0, 8.0, 10.0, 15.0, 30.0];
const UNDO_LIMIT: usize = 50;

/// In-place file-name editor (drawn by `hud`).
pub struct Rename {
    pub path: PathBuf,
    /// The text, caret and selection (initially the file-name stem is selected, like Explorer).
    pub ti: nv_core::textinput::TextInput,
    /// The left button is held in the box (dragging selects).
    pub dragging: bool,
    pub error: Option<String>,
}

pub struct Slideshow {
    pub on: bool,
    pub secs: f32,
    /// Image to show next (known early so it can be prefetched).
    pub next: Option<usize>,
    /// When the current picture appeared (the playback bar shows how far through the interval we are).
    pub since: Instant,
}

impl Slideshow {
    pub fn new() -> Self {
        Slideshow { on: false, secs: 3.0, next: None, since: Instant::now() }
    }
}


impl App {
    /// Ctrl+Shift+H / "Share to...": the file in front goes to the Windows share sheet.
    pub fn share_current(&mut self) {
        let Some(i) = self.target() else { return };
        let path = self.folder.files[i].clone();
        if let Err(e) = nv_win::share::share_files(self.hwnd, &[path]) {
            self.toast(e);
        }
    }

    /// Index of the file actions apply to: the open image, or the selected tile in the gallery.
    pub fn target(&self) -> Option<usize> {
        let i = if self.mode == Mode::Gallery { self.gallery.selected } else { self.folder.index };
        (i < self.folder.files.len()).then_some(i)
    }

    // ---- opening something from another launch ----------------------------------------------------

    /// A second launch of NuViewer asked this window to open `path` (or just to come forward).
    pub fn open_request(&mut self, path: Option<String>, gallery: bool) {
        if path.as_deref().is_some_and(|p| crate::open_as_folder(Path::new(p), !nv_win::is_fullscreen())) {
            return;
        }
        nv_win::instance::bring_to_front(self.hwnd);
        let Some(path) = path.map(PathBuf::from) else { return };
        if !path.exists() {
            self.toast(crate::hud::failure(1001, nv_text::tf("toast.not_found", &[&path.display().to_string()])));
            return;
        }
        if !self.settle_rotation() {
            return;
        }
        self.rename = None;

        // Same folder and the file is already listed: just go to it, keeping caches and view state.
        let dir = if path.is_dir() { None } else { path.parent() };
        if let (Some(dir), Some(i)) = (dir, self.folder.position_ignore_case(&path)) {
            if self.folder.is_dir(dir) {
                self.stop_slideshow(false);
                match (self.mode, gallery) {
                    (Mode::Viewer, false) => self.navigate(i as isize),
                    (Mode::Viewer, true) => {
                        self.navigate(i as isize);
                        self.enter_gallery();
                    }
                    (Mode::Gallery, false) => {
                        self.gallery.selected = i;
                        self.leave_gallery(true);
                    }
                    (Mode::Gallery, true) => self.gallery_select(self.tile_of(i)),
                }
                return;
            }
        }

        let order = nv_core::Order { key: self.settings.sort, descending: self.settings.sort_desc, shuffle: self.folder.order.shuffle };
        match FolderList::open_with(&path, order) {
            Err(e) => self.toast(crate::hud::failure(nv_codecs::errors::classify(&e, ""), nv_text::tf("toast.couldnt_open", &[&e]))),
            Ok(list) => {
                self.replace_folder(list);
                if gallery {
                    self.enter_gallery();
                }
            }
        }
    }

    /// `Ctrl+O` / File > Open: the Windows Open dialog, in the folder that is open. A picture opens like a second launch would.
    pub fn open_dialog_pick(&mut self) {
        let start = self.target().and_then(|i| self.folder.files.get(i)).and_then(|p| p.parent().map(|d| d.to_path_buf()));
        let filter = "Pictures, video, 3D and documents\0*.*\0\0";
        if let Some(p) = nv_win::shell::open_dialog(self.hwnd, "Open", filter, start.as_deref()) {
            self.open_request(Some(p.display().to_string()), false);
        }
    }

    /// `Ctrl+R` / File > Refresh: read the folder again - new files appear, deleted ones go, changed ones are decoded again - and stay
    /// on the picture that is open (or the next one if it is gone). Undo history, sort order and the gallery stay as they are.
    pub fn refresh_folder(&mut self) {
        let Some(path) = self.folder.files.get(self.folder.index).cloned().or_else(|| self.target().and_then(|i| self.folder.files.get(i).cloned())) else { return };
        let before = self.folder.files.len();
        let order = self.folder.order;
        let list = match FolderList::open_with(&path, order) {
            Ok(l) => Ok(l),
            Err(_) => match path.parent() {
                Some(dir) => FolderList::open_with(dir, order),
                None => Err("the folder is gone".to_string()),
            },
        };
        match list {
            Err(e) => self.toast(crate::hud::failure(1001, nv_text::tf("toast.folder_read_failed", &[&e]))),
            Ok(list) => {
                let (undo, was_gallery) = (std::mem::take(&mut self.undo), self.mode == Mode::Gallery);
                let selected = self.gallery.selected;
                let note = list.files.len() as i64 - before as i64;
                self.replace_folder(list);
                self.undo = undo;
                if was_gallery {
                    self.gallery.selected = selected.min(self.folder.files.len().saturating_sub(1));
                    self.enter_gallery();
                }
                self.toast(match note {
                    0 => format!("Refreshed: {} pictures, no change", self.folder.files.len()),
                    n if n > 0 => format!("Refreshed: {} pictures ({n} new)", self.folder.files.len()),
                    n => format!("Refreshed: {} pictures ({} gone)", self.folder.files.len(), -n),
                });
            }
        }
    }

    /// Switch to a different folder: everything tied to the old list is dropped.
    pub(crate) fn replace_folder(&mut self, list: FolderList) {
        self.stop_slideshow(false);
        self.unpin_compare(); // the reference is an index of the old list
        self.undo.clear();
        self.rename = None;
        self.hud.info_for = None;
        self.folder = list;
        self.missing_file = None;
        self.doc_page = 1;
        self.doc_total = None;
        self.reset_document_detail();
        self.strip.requested = None;
        self.strip.scroll = 0.0;
        self.read_folder_changed();
        self.dir = 1;
        self.meta.clear();
        self.failed.clear();
        self.staged.clear();
        self.uploading = None;
        let _ = self.renderer.cancel_upload();
        self.sizes.clear();
        self.gallery.failed.clear();
        self.gallery.keep.clear();
        self.gallery.selected = self.folder.index;
        self.gallery.scroll = 0.0;
        self.renderer.clear_cache();
        self.loader.request(Vec::new());
        self.thumb_request(Vec::new());
        self.mode = Mode::Viewer;
        self.nav_start = None;
        self.after_list_change(); // shows the new current image (or "no images")
    }

    // ---- fullscreen ------------------------------------------------------------------------------

    pub fn toggle_fullscreen_app(&mut self) {
        let fullscreen = nv_win::toggle_fullscreen(self.hwnd);
        self.fullscreen_timers(fullscreen);
        // The WM_SIZE caused by the style change arrives while we're busy handling this key, so resize by hand.
        let (w, h) = nv_win::client_size(self.hwnd);
        let _ = self.renderer.resize(w, h);
        if self.mode == Mode::Gallery {
            let lay = self.layout();
            self.gallery.scroll = lay.clamp_scroll(self.gallery.scroll);
            self.request_thumbs();
        }
        // Draw the new size at once: until a frame of the new size is presented Windows stretches the old one over the
        // changed window, which looks like the picture jumping to another ratio.
        self.draw();
        invalidate(self.hwnd);
    }

    /// Shift+F11 / View > Borderless window: the window without its title bar and frame (not fullscreen).
    pub fn toggle_borderless_app(&mut self) {
        let on = nv_win::toggle_borderless(self.hwnd);
        let (w, h) = nv_win::client_size(self.hwnd);
        let _ = self.renderer.resize(w, h);
        self.draw();
        invalidate(self.hwnd);
        self.toast(if on { "Borderless window: Alt + drag moves it, the edges resize it, Shift+F11 brings the frame back" } else { "Window with its frame" });
    }

    // ---- removing / re-adding files from the list ------------------------------------------------

    /// Forget file `i` everywhere (list, GPU caches, metadata) after it was deleted or moved away.
    pub fn drop_file_at(&mut self, i: usize) {
        let id = self.id_at(i);
        self.compare_file_removed(i); // the reference follows its file, or closes with it
        if self.edits_for == Some(id) {
            self.edits.clear(); // a turn on a picture that is gone has nothing to save
            self.edits_for = None;
        }
        if i == self.folder.index {
            self.doc_page = 1;
            self.doc_total = None;
            self.reset_document_detail();
        }
        self.folder.remove_at(i);
        let n = self.folder.files.len();
        if i < self.gallery.selected {
            self.gallery.selected -= 1;
        }
        self.gallery.selected = self.gallery.selected.min(n.saturating_sub(1));
        self.renderer.forget(id);
        self.staged.retain(|s| s.id != id);
        if self.renderer.upload_progress().map(|(p, _)| p) == Some(id) {
            let _ = self.renderer.cancel_upload();
            self.uploading = None;
        }
        self.meta.remove(&id);
        self.failed.remove(&id);
        self.gallery.failed.remove(&id);
        self.after_list_change();
    }

    /// Re-sync the view after files were added to / removed from the list.
    pub fn after_list_change(&mut self) {
        self.hud.info_for = None;
        self.strip.requested = None;
        self.rebuild_items();
        self.read_settle(); // read mode: the current page must start its spread
        if self.folder.files.is_empty() {
            self.loader.request(Vec::new());
            set_title(self.hwnd, &crate::hud::no_images_title());
            invalidate(self.hwnd);
        } else if self.mode == Mode::Viewer {
            // A rename keeps the same picture and a delete shows the next one: with the view locked the detail
            // stays put across the list change, exactly as it does when navigating.
            self.view.next_picture(self.view_locked);
            self.refresh();
        } else {
            self.request_thumbs();
            set_title(self.hwnd, &self.title());
            invalidate(self.hwnd);
        }
    }

    /// Put `path` (back) into the list and select it.
    fn reveal_in_list(&mut self, path: PathBuf) {
        if path.parent() != Some(self.folder.dir.as_path()) || !nv_core::folder::is_listed_ext(path.extension().and_then(|e| e.to_str()).unwrap_or("")) {
            return;
        }
        let idx = self.folder.insert_sorted(path);
        if self.compare.reference.is_some_and(|r| idx <= r) {
            // Everything from the insertion point moved up one: the reference follows its file.
            self.compare.reference = self.compare.reference.map(|r| r + 1);
        }
        self.gallery.selected = idx;
        self.folder.index = idx;
        self.after_list_change();
    }

    // ---- rename ----------------------------------------------------------------------------------

    pub fn start_rename(&mut self) {
        let Some(i) = self.target() else { return };
        let path = self.folder.files[i].clone();
        let ti = nv_core::textinput::TextInput::name_selected(&file_name_of(&path));
        self.rename = Some(Rename { path, ti, dragging: false, error: None });
        invalidate(self.hwnd);
    }

    pub fn rename_key(&mut self, k: u32) {
        use nv_core::textinput::Outcome;
        let m = nv_win::modifiers();
        let Some(r) = self.rename.as_mut() else { return };
        r.error = None;
        match r.ti.key(k, m.ctrl, m.shift) {
            Outcome::Escape => self.rename = None,
            Outcome::Enter => return self.commit_rename(),
            Outcome::Clipboard(op) => self.rename_clip(op),
            _ => {}
        }
        invalidate(self.hwnd);
    }

    pub fn rename_char(&mut self, c: char) {
        let Some(r) = self.rename.as_mut() else { return };
        if c.is_control() {
            return;
        }
        if "<>:\"/\\|?*".contains(c) {
            r.error = Some("A file name can't contain \\ / : * ? \" < > |".into());
        } else {
            r.error = None;
            r.ti.insert(c);
        }
        invalidate(self.hwnd);
    }

    /// Cut / copy / paste in the rename box.
    pub fn rename_clip(&mut self, op: nv_core::textinput::Clip) {
        use nv_core::textinput::Clip;
        let hwnd = self.hwnd;
        let Some(r) = self.rename.as_mut() else { return };
        match op {
            Clip::Copy => {
                let t = r.ti.selected_text();
                if !t.is_empty() {
                    let _ = shell::clipboard_copy_text(hwnd, &t);
                }
            }
            Clip::Cut => {
                let t = r.ti.cut();
                if !t.is_empty() {
                    let _ = shell::clipboard_copy_text(hwnd, &t);
                }
            }
            Clip::Paste => {
                if let Some(t) = nv_win::files::clipboard_text(hwnd) {
                    // A file name can't hold the characters Windows refuses.
                    let clean: String = t.chars().filter(|c| !"<>:\"/\\|?*".contains(*c)).collect();
                    r.ti.insert_str(&clean);
                }
            }
        }
        invalidate(hwnd);
    }

    /// The character boundary of the rename box closest to window x.
    fn rename_index_at(&self, x: f32) -> usize {
        let Some(r) = &self.rename else { return 0 };
        let Some(g) = self.hud.rename_geom else { return r.ti.cursor };
        let px = self.text_px();
        let rel = x - g.0;
        let (mut best, mut best_d) = (0usize, f32::MAX);
        for i in 0..=r.ti.chars.len() {
            let prefix: String = r.ti.chars[..i].iter().collect();
            let d = (nv_win::text::measure(&prefix, px) as f32 - rel).abs();
            if d < best_d {
                best_d = d;
                best = i;
            }
        }
        best
    }

    /// Is the point on the rename box?
    pub fn rename_box_hit(&self, x: i32, y: i32) -> bool {
        self.hud.rename_geom.is_some_and(|g| (x as f32) >= g.3 && (x as f32) < g.4 && (y as f32) >= g.1 && (y as f32) < g.2)
    }

    /// Left press in the rename box: put the caret there (Shift extends the selection); outside the box nothing happens.
    pub fn rename_press(&mut self, x: i32, y: i32) {
        if !self.rename_box_hit(x, y) {
            return;
        }
        let i = self.rename_index_at(x as f32);
        let shift = nv_win::modifiers().shift;
        if let Some(r) = self.rename.as_mut() {
            r.ti.click_at(i, shift);
            r.dragging = true;
        }
        invalidate(self.hwnd);
    }

    /// Dragging in the rename box selects.
    pub fn rename_drag(&mut self, x: i32) {
        let i = self.rename_index_at(x as f32);
        if let Some(r) = self.rename.as_mut().filter(|r| r.dragging) {
            r.ti.click_at(i, true);
            invalidate(self.hwnd);
        }
    }

    pub fn rename_double(&mut self, x: i32, y: i32) {
        if !self.rename_box_hit(x, y) {
            return;
        }
        let i = self.rename_index_at(x as f32);
        if let Some(r) = self.rename.as_mut() {
            r.ti.select_word_at(i);
        }
        invalidate(self.hwnd);
    }

    /// Right click while renaming: Cut, Copy, Paste, Delete, Select all.
    pub fn rename_menu(&mut self, x: i32, y: i32) {
        use nv_core::textinput::Clip;
        use nv_win::menu::Entry as Item;
        let Some(r) = self.rename.as_ref() else { return };
        let (has_sel, has_text) = (r.ti.selection().is_some(), !r.ti.chars.is_empty());
        let paste_ok = nv_win::files::clipboard_text(self.hwnd).is_some();
        let menu = vec![
            Item::item(1, "Cut\tCtrl+X").enabled(has_sel),
            Item::item(2, "Copy\tCtrl+C").enabled(has_sel),
            Item::item(3, "Paste\tCtrl+V").enabled(paste_ok),
            Item::item(4, "Delete").enabled(has_sel),
            Item::Separator,
            Item::item(5, "Select all\tCtrl+A").enabled(has_text),
        ];
        match nv_win::menu::popup(self.hwnd, x, y, &menu) {
            Some(1) => self.rename_clip(Clip::Cut),
            Some(2) => self.rename_clip(Clip::Copy),
            Some(3) => self.rename_clip(Clip::Paste),
            Some(4) => {
                if let Some(r) = self.rename.as_mut() {
                    let _ = r.ti.cut();
                }
            }
            Some(5) => {
                if let Some(r) = self.rename.as_mut() {
                    r.ti.select_all();
                }
            }
            _ => {}
        }
        invalidate(self.hwnd);
    }

    fn commit_rename(&mut self) {
        let Some(r) = self.rename.as_mut() else { return };
        let new_name: String = r.ti.text();
        let old = r.path.clone();
        // The RAW of a grouped pair takes the new name too, so the pair stays a pair: both are renamed or neither.
        let companions = if nv_core::rawpair::group() { nv_core::rawpair::companions_of(&old) } else { Vec::new() };
        match nv_core::batch::rename_with_companions(&old, &new_name, &companions) {
            Err(e) => {
                r.error = Some(crate::hud::failure(7001, e));
                invalidate(self.hwnd);
            }
            Ok(renamed) => {
                self.rename = None;
                let Some(new) = renamed.first().map(|(_, to)| to.clone()) else {
                    invalidate(self.hwnd); // the same name as before
                    return;
                };
                let mut ops: Vec<UndoOp> = renamed.into_iter().map(|(from, to)| UndoOp::Moved { from, to }).collect();
                self.push_undo(if ops.len() == 1 { ops.remove(0) } else { UndoOp::Group(ops) });
                self.rekey_file(&old, &new);
                self.toast(nv_text::tf("toast.renamed_to", &[&file_name_of(&new)]));
            }
        }
    }

    /// `old` was renamed to `new` on disk: update list, caches and selection to follow it.
    fn rekey_file(&mut self, old: &Path, new: &Path) {
        let (old_id, new_id) = (path_id(old), path_id(new));
        if self.folder.current().map(PathBuf::as_path) == Some(old) {
            self.doc_page = 1;
            self.doc_total = None;
            self.reset_document_detail();
        }
        if let Some(i) = self.folder.position(old) {
            let at = self.folder.replace_at(i, new.to_path_buf());
            if self.mode == Mode::Gallery || self.gallery.selected == i {
                self.gallery.selected = at;
            }
        }
        if self.edits_for == Some(old_id) {
            self.edits_for = Some(new_id); // a pending turn follows its picture to the new name
        }
        self.renderer.rekey(old_id, new_id);
        if let Some(m) = self.meta.remove(&old_id) {
            self.meta.insert(new_id, m);
        }
        if let Some(e) = self.failed.remove(&old_id) {
            self.failed.insert(new_id, e);
        }
        self.gallery.failed.remove(&old_id);
        self.after_list_change();
    }

    // ---- star ratings and colour labels (XMP sidecars) --------------------------------------------

    /// Rate or label the picture on screen (the selected one in the gallery). Saved at once in the picture's `.xmp` sidecar, in
    /// the same fields Bridge, Lightroom, darktable and XnView use; the picture is never touched. A grouped RAW + JPG pair gets
    /// the same rating on both files.
    pub fn rate(&mut self, change: nv_core::xmp::RateChange) {
        let Some(i) = self.target() else { return };
        let path = self.folder.files[i].clone();
        let after = nv_core::xmp::read(&path).changed(change);
        let mut failed = None;
        let mut shown_saved = false;
        for p in nv_core::rawpair::with_companions(&path) {
            match nv_core::xmp::write(&p, &after) {
                Ok(_) => shown_saved |= p == path,
                Err(e) => failed = Some(e),
            }
        }
        // The top bar shows the new rating only when it was saved; otherwise it reads the file's again.
        self.hud.rating = shown_saved.then(|| (self.id_at(i), after));
        match failed {
            None => self.toast(format!("{}  —  {}", file_name_of(&path), after.describe())),
            Some(e) => self.toast(crate::hud::failure(7008, nv_text::tf("toast.rating_not_saved", &[&e]))),
        }
        invalidate(self.hwnd);
    }

    // ---- plug-ins ---------------------------------------------------------------------------------

    /// Plug-ins menu > Reload: read the plug-ins folder again (new formats appear in the list at once).
    pub fn reload_plugins(&mut self) {
        let l = nv_core::plugins::load(self.settings.plugins);
        self.relist_folder();
        let loaded = l.plugins.len();
        if l.skipped.is_empty() {
            self.toast(nv_text::tf("toast.plugins_loaded", &[&loaded]));
        } else {
            let skipped = l.skipped.iter().map(|(id, why)| format!("{id} ({why})")).collect::<Vec<_>>().join("; ");
            self.toast(nv_text::tf("toast.plugins_loaded_skipped", &[&loaded, &skipped]));
        }
    }

    // ---- RAW + JPG pairs --------------------------------------------------------------------------

    /// List the folder again (what is listed changed: documents, RAW + JPG grouping), staying on the same picture.
    pub fn relist_folder(&mut self) {
        let Some(cur) = self.folder.current().cloned() else { return };
        let order = self.folder.order;
        if let Ok(list) = FolderList::open_with(&cur, order) {
            let gallery = self.mode == Mode::Gallery;
            self.replace_folder(list);
            if gallery {
                self.enter_gallery();
            }
        }
    }

    /// RAW + JPG of one shot: listed as two pictures (factory) or as one (the JPG stands for both). Q+Shift, the menus, Settings.
    pub fn toggle_pairs(&mut self) {
        self.settings.pair_group = !self.settings.pair_group;
        nv_core::rawpair::set_group(self.settings.pair_group);
        let on = self.settings.pair_group;
        let _ = nv_core::settings::Settings::change(|s| s.pair_group = on);
        self.relist_folder();
        self.toast(if self.settings.pair_group { "RAW + JPG grouped: one picture for each pair (delete, move, copy and rename act on both)" } else { "RAW and JPG listed separately" });
        invalidate(self.hwnd);
    }

    // ---- delete ----------------------------------------------------------------------------------

    pub fn delete_target(&mut self, permanent: bool) {
        let Some(i) = self.target() else { return };
        let path = self.folder.files[i].clone();
        // With RAW + JPG pairs grouped the picture stands for both files: both go.
        let paths = nv_core::rawpair::with_companions(&path);
        let name = paths.iter().map(|p| file_name_of(p)).collect::<Vec<_>>().join(" + ");
        // The rating (.xmp) and edit (.nuedit) files of the picture go with it: left behind they would be lost to it
        // and would keep a new file from taking the name (see `nv_core::sidecars`). A shared RAW rating stays while
        // another RAW of that name is still there, so `belonging` is asked again once the pictures are gone.
        let sidecars_hint = nv_core::sidecars::belonging(&paths);
        let with_notes = if sidecars_hint.is_empty() { String::new() } else { format!("\n\nIts rating and edit file{} go{} too.", if sidecars_hint.len() == 1 { "" } else { "s" }, if sidecars_hint.len() == 1 { "es" } else { "" }) };
        if permanent {
            if !shell::confirm(self.hwnd, &format!("Permanently delete \"{name}\"?\n\nThis can't be undone.{with_notes}")) {
                invalidate(self.hwnd);
                return;
            }
            let mut failed = None;
            for p in &paths {
                if let Err(e) = std::fs::remove_file(p) {
                    failed = Some(e);
                    break;
                }
            }
            let gone: Vec<PathBuf> = paths.iter().filter(|p| !p.exists()).cloned().collect();
            let notes = nv_core::sidecars::belonging(&gone);
            let note_fail = notes.iter().filter(|n| std::fs::remove_file(n).is_err()).count();
            if !paths[0].exists() {
                self.drop_file_at(i);
            }
            match failed {
                None if note_fail == 0 => self.toast(nv_text::tf("toast.deleted_permanently", &[&name])),
                None => self.toast(nv_text::tf("toast.deleted_permanently_note", &[&name, &note_fail])),
                Some(e) => self.toast(crate::hud::failure(7002, nv_text::tf("toast.delete_failed", &[&e]))),
            }
        } else {
            // Ask first (Settings > Viewer turns this off): Enter = yes, Esc = no. Ctrl+Z brings the file back either way.
            if self.settings.confirm_delete && !shell::confirm_yes(self.hwnd, &format!("Move \"{name}\" to the Recycle Bin?\n\nCtrl+Z brings it back.{with_notes}")) {
                invalidate(self.hwnd);
                return;
            }
            let mut failed = None;
            for p in &paths {
                if let Err(e) = shell::recycle(self.hwnd, p) {
                    failed = Some(e);
                    break;
                }
            }
            let gone: Vec<PathBuf> = paths.iter().filter(|p| !p.exists()).cloned().collect();
            let notes = nv_core::sidecars::belonging(&gone);
            let mut notes_back = Vec::new();
            let mut note_fail = 0;
            for n in &notes {
                match shell::recycle(self.hwnd, n) {
                    Ok(()) => notes_back.push(n.clone()),
                    Err(_) => note_fail += 1,
                }
            }
            let mut ops: Vec<UndoOp> = gone.into_iter().map(|p| UndoOp::Deleted { original: p, notes: Vec::new() }).collect();
            // Its files come back with the first picture (one Ctrl+Z takes them all back).
            if let Some(first) = ops.first_mut() {
                if let UndoOp::Deleted { notes, .. } = first {
                    *notes = notes_back;
                }
            }
            match ops.len() {
                0 => {}
                1 => self.push_undo(ops.remove(0)),
                _ => self.push_undo(UndoOp::Group(ops)),
            }
            let front_gone = !paths[0].exists();
            if front_gone {
                self.drop_file_at(i);
            }
            match failed {
                None if note_fail == 0 => self.toast(nv_text::tf("toast.moved_to_bin", &[&name])),
                None => self.toast(nv_text::tf("toast.moved_to_bin_note", &[&name, &note_fail])),
                Some(e) => self.toast(crate::hud::failure(7002, nv_text::tf("toast.delete_failed", &[&e]))),
            }
        }
        invalidate(self.hwnd);
    }

    // ---- move / copy -----------------------------------------------------------------------------

    fn pick_destination(&self, title: &str) -> Option<PathBuf> {
        // Automation hook: lets tests choose a folder without driving the native dialog.
        if let Some(p) = std::env::var_os("NUVIEWER_PICK_FOLDER") {
            return Some(PathBuf::from(p));
        }
        shell::pick_folder(self.hwnd, title, self.last_dest.as_deref())
    }

    pub fn transfer_target(&mut self, mv: bool) {
        let Some(i) = self.target() else { return };
        let src = self.folder.files[i].clone();
        let Some(dest) = self.pick_destination(if mv { "Move to folder" } else { "Copy to folder" }) else {
            invalidate(self.hwnd);
            return;
        };
        let result = if mv { fileops::move_file(&src, &dest) } else { fileops::copy_file(&src, &dest) };
        match result {
            Err(e) => self.toast(crate::hud::failure(7003, if mv { nv_text::tf("toast.move_failed", &[&e]) } else { nv_text::tf("toast.copy_failed", &[&e]) })),
            Ok(new) => {
                self.last_dest = Some(dest.clone());
                let dest_name = dest.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| dest.display().to_string());
                // The RAW of a grouped pair travels with its JPG.
                let mut ops = vec![if mv { UndoOp::Moved { from: src.clone(), to: new.clone() } } else { UndoOp::Copied { copy: new.clone() } }];
                let mut extra_fail = None;
                let companions = if nv_core::rawpair::group() { nv_core::rawpair::companions_of(&src) } else { Vec::new() };
                for c in companions {
                    match if mv { fileops::move_file(&c, &dest) } else { fileops::copy_file(&c, &dest) } {
                        Ok(n) => ops.push(if mv { UndoOp::Moved { from: c, to: n } } else { UndoOp::Copied { copy: n } }),
                        Err(e) => extra_fail = Some(e),
                    }
                }
                self.push_undo(if ops.len() == 1 { ops.remove(0) } else { UndoOp::Group(ops) });
                if mv {
                    self.drop_file_at(i);
                } else if new.parent() == Some(self.folder.dir.as_path()) {
                    self.folder.insert_sorted(new);
                    self.after_list_change();
                }
                match extra_fail {
                    Some(e) => self.toast(crate::hud::failure(7003, nv_text::tf("toast.raw_not_moved", &[&e]))),
                    None => self.toast(if mv { nv_text::tf("toast.moved_to", &[&dest_name]) } else { nv_text::tf("toast.copied_to", &[&dest_name]) }),
                }
            }
        }
        invalidate(self.hwnd);
    }

    // ---- undo ------------------------------------------------------------------------------------

    pub fn push_undo(&mut self, op: UndoOp) {
        self.undo.push(op);
        if self.undo.len() > UNDO_LIMIT {
            self.undo.remove(0);
        }
    }

    pub fn undo(&mut self) {
        if self.undo_rotation() {
            return; // a turn that isn't saved yet comes first
        }
        let Some(popped) = self.undo.pop() else {
            // Nothing of this session's own: a burn-in made in NuEditor (the journal is shared) can still be taken back.
            if let Some(path) = self.folder.current().cloned() {
                let dir = crate::rotate::backup_dir();
                if let Some(e) = nv_editor::journal::last_for(&dir, &path) {
                    // A failed restore keeps its journal entry, so another Ctrl+Z tries the same picture again.
                    if self.restore_backup(&path, &e.backup) {
                        nv_editor::journal::remove(&dir, &e);
                    }
                    return;
                }
            }
            self.toast("Nothing to undo");
            return;
        };
        // A step that could not be done stays on the stack (only the parts that still need doing), so Ctrl+Z can try again.
        if let Err(left) = self.undo_one(popped) {
            self.push_undo(left);
        }
        invalidate(self.hwnd);
    }

    /// Undo one step. A part that could not be done comes back as `Err` so `undo` can put it on the stack again.
    fn undo_one(&mut self, op: UndoOp) -> Result<(), UndoOp> {
        match op {
            // A pair that was one step comes back as one step (the front file first: the RAW that follows then finds its JPG listed
            // and stays part of that pair).
            UndoOp::Group(ops) => {
                let mut left = Vec::new();
                for o in ops {
                    if let Err(o) = self.undo_one(o) {
                        left.push(o);
                    }
                }
                if left.is_empty() {
                    Ok(())
                } else {
                    Err(UndoOp::Group(left))
                }
            }
            // Back to the old name if it is free, else beside the file that has it now, with a " (2)" suffix.
            UndoOp::Moved { from, to } => match fileops::put_back(&to, &from) {
                Err(e) => {
                    self.toast(crate::hud::failure(7005, nv_text::tf("toast.undo_failed", &[&e])));
                    Err(UndoOp::Moved { from, to })
                }
                Ok(restored) => {
                    if self.folder.position(&to).is_some() {
                        if to.parent() == restored.parent() {
                            self.rekey_file(&to, &restored);
                        } else if let Some(i) = self.folder.position(&to) {
                            self.drop_file_at(i);
                        }
                    } else {
                        self.reveal_in_list(restored.clone());
                    }
                    if restored == from {
                        self.toast(nv_text::tf("toast.undone", &[&file_name_of(&restored)]));
                    } else {
                        self.toast(nv_text::tf("toast.undone_renamed", &[&file_name_of(&from), &file_name_of(&restored)]));
                    }
                    Ok(())
                }
            },
            UndoOp::Copied { copy } => {
                // The copy's rating and edit files go with it (looked up while it is still there).
                let notes = nv_core::sidecars::belonging(std::slice::from_ref(&copy));
                match shell::recycle(self.hwnd, &copy) {
                    Err(e) => {
                        self.toast(crate::hud::failure(7005, nv_text::tf("toast.undo_failed", &[&e])));
                        Err(UndoOp::Copied { copy })
                    }
                    Ok(()) => {
                        let left = notes.iter().filter(|n| shell::recycle(self.hwnd, n).is_err()).count();
                        if let Some(i) = self.folder.position(&copy) {
                            self.drop_file_at(i);
                        }
                        if left == 0 {
                            self.toast(nv_text::tf("toast.copy_removed", &[&file_name_of(&copy)]));
                        } else {
                            self.toast(nv_text::tf("toast.copy_removed_note", &[&file_name_of(&copy)]));
                        }
                        Ok(())
                    }
                }
            }
            UndoOp::Rewritten { path, backup } => {
                if self.restore_backup(&path, &backup) {
                    Ok(())
                } else {
                    Err(UndoOp::Rewritten { path, backup })
                }
            }
            UndoOp::Deleted { original, notes } => match shell::recycle_restore(&original) {
                Err(e) => {
                    // Keep it on the stack: the user can still restore it from the Recycle Bin by hand.
                    self.toast(crate::hud::failure(7005, nv_text::tf("toast.restore_failed", &[&e])));
                    Err(UndoOp::Deleted { original, notes })
                }
                Ok(()) => {
                    // Its rating and edit files come back from the Bin with it.
                    let left = notes.iter().filter(|n| shell::recycle_restore(n).is_err()).count();
                    self.reveal_in_list(original.clone());
                    if left == 0 {
                        self.toast(nv_text::tf("toast.restored", &[&file_name_of(&original)]));
                    } else {
                        self.toast(nv_text::tf("toast.restored_note", &[&file_name_of(&original), &left]));
                    }
                    Ok(())
                }
            },
        }
    }

    // ---- clipboard -------------------------------------------------------------------------------

    pub fn copy_to_clipboard(&mut self, path_only: bool) {
        let Some(i) = self.target() else { return };
        let path = self.folder.files[i].clone();
        if path_only {
            match shell::clipboard_copy_text(self.hwnd, &path.display().to_string()) {
                Ok(()) => self.toast("Copied the file path"),
                Err(e) => self.toast(crate::hud::failure(7006, nv_text::tf("toast.copy_failed", &[&e]))),
            }
            return;
        }
        let source = self.load_path(i);
        let (real, _) = nv_codecs::split_page(&source);
        // A real picture is copied with its NuEditor edits applied (the same pixels the viewer shows); a page of a document
        // keeps the existing path, because a pair file is about the picture file, not one page of it.
        let decoded = if source == real {
            nv_core::quick::decode_for_copy(&real)
        } else {
            nv_core::quick::decode_copy_source(&source, &real)
        };
        match decoded.map(nv_codecs::Image::finish_for_cpu) {
            Err(e) => self.toast(crate::hud::failure(7006, nv_text::tf("toast.copy_failed", &[&e]))),
            Ok(img) => {
                let mut bgra = img.rgba;
                bgra.chunks_exact_mut(4).for_each(|p| p.swap(0, 2));
                match shell::clipboard_copy_image_and_file(self.hwnd, &real, img.width, img.height, &bgra) {
                    Ok(()) => self.toast("Copied image and file"),
                    Err(e) => self.toast(crate::hud::failure(7006, nv_text::tf("toast.copy_failed", &[&e]))),
                }
            }
        }
    }

    /// `Ctrl+X`: the file goes on the clipboard marked "to be moved"; it moves when it is pasted somewhere.
    pub fn cut_file(&mut self) {
        let Some(i) = self.target() else { return };
        let path = self.folder.files[i].clone();
        match nv_win::files::clipboard_set_files(self.hwnd, &[path], true) {
            Ok(()) => self.toast("Cut the file: paste it where it should go"),
            Err(e) => self.toast(crate::hud::failure(7006, nv_text::tf("toast.cut_failed", &[&e]))),
        }
    }

    /// `Ctrl+V`: open the first of the copied files, or the copied picture (kept as a temporary file until it is saved).
    pub fn paste_from_clipboard(&mut self) {
        use nv_win::transfer::{from_clipboard, is_incoming, Incoming};
        match from_clipboard() {
            Ok(Some(Incoming::Files { paths, .. } | Incoming::Made(paths))) => {
                let Some(first) = paths.into_iter().next() else { return };
                let temporary = is_incoming(&first);
                self.open_request(Some(first.to_string_lossy().into_owned()), false);
                if temporary {
                    self.toast("Pasted into a temporary file: use Save as or Copy to to keep it");
                }
            }
            Ok(None) => self.toast("There is no file or picture on the clipboard"),
            Err(e) => self.toast(crate::hud::failure(7006, nv_text::tf("toast.paste_failed", &[&e]))),
        }
    }

    /// Drag the file on screen out of the window, to Explorer, a chat, an editor. Returns when it is dropped.
    pub fn drag_file_out(&mut self) {
        let Some(i) = self.target() else { return };
        let path = self.folder.files[i].clone();
        nv_win::release_capture();
        // In fullscreen the taskbar is the way to another program: it is there while dragging.
        let fullscreen = nv_win::is_fullscreen();
        if fullscreen {
            nv_win::set_taskbar_hidden(self.hwnd, false);
        }
        let result = nv_win::files::drag_files(&[path]);
        if fullscreen {
            nv_win::set_taskbar_hidden(self.hwnd, true);
            self.taskbar_shown = false;
        }
        match result {
            Ok(nv_win::files::DragEnd::Moved) => self.refresh_folder(),
            Ok(_) => {}
            Err(e) => self.toast(nv_text::tf("toast.drag_failed", &[&e])),
        }
        nv_win::invalidate(self.hwnd);
    }

    // ---- slideshow -------------------------------------------------------------------------------

    pub fn toggle_slideshow(&mut self) {
        if self.slide.on {
            self.stop_slideshow(true);
        } else {
            self.start_slideshow();
        }
    }

    fn start_slideshow(&mut self) {
        if self.folder.files.is_empty() {
            return;
        }
        if self.mode == Mode::Gallery {
            self.leave_gallery(true);
        }
        self.slide.on = true;
        self.slide.since = Instant::now();
        set_timer(self.hwnd, TIMER_UI, 250); // keeps the playback bar's progress moving
        self.pick_next();
        set_timer(self.hwnd, TIMER_SLIDE, self.slide_ms());
        self.refresh(); // include the upcoming image in the prefetch set
        self.toast(nv_text::tf("toast.slideshow_started", &[&format!("{:.0}", self.slide.secs)]));
    }

    pub fn stop_slideshow(&mut self, announce: bool) {
        if self.slide.on {
            self.slide.on = false;
            self.slide.next = None;
            kill_timer(self.hwnd, TIMER_SLIDE);
            kill_timer(self.hwnd, TIMER_UI);
            if announce {
                self.toast("Slideshow stopped");
            }
            set_title(self.hwnd, &self.title());
        }
    }

    pub fn adjust_speed(&mut self, step: i32) {
        let cur = SLIDE_STEPS_S.iter().position(|&s| (s - self.slide.secs).abs() < 0.01).unwrap_or(2) as i32;
        let next = (cur + step).clamp(0, SLIDE_STEPS_S.len() as i32 - 1) as usize;
        self.slide.secs = SLIDE_STEPS_S[next];
        if self.slide.on {
            set_timer(self.hwnd, TIMER_SLIDE, self.slide_ms());
        }
        self.toast(nv_text::tf("toast.slideshow_interval", &[&format!("{:.0}", self.slide.secs)]));
    }

    /// Decide the next image now (so it can be prefetched). It is the next one in the list, which is in random order
    /// while shuffle is on, and the next spread in read mode.
    pub fn pick_next(&mut self) {
        let n = self.folder.files.len();
        self.slide.next = (n > 1).then(|| {
            if self.is_cbz_document() {
                (self.folder.index + 1) % n // slideshow moves between files, not between virtual CBZ page indices
            } else {
                let (start, len) = self.current_spread();
                (start + len) % n
            }
        });
    }

    pub fn slideshow_tick(&mut self) {
        if !self.slide.on || self.mode != Mode::Viewer || self.folder.files.len() < 2 {
            return;
        }
        let n = self.folder.files.len();
        let to = self.slide.next.filter(|&i| i < n).unwrap_or_else(|| {
            if self.is_cbz_document() {
                (self.folder.index + 1) % n
            } else {
                let (start, len) = self.current_spread();
                (start + len) % n
            }
        });
        if to <= self.folder.index && !self.settings.more.play_loop {
            self.stop_slideshow(true); // loop off: the slideshow ends after the last picture
            return;
        }
        self.slide.since = Instant::now();
        self.navigate_with_dir(to, 1);
        self.pick_next();
        self.refresh();
    }
}
