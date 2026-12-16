//! Duplicate cleanup in the Similar pictures view: group the near-duplicates, keep the best of a
//! group and delete the rest as one undoable batch. The grouping itself is `nv_core::simhash`;
//! this file has the keep-best rule, the preview window and what the buttons do.

use crate::app::App;
use crate::draw::{fmt_bytes, fmt_date};
use nv_core::xmp::Meta;
use nv_win::ui::{Form, ID_CANCEL, ID_OK, SELECTION_CHANGED};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// How the keeper of a group is chosen. Every rule ends with the same tie-breaks (the other
/// criteria, then the name) so the choice is the same every time.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Rule {
    /// Resolution, rating, file size, newest: the default the plan asks for.
    Balanced,
    Rating,
    Size,
    Newest,
    Oldest,
    /// The row picked in the list.
    Manual,
}

impl Rule {
    pub const ALL: [Rule; 6] = [Rule::Balanced, Rule::Rating, Rule::Size, Rule::Newest, Rule::Oldest, Rule::Manual];

    pub fn label(self) -> &'static str {
        match self {
            Rule::Balanced => "Resolution, rating, size, date (recommended)",
            Rule::Rating => "Highest rating first",
            Rule::Size => "Largest file first",
            Rule::Newest => "Newest first",
            Rule::Oldest => "Oldest first",
            Rule::Manual => "Manual: pick a row in the list",
        }
    }
}

/// One row of the cleanup: a tile of the similar view and every file it stands for (a grouped
/// RAW + JPG pair is one row, and deleting it deletes both).
#[derive(Clone, Debug)]
pub struct Unit {
    /// The file shown for it (the JPG of a pair).
    pub front: PathBuf,
    /// Everything a delete takes: front first, then the RAW companions.
    pub files: Vec<PathBuf>,
    /// The file names joined with " + ".
    pub name: String,
    pub width: u32,
    pub height: u32,
    /// Stars, or -1 for a rejected picture.
    pub rating: i32,
    pub size: u64,
    /// Seconds since the epoch (the newest file of the row).
    pub modified: i64,
    /// RAW + JPG shown together (grouped, or merged here because both are in the group).
    pub paired: bool,
}

impl Unit {
    pub fn pixels(&self) -> u64 {
        self.width as u64 * self.height as u64
    }
}

fn numbers(u: &Unit, rule: Rule) -> (i64, i64, i64, i64) {
    let px = u.pixels().min(i64::MAX as u64) as i64;
    let rating = u.rating as i64;
    let size = u.size.min(i64::MAX as u64) as i64;
    match rule {
        Rule::Balanced | Rule::Manual => (px, rating, size, u.modified),
        Rule::Rating => (rating, px, size, u.modified),
        Rule::Size => (size, px, rating, u.modified),
        Rule::Newest => (u.modified, px, rating, size),
        Rule::Oldest => (-u.modified, px, rating, size),
    }
}

/// The row a rule keeps: the largest key, and the smaller name on a tie.
pub fn best(units: &[Unit], rule: Rule) -> Option<usize> {
    if units.is_empty() {
        return None;
    }
    if rule == Rule::Manual {
        return Some(0);
    }
    (0..units.len()).max_by(|&a, &b| {
        let (x, y) = (&units[a], &units[b]);
        numbers(x, rule).cmp(&numbers(y, rule)).then_with(|| y.name.cmp(&x.name))
    })
}

/// "6000×4000" or "?×?" when the header could not be read (a RAW without a JPG here).
fn resolution(u: &Unit) -> String {
    if u.width == 0 || u.height == 0 {
        "?×?".into()
    } else {
        format!("{}×{}", u.width, u.height)
    }
}

fn rating_text(r: i32) -> String {
    if r < 0 {
        "✕".into()
    } else if r == 0 {
        "-".into()
    } else {
        "★".repeat(r as usize)
    }
}

fn short_name(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let kept: String = s.chars().take(max.saturating_sub(1)).collect();
    format!("{kept}…")
}

fn row(u: &Unit, keeper: bool) -> String {
    let date = fmt_date(u.modified);
    format!(
        "{}  {}  ·  {}  ·  {}  ·  {}  ·  {}",
        if keeper { nv_text::tr("KEEP").into_owned() } else { format!("{} ", nv_text::tr("del")) },
        short_name(&u.name, 34),
        resolution(u),
        rating_text(u.rating),
        fmt_bytes(u.size),
        &date[..10.min(date.len())]
    )
}

fn summary(units: &[Unit], keeper: usize, reject: bool) -> String {
    let victims = units.len().saturating_sub(1);
    let bytes: u64 = units.iter().enumerate().filter(|(i, _)| *i != keeper).map(|(_, u)| u.size).sum();
    let files: usize = units.iter().enumerate().filter(|(i, _)| *i != keeper).map(|(_, u)| u.files.len()).sum();
    let what = if reject { nv_text::tr("marking rejected").into_owned() } else { nv_text::tr("deleting").into_owned() };
    let files_text = if files == 1 { nv_text::t("dupes.files_one").to_string() } else { nv_text::tf("dupes.files_many", &[&files]) };
    if victims == 1 {
        nv_text::tf("dupes.summary_one", &[&units[keeper].name, &what, &files_text, &fmt_bytes(bytes)])
    } else {
        nv_text::tf("dupes.summary_many", &[&units[keeper].name, &what, &files_text, &fmt_bytes(bytes), &victims])
    }
}

fn thumb_of(path: &Path) -> Option<(u32, u32, Vec<u8>)> {
    let img = nv_core::thumbs::make_thumb(path).ok()?;
    Some((img.width, img.height, img.rgba))
}

/// Build the rows of a similar group from a listing. A grouped RAW + JPG is one row (its RAW is not
/// a tile of its own); with pairs shown separately, a RAW and its JPG in the same group are still put
/// together so a cleanup can never split a pair. Also returns what has to be left alone.
fn units_of_group(l: &crate::model::Listing, group: &[u64]) -> (Vec<Unit>, Vec<String>) {
    let by_id: HashMap<u64, &crate::model::Entry> = l.all.iter().map(|e| (e.id, e)).collect();
    let in_group: HashSet<u64> = group.iter().copied().collect();
    // A RAW hidden behind a JPG (pairs grouped): its front's row brings it along.
    let mut front_of_raw: HashMap<u64, u64> = HashMap::new();
    for (front, raws) in &l.pair_raws {
        for &r in raws {
            front_of_raw.insert(l.all[r].id, l.all[*front].id);
        }
    }
    let mut notes = Vec::new();
    let mut live: Vec<u64> = Vec::new();
    for &id in group {
        match front_of_raw.get(&id) {
            Some(front) if !in_group.contains(front) => {
                let raw = by_id.get(&id).map(|e| e.name.clone()).unwrap_or_default();
                let front = by_id.get(front).map(|e| e.name.clone()).unwrap_or_default();
                notes.push(format!("{raw} is the RAW of {front} (not in this group): left alone"));
            }
            // Its front is in the group and stands for both.
            Some(_) => {}
            None => live.push(id),
        }
    }
    let mut used: HashSet<u64> = HashSet::new();
    let mut units = Vec::new();
    for &id in &live {
        if !used.insert(id) {
            continue;
        }
        let Some(e) = by_id.get(&id) else { continue };
        let mut files = vec![e.path.clone()];
        let mut names = vec![e.name.clone()];
        let mut paired = false;
        for r in l.pair_files(id) {
            names.push(r.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
            files.push(r);
            paired = true;
        }
        if !l.pairs {
            // The JPG and RAW of one shot as two tiles: one row, kept or deleted together.
            for &other in &live {
                if other == id || used.contains(&other) {
                    continue;
                }
                let Some(o) = by_id.get(&other) else { continue };
                let same_stem = e.path.file_stem().map(|s| s.to_string_lossy().to_lowercase()) == o.path.file_stem().map(|s| s.to_string_lossy().to_lowercase());
                let a_pair = (nv_codecs::is_raw_ext(&e.ext) && nv_core::rawpair::is_front_ext(&o.ext)) || (nv_codecs::is_raw_ext(&o.ext) && nv_core::rawpair::is_front_ext(&e.ext));
                if same_stem && a_pair {
                    used.insert(other);
                    names.push(o.name.clone());
                    files.push(o.path.clone());
                    paired = true;
                }
            }
        }
        let (mut width, mut height, mut rating, mut size, mut modified) = (0u32, 0u32, i32::MIN, 0u64, 0i64);
        for f in &files {
            if let Some((w, h)) = nv_codecs::peek_size(f) {
                if w as u64 * h as u64 > width as u64 * height as u64 {
                    (width, height) = (w, h);
                }
            }
            if let Ok(m) = std::fs::metadata(f) {
                size += m.len();
                if let Ok(t) = m.modified() {
                    modified = modified.max(t.duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0));
                }
            }
            // The sidecar of each file; a grouped pair may have a rating on its RAW too.
            let meta = l.ratings.get(&crate::model::path_id(f)).copied().unwrap_or_else(|| nv_core::xmp::read(f));
            let r = if meta.rejected { -1 } else { meta.stars as i32 };
            rating = rating.max(r);
        }
        if rating == i32::MIN {
            rating = 0;
        }
        units.push(Unit { front: e.path.clone(), files, name: names.join(" + "), width, height, rating, size, modified, paired });
    }
    (units, notes)
}

impl App {
    /// The id the "Keep the best..." command works from: the focused tile, else the first selected one.
    fn keep_focus(&self) -> Option<u64> {
        self.sel
            .cursor
            .and_then(|c| self.listing.get(c))
            .map(|e| e.id)
            .or_else(|| self.listing.iter().find(|e| self.sel.ids.contains(&e.id)).map(|e| e.id))
    }

    /// The preview of a group with the keeper highlighted: change the rule, pick another row, then
    /// delete the rest (Recycle Bin, one Ctrl+Z) or mark them rejected.
    pub fn keep_best_dialog(&mut self) {
        if !self.listing.sim_filter.on() {
            self.toast("Turn on Similar pictures first (View > Similar pictures)");
            return;
        }
        if self.hashing() {
            self.toast("Wait until the scan of this folder is done");
            return;
        }
        let Some(focus) = self.keep_focus() else {
            self.toast("Focus a picture first");
            return;
        };
        let group = self.listing.duplicate_groups_now().into_iter().find(|g| g.contains(&focus));
        let Some(group) = group else {
            self.toast("This picture has no near-duplicate in the folder");
            return;
        };
        let (units, notes) = units_of_group(&self.listing, &group);
        if units.len() < 2 {
            self.toast("This group has nothing to clean up");
            return;
        }
        let Ok(form) = Form::new("Keep the best of a similar group", 730, 566) else { return };
        let files: usize = units.iter().map(|u| u.files.len()).sum();
        form.label(14, 12, 700, 18, &nv_text::tf("dupes.group_size", &[&units.len(), &files]));
        form.label(14, 38, 44, 18, "Keep");
        let rules: Vec<&str> = Rule::ALL.iter().map(|r| r.label()).collect();
        form.combo(10, 60, 34, 656, 260, &rules, 0);
        form.list(11, 14, 62, 470, 348);
        form.picture_view(12, 494, 62, 212, 212);
        form.label_id(13, 494, 280, 212, 130, "");
        form.label_id(14, 14, 418, 692, 38, "");
        if !notes.is_empty() {
            form.label(14, 452, 692, 18, &notes.join("  ·  "));
        }
        form.check(15, 14, 472, 692, 20, "Mark the others rejected (XMP -1) instead of deleting them", false);
        form.label(14, 496, 692, 18, "Delete moves them to the Recycle Bin: Ctrl+Z brings the whole batch back.");
        form.button(ID_OK, 500, 522, 120, 28, "Delete the others", true);
        form.button(ID_CANCEL, 626, 522, 90, 28, "Cancel", false);

        let mut keeper = best(&units, Rule::Balanced).unwrap_or(0);
        let mut rule = Rule::Balanced;
        let mut reject = false;
        let refresh = |f: &Form, keeper: usize, rule: Rule, reject: bool| {
            let rows: Vec<String> = units.iter().enumerate().map(|(i, u)| row(u, i == keeper)).collect();
            f.list_set(11, &rows, Some(keeper));
            f.set_text(14, &summary(&units, keeper, reject));
            f.set_text(13, &format!("{}  ·  {}\n{}", units[keeper].name, resolution(&units[keeper]), if units[keeper].paired { nv_text::tr("RAW + JPG: kept or deleted together").into_owned() } else { String::new() }));
            f.combo_set(10, Rule::ALL.iter().position(|r| *r == rule).unwrap_or(0));
            if let Some(hwnd) = f.control(12) {
                match thumb_of(&units[keeper].front) {
                    Some((w, h, rgba)) => nv_win::picview::show_overview(hwnd, nv_win::picview::Bitmap::from_rgba(w, h, &rgba), [0.0, 0.0, 1.0, 1.0]),
                    None => nv_win::picview::show_words(hwnd, "No preview"),
                }
            }
        };
        refresh(&form, keeper, rule, reject);
        let mut answer: Option<(usize, bool)> = None;
        form.run(&mut |f: &Form, id: u16| {
            if id == (10 | SELECTION_CHANGED) {
                let picked = Rule::ALL.get(f.combo_index(10)).copied().unwrap_or(Rule::Balanced);
                if picked != Rule::Manual {
                    rule = picked;
                    keeper = best(&units, rule).unwrap_or(0);
                    refresh(f, keeper, rule, reject);
                }
                false
            } else if id == (11 | SELECTION_CHANGED) {
                if let Some(i) = f.list_index(11) {
                    if i != keeper {
                        keeper = i;
                        rule = Rule::Manual;
                        refresh(f, keeper, rule, reject);
                    }
                }
                false
            } else if id == 15 {
                reject = f.is_checked(15);
                f.set_text(14, &summary(&units, keeper, reject));
                f.set_text(ID_OK, if reject { "Mark rejected" } else { "Delete the others" });
                false
            } else if id == ID_OK {
                reject = f.is_checked(15);
                answer = Some((keeper, reject));
                true
            } else {
                id == ID_CANCEL
            }
        });
        let Some((keeper, reject)) = answer else { return };
        let victims: Vec<PathBuf> = units.iter().enumerate().filter(|(i, _)| *i != keeper).flat_map(|(_, u)| u.files.iter().cloned()).collect();
        if victims.is_empty() {
            return;
        }
        if reject {
            self.mark_rejected(victims);
        } else {
            self.delete_paths_now(victims, false);
        }
    }

    /// Write `xmp:Rating` -1 on every file (keeping its label), as one undo step.
    fn mark_rejected(&mut self, files: Vec<PathBuf>) {
        let mut before: Vec<(PathBuf, Meta)> = Vec::new();
        let mut wrote = Vec::new();
        let mut failed = None;
        for p in &files {
            let old = nv_core::xmp::read(p);
            let mut after = old;
            after.rejected = true;
            after.stars = 0;
            match nv_core::xmp::write(p, &after) {
                Ok(sidecar) => {
                    before.push((p.clone(), old));
                    wrote.push(sidecar);
                    if let Some(e) = self.listing.all.iter().find(|e| &e.path == p) {
                        self.listing.ratings.insert(e.id, after);
                    }
                }
                Err(e) => failed = Some(e),
            }
        }
        for p in wrote {
            self.note_self_write(&p);
        }
        self.push_undo(crate::undo::Step::Rated(before));
        match failed {
            Some(e) => self.toast(nv_text::tf("toast.rating_not_saved", &[&e])),
            None => {
                self.toast(if files.len() == 1 { nv_text::tf("dupes.marked_one", &[]) } else { nv_text::tf("dupes.marked_many", &[&files.len()]) });
            }
        }
        if self.listing.rating_filter != nv_core::xmp::Filter::All {
            self.rearrange_keeping_focus();
        }
        nv_win::invalidate(self.hwnd);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Kind, Listing, Order, Show};

    fn unit(name: &str, w: u32, h: u32, rating: i32, size: u64, modified: i64) -> Unit {
        Unit { front: PathBuf::from(name), files: vec![PathBuf::from(name)], name: name.into(), width: w, height: h, rating, size, modified, paired: false }
    }

    fn entry(name: &str) -> crate::model::Entry {
        let path = PathBuf::from(format!("C:\\t\\{name}"));
        let ext = Path::new(name).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        let kind = if nv_codecs::is_raw_ext(&ext) { Kind::Raw } else { Kind::Picture };
        let id = crate::model::path_id(&path);
        crate::model::Entry { id, path, name: name.into(), ext, kind, size: 1, modified: 1 }
    }

    #[test]
    fn a_grouped_raw_is_one_row_with_its_jpg() {
        let (raw, jpg, other) = (entry("IMG_1.CR2"), entry("IMG_1.JPG"), entry("IMG_2.JPG"));
        let mut l = Listing::new(Show::Media, Order::default());
        l.all = vec![raw.clone(), jpg.clone(), other.clone()];
        l.pairs = true;
        l.pair_raws.insert(1, vec![0]); // the JPG at index 1 stands for the RAW at 0
        let (units, notes) = units_of_group(&l, &[jpg.id, raw.id, other.id]);
        assert_eq!(units.len(), 2, "the pair is one row");
        let u = units.iter().find(|u| u.front == jpg.path).unwrap();
        assert_eq!(u.files, vec![jpg.path.clone(), raw.path.clone()], "deleting the row takes both files");
        assert!(u.paired);
        assert!(notes.is_empty());
    }

    #[test]
    fn a_raw_behind_a_jpg_outside_the_group_is_left_alone() {
        let (raw, jpg) = (entry("IMG_1.CR2"), entry("IMG_1.JPG"));
        let mut l = Listing::new(Show::Media, Order::default());
        l.all = vec![raw.clone(), jpg.clone()];
        l.pairs = true;
        l.pair_raws.insert(1, vec![0]);
        let (units, notes) = units_of_group(&l, &[raw.id]);
        assert!(units.is_empty(), "the RAW is never a row of its own while its JPG stands for it");
        assert_eq!(notes.len(), 1);
        assert!(notes[0].contains("IMG_1.JPG"), "{}", notes[0]);
    }

    #[test]
    fn ungrouped_pairs_in_one_group_are_still_put_together() {
        let (raw, jpg) = (entry("IMG_1.CR2"), entry("IMG_1.JPG"));
        let mut l = Listing::new(Show::Media, Order::default());
        l.all = vec![raw.clone(), jpg.clone()];
        l.pairs = false;
        let (units, _) = units_of_group(&l, &[jpg.id, raw.id]);
        assert_eq!(units.len(), 1, "one row for the two halves of the pair");
        assert_eq!(units[0].files.len(), 2);
        assert!(units[0].paired);
        // A RAW and a JPG of different shots are two rows.
        let other = entry("IMG_2.CR2");
        l.all.push(other.clone());
        let (units, _) = units_of_group(&l, &[jpg.id, other.id]);
        assert_eq!(units.len(), 2);
    }

    #[test]
    fn the_default_rule_takes_the_highest_resolution() {
        let units = [unit("a.jpg", 1000, 1000, 5, 9, 9), unit("b.jpg", 2000, 1000, 0, 1, 1)];
        assert_eq!(best(&units, Rule::Balanced), Some(1));
    }

    #[test]
    fn each_rule_leads_with_its_own_criterion() {
        let units = [unit("a.jpg", 4000, 3000, 1, 500, 10), unit("b.jpg", 1000, 1000, 5, 900, 20), unit("c.jpg", 2000, 2000, 3, 100, 30)];
        assert_eq!(best(&units, Rule::Balanced), Some(0), "12 MP wins on resolution");
        assert_eq!(best(&units, Rule::Rating), Some(1));
        assert_eq!(best(&units, Rule::Size), Some(1));
        assert_eq!(best(&units, Rule::Newest), Some(2));
        assert_eq!(best(&units, Rule::Oldest), Some(0));
    }

    #[test]
    fn a_tie_keeps_the_same_one_every_time() {
        let units = [unit("z.jpg", 10, 10, 0, 1, 1), unit("a.jpg", 10, 10, 0, 1, 1)];
        assert_eq!(best(&units, Rule::Balanced), Some(1), "the smaller name");
        assert_eq!(best(&units, Rule::Balanced), Some(1));
        assert_eq!(best(&[], Rule::Balanced), None);
    }

    #[test]
    fn a_rejected_picture_rates_below_an_unrated_one() {
        let units = [unit("a.jpg", 10, 10, -1, 1, 1), unit("b.jpg", 10, 10, 0, 1, 1)];
        assert_eq!(best(&units, Rule::Rating), Some(1));
    }

    #[test]
    fn the_row_text_marks_the_keeper() {
        let u = unit("a.jpg", 6000, 4000, 3, 1024 * 1024, 1_700_000_000);
        assert!(row(&u, true).starts_with("KEEP  a.jpg"));
        assert!(row(&u, false).starts_with("del   a.jpg"));
        assert!(row(&u, true).contains("6000×4000") && row(&u, true).contains("★★★"));
        let cut = short_name(&"x".repeat(50), 10);
        assert_eq!(cut.chars().count(), 10);
        assert!(cut.ends_with('…'), "long names are cut with an ellipsis");
        assert_eq!(short_name("short.jpg", 10), "short.jpg");
    }
}
