//! Collections ("Picks") in NuGallery: showing a `.lst` as a listing, adding the selection to one, renaming, deleting,
//! exporting / importing CSV, and checking which entries are missing. The format itself is `nv_core::collections`; this is
//! only the window's part of it.

use crate::app::{Active, App, Focus, Msg};
use crate::menus::CollectionCmd;
use crate::model::{self, CollectionView, Entry, ListingKind, Selection};
use nv_core::collections::{self, Collection, ImportMode};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

impl App {
    // ---- where a collection can put things -------------------------------------------------------------

    /// The real folder behind the view: the folder itself, or for a collection the folder last browsed (or the first
    /// entry's). Used where a command needs a folder to write into (paste, compress, PDF, the importer).
    pub fn real_dir(&self) -> Option<PathBuf> {
        if !self.listing.is_collection() {
            return (!self.listing.dir.as_os_str().is_empty()).then(|| self.listing.dir.clone());
        }
        self.persist
            .dir
            .clone()
            .filter(|d| d.is_dir())
            .or_else(|| {
                self.listing
                    .collection
                    .as_ref()
                    .and_then(|c| c.data.paths().iter().find_map(|p| p.parent().map(Path::to_path_buf)))
                    .filter(|d| d.is_dir())
            })
            .or_else(|| self.listing.collection.as_ref().and_then(|c| c.file.parent().map(Path::to_path_buf)))
    }

    // ---- showing a collection --------------------------------------------------------------------------

    /// Show the collection in `file`. One text-file read; nothing is looked up on disk for its entries.
    pub fn open_collection(&mut self, file: PathBuf, select: Vec<PathBuf>, history: bool) {
        self.end_search();
        // A collection is a place of its own: the words and criteria of a search do not follow into it.
        self.set_search_criteria(nv_core::criteria::Criteria::default());
        let data = match collections::load(&file) {
            Ok(c) => c,
            Err(e) => {
                self.toast(nv_text::tf("toast.cant_open_folder", &[&e]));
                return;
            }
        };
        self.push_history(&file, history);
        self.restore = None;
        self.active = None;
        self.listing.search.clear();
        self.archive = None;
        self.stop_watch(crate::watch::WatchState::Off); // a collection is not a folder
        if let Some(show) = self.archive_show.take() {
            self.listing.show = show;
        }
        self.loading = None;
        self.timing.nav_start = Some(std::time::Instant::now());
        self.timing.reported = false;
        self.scan_gen += 1;
        self.hash_gen = 0;
        self.hash_done = false;
        let keys: HashSet<String> = data.paths().iter().map(|p| collections::normalize_key(p)).collect();
        self.listing.missing.retain(|k| keys.contains(k));
        self.listing.kind = ListingKind::Collection;
        self.listing.collection = Some(CollectionView { file: file.clone(), data });
        let all = self.collection_entries();
        self.listing.set_entries(file, all);
        self.collection_selection(select);
        self.scroll = 0.0;
        self.clamp_scroll();
        self.thumb_failed.clear();
        self.warm_done.clear();
        self.warm.request(Vec::new());
        self.refine_list.clear();
        self.refine.request(Vec::new());
        self.folder_size = crate::app::FolderSize { gen: self.folder_size.gen + 1, ..Default::default() };
        self.timing.visible_ready_ms = None;
        self.timing.visible_count = 0;
        self.request_thumbs();
        self.after_focus_change();
        self.update_title();
        self.start_ratings();
        self.start_hashes();
        nv_win::invalidate(self.hwnd);
    }

    /// Read the open collection file again (F5, or after an operation), keeping the selection and the focused item.
    pub fn reload_collection(&mut self, select: Vec<PathBuf>) {
        let Some(file) = self.listing.collection.as_ref().map(|c| c.file.clone()) else { return };
        let data = match collections::load(&file) {
            Ok(c) => c,
            Err(e) => {
                self.toast(nv_text::tf("toast.cant_open_folder", &[&e]));
                return;
            }
        };
        let cursor_id = self.sel.cursor.and_then(|c| self.listing.get(c)).map(|e| e.id);
        let kept_ids = self.sel.ids.clone();
        let old_scroll = self.scroll;
        let keys: HashSet<String> = data.paths().iter().map(|p| collections::normalize_key(p)).collect();
        self.listing.missing.retain(|k| keys.contains(k));
        if let Some(view) = self.listing.collection.as_mut() {
            view.data = data;
        }
        let all = self.collection_entries();
        self.listing.set_entries(file, all);
        let present: HashSet<u64> = self.listing.all.iter().map(|e| e.id).collect();
        self.sel = Selection::default();
        self.sel.ids = kept_ids.into_iter().filter(|id| present.contains(id)).collect();
        for p in &select {
            let id = model::path_id(p);
            if present.contains(&id) {
                self.sel.ids.insert(id);
            }
        }
        self.sel.cursor = select
            .first()
            .and_then(|p| self.listing.position_of(model::path_id(p)))
            .or_else(|| cursor_id.and_then(|id| self.listing.position_of(id)))
            .or(if self.listing.len() > 0 { Some(0) } else { None });
        self.sel.anchor = self.sel.cursor;
        self.scroll = old_scroll;
        self.clamp_scroll();
        self.thumb_failed.clear();
        self.scan_gen += 1;
        self.hash_gen = 0;
        self.hash_done = false;
        self.request_thumbs();
        self.after_focus_change();
        self.update_title();
        self.start_ratings();
        self.start_hashes();
        nv_win::invalidate(self.hwnd);
    }

    /// Entries for the open collection's paths (no disk access).
    fn collection_entries(&self) -> Vec<Entry> {
        self.listing.collection.as_ref().map(|c| c.data.paths().iter().map(|p| model::entry_of_path(p)).collect()).unwrap_or_default()
    }

    /// Select the paths asked for (the first one is the focused item), or the first entry when none.
    fn collection_selection(&mut self, select: Vec<PathBuf>) {
        self.sel = Selection::default();
        for p in &select {
            let id = model::path_id(p);
            if self.listing.position_of(id).is_some() {
                self.sel.ids.insert(id);
            }
        }
        self.sel.cursor = select
            .first()
            .and_then(|p| self.listing.position_of(model::path_id(p)))
            .or(if self.listing.len() > 0 { Some(0) } else { None });
        self.sel.anchor = self.sel.cursor;
    }

    // ---- adding, naming, renaming, deleting -------------------------------------------------------------

    /// Ask for a collection name: `Some(file)` renames it, `None` adds the selection to the name typed (making it if new).
    pub fn prompt_collection(&mut self, file: Option<PathBuf>) {
        let name = file
            .as_deref()
            .and_then(collections::name_of)
            .or_else(|| self.listing.collection.as_ref().map(|c| c.data.name.clone()))
            .or_else(|| self.last_collection.clone())
            .unwrap_or_else(|| "Picks".into());
        self.active = Some(Active { focus: Focus::Collection(file), ti: crate::input::TextInput::selected(&name), error: None });
        nv_win::invalidate(self.hwnd);
    }

    /// The name box was confirmed: rename, or add the selection (a new name makes a new collection).
    pub fn finish_collection_name(&mut self, file: Option<PathBuf>, text: &str, mut active: Active) {
        let name = match collections::valid_name(text) {
            Ok(n) => n,
            Err(e) => {
                active.error = Some(e);
                self.active = Some(active);
                return;
            }
        };
        match file {
            Some(old) => {
                if collections::name_of(&old).as_deref() == Some(name.as_str()) {
                    return;
                }
                let new = collections::file_for(&name);
                if new.exists() {
                    active.error = Some(format!("\"{name}\" already exists"));
                    self.active = Some(active);
                    return;
                }
                if let Err(e) = std::fs::rename(&old, &new) {
                    active.error = Some(e.to_string());
                    self.active = Some(active);
                    return;
                }
                self.last_collection = Some(name.clone());
                self.toast(format!("Renamed to \"{name}\""));
                if self.listing.collection.as_ref().is_some_and(|c| c.file == old) {
                    self.open_collection(new, Vec::new(), false);
                }
            }
            None => {
                let paths = self.picked_for_collection();
                self.add_paths_to_collection(&collections::file_for(&name), &paths);
            }
        }
    }

    /// The selected files that make sense in a collection (folders are not gathered in, pictures of a folded
    /// sequence and the RAW of a pair are, like copy / move).
    fn picked_for_collection(&self) -> Vec<PathBuf> {
        self.picked_paths().into_iter().filter(|p| p.is_file()).collect()
    }

    /// Add `paths` to the collection in `file` (made when it does not exist yet) and say how many were new.
    pub fn add_paths_to_collection(&mut self, file: &Path, paths: &[PathBuf]) {
        let name = collections::name_of(file).unwrap_or_else(|| "Collection".into());
        let mut c = if file.exists() {
            match collections::load(file) {
                Ok(c) => c,
                Err(e) => {
                    self.toast(nv_text::tf("toast.cant_open_folder", &[&e]));
                    return;
                }
            }
        } else {
            Collection::new(name.clone())
        };
        let before = c.len();
        for p in paths {
            c.add(p);
        }
        let added = c.len() - before;
        if let Err(e) = c.save(file) {
            self.toast(nv_text::tf("toast.cant_open_folder", &[&e]));
            return;
        }
        self.last_collection = Some(name.clone());
        self.toast(format!("{added} added to \"{name}\" ({} in all)", c.len()));
        if self.listing.collection.as_ref().is_some_and(|v| v.file == file) {
            self.reload_collection(Vec::new());
        }
    }

    /// Add the selection to an existing collection by name (the menu's "Add to ...").
    pub fn add_selection_to(&mut self, name: &str) {
        let paths = self.picked_for_collection();
        self.add_paths_to_collection(&collections::file_for(name), &paths);
    }

    /// Delete the collection on screen (never the pictures in it).
    pub fn delete_collection(&mut self) {
        let Some((file, name)) = self.listing.collection.as_ref().map(|c| (c.file.clone(), c.data.name.clone())) else { return };
        if !nv_win::shell::confirm_yes(self.hwnd, &format!("Delete the collection \"{name}\"?\n\nThe pictures in it are not touched.")) {
            return;
        }
        match std::fs::remove_file(&file) {
            Ok(()) => {
                self.toast(format!("Deleted the collection \"{name}\""));
                if let Some(dir) = self.real_dir() {
                    self.go(dir, Vec::new(), true);
                }
            }
            Err(e) => self.toast(nv_text::tf("toast.delete_failed", &[&e.to_string()])),
        }
    }

    // ---- export / import -------------------------------------------------------------------------------

    /// Write the open collection as CSV (path, rating, label, date taken) to a file the user chooses.
    pub fn export_collection(&mut self) {
        let Some(view) = &self.listing.collection else { return };
        let (data, name, start) = (view.data.clone(), view.data.name.clone(), view.file.parent().map(Path::to_path_buf));
        let Some(dest) = nv_win::shell::save_dialog(self.hwnd, "Export collection as CSV", "CSV (*.csv)\0*.csv\0All files\0*.*\0\0", &format!("{name}.csv"), start.as_deref(), "csv") else {
            return;
        };
        self.spawn_job("Exporting collection", move |progress, _cancel| {
            let total = data.len();
            let mut text = String::from(collections::CSV_HEADER);
            for (i, p) in data.paths().iter().enumerate() {
                if !progress(format!("{} / {total}", i + 1)) {
                    return crate::app::JobResult { message: "Export cancelled".into(), refresh: false, select: Vec::new() };
                }
                let m = nv_core::xmp::read(p);
                let meta = collections::CsvMeta {
                    rating: if m.rejected { -1 } else { m.stars as i8 },
                    label: m.label.map(|l| l.name().to_string()),
                    taken: nv_codecs::metadata::date_taken(p),
                };
                text.push_str(&collections::csv_line(p, &meta));
            }
            match std::fs::write(&dest, text) {
                Ok(()) => crate::app::JobResult { message: format!("Exported {total} paths to {}", dest.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()), refresh: false, select: Vec::new() },
                Err(e) => crate::app::JobResult { message: format!("Couldn't write the CSV: {e}"), refresh: false, select: Vec::new() },
            }
        });
    }

    /// Import a CSV or a path list into the open collection, merging or replacing.
    pub fn import_collection(&mut self, replace: bool) {
        let Some(view) = &self.listing.collection else { return };
        let start = view.file.parent().map(Path::to_path_buf);
        let Some(src) = nv_win::shell::open_dialog(self.hwnd, "Import into the collection", "Collections and CSV (*.csv;*.lst;*.txt)\0*.csv;*.lst;*.txt\0All files\0*.*\0\0", start.as_deref()) else {
            return;
        };
        let text = match std::fs::read_to_string(&src) {
            Ok(t) => t,
            Err(e) => {
                self.toast(nv_text::tf("collections.cant_read", &[&src.display(), &e]));
                return;
            }
        };
        let Some(view) = self.listing.collection.as_mut() else { return };
        let report = view.data.import_text(&text, if replace { ImportMode::Replace } else { ImportMode::Merge });
        let file = view.file.clone();
        let name = view.data.name.clone();
        if let Err(e) = view.data.save(&file) {
            self.toast(nv_text::tf("toast.cant_open_folder", &[&e]));
            return;
        }
        self.toast(nv_text::tf("collections.imported", &[&name, &report.added, &report.already]));
        self.reload_collection(Vec::new());
    }

    // ---- missing entries -------------------------------------------------------------------------------

    /// Look up every entry of the open collection on a worker thread (never on the UI thread: a removed drive can take
    /// seconds to answer) and flag the ones that are gone. The entries stay in the file.
    pub fn check_collection(&mut self) {
        let Some(view) = &self.listing.collection else { return };
        let (file, paths) = (view.file.clone(), view.data.paths().to_vec());
        let (tx, wake) = (self.tx.clone(), self.wake.clone());
        self.spawn_job("Checking the collection", move |progress, _cancel| {
            let total = paths.len();
            let mut missing = Vec::new();
            for (i, p) in paths.iter().enumerate() {
                if i % 50 == 0 && !progress(format!("{} / {total}", i)) {
                    break;
                }
                if !p.exists() {
                    missing.push(p.clone());
                }
            }
            let _ = tx.send(Msg::CollectionChecked { file, missing, total });
            wake();
            crate::app::JobResult { message: String::new(), refresh: false, select: Vec::new() }
        });
    }

    /// The worker's answer: flag what is missing in the view (the `.lst` file is not changed).
    pub fn on_collection_checked(&mut self, file: PathBuf, missing: Vec<PathBuf>, total: usize) {
        if !self.listing.collection.as_ref().is_some_and(|c| c.file == file) {
            return;
        }
        self.listing.missing = missing.iter().map(|p| collections::normalize_key(p)).collect();
        let n = missing.len();
        if n == 0 {
            self.toast(nv_text::tf("collections.all_exist", &[&total]));
        } else {
            self.toast(nv_text::tf("collections.n_missing", &[&n, &total]));
        }
        self.update_title();
        nv_win::invalidate(self.hwnd);
    }

    /// Remove the entries the last check found missing (the user asks for this; the pictures themselves are not touched).
    pub fn clean_collection(&mut self) {
        let missing = self.listing.missing.clone();
        let Some(view) = &self.listing.collection else { return };
        if missing.is_empty() {
            self.toast("Nothing is marked missing: check the collection first");
            return;
        }
        let name = view.data.name.clone();
        let n = view.data.paths().iter().filter(|p| missing.contains(&collections::normalize_key(p))).count();
        if n == 0 {
            self.toast("Nothing is marked missing: check the collection first");
            return;
        }
        let text = if n == 1 { nv_text::tf("collections.remove_one", &[&name]) } else { nv_text::tf("collections.remove_many", &[&n, &name]) };
        if !nv_win::shell::confirm_yes(self.hwnd, &text) {
            return;
        }
        let Some(view) = self.listing.collection.as_mut() else { return };
        let gone = view.data.remove_keys(&missing);
        let file = view.file.clone();
        if let Err(e) = view.data.save(&file) {
            self.toast(nv_text::tf("toast.cant_open_folder", &[&e]));
            return;
        }
        self.listing.missing.clear();
        self.toast(if gone == 1 { nv_text::tf("collections.removed_one", &[&name]) } else { nv_text::tf("collections.removed_many", &[&gone, &name]) });
        self.reload_collection(Vec::new());
    }

    /// An operation took these paths away (delete, move, rename): flag them in a collection view without waiting for a
    /// full check. Undo calls it with `missing = false`.
    pub fn collection_note_missing(&mut self, paths: &[PathBuf], missing: bool) {
        if !self.listing.is_collection() {
            return;
        }
        for p in paths {
            let k = collections::normalize_key(p);
            if missing {
                self.listing.missing.insert(k);
            } else {
                self.listing.missing.remove(&k);
            }
        }
        self.update_title();
        nv_win::invalidate(self.hwnd);
    }

    // ---- the menu's commands ---------------------------------------------------------------------------

    pub fn run_collection(&mut self, c: CollectionCmd) {
        match c {
            CollectionCmd::Add | CollectionCmd::New => self.prompt_collection(None),
            CollectionCmd::AddTo(name) => self.add_selection_to(&name),
            CollectionCmd::Open(name) => self.open_collection(collections::file_for(&name), Vec::new(), true),
            CollectionCmd::Rename => {
                if let Some(file) = self.listing.collection.as_ref().map(|c| c.file.clone()) {
                    self.prompt_collection(Some(file));
                }
            }
            CollectionCmd::Delete => self.delete_collection(),
            CollectionCmd::Export => self.export_collection(),
            CollectionCmd::ImportMerge => self.import_collection(false),
            CollectionCmd::ImportReplace => self.import_collection(true),
            CollectionCmd::CheckMissing => self.check_collection(),
            CollectionCmd::CleanMissing => self.clean_collection(),
            CollectionCmd::Reload => self.reload_collection(Vec::new()),
        }
    }
}
