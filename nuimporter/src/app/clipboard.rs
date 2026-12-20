//! The Clipboard tab: the clipboard status line and the RAM-held history items (bulk save, keep, remove).

use super::*;
use super::types::*;
use super::session::bulk_save_items;
use super::transfer::{fmt_bytes, now_stamp};

impl App {
    /// What the Clipboard tab says about the clipboard now, and whether it changed. Cheap by
    /// construction: the clipboard sequence number is one call with no open and no copy, the
    /// picture size comes from its header alone (never a decode), and a history read only
    /// starts when the sequence actually moved (forced on entering the tab).
    pub(super) fn refresh_clip_status(&mut self, force: bool) {
        if !force && self.clip_checked.elapsed() < std::time::Duration::from_millis(700) {
            return;
        }
        let seq = capture::clipboard_sequence();
        if !force && seq != 0 && seq == self.clip_seq {
            self.clip_checked = std::time::Instant::now();
            return;
        }
        self.clip_checked = std::time::Instant::now();
        self.clip_seq = seq;
        if let Some((w, h)) = capture::clipboard_image_size(self.hwnd) {
            self.clip_status = ClipStatus::Image(w, h);
        } else {
            let files = capture::clipboard_files(self.hwnd).into_iter().filter(|p| p.is_file()).count();
            self.clip_status = if files > 0 {
                ClipStatus::Files(files)
            } else if nv_win::transfer::clipboard_has_content() {
                ClipStatus::Other
            } else {
                ClipStatus::None
            };
        }
        if self.active_tab == SrcTab::Clipboard {
            self.ensure_clip_history(false);
        }
    }

    pub(super) fn clip_status_line(&self) -> String {
        match self.clip_status {
            ClipStatus::Image(w, h) => nv_text::tf("importer.clip_has", &[&w, &h]),
            ClipStatus::Files(n) => nv_text::tf("importer.clip_files", &[&n]),
            ClipStatus::Other => nv_text::t("importer.clip_other").to_string(),
            ClipStatus::None => nv_text::t("importer.clip_none").to_string(),
        }
    }
}

impl App {
    // ---------------------------------------------------------------------------------------------- clipboard history, in RAM
    //
    // The Windows clipboard history (up to 25 items, kept by Windows itself) is the
    // accumulation: whatever the user copies, from any program, lands there whether or not
    // this window was open. Reading it (`transfer::clipboard_history`, on a thread) copies
    // each picture's encoded bytes into RAM here — no hook, no polling, no disk writes — and
    // the strip is ours to manage from then on: copy an item back out, bulk-save it to the
    // destination folder, keep it, or remove it. A read is triggered by entering the tab, by
    // the Paste button, or by the clipboard sequence number moving (one cheap call, in
    // `refresh_clip_status`); items already taken are skipped by their history timestamp, so
    // repeats cost nothing. If Windows refuses the read (history off / access denied), the
    // current clipboard item alone is taken the same way (`merge_current_clipboard`).

    /// Put one clipboard-history item on the strip (RAM bytes, or a real file by reference).
    pub(super) fn push_ram_item(&mut self, name: String, thumb: Thumb, w: u32, h: u32, ram_bytes: Option<Vec<u8>>, src_path: Option<PathBuf>, unix: i64) {
        self.push_session(Source::Clipboard, name.clone(), w, h, None, thumb);
        if let Some(last) = self.session.last_mut() {
            last.ram_bytes = ram_bytes;
            last.src_path = src_path;
            last.orig_name = name;
            if unix > 0 {
                last.time = time_of(unix);
            }
        }
    }

    /// Take a picture's encoded bytes into RAM (a history bitmap, a container piece from a
    /// drop). Identical bytes already on the strip are not taken twice.
    pub(super) fn add_ram_bytes(&mut self, name: &str, bytes: Vec<u8>, unix: i64) -> bool {
        let key = bytes_key(&bytes);
        if self.session.iter().any(|it| it.ram_bytes.as_ref().is_some_and(|b| bytes_key(b) == key)) {
            return false;
        }
        let ext = Path::new(name).extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_else(|| "png".into());
        let (thumb, w, h) = match nv_codecs::decode_bytes_hint(&bytes, &ext).ok().map(|im| im.finish_for_cpu()) {
            Some(im) => {
                let shot = Shot { width: im.width, height: im.height, rgba: im.rgba };
                let (w, h) = (shot.width, shot.height);
                (Thumb::Pixels(small_pixels(&shot)), w, h)
            }
            None => (Thumb::Pixels(Arc::new(Pixels::new(1, 1, vec![0, 0, 0, 255]))), 0, 0),
        };
        self.push_ram_item(name.to_string(), thumb, w, h, Some(bytes), None, unix);
        true
    }

    /// Take a real file into the strip by reference (its bytes are read only when saved).
    pub(super) fn add_ram_path(&mut self, path: &Path, name: &str, unix: i64) -> bool {
        if self.session.iter().any(|it| it.src_path.as_deref() == Some(path)) {
            return false;
        }
        self.push_ram_item(name.to_string(), Thumb::Path(path.to_path_buf()), 0, 0, None, Some(path.to_path_buf()), unix);
        true
    }

    /// Take every file in `paths` into the strip by reference. Returns how many landed.
    pub(super) fn add_ram_paths(&mut self, paths: &[PathBuf]) -> usize {
        let mut n = 0;
        for p in paths.iter().filter(|p| p.is_file()) {
            let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "picture.png".into());
            if self.add_ram_path(p, &name, 0) {
                n += 1;
            }
        }
        if n > 0 {
            self.set_status(&nv_text::tf("importer.stage_added", &[&n]));
        }
        n
    }

    /// Merge one history read into the strip (oldest first, as `clipboard_history` returns
    /// them). Timestamps already taken are skipped before their contents are touched again.
    pub(super) fn merge_history(&mut self, items: Vec<nv_win::transfer::HistoryItemData>) -> usize {
        let mut n = 0;
        for it in items {
            if it.unix != 0 && !self.clip_seen.insert(it.unix) {
                continue;
            }
            let added = match (it.bytes, &it.path) {
                (Some(b), _) => self.add_ram_bytes(&it.name, b, it.unix),
                (None, Some(p)) => self.add_ram_path(p, &it.name, it.unix),
                (None, None) => false,
            };
            if added {
                n += 1;
            }
        }
        n
    }

    /// The fallback when the history cannot be read: take the clipboard's current picture
    /// and/or files into RAM. Duplicates of what's already on the strip are skipped.
    pub(super) fn merge_current_clipboard(&mut self) -> usize {
        let mut n = 0;
        if let Some(shot) = capture::clipboard_image(self.hwnd) {
            let pixels = Pixels::new(shot.width, shot.height, shot.rgba.clone());
            if let Ok(bytes) = nv_editor::convert::encode(&pixels, nv_editor::convert::Out::Png, [255; 3], None) {
                let key = bytes_key(&bytes);
                if !self.session.iter().any(|it| it.ram_bytes.as_ref().is_some_and(|b| bytes_key(b) == key)) {
                    let name = format!("Pasted {}.png", now_stamp().replace(':', "").replace('-', ""));
                    let (w, h) = (shot.width, shot.height);
                    self.push_ram_item(name, Thumb::Pixels(small_pixels(&shot)), w, h, Some(bytes), None, 0);
                    n += 1;
                }
            }
        }
        for p in capture::clipboard_files(self.hwnd).into_iter().filter(|p| p.is_file()) {
            let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "picture.png".into());
            if self.add_ram_path(&p, &name, 0) {
                n += 1;
            }
        }
        n
    }

    /// Start a history read on a thread (or take the current item at once when the test
    /// kill-switch `NUIMPORTER_NO_HISTORY=1` is set). Auto-reads are rate-limited; the Paste
    /// button and entering the tab pass `force`.
    pub(super) fn ensure_clip_history(&mut self, force: bool) {
        if self.clip_fetching {
            return;
        }
        if !force && self.last_clip_fetch.elapsed() < std::time::Duration::from_secs(2) {
            return;
        }
        self.last_clip_fetch = std::time::Instant::now();
        if std::env::var("NUIMPORTER_NO_HISTORY").ok().as_deref() == Some("1") {
            let added = self.merge_current_clipboard();
            self.clip_history_done(added);
            return;
        }
        self.clip_fetching = true;
        let seen = self.clip_seen.clone();
        let (tx, wake) = (self.tx.clone(), self.wake.clone());
        std::thread::spawn(move || {
            let r = nv_win::transfer::clipboard_history(&seen);
            let _ = tx.send(Msg::ClipHistory(r));
            wake();
        });
    }

    /// A history read landed (on a thread's answer, or the kill-switch's inline take):
    /// announce what it added, and run a pending test-hook bulk save.
    pub(super) fn clip_history_done(&mut self, added: usize) {
        let announce = self.clip_fetch_announce;
        self.clip_fetch_announce = false;
        if added > 0 {
            self.set_status(&nv_text::tf("importer.stage_added", &[&added]));
        } else if announce && !self.session.iter().any(is_ram_item) {
            // Nothing new, and nothing held either: the clipboard (and history) had no
            // picture or file to take. (Re-pressing Paste with the item already on the
            // strip is a no-op, not an empty clipboard.)
            self.set_status(nv_text::t("importer.clipboard_empty"));
        }
        if self.pending_clip_bulk {
            self.pending_clip_bulk = false;
            self.bulk_save_staged(false);
        }
        invalidate(self.hwnd);
    }

    /// "From the clipboard (paste)": read the Windows clipboard history into the strip.
    pub(super) fn from_clipboard(&mut self) {
        self.clip_fetch_announce = true;
        self.ensure_clip_history(true);
    }

    /// "RAM: X used · N items" for the Clipboard tab. The held bytes are just vector lengths
    /// — no disk is asked, and this stays cheap enough to run every frame.
    pub(super) fn ram_info_line(&self) -> String {
        let mut total = 0u64;
        let mut count = 0usize;
        for it in &self.session {
            if is_ram_item(it) {
                count += 1;
                total += it.ram_bytes.as_ref().map(|b| b.len() as u64).unwrap_or(0);
            }
        }
        nv_text::tf("importer.ram_info", &[&fmt_bytes(total), &count])
    }

    /// After session items are removed: remap the selection and preview pin to the survivors
    /// (the pin is dropped with its picture), and forget per-index caches.
    pub(super) fn remap_after_removal(&mut self, removed: &std::collections::HashSet<usize>) {
        let old_selected = self.selected;
        let old_pin = self.preview_pin;
        let mut map: Vec<Option<usize>> = Vec::with_capacity(self.session.len());
        let mut n = 0usize;
        for i in 0..self.session.len() {
            if removed.contains(&i) {
                map.push(None);
            } else {
                map.push(Some(n));
                n += 1;
            }
        }
        let pick = |old: Option<usize>| -> Option<usize> {
            let o = old?;
            if let Some(m) = map.get(o).copied().flatten() {
                return Some(m);
            }
            (o..map.len()).find_map(|i| map[i]).or_else(|| (0..o.min(map.len())).rev().find_map(|i| map[i]))
        };
        let new_selected = pick(old_selected);
        self.preview_pin = old_pin.and_then(|o| map.get(o).copied().flatten());
        let mut idx = 0usize;
        self.session.retain(|_| {
            let keep = !removed.contains(&idx);
            idx += 1;
            keep
        });
        self.thumb_failed.clear();
        self.overlay_cache.clear();
        self.overlay_still = None;
        self.selected = None;
        self.apply_selection(new_selected);
    }

    /// Remove session items (RAM-held bytes are freed with them; files already bulk-saved to
    /// the destination, and the real files history items point at, stay where they are).
    pub(super) fn remove_session_items(&mut self, removed: &[usize]) {
        if removed.is_empty() {
            return;
        }
        let set: std::collections::HashSet<usize> = removed.iter().copied().collect();
        self.remap_after_removal(&set);
        invalidate(self.hwnd);
    }

    pub(super) fn remove_session_item(&mut self, idx: usize) {
        if idx < self.session.len() {
            self.remove_session_items(&[idx]);
        }
    }

    pub(super) fn toggle_keep(&mut self, idx: usize) {
        if let Some(it) = self.session.get_mut(idx) {
            if is_ram_item(it) {
                it.kept = !it.kept;
                invalidate(self.hwnd);
            }
        }
    }

    /// Bulk-save every RAM-held history item to the destination folder (the name pattern or
    /// the original names, per the cycle button). With `clear_after`, the items just saved
    /// (except kept ones) also leave the strip, freeing their RAM.
    pub(super) fn bulk_save_staged(&mut self, clear_after: bool) {
        let targets: Vec<usize> = self.session.iter().enumerate().filter(|(_, it)| is_ram_item(it)).map(|(i, _)| i).collect();
        if targets.is_empty() {
            return self.set_status(nv_text::t("importer.stage_none"));
        }
        let prefs = self.prefs_of();
        let (saved, failed, done) = bulk_save_items(&mut self.session, &targets, &prefs, self.pictures.clone(), self.stage_name_original, utc());
        let metas: Vec<PathBuf> = done.iter().filter_map(|&i| self.session.get(i).and_then(|it| it.saved_path.clone())).collect();
        for p in &metas {
            self.apply_meta(p);
        }
        let mut status = nv_text::tf("importer.stage_saved", &[&saved, &failed]);
        if clear_after {
            let to_clear: Vec<usize> = done.into_iter().filter(|&i| !self.session[i].kept).collect();
            let cleared = to_clear.len();
            self.remove_session_items(&to_clear);
            if cleared > 0 {
                status = format!("{} · {}", status, nv_text::tf("importer.stage_cleared", &[&cleared]));
            }
        }
        self.set_status(&status);
        invalidate(self.hwnd);
    }

    /// Clear the strip without saving: every RAM-held history item except the kept ones.
    pub(super) fn clear_staged(&mut self) {
        let targets: Vec<usize> = self.session.iter().enumerate().filter(|(_, it)| is_ram_item(it) && !it.kept).map(|(i, _)| i).collect();
        if targets.is_empty() {
            return self.set_status(nv_text::t("importer.stage_none"));
        }
        let msg = nv_text::tf("importer.stage_confirm_clear", &[&targets.len()]);
        if !nv_win::shell::confirm(self.hwnd, &msg) {
            return;
        }
        let n = targets.len();
        self.remove_session_items(&targets);
        self.set_status(&nv_text::tf("importer.stage_cleared", &[&n]));
    }
}
