//! Star ratings and colour labels in the gallery: read from the XMP sidecars in the background, drawn on the tiles, changed with
//! Shift+0..5 / Shift+6..9 (the viewer uses the same keys), and used to show only what you want to see. The pictures are never
//! touched; see `nv_core::xmp`.

use crate::app::{App, Msg};
use crate::gfx::{line_h, rgb, Text};
use crate::model::{Kind, SimFilter};
use nv_core::xmp::{self, Filter, Label, Meta, RateChange};
use nv_render::Renderer;
use std::path::PathBuf;

/// How far into a picture the gallery looks for an XMP packet (a whole folder is read, so not far).
const LOOK_BYTES: u64 = 96 * 1024;

impl App {
    /// After a folder was read: look up every picture's rating off the UI thread. Results arrive in chunks (`Msg::Ratings`).
    pub fn start_ratings(&mut self) {
        self.listing.ratings_done = false;
        self.listing.ratings_read.clear();
        let work: Vec<(u64, PathBuf)> = self.listing.all.iter().filter(|e| matches!(e.kind, Kind::Picture | Kind::Raw)).map(|e| (e.id, e.path.clone())).collect();
        if work.is_empty() {
            self.listing.ratings_done = true;
            return;
        }
        self.read_ratings(work);
    }

    /// Read these pictures' ratings off the UI thread; the empty chunk at the end says the pass is over.
    fn read_ratings(&mut self, work: Vec<(u64, PathBuf)>) {
        let (tx, wake, gen) = (self.tx.clone(), self.wake.clone(), self.scan_gen);
        std::thread::spawn(move || {
            for chunk in work.chunks(200) {
                // Also the pictures without a rating: the name may have had one before it was another picture's.
                let items: Vec<(u64, Meta)> = chunk.iter().map(|(id, p)| (*id, xmp::read_within(p, LOOK_BYTES))).collect();
                if tx.send(Msg::Ratings { gen, items }).is_err() {
                    return;
                }
                wake();
            }
            // The end marker: an empty chunk (a picture that cannot be read never leaves the pass unfinished).
            let _ = tx.send(Msg::Ratings { gen, items: Vec::new() });
            wake();
        });
    }

    /// The view grew after the ratings pass ended (a filter cleared, a word removed): read the rated kinds it has
    /// never read, so a rating / label criteria does not drop them as "unknown" for ever.
    pub fn queue_new_ratings(&mut self) {
        if !self.listing.ratings_done || self.loading.is_some() {
            return;
        }
        if !self.listing.criteria.as_ref().is_some_and(|c| c.needs_meta()) {
            return;
        }
        let todo: Vec<(u64, PathBuf)> = self
            .listing
            .view
            .iter()
            .filter_map(|&k| {
                let e = &self.listing.all[k];
                (matches!(e.kind, Kind::Picture | Kind::Raw) && !self.listing.ratings_read.contains(&e.id)).then(|| (e.id, e.path.clone()))
            })
            .collect();
        if todo.is_empty() {
            return;
        }
        self.listing.ratings_done = false;
        self.read_ratings(todo);
    }

    /// A chunk of ratings arrived for the folder that is showing.
    pub fn on_ratings(&mut self, gen: u64, items: Vec<(u64, Meta)>) {
        if gen != self.scan_gen {
            return;
        }
        if items.is_empty() {
            // The pass is over: a criteria on stars or a label knows every answer now.
            self.listing.ratings_done = true;
            if self.listing.criteria.as_ref().is_some_and(|c| c.needs_meta()) {
                self.rearrange_keeping_focus();
            }
            self.queue_new_ratings(); // the view may have grown while it ran
            return;
        }
        let mut changed = false;
        for (id, meta) in items {
            self.listing.ratings_read.insert(id);
            changed |= if meta.is_empty() { self.listing.ratings.remove(&id).is_some() } else { self.listing.ratings.insert(id, meta) != Some(meta) };
        }
        if !changed {
            return;
        }
        // The stars are a sortable column too: a list sorted by them (or filtered by a criteria) follows as they arrive.
        if self.listing.rating_filter != Filter::All || self.listing.fact_sort == Some(crate::columns::Col::Rating) || self.listing.criteria.as_ref().is_some_and(|c| c.needs_meta()) {
            self.rearrange_keeping_focus();
        } else {
            nv_win::invalidate(self.hwnd);
        }
    }

    /// After a folder was read, and only when the duplicate finder is on: hash every picture off the UI thread. A 500-picture
    /// folder costs one `make_thumb` per file (a cache hit after the first time), so it is the same order of work as the ratings
    /// pass. Results arrive in chunks (`Msg::Hashes`). The finder is lazy: a folder read with the filter off starts nothing.
    pub fn start_hashes(&mut self) {
        if !self.listing.sim_filter.on() || self.loading.is_some() || self.hash_gen == self.scan_gen {
            return;
        }
        let work: Vec<(u64, PathBuf)> = self.listing.all.iter().filter(|e| matches!(e.kind, Kind::Picture | Kind::Raw)).map(|e| (e.id, e.path.clone())).collect();
        self.hash_gen = self.scan_gen;
        self.hash_done = work.is_empty();
        if work.is_empty() {
            return;
        }
        let (tx, wake, gen) = (self.tx.clone(), self.wake.clone(), self.scan_gen);
        std::thread::spawn(move || {
            for chunk in work.chunks(200) {
                let items: Vec<(u64, u64)> = chunk.iter().filter_map(|(id, p)| nv_core::thumbs::make_thumb(p).ok().map(|img| (*id, nv_core::simhash::dhash(&img)))).collect();
                if items.is_empty() {
                    continue;
                }
                if tx.send(Msg::Hashes { gen, items }).is_err() {
                    return;
                }
                wake();
            }
            // An empty `Msg::Hashes` is the end marker, so a picture that could not be read never leaves the UI "scanning".
            let _ = tx.send(Msg::Hashes { gen, items: Vec::new() });
            wake();
        });
    }

    /// A chunk of perceptual hashes arrived for the folder that is showing; an empty chunk means the scan is over.
    pub fn on_hashes(&mut self, gen: u64, items: Vec<(u64, u64)>) {
        if gen != self.scan_gen {
            return;
        }
        if items.is_empty() {
            self.hash_done = true;
            if self.listing.sim_filter.on() {
                self.rearrange_keeping_focus();
                self.toast_similar_found();
            }
            return;
        }
        let mut changed = false;
        for (id, hash) in items {
            changed |= self.listing.add_hash(id, hash);
        }
        if !changed {
            return;
        }
        if self.listing.sim_filter.on() {
            self.rearrange_keeping_focus();
        } else {
            nv_win::invalidate(self.hwnd);
        }
    }

    /// Is a hash scan for the current folder still running (or waiting for the folder read to finish)?
    pub fn hashing(&self) -> bool {
        if !self.listing.sim_filter.on() {
            return false;
        }
        if self.loading.is_some() || self.hash_gen != self.scan_gen {
            return true;
        }
        !self.hash_done
    }

    /// "23 pictures in 9 similar groups" (or the exact wording for one).
    fn toast_similar_found(&mut self) {
        let (groups, files) = self.listing.similar_summary();
        self.toast(nv_text::tf("toast.similar_summary", &[&files, &groups]));
    }

    /// Show only the exact duplicates / similar pictures (View > Similar pictures, and the toolbar's Show dropdown). Like
    /// shuffle this is a view state for this run: it is never written to the settings file.
    pub fn set_sim_filter(&mut self, f: SimFilter) {
        self.listing.sim_filter = f;
        if f.on() {
            self.start_hashes();
        }
        self.rearrange_keeping_focus();
        if !f.on() {
            self.toast(nv_text::t("Showing every picture").to_string());
        } else if self.hashing() {
            self.toast(nv_text::t("Scanning for similar pictures…").to_string());
        } else {
            self.toast_similar_found();
        }
    }

    /// Rate or label the selected pictures (the focused one when nothing is selected). A grouped RAW + JPG tile gets it on both
    /// files. With several pictures selected they all take over what the focused one becomes.
    pub fn rate_selected(&mut self, change: RateChange) {
        let picked: Vec<(u64, PathBuf)> = self.sel.entries(&self.listing).into_iter().filter(|e| matches!(e.kind, Kind::Picture | Kind::Raw)).map(|e| (e.id, e.path.clone())).collect();
        let Some(first) = self.sel.cursor.and_then(|c| self.listing.get(c)).filter(|e| matches!(e.kind, Kind::Picture | Kind::Raw)).map(|e| e.id).or(picked.first().map(|p| p.0)) else {
            self.toast(nv_text::t("Nothing to rate here"));
            return;
        };
        let base = self.listing.ratings.get(&first).copied().unwrap_or_else(|| picked.iter().find(|p| p.0 == first).map(|p| xmp::read(&p.1)).unwrap_or_default());
        let new = base.changed(change);
        let mut failed = None;
        let mut done = 0;
        let mut wrote = Vec::new();
        for (id, path) in &picked {
            let now = self.listing.ratings.get(id).copied().unwrap_or_else(|| xmp::read(path));
            let after = now.follow(new, change);
            let mut files = vec![path.clone()];
            files.extend(self.listing.pair_files(*id));
            let mut shown_saved = false;
            for f in files {
                match xmp::write(&f, &after) {
                    Ok(sidecar) => {
                        shown_saved |= f == *path;
                        wrote.push(sidecar);
                    }
                    Err(e) => failed = Some(e),
                }
            }
            // A tile shows the new rating only when it was saved.
            if !shown_saved {
                continue;
            }
            if after.is_empty() {
                self.listing.ratings.remove(id);
            } else {
                self.listing.ratings.insert(*id, after);
            }
            done += 1;
        }
        // The watcher will report these sidecars too; that is our own write, not a change to read the folder for.
        for p in wrote {
            self.note_self_write(&p);
        }
        if self.listing.rating_filter != Filter::All || self.listing.fact_sort == Some(crate::columns::Col::Rating) {
            self.rearrange_keeping_focus();
        }
        match failed {
            Some(e) => self.toast(nv_text::tf("gallery.rating_not_saved", &[&e])),
            None if done == 1 => self.toast(nv_text::tf("gallery.rated_one", &[&picked[0].1.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), &nv_text::tr(&new.describe())])),
            None => self.toast(nv_text::tf("gallery.rated_many", &[&done, &nv_text::tr(&new.describe())])),
        }
        nv_win::invalidate(self.hwnd);
    }

    /// Run a plug-in's command on the selected files (the ones it applies to).
    pub fn run_plugin(&mut self, pi: usize, ci: usize) {
        let loaded = nv_core::plugins::current();
        let files: Vec<PathBuf> = self.sel.entries(&self.listing).into_iter().filter(|e| !e.is_dir()).map(|e| e.path.clone()).collect();
        let Some((p, c)) = loaded.plugins.get(pi).and_then(|p| p.commands.get(ci).map(|c| (p, c))) else { return };
        match nv_core::plugins::run_command(p, c, &files) {
            Ok(n) => self.toast(format!("{}: {}{}", p.name, c.name, if n > 1 { format!(" ({n} started)") } else { String::new() })),
            Err(e) => self.toast(e),
        }
    }

    /// Show only the pictures that pass `f` (View > Rating).
    pub fn set_rating_filter(&mut self, f: Filter) {
        self.listing.rating_filter = f;
        self.rearrange_keeping_focus();
        self.toast(if f == Filter::All { nv_text::t("Showing every rating").to_string() } else { nv_text::tf("gallery.showing_rating", &[&nv_text::tr(&f.label())]) });
    }

    /// The rating keys: Shift+0..5 stars, Shift+6..9 and Shift+` colour labels, Ctrl+Shift+X reject, Ctrl+Shift+` no label.
    /// True if the key was one of them.
    pub fn rating_key(&mut self, vk: u32, ctrl: bool, shift: bool, alt: bool) -> bool {
        if alt || !shift {
            return false;
        }
        let change = match vk {
            0x30..=0x35 if !ctrl => RateChange::Stars((vk - 0x30) as u8),
            0x36 if !ctrl => RateChange::Label(Some(Label::Red)),
            0x37 if !ctrl => RateChange::Label(Some(Label::Yellow)),
            0x38 if !ctrl => RateChange::Label(Some(Label::Green)),
            0x39 if !ctrl => RateChange::Label(Some(Label::Blue)),
            0xC0 if !ctrl => RateChange::Label(Some(Label::Purple)),
            0xC0 => RateChange::Label(None),
            0x58 if ctrl => RateChange::ToggleReject,
            _ => return false,
        };
        self.rate_selected(change);
        true
    }
}

/// Stars in the lower left of a thumbnail and the colour label as a dot at the upper left; a rejected picture is dimmed by a cross.
pub fn draw_badge(r: &mut Renderer, text: &mut Text, b: [f32; 4], m: Meta, d: f32) {
    let big = (b[2] - b[0]) >= 70.0 * d;
    if let Some(l) = m.label {
        let s = (if big { 12.0 } else { 8.0 }) * d;
        let (x, y) = (b[0] + 6.0 * d, b[1] + 6.0 * d);
        let _ = r.fill_rect([x - 1.0, y - 1.0, x + s + 1.0, y + s + 1.0], rgb(0x000000, 0.6));
        let _ = r.fill_rect([x, y, x + s, y + s], rgb(l.rgb(), 1.0));
    }
    let s = m.stars_text();
    if s.is_empty() {
        return;
    }
    let font = (if big { 13.0 } else { 9.0 } * d) as i32;
    let w = text.width(&s, font) as f32 + 8.0 * d;
    let h = line_h(font) + 2.0 * d;
    let (x, y) = (b[0] + 4.0 * d, b[3] - h - 4.0 * d);
    let _ = r.fill_rect([x, y, x + w, y + h], rgb(0x000000, 0.7));
    text.draw(r, &s, font, x + 4.0 * d, y + d, if m.rejected { rgb(0xE5484D, 1.0) } else { rgb(0xF5C518, 1.0) });
}
