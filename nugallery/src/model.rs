//! The folder as the gallery sees it: entries (folders and files), how they are filtered, searched and ordered, and
//! which of them are selected. No drawing and no window in here.

use crate::columns::Col;
use crate::groups::{compare_keys, key_of, spans, Clock, Group, GroupSpan, Key};
use nv_core::collections::{self, Collection};
use nv_core::criteria::Match;
use nv_core::facts::Facts;
use nv_core::folder::{natural_cmp, shuffle_key, SortKey};
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Folder,
    /// Camera RAW.
    Raw,
    Picture,
    /// PDF, Office, archives with a preview, text: shown by a preview or a card.
    Document,
    Model,
    /// Something we can't show (no thumbnail): listed when "all files" is on.
    Other,
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub id: u64,
    pub path: PathBuf,
    pub name: String,
    /// Lower case, no dot.
    pub ext: String,
    pub kind: Kind,
    pub size: u64,
    /// Seconds since 1970 (UTC).
    pub modified: i64,
}

impl Entry {
    pub fn is_dir(&self) -> bool {
        self.kind == Kind::Folder
    }

    /// Does this entry get a thumbnail made from its contents?
    pub fn has_thumb(&self) -> bool {
        matches!(self.kind, Kind::Raw | Kind::Picture | Kind::Document | Kind::Model)
    }

    /// Gets a thumbnail request: pictures and documents their own, a folder the first picture in it (its "cover").
    pub fn wants_thumb(&self) -> bool {
        self.has_thumb() || self.is_dir()
    }

    /// Can the viewer show it?
    pub fn viewable(&self) -> bool {
        self.has_thumb() && !(self.kind == Kind::Document && !nv_codecs::is_supported_ext(&self.ext))
    }
}

/// A stable number for a path (case-insensitive, like the file system): the key of its thumbnail and its selection.
pub fn path_id(p: &Path) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    p.to_string_lossy().to_lowercase().hash(&mut h);
    h.finish()
}

/// An entry for a path named in a collection. Nothing on disk is read here (opening a collection touches only its own text
/// file): the size and date stay 0 until the details panel reads the focused picture; the tile's thumbnail read will say
/// whether the file is there.
pub fn entry_of_path(path: &Path) -> Entry {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.display().to_string());
    let ext = path.extension().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default();
    let kind = kind_of_ext(&ext);
    Entry { id: path_id(path), path: path.to_path_buf(), name, ext, kind, size: 0, modified: 0 }
}

pub fn kind_of_ext(ext: &str) -> Kind {
    let e = ext.to_ascii_lowercase();
    if nv_codecs::is_raw_ext(&e) {
        Kind::Raw
    } else if matches!(e.as_str(), "pdf" | "ai" | "eps" | "swf" | "fla" | "html" | "htm" | "xhtml" | "mhtml" | "mht") || nv_codecs::fontview::is_ext(&e) || (!nv_codecs::is_supported_ext(&e) && nv_codecs::is_document_ext(&e)) {
        Kind::Document
    } else if nv_codecs::model::EXTS.contains(&e.as_str()) {
        Kind::Model
    } else if nv_codecs::is_supported_ext(&e) {
        Kind::Picture
    } else {
        Kind::Other
    }
}

/// Thumbnails that were made the quick way (from the EXIF picture) and still owe their real version.
fn provisional() -> &'static std::sync::Mutex<HashSet<PathBuf>> {
    static SET: std::sync::OnceLock<std::sync::Mutex<HashSet<PathBuf>>> = std::sync::OnceLock::new();
    SET.get_or_init(|| std::sync::Mutex::new(HashSet::new()))
}

/// Was the thumbnail just delivered for `path` the quick stand-in? (True once.)
pub fn take_provisional(path: &Path) -> bool {
    provisional().lock().unwrap().remove(path)
}

/// The thumbnail work: a picture's own thumbnail, or for a folder the thumbnail of the first picture in it (by name,
/// ordinary pictures before RAW files). `Err` for a folder without pictures.
pub fn thumb_work(path: &Path) -> Result<nv_codecs::Image, String> {
    if !path.is_dir() {
        // A big photo on a slow disk: its own small picture first (a few KB read), the real thumbnail follows (see `refine`).
        if let Some(img) = nv_core::thumbs::quick_thumb(path) {
            provisional().lock().unwrap().insert(path.to_path_buf());
            return Ok(img);
        }
        return nv_core::thumbs::make_thumb(path);
    }
    let rd = std::fs::read_dir(path).map_err(|e| e.to_string())?;
    let mut best: Option<(bool, String, PathBuf)> = None;
    for e in rd.flatten().take(4000) {
        let Ok(t) = e.file_type() else { continue };
        if !t.is_file() {
            continue;
        }
        let name = e.file_name().to_string_lossy().into_owned();
        let ext = Path::new(&name).extension().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default();
        if !nv_codecs::is_supported_ext(&ext) || matches!(kind_of_ext(&ext), Kind::Model | Kind::Document) {
            continue;
        }
        let raw = nv_codecs::is_raw_ext(&ext);
        let better = match &best {
            None => true,
            Some((braw, bname, _)) => (raw, nv_core::folder::natural_cmp(&name, bname)) < (*braw, std::cmp::Ordering::Equal),
        };
        if better {
            best = Some((raw, name, e.path()));
        }
    }
    match best {
        Some((_, _, p)) => nv_core::thumbs::make_thumb(&p),
        None => Err("no picture in this folder".into()),
    }
}

/// Read a folder. `Err` if it can't be opened. Hidden and system files are left out unless `show_hidden`.
pub fn scan(dir: &Path, show_hidden: bool) -> Result<Vec<Entry>, String> {
    use std::os::windows::fs::MetadataExt;
    let rd = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut out = Vec::new();
    for e in rd.flatten() {
        let Ok(meta) = e.metadata() else { continue };
        if !show_hidden && meta.file_attributes() & 0x6 != 0 {
            continue; // hidden or system
        }
        let path = e.path();
        // A file of an archive that is still being unpacked, and the marks the archive cache keeps in its folders.
        if path.extension().is_some_and(|x| x == nv_core::archive_tools::PART_EXT) || matches!(e.file_name().to_str(), Some(".done" | ".want.txt" | ".touch")) {
            continue;
        }
        let is_dir = meta.is_dir() || (meta.file_type().is_symlink() && std::fs::metadata(&path).map(|m| m.is_dir()).unwrap_or(false));
        let name = e.file_name().to_string_lossy().into_owned();
        let ext = if is_dir { String::new() } else { path.extension().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default() };
        let kind = if is_dir { Kind::Folder } else { kind_of_ext(&ext) };
        let modified = meta.modified().map(nv_core::batch::unix_of).unwrap_or(0);
        out.push(Entry { id: path_id(&path), path, name, ext, kind, size: if is_dir { 0 } else { meta.len() }, modified });
    }
    Ok(out)
}

/// The "Show only…" choices.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Show {
    /// Pictures, RAW, documents and 3D models (what the viewer can open). The default.
    #[default]
    Media,
    /// Every file.
    All,
    Pictures,
    Raw,
    Jpeg,
    Png,
    Gif,
    Webp,
    Tiff,
    Documents,
    Models,
}

impl Show {
    pub const ALL_CHOICES: [Show; 11] = [Show::Media, Show::All, Show::Pictures, Show::Raw, Show::Jpeg, Show::Png, Show::Gif, Show::Webp, Show::Tiff, Show::Documents, Show::Models];

    pub fn id(self) -> &'static str {
        match self {
            Show::Media => "media",
            Show::All => "all",
            Show::Pictures => "pictures",
            Show::Raw => "raw",
            Show::Jpeg => "jpeg",
            Show::Png => "png",
            Show::Gif => "gif",
            Show::Webp => "webp",
            Show::Tiff => "tiff",
            Show::Documents => "documents",
            Show::Models => "models",
        }
    }

    pub fn from_id(v: &str) -> Option<Show> {
        Self::ALL_CHOICES.into_iter().find(|s| s.id() == v.trim().to_ascii_lowercase())
    }

    pub fn label(self) -> &'static str {
        match self {
            Show::Media => "Pictures and documents",
            Show::All => "All files",
            Show::Pictures => "Pictures only",
            Show::Raw => "RAW only",
            Show::Jpeg => "JPEG only",
            Show::Png => "PNG only",
            Show::Gif => "GIF only",
            Show::Webp => "WebP only",
            Show::Tiff => "TIFF only",
            Show::Documents => "Documents only",
            Show::Models => "3D models only",
        }
    }

    /// Does a file pass? (Folders are handled by the caller.)
    pub fn accepts(self, e: &Entry) -> bool {
        match self {
            Show::Media => e.kind != Kind::Other,
            Show::All => true,
            Show::Pictures => e.kind == Kind::Picture,
            Show::Raw => e.kind == Kind::Raw,
            Show::Jpeg => matches!(e.ext.as_str(), "jpg" | "jpeg" | "jpe" | "jfif"),
            Show::Png => matches!(e.ext.as_str(), "png" | "apng"),
            Show::Gif => e.ext == "gif",
            Show::Webp => e.ext == "webp",
            Show::Tiff => matches!(e.ext.as_str(), "tif" | "tiff"),
            Show::Documents => e.kind == Kind::Document,
            Show::Models => e.kind == Kind::Model,
        }
    }
}

/// How the list is ordered. Folders always come first.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Order {
    pub key: SortKey,
    pub descending: bool,
    /// A seed: random order that stays the same for the same seed (shared with the viewer through `--shuffle`).
    pub shuffle: Option<u64>,
}

/// What sorting by a details column needs besides the entries: the facts read in the background and the ratings.
/// `col` is `None` while the plain folder key (`Order`) is the sort.
#[derive(Clone, Copy)]
pub struct FactOrder<'a> {
    pub col: Option<Col>,
    pub facts: &'a HashMap<u64, Facts>,
    pub ratings: &'a HashMap<u64, nv_core::xmp::Meta>,
    /// A search's root, so the Folder column sorts the paths it shows (relative under it).
    pub folder_root: Option<&'a Path>,
}

impl<'a> FactOrder<'a> {
    pub fn none(facts: &'a HashMap<u64, Facts>, ratings: &'a HashMap<u64, nv_core::xmp::Meta>) -> Self {
        FactOrder { col: None, facts, ratings, folder_root: None }
    }
}

fn compare(a: &Entry, b: &Entry, o: Order, f: FactOrder) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    match (a.is_dir(), b.is_dir()) {
        (true, false) => return Ordering::Less,
        (false, true) => return Ordering::Greater,
        _ => {}
    }
    let by_name = || natural_cmp(&a.name, &b.name).then_with(|| a.name.cmp(&b.name));
    if let (Some(seed), false) = (o.shuffle, a.is_dir()) {
        return shuffle_key(&a.path, seed).cmp(&shuffle_key(&b.path, seed)).then_with(by_name);
    }
    if let Some(col) = f.col {
        // A fact column sorts itself (unknown values always last, in both directions); the name breaks its ties.
        return compare_column(a, b, col, f, o.descending).then_with(by_name);
    }
    let key = match o.key {
        SortKey::Name => by_name(),
        SortKey::Modified => a.modified.cmp(&b.modified).then_with(by_name),
        SortKey::Size => a.size.cmp(&b.size).then_with(by_name),
        SortKey::Type => a.ext.cmp(&b.ext).then_with(by_name),
    };
    if o.descending { key.reverse() } else { key }
}

/// The Folder column with a root: a folder under `root` is shown relative to it (the root itself as "."), anything
/// else (or no root) with its full path.
pub fn folder_text_under(e: &Entry, root: Option<&Path>) -> String {
    let Some(parent) = e.path.parent() else { return String::new() };
    match root {
        Some(r) => match parent.strip_prefix(r) {
            Ok(rest) if rest.as_os_str().is_empty() => ".".to_string(),
            Ok(rest) => rest.display().to_string(),
            Err(_) => parent.display().to_string(),
        },
        None => parent.display().to_string(),
    }
}

/// An entry as the criteria test it (name, extension, folder or file, size, date).
pub fn item_of(e: &Entry) -> nv_core::criteria::Item {
    nv_core::criteria::Item { name: e.name.clone(), ext: e.ext.clone(), is_dir: e.is_dir(), size: e.size, modified: (e.modified > 0).then_some(e.modified) }
}

/// Does an entry whose criteria answer is `answer` stay in the list?
///
/// Yes keeps it, No drops it. Unknown keeps it only while what it needs has really not been read yet:
/// - facts: the criteria asks them, this kind of file is one whose facts get read (a folder has none), and none
///   was read for it yet;
/// - a rating or label: the ratings pass of the listing is still running.
///
/// Everything else that is Unknown goes: a broken video or a text file whose facts were read and hold no width, an
/// online-only file (read as empty), a folder.
pub fn criteria_keeps(answer: Match, e: &Entry, c: &nv_core::criteria::Criteria, facts: Option<&Facts>, ratings_done: bool) -> bool {
    match answer {
        Match::Yes => true,
        Match::No => false,
        Match::Unknown => {
            let waiting_facts = c.needs_facts() && crate::app::App::reads_facts(e.kind) && facts.is_none();
            let waiting_rating = c.needs_meta() && !ratings_done;
            waiting_facts || waiting_rating
        }
    }
}

/// Compare two values that may be unknown (None): an unknown value comes last in both directions, never a guess.
fn opt_cmp<T: PartialOrd>(a: Option<T>, b: Option<T>, desc: bool) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    match (a, b) {
        (Some(x), Some(y)) => {
            let o = x.partial_cmp(&y).unwrap_or(Ordering::Equal);
            if desc { o.reverse() } else { o }
        }
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

fn opt_text(a: Option<&str>, b: Option<&str>, desc: bool) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    match (a, b) {
        (Some(x), Some(y)) => {
            let o = natural_cmp(x, y);
            if desc { o.reverse() } else { o }
        }
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

fn compare_column(a: &Entry, b: &Entry, col: Col, f: FactOrder, desc: bool) -> std::cmp::Ordering {
    let fa = f.facts.get(&a.id);
    let fb = f.facts.get(&b.id);
    let dims = |x: Option<&Facts>| x.and_then(|x| match (x.width, x.height) { (Some(w), Some(h)) => Some((w as u64 * h as u64, w)), _ => None });
    match col {
        Col::Folder => opt_text(Some(&folder_text_under(a, f.folder_root)), Some(&folder_text_under(b, f.folder_root)), desc),
        Col::Dimensions => opt_cmp(dims(fa), dims(fb), desc),
        Col::Length => opt_cmp(fa.and_then(|x| x.duration_ms), fb.and_then(|x| x.duration_ms), desc),
        Col::Fps => opt_cmp(fa.and_then(|x| x.fps), fb.and_then(|x| x.fps), desc),
        Col::Frames => opt_cmp(fa.and_then(|x| x.frames), fb.and_then(|x| x.frames), desc),
        Col::Codec => opt_text(fa.and_then(|x| x.codec.as_deref()), fb.and_then(|x| x.codec.as_deref()), desc),
        Col::Rating => {
            let stars = |e: &Entry| f.ratings.get(&e.id).map(|m| m.stars).filter(|s| *s > 0);
            opt_cmp(stars(a), stars(b), desc)
        }
        Col::Tags => {
            let tags = |x: Option<&Facts>| x.map(|x| x.tags.join(", ")).filter(|t| !t.is_empty());
            opt_text(tags(fa).as_deref(), tags(fb).as_deref(), desc)
        }
        // The plain keys are sorted by `Order`, never through here.
        Col::Name | Col::Size | Col::Type | Col::Modified => std::cmp::Ordering::Equal,
    }
}

/// Indices into `all` of what is shown, in order: filtered by `show` (folders stay unless `folders` is off), by the
/// search words (every word must be in the name), then sorted.
pub fn arrange_grouped(all: &[Entry], show: Show, folders: bool, search: &str, order: Order, facts: FactOrder, group: Group, clock: Clock) -> Vec<usize> {
    let words: Vec<String> = search.split_whitespace().map(|w| w.to_lowercase()).collect();
    let mut idx: Vec<usize> = (0..all.len())
        .filter(|&i| {
            let e = &all[i];
            let pass = if e.is_dir() { folders } else { show.accepts(e) };
            pass && (words.is_empty() || {
                let lower = e.name.to_lowercase();
                words.iter().all(|w| lower.contains(w.as_str()))
            })
        })
        .collect();
    if group.on() {
        let mut keys: Vec<Option<Key>> = vec![None; all.len()];
        for &i in &idx {
            keys[i] = Some(key_of(&all[i], group.by, clock));
        }
        idx.sort_by(|&a, &b| {
            let (ka, kb) = (keys[a].as_ref().unwrap(), keys[b].as_ref().unwrap());
            compare_keys(ka, kb, group.descending).then_with(|| compare(&all[a], &all[b], order, facts))
        });
    } else {
        idx.sort_by(|&a, &b| compare(&all[a], &all[b], order, facts));
    }
    idx
}

/// Fold runs of numbered pictures (`shot_0001.png`, `shot_0002.png` ...) into one tile each: `view` is the list in order (indices
/// into `all`); returns the list with every run reduced to its first frame, and for each run (keyed by the first frame's entry
/// index) all its frames' entry indices. Only pictures of the same kind and extension are ever folded together, so a RAW and
/// its JPG are never merged.
pub fn fold_sequences(all: &[Entry], view: &[usize], min: usize) -> (Vec<usize>, std::collections::HashMap<usize, Vec<usize>>) {
    let paths: Vec<PathBuf> = view.iter().map(|&i| if all[i].kind == Kind::Picture { all[i].path.clone() } else { PathBuf::new() }).collect();
    let runs = nv_core::sequence::find_runs(&paths, min);
    let mut kept = Vec::with_capacity(view.len());
    let mut members = std::collections::HashMap::new();
    let (mut i, mut r) = (0, 0);
    while i < view.len() {
        if r < runs.len() && runs[r].start == i {
            kept.push(view[i]);
            members.insert(view[i], view[runs[r].start..=runs[r].end].to_vec());
            i = runs[r].end + 1;
            r += 1;
        } else {
            kept.push(view[i]);
            i += 1;
        }
    }
    (kept, members)
}

/// RAW + JPG pairs grouped: of a RAW and a JPG / HEIF of the same name in `view`, only the JPG is kept (it stands for the pair).
/// Returns the list and, for each JPG that stands for a RAW, the entry indices of its RAW files. A RAW without a JPG in `view`
/// (for example while "RAW only" is shown) is never touched.
pub fn group_pairs(all: &[Entry], view: &[usize]) -> (Vec<usize>, std::collections::HashMap<usize, Vec<usize>>) {
    let stem = |e: &Entry| Path::new(&e.name).file_stem().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default();
    let mut fronts: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for &i in view {
        let e = &all[i];
        if !e.is_dir() && nv_core::rawpair::is_front_ext(&e.ext) {
            fronts.entry(stem(e)).or_insert(i);
        }
    }
    let mut members: std::collections::HashMap<usize, Vec<usize>> = std::collections::HashMap::new();
    if fronts.is_empty() {
        return (view.to_vec(), members);
    }
    let kept = view
        .iter()
        .copied()
        .filter(|&i| {
            let e = &all[i];
            if e.is_dir() || e.kind != Kind::Raw {
                return true;
            }
            match fronts.get(&stem(e)) {
                Some(&front) => {
                    members.entry(front).or_default().push(i);
                    false
                }
                None => true,
            }
        })
        .collect();
    (kept, members)
}

/// One picture of what a tile stands for (see `Listing::shots`).
#[derive(Clone, Debug, PartialEq)]
pub struct Shot {
    /// The picture that is shown.
    pub front: PathBuf,
    /// The RAW files hidden behind it.
    pub raws: Vec<PathBuf>,
}

impl Shot {
    /// All its files, the shown one first.
    pub fn files(&self) -> impl Iterator<Item = &PathBuf> {
        std::iter::once(&self.front).chain(&self.raws)
    }
}

/// How the duplicate finder filters the folder (a per-run view state, never saved, like shuffle).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum SimFilter {
    #[default]
    Off,
    /// The same perceptual hash.
    Exact,
    /// Hashes at most `nv_core::simhash::SIMILAR_DISTANCE` bits apart.
    Similar,
}

impl SimFilter {
    pub const ALL: [SimFilter; 3] = [SimFilter::Off, SimFilter::Exact, SimFilter::Similar];

    pub fn label(self) -> &'static str {
        match self {
            SimFilter::Off => "Off",
            SimFilter::Exact => "Exact duplicates",
            SimFilter::Similar => "Similar pictures",
        }
    }

    pub fn on(self) -> bool {
        self != SimFilter::Off
    }

    /// A short name for the test line (`NUGALLERY_TEST`).
    pub fn id(self) -> &'static str {
        match self {
            SimFilter::Off => "off",
            SimFilter::Exact => "exact",
            SimFilter::Similar => "similar",
        }
    }
}

/// The connected groups of near-duplicates under `level` (each group sorted, groups by their first id). Exact groups
/// identical hashes; Similar joins everything linked by a chain of hashes at most `SIMILAR_DISTANCE` apart, so
/// A~B and B~C are one group even when A is not~C. Singletons are left out.
///
/// The pure rule the view and the cleanup both stand on (the view runs the same thing incrementally through
/// `nv_core::simhash::GroupIndex`, and the tests keep the two in step).
#[cfg_attr(not(test), allow(dead_code))]
pub fn duplicate_groups(hashes: &HashMap<u64, u64>, level: SimFilter) -> Vec<Vec<u64>> {
    if !level.on() {
        return Vec::new();
    }
    // Sorted by id so the groups come out the same whatever order the map iterates in.
    let mut items: Vec<(u64, u64)> = hashes.iter().map(|(&id, &h)| (id, h)).collect();
    items.sort_unstable_by_key(|p| p.0);
    match level {
        SimFilter::Exact => nv_core::simhash::exact_groups(&items),
        SimFilter::Similar => nv_core::simhash::similar_groups(&items, nv_core::simhash::SIMILAR_DISTANCE),
        SimFilter::Off => Vec::new(),
    }
}

/// What a listing shows: a folder on disk, a collection (a `.lst` file of paths from many folders), or the hits of a
/// search that walked a folder's subfolders or the whole computer.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum ListingKind {
    #[default]
    Folder,
    Collection,
    Search,
}

/// The collection a listing shows: its file and its parsed paths (kept so adding / removing / saving works on the same data).
#[derive(Clone, Debug)]
pub struct CollectionView {
    pub file: PathBuf,
    pub data: Collection,
}

impl CollectionView {
    pub fn name(&self) -> &str {
        &self.data.name
    }
}

/// The folder (or collection) being shown.
pub struct Listing {
    /// `dir` is the folder, or for a collection its `.lst` file (a path the rest of the program can navigate to);
    /// for a search it stays the folder the search was started from (the hits are in `all`).
    pub kind: ListingKind,
    pub collection: Option<CollectionView>,
    /// Paths the last missing check (or a delete / move) found gone, by `collections::normalize_key`. They stay listed.
    pub missing: HashSet<String>,
    pub dir: PathBuf,
    /// A search's root: the Folder column shows a hit's folder relative to it (or the full path when `search_relative`
    /// is off, a whole-computer search).
    pub search_root: PathBuf,
    pub search_relative: bool,
    /// The criteria in force on the folder (a live filter in scope "This folder"), if any.
    pub criteria: Option<nv_core::criteria::Criteria>,
    /// The background ratings pass for this listing has ended (its stars and labels are all read).
    pub ratings_done: bool,
    /// The ids the ratings pass has read (an entry with no stars is read too, it is just empty): a hit that came
    /// into the view later is not mistaken for a read one.
    pub ratings_read: HashSet<u64>,
    pub all: Vec<Entry>,
    /// Indices into `all`, filtered and sorted.
    pub view: Vec<usize>,
    pub show: Show,
    pub folders: bool,
    pub search: String,
    pub order: Order,
    /// The details column the list is sorted by, when it is not one of the plain folder keys: the gallery's own key on
    /// top of `order` (`SortKey` is shared with the viewer and stays as it is). `order.key` keeps the last plain key.
    pub fact_sort: Option<Col>,
    /// What is known about each file (size, length, fps, frames, codec, tags), by entry id, filled in the background.
    pub facts: HashMap<u64, Facts>,
    /// Fold image sequences of at least this many frames into one tile (only while sorted by name, ascending).
    pub fold: Option<usize>,
    /// The folded runs: entry index of the first frame -> entry indices of all its frames.
    pub runs: std::collections::HashMap<usize, Vec<usize>>,
    /// RAW + JPG pairs shown as one tile (the JPG); off = every file is a tile of its own.
    pub pairs: bool,
    /// The grouped pairs: entry index of the JPG -> entry indices of its RAW files.
    pub pair_raws: std::collections::HashMap<usize, Vec<usize>>,
    /// Star ratings and colour labels read from the XMP sidecars, by entry id (filled in the background after a folder is read).
    pub ratings: std::collections::HashMap<u64, nv_core::xmp::Meta>,
    /// Which ratings are shown (folders always are).
    pub rating_filter: nv_core::xmp::Filter,
    /// Which pictures have a near-duplicate (off by default; never saved).
    pub sim_filter: SimFilter,
    /// Perceptual hashes of the pictures in the folder, by entry id, filled in the background after a folder is read.
    pub hashes: HashMap<u64, u64>,
    /// The near-duplicate index of `hashes` for the filter it was built for (kept up to date as hashes arrive, so the
    /// filter's list does not regroup the whole folder on every chunk).
    pub sim_cache: Option<(SimFilter, nv_core::simhash::GroupIndex)>,
    /// The group view (off by default).
    pub group: Group,
    /// The group headers of `view`: where each starts and what it says (empty without groups).
    pub groups: Vec<GroupSpan>,
}

impl Listing {
    pub fn new(show: Show, order: Order) -> Self {
        Listing {
            kind: ListingKind::Folder,
            collection: None,
            missing: HashSet::new(),
            dir: PathBuf::new(),
            search_root: PathBuf::new(),
            search_relative: false,
            criteria: None,
            ratings_done: false,
            ratings_read: HashSet::new(),
            all: Vec::new(),
            view: Vec::new(),
            show,
            folders: true,
            search: String::new(),
            order,
            fact_sort: None,
            facts: HashMap::new(),
            fold: None,
            runs: Default::default(),
            pairs: false,
            pair_raws: Default::default(),
            ratings: Default::default(),
            rating_filter: Default::default(),
            sim_filter: SimFilter::default(),
            hashes: Default::default(),
            sim_cache: None,
            group: Group::default(),
            groups: Vec::new(),
        }
    }

    pub fn is_collection(&self) -> bool {
        self.kind == ListingKind::Collection
    }

    /// Are these the hits of a search (the entries come from many folders)?
    pub fn is_search(&self) -> bool {
        self.kind == ListingKind::Search
    }

    /// Where the Folder column cuts a hit's path: the search root's own parent, so a hit in the start folder
    /// shows the start folder's name and one below it "name\a\b". None for a whole-computer search (full paths).
    pub fn folder_base(&self) -> Option<&Path> {
        if !(self.is_search() && self.search_relative) {
            return None;
        }
        self.search_root.parent().filter(|p| !p.as_os_str().is_empty())
    }

    /// The Folder column of a hit (see `folder_base`).
    pub fn folder_text(&self, e: &Entry) -> String {
        folder_text_under(e, self.folder_base())
    }

    /// Throw every entry away (a new search starts from nothing) but keep the folder it is of.
    pub fn clear_entries(&mut self) {
        self.all.clear();
        self.view.clear();
        self.facts.clear();
        self.ratings.clear();
        self.ratings_done = false;
        self.ratings_read.clear();
        self.clear_hashes();
        self.runs.clear();
        self.pair_raws.clear();
        self.groups.clear();
        self.missing.clear();
    }

    /// Is this path one of the entries the last check found missing? (With nothing flagged this costs one empty-set
    /// test, so the ordinary folder view does no path work per tile.)
    pub fn missing_of(&self, p: &Path) -> bool {
        !self.missing.is_empty() && self.missing.contains(&collections::normalize_key(p))
    }

    /// First item index of every group header, for the grid.
    pub fn group_starts(&self) -> Vec<usize> {
        self.groups.iter().map(|g| g.start).collect()
    }

    pub fn set_entries(&mut self, dir: PathBuf, all: Vec<Entry>) {
        if self.dir != dir {
            self.clear_hashes();
            self.ratings.clear();
            self.ratings_done = false;
            self.ratings_read.clear();
            self.facts.clear();
        }
        self.dir = dir;
        self.all = all;
        self.rearrange();
    }

    /// The label of what the list is sorted by (a details column when that is the sort).
    pub fn sort_label(&self) -> &'static str {
        self.fact_sort.map(|c| c.label()).unwrap_or_else(|| self.order.key.label())
    }

    /// Does the header of `col` carry the sort arrow?
    pub fn sort_arrow_on(&self, col: Col) -> bool {
        if self.order.shuffle.is_some() {
            return false;
        }
        match col.base_key() {
            Some(k) => self.fact_sort.is_none() && self.order.key == k,
            None => self.fact_sort == Some(col),
        }
    }

    /// One perceptual hash arrived from the scan: add it to the list and to the filter's index (if that is on).
    /// Returns true when it changed anything.
    pub fn add_hash(&mut self, id: u64, hash: u64) -> bool {
        match self.hashes.insert(id, hash) {
            Some(old) if old == hash => false,
            Some(_) => {
                // The index holds the old hash under this id: it starts over with the next grouping.
                self.sim_cache = None;
                true
            }
            None => {
                // Keep any existing index current even while the filter is off: turning it back on must not
                // show a group that lost the hashes that arrived in between.
                if let Some((_, index)) = self.sim_cache.as_mut() {
                    index.add(id, hash);
                }
                true
            }
        }
    }

    /// Throw the hashes away (a new folder was read, or the scan starts over).
    pub fn clear_hashes(&mut self) {
        self.hashes.clear();
        self.sim_cache = None;
    }

    /// Make sure the index of the current filter holds every hash, building it if it isn't there or is for another
    /// filter (switching Exact <-> Similar). Hashes added while it exists are added as they arrive (`add_hash`).
    fn ensure_sim_cache(&mut self) {
        let level = self.sim_filter;
        if !level.on() {
            return;
        }
        if self.sim_cache.as_ref().map(|(l, _)| *l) == Some(level) {
            return;
        }
        let max_distance = if level == SimFilter::Exact { 0 } else { nv_core::simhash::SIMILAR_DISTANCE };
        let mut index = nv_core::simhash::GroupIndex::new(max_distance);
        // By id, so the groups do not depend on the map's order.
        let mut items: Vec<(u64, u64)> = self.hashes.iter().map(|(&id, &h)| (id, h)).collect();
        items.sort_unstable_by_key(|p| p.0);
        for (id, h) in items {
            index.add(id, h);
        }
        self.sim_cache = Some((level, index));
    }

    /// The groups the Similar pictures view shows right now (empty when the filter is off).
    pub fn duplicate_groups_now(&mut self) -> Vec<Vec<u64>> {
        if !self.sim_filter.on() {
            return Vec::new();
        }
        self.ensure_sim_cache();
        self.sim_cache.as_mut().map(|(_, index)| index.groups()).unwrap_or_default()
    }

    pub fn rearrange(&mut self) {
        let clock = Clock::local();
        let root = self.folder_base();
        let facts = FactOrder { col: self.fact_sort, folder_root: root, ..FactOrder::none(&self.facts, &self.ratings) };
        // A search whose criteria names types or extensions shows what it found: the Show filter would hide a
        // document asked for behind "pictures only" (the walk counts the same way).
        let show = if self.is_search() && self.criteria.as_ref().is_some_and(|c| !c.kinds.is_empty() || !c.extensions.is_empty()) { Show::All } else { self.show };
        self.view = arrange_grouped(&self.all, show, self.folders, &self.search, self.order, facts, self.group, clock);
        self.pair_raws.clear();
        // A search's hits come from many folders: folding them into sequences or pairing RAW + JPG would reach
        // across folders, so a search listing shows every hit as it is.
        if self.pairs && !self.is_search() {
            let (kept, raws) = group_pairs(&self.all, &self.view);
            self.view = kept;
            self.pair_raws = raws;
        }
        if self.rating_filter != nv_core::xmp::Filter::All {
            let (all, ratings, f) = (&self.all, &self.ratings, self.rating_filter);
            self.view.retain(|&k| all[k].is_dir() || f.accepts(&ratings.get(&all[k].id).copied().unwrap_or_default()));
        }
        if self.sim_filter.on() {
            self.ensure_sim_cache();
            let all = &self.all;
            let keep = self.sim_cache.as_mut().map(|(_, index)| index.partners()).unwrap_or_default();
            self.view.retain(|&k| all[k].is_dir() || keep.contains(&all[k].id));
        }
        // The advanced criteria (a live filter in a folder; a search listing's hits were tested by the walk).
        if let Some(c) = &self.criteria {
            if !self.is_search() {
                let (all, facts, ratings, done) = (&self.all, &self.facts, &self.ratings, self.ratings_done);
                self.view.retain(|&k| {
                    let e = &all[k];
                    let f = facts.get(&e.id);
                    let answer = c.matches(&item_of(e), f, ratings.get(&e.id));
                    criteria_keeps(answer, e, c, f, done)
                });
            }
        }
        self.runs.clear();
        if let Some(min) = self.fold.filter(|_| !self.is_search() && self.order.key == SortKey::Name && !self.order.descending && self.order.shuffle.is_none() && self.fact_sort.is_none()) {
            let (kept, runs) = fold_sequences(&self.all, &self.view, min);
            self.view = kept;
            self.runs = runs;
        }
        self.groups = if self.group.on() { spans(self.view.iter().map(|&k| key_of(&self.all[k], self.group.by, clock))) } else { Vec::new() };
    }

    /// How many frames the tile of entry `id` stands for, if it is a folded sequence.
    pub fn sequence_len(&self, id: u64) -> Option<usize> {
        self.runs.iter().find(|(first, _)| self.all[**first].id == id).map(|(_, v)| v.len())
    }

    /// The RAW files that entry `id` stands for when RAW + JPG pairs are grouped (empty for every other entry).
    pub fn pair_files(&self, id: u64) -> Vec<PathBuf> {
        if self.pair_raws.is_empty() {
            return Vec::new();
        }
        self.pair_raws.iter().find(|(front, _)| self.all[**front].id == id).map(|(_, v)| v.iter().map(|&k| self.all[k].path.clone()).collect()).unwrap_or_default()
    }

    /// The paths of every frame of the sequence that entry `id` stands for (None for an ordinary entry).
    pub fn sequence_files(&self, id: u64) -> Option<Vec<PathBuf>> {
        self.runs.iter().find(|(first, _)| self.all[**first].id == id).map(|(_, v)| v.iter().map(|&k| self.all[k].path.clone()).collect())
    }

    /// Every picture the tile of `e` stands for: all the frames of a folded sequence, else `e` itself; each with the RAW
    /// files that go with it while RAW + JPG pairs are grouped. A command on a tile works on these, not on `e.path` alone.
    pub fn shots(&self, e: &Entry) -> Vec<Shot> {
        let raws = |k: Option<&Vec<usize>>| k.map(|v| v.iter().map(|&r| self.all[r].path.clone()).collect()).unwrap_or_default();
        match self.runs.iter().find(|(first, _)| self.all[**first].id == e.id) {
            Some((_, frames)) => frames.iter().map(|&k| Shot { front: self.all[k].path.clone(), raws: raws(self.pair_raws.get(&k)) }).collect(),
            None => vec![Shot { front: e.path.clone(), raws: self.pair_files(e.id) }],
        }
    }

    /// (groups, pictures) that the similarity filter is showing: groups are connected sets of matches. `(0, 0)` when
    /// the filter is off. Used for the toast after the filter changes.
    pub fn similar_summary(&mut self) -> (usize, usize) {
        if !self.sim_filter.on() {
            return (0, 0);
        }
        let groups = self.duplicate_groups_now();
        let ids: HashSet<u64> = self.view.iter().filter(|&&k| !self.all[k].is_dir()).map(|&k| self.all[k].id).collect();
        // A group counts only when at least two of its members are in the view (the other filters can cut into it).
        let mut in_view: HashMap<usize, usize> = HashMap::new();
        for (gi, g) in groups.iter().enumerate() {
            for id in g {
                if ids.contains(id) {
                    *in_view.entry(gi).or_default() += 1;
                }
            }
        }
        (in_view.values().filter(|&&n| n > 1).count(), ids.len())
    }

    pub fn len(&self) -> usize {
        self.view.len()
    }

    pub fn get(&self, i: usize) -> Option<&Entry> {
        self.view.get(i).map(|&k| &self.all[k])
    }

    pub fn position_of(&self, id: u64) -> Option<usize> {
        self.view.iter().position(|&k| self.all[k].id == id)
    }

    pub fn iter(&self) -> impl Iterator<Item = &Entry> {
        self.view.iter().map(|&k| &self.all[k])
    }

    /// (folders, pictures + RAW, documents, other files, total bytes of the files) of everything in the folder, shown or not.
    pub fn stats(&self) -> Stats {
        let mut s = Stats::default();
        for e in &self.all {
            match e.kind {
                Kind::Folder => s.folders += 1,
                Kind::Picture | Kind::Raw | Kind::Model => s.pictures += 1,
                Kind::Document => s.documents += 1,
                Kind::Other => s.other += 1,
            }
            s.bytes += e.size;
        }
        s
    }
}

#[derive(Default, Clone, Copy, Debug, PartialEq)]
pub struct Stats {
    pub folders: usize,
    pub pictures: usize,
    pub documents: usize,
    pub other: usize,
    pub bytes: u64,
}

/// Which entries are selected, plus the focused one.
#[derive(Default)]
pub struct Selection {
    pub ids: HashSet<u64>,
    /// The focused item (view index): keyboard moves start here, and it is what the right panel describes.
    pub cursor: Option<usize>,
    /// Where a Shift range starts.
    pub anchor: Option<usize>,
}

impl Selection {
    pub fn clear(&mut self) {
        self.ids.clear();
    }

    pub fn is_selected(&self, id: u64) -> bool {
        self.ids.contains(&id)
    }

    pub fn only(&mut self, l: &Listing, i: usize) {
        self.ids.clear();
        if let Some(e) = l.get(i) {
            self.ids.insert(e.id);
            self.cursor = Some(i);
            self.anchor = Some(i);
        }
    }

    pub fn toggle(&mut self, l: &Listing, i: usize) {
        if let Some(e) = l.get(i) {
            if !self.ids.remove(&e.id) {
                self.ids.insert(e.id);
            }
            self.cursor = Some(i);
            self.anchor = Some(i);
        }
    }

    /// Select the range from the anchor to `i` (replacing the selection; `add` keeps what was selected).
    pub fn range_to(&mut self, l: &Listing, i: usize, add: bool) {
        let a = self.anchor.unwrap_or(i).min(l.len().saturating_sub(1));
        if !add {
            self.ids.clear();
        }
        let (lo, hi) = (a.min(i), a.max(i));
        for k in lo..=hi.min(l.len().saturating_sub(1)) {
            if let Some(e) = l.get(k) {
                self.ids.insert(e.id);
            }
        }
        self.cursor = Some(i);
    }

    pub fn all(&mut self, l: &Listing) {
        self.ids = l.iter().map(|e| e.id).collect();
    }

    pub fn invert(&mut self, l: &Listing) {
        self.ids = l.iter().map(|e| e.id).filter(|id| !self.ids.contains(id)).collect();
    }

    /// The selected entries in list order. With nothing selected, the focused one (so a menu command on a single
    /// item works without clicking it first).
    pub fn entries<'a>(&self, l: &'a Listing) -> Vec<&'a Entry> {
        let picked: Vec<&Entry> = l.iter().filter(|e| self.ids.contains(&e.id)).collect();
        if picked.is_empty() {
            self.cursor.and_then(|c| l.get(c)).into_iter().collect()
        } else {
            picked
        }
    }

    pub fn count(&self, l: &Listing) -> usize {
        l.iter().filter(|e| self.ids.contains(&e.id)).count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn entry(name: &str, kind: Kind, size: u64, modified: i64) -> Entry {
        let path = PathBuf::from(format!("C:\\t\\{name}"));
        let ext = Path::new(name).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        Entry { id: path_id(&path), path, name: name.to_string(), ext, kind, size, modified }
    }

    fn sample() -> Vec<Entry> {
        vec![
            entry("img10.jpg", Kind::Picture, 300, 30),
            entry("img2.jpg", Kind::Picture, 100, 10),
            entry("Sub", Kind::Folder, 0, 99),
            entry("raw1.raf", Kind::Raw, 900, 20),
            entry("notes.txt", Kind::Other, 5, 50),
            entry("a.png", Kind::Picture, 200, 40),
        ]
    }

    fn names(all: &[Entry], idx: &[usize]) -> Vec<String> {
        idx.iter().map(|&i| all[i].name.clone()).collect()
    }

    /// The plain order (no grouping), as the tests below use it.
    fn arrange(all: &[Entry], show: Show, folders: bool, search: &str, order: Order) -> Vec<usize> {
        let (facts, ratings) = (HashMap::new(), HashMap::new());
        arrange_grouped(all, show, folders, search, order, FactOrder::none(&facts, &ratings), Group::default(), Clock::local())
    }

    #[test]
    fn a_fact_column_sorts_known_values_and_keeps_unknown_ones_last_both_ways() {
        let all = sample();
        let mut facts = HashMap::new();
        facts.insert(all[0].id, Facts { width: Some(1920), height: Some(1080), ..Default::default() }); // img10.jpg
        facts.insert(all[1].id, Facts { width: Some(640), height: Some(480), ..Default::default() }); // img2.jpg
        facts.insert(all[5].id, Facts { width: Some(1920), height: Some(1080), ..Default::default() }); // a.png, same pixels as img10
        let ratings = HashMap::new();
        let by = |desc: bool| {
            let f = FactOrder { col: Some(Col::Dimensions), facts: &facts, ratings: &ratings, folder_root: None };
            let v = arrange_grouped(&all, Show::All, true, "", Order { descending: desc, ..Order::default() }, f, Group::default(), Clock::local());
            names(&all, &v)
        };
        // Sub is a folder (always first); then by pixel count, then width, then name; no facts = last, by name.
        let up = by(false);
        assert_eq!(up, ["Sub", "img2.jpg", "a.png", "img10.jpg", "notes.txt", "raw1.raf"]);
        let down = by(true);
        assert_eq!(down, ["Sub", "a.png", "img10.jpg", "img2.jpg", "notes.txt", "raw1.raf"], "the known values reverse, the unknown ones stay last");
        // A column whose value nobody has keeps the name order (the tie-break).
        let f = FactOrder { col: Some(Col::Codec), facts: &facts, ratings: &ratings, folder_root: None };
        let v = arrange_grouped(&all, Show::All, true, "", Order::default(), f, Group::default(), Clock::local());
        assert_eq!(names(&all, &v), ["Sub", "a.png", "img2.jpg", "img10.jpg", "notes.txt", "raw1.raf"]);
    }

    #[test]
    fn a_tile_stands_for_every_frame_and_each_raw_behind_them() {
        let mut all = Vec::new();
        for n in 1..=3 {
            all.push(entry(&format!("shot_{n:04}.cr3"), Kind::Raw, 1, 0));
            all.push(entry(&format!("shot_{n:04}.jpg"), Kind::Picture, 1, 0));
        }
        all.extend([entry("pair.cr3", Kind::Raw, 1, 0), entry("pair.jpg", Kind::Picture, 1, 0), entry("single.png", Kind::Picture, 1, 0)]);
        let mut l = Listing::new(Show::Media, Order::default());
        l.pairs = true;
        l.fold = Some(3);
        l.set_entries(PathBuf::from("C:\\t"), all);
        let of = |l: &Listing, name: &str| {
            let e = l.iter().find(|e| e.name == name).unwrap_or_else(|| panic!("no tile {name}"));
            l.shots(e).iter().map(|s| s.files().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect::<Vec<_>>().join(" + ")).collect::<Vec<_>>()
        };
        assert_eq!(l.len(), 3, "the run, the pair and the single one");
        assert_eq!(of(&l, "shot_0001.jpg"), ["shot_0001.jpg + shot_0001.cr3", "shot_0002.jpg + shot_0002.cr3", "shot_0003.jpg + shot_0003.cr3"]);
        assert_eq!(of(&l, "pair.jpg"), ["pair.jpg + pair.cr3"]);
        assert_eq!(of(&l, "single.png"), ["single.png"]);
        // Pairs not grouped: every RAW is a tile of its own (so the numbered JPEGs, a RAW between each, are no run) and no
        // tile brings one along.
        l.pairs = false;
        l.rearrange();
        assert_eq!(l.len(), 9);
        assert_eq!(of(&l, "shot_0001.jpg"), ["shot_0001.jpg"]);
        assert_eq!(of(&l, "pair.jpg"), ["pair.jpg"]);
    }

    #[test]
    fn numbered_pictures_fold_into_one_tile_and_raw_pairs_never_do() {
        let mut all = Vec::new();
        for n in 1..=12 {
            all.push(entry(&format!("shot_{n:04}.png"), Kind::Picture, 10, n));
        }
        all.push(entry("DSCF0001.RAF", Kind::Raw, 10, 1));
        all.push(entry("DSCF0001.JPG", Kind::Picture, 10, 1));
        all.push(entry("DSCF0002.RAF", Kind::Raw, 10, 1));
        all.push(entry("DSCF0002.JPG", Kind::Picture, 10, 1));
        all.push(entry("cover.png", Kind::Picture, 10, 1));
        let order = Order::default();
        let view = arrange(&all, Show::Media, true, "", order);
        let (kept, runs) = fold_sequences(&all, &view, 10);
        assert_eq!(kept.len(), view.len() - 11, "12 frames become one tile");
        assert_eq!(runs.len(), 1);
        let first = *runs.keys().next().unwrap();
        assert_eq!(all[first].name, "shot_0001.png");
        assert_eq!(runs[&first].len(), 12);
        // The RAW / JPG pairs are all still there, separately.
        for name in ["DSCF0001.RAF", "DSCF0001.JPG", "DSCF0002.RAF", "DSCF0002.JPG"] {
            assert!(kept.iter().any(|&i| all[i].name == name), "{name} must stay listed");
        }
        // Fewer frames than the minimum: nothing folds.
        assert_eq!(fold_sequences(&all, &view, 13).0.len(), view.len());
    }

    #[test]
    fn grouped_pairs_keep_the_jpg_and_a_lone_raw_stays() {
        let all = vec![
            entry("DSCF0001.RAF", Kind::Raw, 900, 1),
            entry("DSCF0001.JPG", Kind::Picture, 90, 1),
            entry("DSCF0002.RAF", Kind::Raw, 900, 2),
            entry("DSCF0003.JPG", Kind::Picture, 90, 3),
            entry("Sub", Kind::Folder, 0, 4),
        ];
        let mut l = Listing::new(Show::Media, Order::default());
        l.set_entries(PathBuf::from("C:\\t"), all.clone());
        assert_eq!(l.len(), 5, "factory: every file is its own tile");
        l.pairs = true;
        l.rearrange();
        let shown: Vec<&str> = l.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(shown, ["Sub", "DSCF0001.JPG", "DSCF0002.RAF", "DSCF0003.JPG"]);
        let jpg = l.iter().find(|e| e.name == "DSCF0001.JPG").unwrap().id;
        assert_eq!(l.pair_files(jpg), vec![all[0].path.clone()]);
        let lone = l.iter().find(|e| e.name == "DSCF0003.JPG").unwrap().id;
        assert!(l.pair_files(lone).is_empty());
        // "RAW only" has no JPG in view, so nothing is grouped away.
        l.show = Show::Raw;
        l.rearrange();
        assert_eq!(l.len(), 3, "Sub + both RAW files");
    }

    #[test]
    fn a_listing_folds_only_while_sorted_by_name_upwards() {
        let mut l = Listing::new(Show::Media, Order::default());
        let all: Vec<Entry> = (1..=10).map(|n| entry(&format!("f_{n:03}.png"), Kind::Picture, 1, n)).collect();
        l.fold = Some(5);
        l.set_entries(PathBuf::from("C:	"), all);
        assert_eq!(l.len(), 1);
        let id = l.get(0).unwrap().id;
        assert_eq!(l.sequence_len(id), Some(10));
        assert_eq!(l.sequence_files(id).map(|v| v.len()), Some(10));
        l.order.key = SortKey::Size;
        l.rearrange();
        assert_eq!(l.len(), 10, "another order shows every picture");
        assert!(l.runs.is_empty());
    }

    #[test]
    fn a_collection_entry_is_made_without_reading_the_disk() {
        let p = PathBuf::from(r"C:\pics\รูป.jpg");
        let e = entry_of_path(&p);
        assert_eq!((e.name.as_str(), e.ext.as_str(), e.kind), ("รูป.jpg", "jpg", Kind::Picture));
        assert_eq!((e.size, e.modified), (0, 0), "opening a collection reads only its own file");
        let mut l = Listing::new(Show::Media, Order::default());
        l.kind = ListingKind::Collection;
        l.missing.insert(nv_core::collections::normalize_key(&p));
        assert!(l.is_collection());
        assert!(l.missing_of(&p) && l.missing_of(Path::new(r"c:\PICS\รูป.JPG")), "case does not matter");
        assert!(!l.missing_of(Path::new(r"C:\pics\other.jpg")));
    }

    #[test]
    fn kinds_follow_the_extension() {
        assert_eq!(kind_of_ext("JPG"), Kind::Picture);
        assert_eq!(kind_of_ext("raf"), Kind::Raw);
        assert_eq!(kind_of_ext("pdf"), Kind::Document);
        assert_eq!(kind_of_ext("stl"), Kind::Model);
        assert!(matches!(kind_of_ext("txt"), Kind::Document | Kind::Other), "plain text gets a card when documents are listed");
        assert_eq!(kind_of_ext("xyz"), Kind::Other);
    }

    #[test]
    fn folders_first_then_natural_name_order() {
        let all = sample();
        let v = arrange(&all, Show::Media, true, "", Order::default());
        assert_eq!(names(&all, &v), ["Sub", "a.png", "img2.jpg", "img10.jpg", "raw1.raf"]);
        let v = arrange(&all, Show::Media, true, "", Order { descending: true, ..Order::default() });
        assert_eq!(names(&all, &v), ["Sub", "raw1.raf", "img10.jpg", "img2.jpg", "a.png"], "descending keeps folders on top");
    }

    #[test]
    fn other_sort_keys() {
        let all = sample();
        let by = |key| names(&all, &arrange(&all, Show::All, true, "", Order { key, ..Order::default() }));
        assert_eq!(by(SortKey::Size), ["Sub", "notes.txt", "img2.jpg", "a.png", "img10.jpg", "raw1.raf"]);
        assert_eq!(by(SortKey::Modified), ["Sub", "img2.jpg", "raw1.raf", "img10.jpg", "a.png", "notes.txt"]);
        assert_eq!(by(SortKey::Type), ["Sub", "img2.jpg", "img10.jpg", "a.png", "raw1.raf", "notes.txt"]);
    }

    #[test]
    fn group_view_orders_by_group_then_by_the_ordinary_sort() {
        use crate::groups::GroupBy;
        let all = sample();
        let clock = Clock { now: 100, utc_offset_minutes: 0 };
        let (facts, ratings) = (HashMap::new(), HashMap::new());
        let g = |by, descending, order: Order| names(&all, &arrange_grouped(&all, Show::All, true, "", order, FactOrder::none(&facts, &ratings), Group { by, descending }, clock));
        // Type: folders first, then JPG (img2, img10 by name), PNG, RAF, TXT.
        assert_eq!(g(GroupBy::Type, false, Order::default()), ["Sub", "img2.jpg", "img10.jpg", "a.png", "raw1.raf", "notes.txt"]);
        assert_eq!(g(GroupBy::Type, true, Order::default()), ["Sub", "notes.txt", "raw1.raf", "a.png", "img2.jpg", "img10.jpg"]);
        // Name: A, I, N, R; the folder stays in front when descending too, and the order inside a group is still the sort.
        assert_eq!(g(GroupBy::Name, false, Order::default()), ["Sub", "a.png", "img2.jpg", "img10.jpg", "notes.txt", "raw1.raf"]);
        assert_eq!(g(GroupBy::Name, true, Order::default()), ["Sub", "raw1.raf", "notes.txt", "img2.jpg", "img10.jpg", "a.png"]);
        let by_size_desc = Order { key: SortKey::Size, descending: true, shuffle: None };
        assert_eq!(g(GroupBy::Name, false, by_size_desc), ["Sub", "a.png", "img10.jpg", "img2.jpg", "notes.txt", "raw1.raf"]);
        // No grouping = the plain order.
        assert_eq!(g(GroupBy::None, false, Order::default()), names(&all, &arrange(&all, Show::All, true, "", Order::default())));
    }

    #[test]
    fn a_listing_cuts_groups_after_every_filter() {
        use crate::groups::GroupBy;
        let mut l = Listing::new(Show::All, Order::default());
        l.group = Group { by: GroupBy::Type, descending: false };
        l.set_entries(PathBuf::from("C:\\t"), sample());
        let heads: Vec<(usize, &str, usize)> = l.groups.iter().map(|g| (g.start, g.label.as_str(), g.count)).collect();
        assert_eq!(heads, [(0, "Folders", 1), (1, "JPG", 2), (3, "PNG", 1), (4, "RAF", 1), (5, "TXT", 1)]);
        assert_eq!(l.group_starts(), [0, 1, 3, 4, 5]);
        // A search shrinks the groups with it.
        l.search = "img".into();
        l.rearrange();
        assert_eq!(l.groups.iter().map(|g| (g.label.as_str(), g.count)).collect::<Vec<_>>(), [("JPG", 2)]);
        l.group.by = GroupBy::None;
        l.rearrange();
        assert!(l.groups.is_empty());
    }

    #[test]
    fn show_filters_and_search() {
        let all = sample();
        let shown = |show, folders, q: &str| names(&all, &arrange(&all, show, folders, q, Order::default()));
        assert_eq!(shown(Show::Media, true, ""), ["Sub", "a.png", "img2.jpg", "img10.jpg", "raw1.raf"]);
        assert_eq!(shown(Show::All, false, ""), ["a.png", "img2.jpg", "img10.jpg", "notes.txt", "raw1.raf"]);
        assert_eq!(shown(Show::Raw, true, ""), ["Sub", "raw1.raf"]);
        assert_eq!(shown(Show::Jpeg, false, ""), ["img2.jpg", "img10.jpg"]);
        assert_eq!(shown(Show::Media, false, "IMG 10"), ["img10.jpg"], "all words, any case");
        assert_eq!(shown(Show::Media, true, "zzz"), Vec::<String>::new());
    }

    #[test]
    fn duplicate_levels_keep_both_members_of_each_pair() {
        let mut hashes = HashMap::new();
        hashes.insert(1, 0u64);
        hashes.insert(2, 0u64); // exact with 1
        hashes.insert(3, 0b1111u64); // 4 bits from 1
        hashes.insert(4, u64::MAX); // no partner
        hashes.insert(5, 0x0FFFu64); // 12 bits from 1 (the Similar limit), 8 from 3

        let kept = |g: Vec<Vec<u64>>| -> HashSet<u64> { g.into_iter().flatten().collect() };
        let exact = kept(duplicate_groups(&hashes, SimFilter::Exact));
        assert_eq!(exact, HashSet::from([1, 2]), "only the identical hashes");

        let similar = kept(duplicate_groups(&hashes, SimFilter::Similar));
        assert_eq!(similar, HashSet::from([1, 2, 3, 5]), "every member of every close pair; the loner 4 stays hidden");

        assert!(duplicate_groups(&hashes, SimFilter::Off).is_empty());
        assert!(duplicate_groups(&HashMap::new(), SimFilter::Similar).is_empty(), "an empty scan shows no pictures");
    }

    #[test]
    fn a_similar_chain_is_one_group_but_exact_is_not() {
        // A~B and B~C at 12 bits each; A and C are 24 apart.
        let mut hashes = HashMap::new();
        hashes.insert(1, 0u64);
        hashes.insert(2, 0x003F_003Fu64);
        hashes.insert(3, 0x0FFF_0FFFu64);
        assert_eq!(duplicate_groups(&hashes, SimFilter::Similar), vec![vec![1, 2, 3]]);
        assert!(duplicate_groups(&hashes, SimFilter::Exact).is_empty());
    }

    #[test]
    fn the_similarity_filter_keeps_whole_groups_and_hides_loners() {
        let all = vec![
            entry("a.jpg", Kind::Picture, 1, 0),
            entry("b.jpg", Kind::Picture, 1, 0),
            entry("c.jpg", Kind::Picture, 1, 0),
            entry("d.jpg", Kind::Picture, 1, 0),
            entry("Sub", Kind::Folder, 0, 0),
        ];
        let mut l = Listing::new(Show::Media, Order::default());
        l.set_entries(PathBuf::from("C:\\t"), all);
        let id = |l: &Listing, name: &str| l.all.iter().find(|e| e.name == name).unwrap().id;
        let (a, b, c, d) = (id(&l, "a.jpg"), id(&l, "b.jpg"), id(&l, "c.jpg"), id(&l, "d.jpg"));
        l.add_hash(a, 0);
        l.add_hash(b, 0);
        l.add_hash(c, 0b1111);
        l.add_hash(d, u64::MAX);

        l.sim_filter = SimFilter::Exact;
        l.rearrange();
        assert_eq!(l.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["Sub", "a.jpg", "b.jpg"]);
        assert_eq!(l.similar_summary(), (1, 2));

        l.sim_filter = SimFilter::Similar;
        l.rearrange();
        assert_eq!(l.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["Sub", "a.jpg", "b.jpg", "c.jpg"], "c is close to a, so both sides of the pair stay");
        assert_eq!(l.similar_summary(), (1, 3));

        // A scan that has not delivered anything yet hides the pictures but never the folders.
        l.clear_hashes();
        l.rearrange();
        assert_eq!(l.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["Sub"]);
        assert_eq!(l.similar_summary(), (0, 0));
    }

    #[test]
    fn shuffle_matches_the_viewers_order_and_keeps_folders_first() {
        let all = sample();
        let o = Order { shuffle: Some(5), ..Order::default() };
        let a = arrange(&all, Show::All, true, "", o);
        let b = arrange(&all, Show::All, true, "", o);
        assert_eq!(a, b);
        assert_eq!(all[a[0]].name, "Sub");
        let mut files: Vec<PathBuf> = all.iter().filter(|e| !e.is_dir()).map(|e| e.path.clone()).collect();
        nv_core::folder::sort_files(&mut files, nv_core::Order { shuffle: Some(5), ..Default::default() });
        let ours: Vec<PathBuf> = a.iter().filter(|&&i| !all[i].is_dir()).map(|&i| all[i].path.clone()).collect();
        assert_eq!(ours, files, "the viewer, given the same seed, walks the files in the order the gallery shows");
    }

    #[test]
    fn selection_modes() {
        let all = sample();
        let mut l = Listing::new(Show::Media, Order::default());
        l.set_entries(PathBuf::from("C:\\t"), all);
        let mut s = Selection::default();
        s.only(&l, 1);
        assert_eq!(s.count(&l), 1);
        s.toggle(&l, 3);
        assert_eq!(s.count(&l), 2);
        s.toggle(&l, 1);
        assert_eq!(s.count(&l), 1);
        s.only(&l, 1);
        s.range_to(&l, 3, false);
        assert_eq!(s.count(&l), 3);
        s.invert(&l);
        assert_eq!(s.count(&l), 2);
        s.all(&l);
        assert_eq!(s.count(&l), 5);
        s.clear();
        s.cursor = Some(2);
        assert_eq!(s.entries(&l).len(), 1, "no selection: the focused item");
        assert_eq!(s.entries(&l)[0].name, "img2.jpg");
    }

    #[test]
    fn scanning_a_real_folder() {
        let d = std::env::temp_dir().join(format!("nv_gal_scan_{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(d.join("sub")).unwrap();
        fs::write(d.join("a.jpg"), b"12345").unwrap();
        fs::write(d.join("b.raf"), b"1").unwrap();
        fs::write(d.join("c.xyz"), b"1").unwrap();
        let mut es = scan(&d, false).unwrap();
        es.sort_by(|a, b| a.name.cmp(&b.name));
        let got: Vec<(String, Kind, u64)> = es.iter().map(|e| (e.name.clone(), e.kind, e.size)).collect();
        assert_eq!(got, [("a.jpg".into(), Kind::Picture, 5), ("b.raf".into(), Kind::Raw, 1), ("c.xyz".into(), Kind::Other, 1), ("sub".into(), Kind::Folder, 0)]);
        assert!(es.iter().all(|e| e.modified > 1_600_000_000));
        assert!(scan(&d.join("nope"), false).is_err());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_folder_gets_the_first_picture_in_it_as_its_cover() {
        let d = std::env::temp_dir().join(format!("nv_gal_cover_{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(d.join("empty")).unwrap();
        fs::create_dir_all(d.join("pics")).unwrap();
        fs::write(d.join("pics").join("notes.txt"), "x").unwrap();
        assert!(thumb_work(&d.join("empty")).is_err());
        assert!(thumb_work(&d.join("pics")).is_err(), "text is not a cover");
        // Two PNGs: b is red, a is blue; the cover is the first by name (a).
        let make = |name: &str, c: [u8; 3]| {
            let mut rgba = Vec::new();
            for _ in 0..64 {
                rgba.extend([c[0], c[1], c[2], 255]);
            }
            let px = nv_editor::Pixels::new(8, 8, rgba);
            fs::write(d.join("pics").join(name), nv_editor::save::encode(&px, nv_editor::save::Format::Png, None).unwrap()).unwrap();
        };
        make("b.png", [255, 0, 0]);
        make("a.png", [0, 0, 255]);
        let t = thumb_work(&d.join("pics")).unwrap();
        assert!(t.rgba[2] > 200 && t.rgba[0] < 60, "the cover is a.png (blue): {:?}", &t.rgba[..4]);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn ids_ignore_case() {
        assert_eq!(path_id(Path::new("C:\\A\\b.JPG")), path_id(Path::new("c:\\a\\B.jpg")));
    }

    fn search_hit(rel: &str) -> Entry {
        let path = PathBuf::from(format!(r"C:\root\{rel}"));
        let ext = Path::new(rel).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        Entry { id: path_id(&path), path, name: rel.rsplit('\\').next().unwrap_or(rel).to_string(), ext, kind: Kind::Picture, size: 1, modified: 1 }
    }

    #[test]
    fn a_search_shows_where_its_hits_are() {
        let mut l = Listing::new(Show::All, Order::default());
        l.kind = ListingKind::Search;
        l.search_root = PathBuf::from(r"C:\root");
        assert!(l.is_search() && !l.is_collection());
        assert_eq!(l.folder_text(&search_hit("a.jpg")), r"C:\root", "the full path without a folder search");
        l.search_relative = true;
        // Relative to the start folder's parent: the start folder's own name, then name\a\b below it.
        assert_eq!(l.folder_text(&search_hit("a.jpg")), "root");
        assert_eq!(l.folder_text(&search_hit(r"sub\b.jpg")), r"root\sub");
        assert_eq!(l.folder_text(&search_hit(r"sub\deep\c.jpg")), r"root\sub\deep");
        assert_eq!(folder_text_under(&search_hit(r"sub\b.jpg"), Some(Path::new(r"C:\elsewhere"))), r"C:\root\sub", "not under the root: the full path");
    }

    #[test]
    fn a_search_never_pairs_or_folds_across_folders() {
        let mut l = Listing::new(Show::All, Order::default());
        l.kind = ListingKind::Search;
        l.pairs = true;
        l.fold = Some(2);
        let mut all = vec![search_hit(r"one\shot_0001.png"), search_hit(r"two\shot_0002.png")];
        all.push(search_hit(r"one\pair.jpg"));
        all.push(search_hit(r"two\pair.cr3"));
        all[3].kind = Kind::Raw;
        l.set_entries(PathBuf::from(r"C:\root"), all);
        assert_eq!(l.len(), 4, "four hits stay four (a numbered pair and a RAW / JPG pair from different folders do not merge)");
        assert!(l.runs.is_empty() && l.pair_raws.is_empty());
    }

    #[test]
    fn a_criteria_filters_live_but_keeps_what_is_not_known_yet() {
        use nv_core::criteria::Criteria;
        let mut l = Listing::new(Show::All, Order::default());
        l.set_entries(PathBuf::from(r"C:\t"), vec![entry("beach.jpg", Kind::Picture, 10, 20), entry("forest.jpg", Kind::Picture, 10, 20), entry("beach.png", Kind::Picture, 10, 20)]);
        l.criteria = Some(Criteria { name: vec!["beach".into()], ..Criteria::default() });
        l.rearrange();
        assert_eq!(l.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["beach.jpg", "beach.png"]);
        // A width nobody has read yet is Unknown, not No: the file stays until the facts arrive.
        l.criteria = Some(Criteria { width_from: Some(1000), ..Criteria::default() });
        l.rearrange();
        assert_eq!(l.len(), 3);
        let id = l.all[0].id;
        l.facts.insert(id, Facts { width: Some(100), ..Default::default() });
        l.rearrange();
        assert_eq!(l.len(), 2, "the one known to be too narrow is gone");
        l.criteria = None;
        l.rearrange();
        assert_eq!(l.len(), 3, "no criteria: everything");
    }

    #[test]
    fn an_unknown_entry_stays_only_while_what_it_needs_is_unread() {
        use nv_core::criteria::Criteria;
        let video = entry("clip.mp4", Kind::Other, 10, 10);
        let text = entry("notes.txt", Kind::Document, 10, 10);
        let folder = entry("sub", Kind::Folder, 0, 10);
        let no_facts = Facts::default();
        let width = Criteria { width_from: Some(300), ..Criteria::default() };
        // A broken video: kept before its facts are read, out once they were read and hold no width.
        assert!(criteria_keeps(Match::Unknown, &video, &width, None, true));
        assert!(!criteria_keeps(Match::Unknown, &video, &width, Some(&no_facts), true));
        // A text file: out once read (it has no width either).
        assert!(!criteria_keeps(Match::Unknown, &text, &width, Some(&no_facts), true));
        // A folder has no facts coming: out at once.
        assert!(!criteria_keeps(Match::Unknown, &folder, &width, None, true));
        // An online-only file is read as empty facts, so it goes like the broken one.
        assert!(!criteria_keeps(Match::Unknown, &video, &width, Some(&no_facts), true));
        // Yes and No are plain, whatever is being read.
        assert!(criteria_keeps(Match::Yes, &folder, &width, None, false));
        assert!(!criteria_keeps(Match::No, &video, &width, None, false));
        // A rating criterion: kept while the ratings pass runs, out when it is done.
        let stars = Criteria { rating: Some(4), ..Criteria::default() };
        assert!(criteria_keeps(Match::Unknown, &video, &stars, None, false));
        assert!(!criteria_keeps(Match::Unknown, &video, &stars, None, true));
        // Combined width + rating: the facts are read but the stars are not -> kept; both done -> out.
        let both = Criteria { width_from: Some(300), rating: Some(4), ..Criteria::default() };
        assert!(criteria_keeps(Match::Unknown, &video, &both, Some(&no_facts), false));
        assert!(!criteria_keeps(Match::Unknown, &video, &both, Some(&no_facts), true));
        // Facts not read yet: kept even when the ratings pass is over.
        assert!(criteria_keeps(Match::Unknown, &video, &width, None, true));
    }

    /// How long a re-sort of the biggest search (`MAX_HITS`) takes: the sort spacing of `search.rs` grows with it.
    /// `cargo test -p nugallery --bin nugallery measure_100k_sort -- --ignored --nocapture`
    #[test]
    #[ignore = "only prints the time of a 100 000 entry re-sort; run by hand"]
    fn measure_100k_sort() {
        let all: Vec<Entry> = (0..100_000).map(|i| entry(&format!("f{i:06}.jpg"), Kind::Picture, i as u64, i as i64)).collect();
        let mut l = Listing::new(Show::All, Order::default());
        l.set_entries(PathBuf::from(r"C:\big"), all);
        let t = std::time::Instant::now();
        l.rearrange();
        println!("rearrange of 100 000 entries: {:?}", t.elapsed());
        assert_eq!(l.len(), 100_000);
    }
}
