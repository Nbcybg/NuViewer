//! Searching: where to look (the folder shown, it and its subfolders, or the whole computer) and what for (the words in
//! the search box plus the advanced criteria). The walk itself is `nv_core::filesearch`; this file is its state, the
//! worker that runs it, and what the window does with the hits as they arrive.
//!
//! A folder search is the ordinary live filter (nothing here). The other two scopes replace the listing with a search
//! listing of their own (`ListingKind::Search`): `dir` stays the folder the search was started from, and every hit is a
//! real entry (its own path, the size and date the walk saw), so thumbnails, the details panel, opening, rating, copy /
//! move / delete / rename and collections all work on it. The folder view is remembered and comes back with Back, Esc
//! after the walk stopped, or a cleared box.

use crate::app::{App, Msg, NavPoint};
use crate::model::{self, Entry, ListingKind, Show};
use nv_core::criteria::{Criteria, Item, Match};
use nv_core::filesearch::{self, Options};
use nv_core::xmp;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// Most hits one search lists; past it the walk stops and says so.
pub const MAX_HITS: usize = 100_000;
/// Hits are sorted into the list at most this often (the user may be scrolling and opening while the walk runs).
const SORT_EVERY: Duration = Duration::from_millis(333);
/// How much of a file is searched for its XMP rating packet (the same limit the gallery's ratings pass uses).
const XMP_LOOK: u64 = 96 * 1024;
/// Windows' file attribute bits of a file whose data is only online (OneDrive and the like): opening it downloads it.
const ATTR_OFFLINE: u32 = 0x0000_1000;
const ATTR_RECALL_ON_OPEN: u32 = 0x0004_0000;
const ATTR_RECALL_ON_DATA_ACCESS: u32 = 0x0040_0000;

fn is_online_only(attributes: u32) -> bool {
    attributes & (ATTR_OFFLINE | ATTR_RECALL_ON_OPEN | ATTR_RECALL_ON_DATA_ACCESS) != 0
}

/// Where the search looks.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Scope {
    /// The folder on screen only (the ordinary live filter).
    #[default]
    Folder,
    /// It and everything under it.
    Subfolders,
    /// Every fixed and removable drive (never a network drive).
    Computer,
}

impl Scope {
    pub const ALL: [Scope; 3] = [Scope::Folder, Scope::Subfolders, Scope::Computer];

    pub fn id(self) -> &'static str {
        match self {
            Scope::Folder => "folder",
            Scope::Subfolders => "subfolders",
            Scope::Computer => "computer",
        }
    }

    pub fn from_id(v: &str) -> Option<Scope> {
        Scope::ALL.into_iter().find(|s| s.id() == v.trim().to_ascii_lowercase())
    }

    /// The menu line (an English phrase, translated where it is drawn).
    pub fn label(self) -> &'static str {
        match self {
            Scope::Folder => "This folder",
            Scope::Subfolders => "This folder and its subfolders",
            Scope::Computer => "Whole computer",
        }
    }

    /// The scope button's short text.
    pub fn short(self) -> &'static str {
        match self {
            Scope::Folder => "Folder",
            Scope::Subfolders => "Subfolders",
            Scope::Computer => "Computer",
        }
    }

    /// What the empty search box says.
    pub fn placeholder(self) -> &'static str {
        match self {
            Scope::Folder => "Search this folder",
            Scope::Subfolders => "Search with subfolders",
            Scope::Computer => "Search the computer",
        }
    }
}

/// The search in this run: the scope and criteria in force, and how the walk (if one is showing) is doing.
pub struct SearchState {
    pub scope: Scope,
    /// The criteria in force (the advanced dialog's choices).
    pub criteria: Criteria,
    /// What the dialog was last closed with (kept for this run only, so opening it again shows it).
    pub last_criteria: Criteria,
    /// Counts every walk started: messages of an older one are dropped.
    pub gen: u64,
    pub running: bool,
    pub cancel: Option<Arc<AtomicBool>>,
    /// Hits that passed the criteria (before the Show filter).
    pub found: usize,
    /// Hits in the listing.
    pub listed: usize,
    pub folders: u64,
    pub unreadable: u64,
    /// Online-only files a criteria left unopened.
    pub online: u64,
    /// Hits the Show filter hides.
    pub hidden: usize,
    /// The Show filter the walk counted with.
    pub show: Show,
    /// The walk was stopped by the user (Esc).
    pub stopped: bool,
    /// The walk ended by itself.
    pub done: bool,
    /// The walk was stopped at [`MAX_HITS`].
    pub capped: bool,
    pub current: PathBuf,
    /// The folder view the search started from: Back and Esc return to it.
    pub origin: Option<NavPoint>,
    /// Paths that were listed and are gone (deleted or moved away): an undo that brings one back lists it again.
    pub gone: HashSet<PathBuf>,
    /// How many hits the facts pass knows (a new hit starts it over, so late hits get their facts too).
    pub facts_known: usize,
    /// How long the last re-sort took: the next one waits at least 5 times that.
    pub last_cost: Duration,
    sort_at: Option<Instant>,
    sort_waiting: bool,
}

impl Default for SearchState {
    fn default() -> Self {
        SearchState {
            scope: Scope::Folder,
            criteria: Criteria::default(),
            last_criteria: Criteria::default(),
            gen: 0,
            running: false,
            cancel: None,
            found: 0,
            listed: 0,
            folders: 0,
            unreadable: 0,
            online: 0,
            hidden: 0,
            show: Show::Media,
            stopped: false,
            done: false,
            capped: false,
            current: PathBuf::new(),
            origin: None,
            gone: HashSet::new(),
            facts_known: 0,
            last_cost: Duration::ZERO,
            sort_at: None,
            sort_waiting: false,
        }
    }
}

impl SearchState {
    /// Is a search showing (running, or its results)?
    pub fn active(&self) -> bool {
        self.running || self.done || self.stopped
    }

    /// The search line for the status bar, or None when no search is showing.
    pub fn status(&self) -> Option<String> {
        if !self.active() {
            return None;
        }
        let n = |v: u64| thousands(v);
        let mut s = if self.running {
            nv_text::tf("search.running", &[&n(self.folders), &n(self.found as u64), &self.current.display().to_string()])
        } else if self.stopped {
            nv_text::tf("search.stopped", &[&n(self.found as u64)])
        } else if self.capped {
            nv_text::tf("search.capped", &[&n(MAX_HITS as u64)])
        } else {
            nv_text::tf("search.done", &[&n(self.found as u64), &n(self.folders)])
        };
        if self.unreadable > 0 {
            s += &format!(" · {}", nv_text::tf("search.unreadable", &[&n(self.unreadable)]));
        }
        if self.hidden > 0 {
            s += &format!(" · {}", nv_text::tf("search.hidden_by_show", &[&n(self.found as u64), &n(self.hidden as u64), &nv_text::tr(self.show.label())]));
        }
        if self.online > 0 {
            s += &format!(" · {}", nv_text::tf("search.online_only", &[&n(self.online)]));
        }
        Some(s)
    }

    /// Nothing of an old search is left (a folder was opened).
    fn clear_results(&mut self) {
        self.running = false;
        self.done = false;
        self.stopped = false;
        self.capped = false;
        self.found = 0;
        self.listed = 0;
        self.folders = 0;
        self.unreadable = 0;
        self.online = 0;
        self.hidden = 0;
        self.current.clear();
        self.gone.clear();
        self.facts_known = 0;
        self.sort_at = None;
        self.sort_waiting = false;
    }
}

/// "1,234": a count as people read it.
pub fn thousands(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// The roots a computer search walks: the drives `filesearch` finds, or what a test gave in `NUGALLERY_TEST_ROOTS`
/// ("path;path") so a script never walks the real computer.
fn computer_roots() -> Vec<PathBuf> {
    if let Some(v) = std::env::var_os("NUGALLERY_TEST_ROOTS") {
        let list: Vec<PathBuf> = v.to_string_lossy().split(';').filter(|s| !s.trim().is_empty()).map(|s| PathBuf::from(s.trim())).collect();
        if !list.is_empty() {
            return list;
        }
    }
    filesearch::computer_roots()
}

/// A walk entry as the gallery lists it: the size and date come from the walk (no second stat).
pub fn to_entry(e: &filesearch::Entry) -> Entry {
    let ext = if e.is_dir { String::new() } else { e.path.extension().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default() };
    let kind = if e.is_dir { model::Kind::Folder } else { model::kind_of_ext(&ext) };
    Entry { id: model::path_id(&e.path), path: e.path.clone(), name: e.name.clone(), ext, kind, size: e.size, modified: e.modified.unwrap_or(0) }
}

/// Size and date of a path, or None when it is gone (a listed hit that no longer exists).
fn stat_file(p: &Path) -> Option<(u64, i64)> {
    let m = std::fs::metadata(p).ok()?;
    Some((m.len(), m.modified().ok().map(nv_core::batch::unix_of).unwrap_or(0)))
}

/// The file's facts (dimensions, length, fps, codec, keywords), read the same way the details view reads them.
fn read_facts(path: &Path) -> nv_core::facts::Facts {    nv_core::facts::read(path, &|p| {
        nv_win::props::read(p)
            .map(|fields| {
                fields
                    .into_iter()
                    .filter(|(f, _)| *f == nv_win::props::Field::Keywords)
                    .flat_map(|(_, v)| v.split(';').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect::<Vec<_>>())
                    .collect()
            })
            .unwrap_or_default()
    })
}

/// The walk, on its own thread: `filesearch` hands over batches; each candidate is tested for the costly criteria
/// (facts / rating sidecar) and only a Yes is sent to the window. Online-only files are never opened.
///
/// The costly part runs on a few reader threads: the walker puts candidates in a bounded queue (it waits when it is
/// full, so memory stays bounded) and the readers open them. Everything shared - the hits, the counters, the cap -
/// is under one lock, so the numbers are exact whatever the order. The final `done` message is sent even when the
/// walk (or a reader) panics: `catch_unwind` around the run, and the readers are always joined.
#[allow(clippy::too_many_arguments)]
fn walk(gen: u64, roots: Vec<PathBuf>, crit: Criteria, show: Show, filter_show: bool, show_hidden: bool, cancel: Arc<AtomicBool>, tx: mpsc::Sender<Msg>, wake: Arc<dyn Fn() + Send + Sync>) {
    let opts = Options { show_hidden, ..Options::default() };
    // A test can slow the walk down (ms per entry) so a script can stop it while it runs.
    let delay: Option<u64> = std::env::var("NUGALLERY_TEST_WALK_MS").ok().and_then(|v| v.parse().ok());
    let filter = |e: &filesearch::Entry| -> bool {
        if cancel.load(Ordering::Relaxed) {
            return false;
        }
        if let Some(ms) = delay {
            std::thread::sleep(Duration::from_millis(ms));
        }
        crit.name_only(&Item::from_entry(e)) != Match::No
    };
    let costly = crit.needs_facts() || crit.needs_meta();
    let pipe = Arc::new(Pipe {
        state: Mutex::new(PipeState {
            queue: VecDeque::new(),
            quit: false,
            pending: Vec::new(),
            last_send: Instant::now(),
            folders: 0,
            unreadable: 0,
            current: PathBuf::new(),
            found: 0,
            hidden: 0,
            online: 0,
            capped: false,
            show,
            filter_show,
            gen,
            tx,
            wake,
            cancel: cancel.clone(),
        }),
        room: Condvar::new(),
        work: Condvar::new(),
    });
    let readers: Vec<std::thread::JoinHandle<()>> = if costly {
        (0..READERS)
            .map(|_| {
                let (pipe, crit) = (pipe.clone(), crit.clone());
                std::thread::spawn(move || reader(&pipe, &crit))
            })
            .collect()
    } else {
        Vec::new()
    };
    // One file can take a while to open (a big video, a slow disk): this keeps the status line moving meanwhile.
    let ticker_stop = Arc::new(AtomicBool::new(false));
    let ticker = costly.then(|| {
        let (pipe, stop) = (pipe.clone(), ticker_stop.clone());
        std::thread::spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                std::thread::sleep(PROGRESS_EVERY);
                let mut st = pipe.state.lock().unwrap_or_else(|p| p.into_inner());
                if !st.quit {
                    st.maybe_send(false);
                }
            }
        })
    });
    // A panic anywhere in the walk is caught here: the search still gets its last word below.
    let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        filesearch::run(&roots, &opts, &filter, &cancel, &mut |batch: filesearch::Batch| {
            let mut st = pipe.state.lock().unwrap_or_else(|p| p.into_inner());
            st.folders = batch.progress.folders_read;
            st.unreadable = batch.progress.unreadable;
            if !batch.progress.current.as_os_str().is_empty() {
                st.current = batch.progress.current.clone();
            }
            for e in batch.hits {
                if st.capped || cancel.load(Ordering::Relaxed) {
                    break;
                }
                if costly {
                    // Bounded: the walker waits here while the readers catch up (and says how it is doing).
                    while st.queue.len() >= QUEUE_MAX && !st.capped {
                        st.maybe_send(false);
                        let (guard, _) = pipe.room.wait_timeout(st, Duration::from_millis(100)).unwrap_or_else(|p| p.into_inner());
                        st = guard;
                    }
                    if st.capped {
                        break;
                    }
                    st.queue.push_back(e);
                    pipe.work.notify_one();
                } else {
                    st.accept(to_entry(&e));
                }
            }
            st.maybe_send(false);
        });
    }));
    let _ = run;
    {
        let mut st = pipe.state.lock().unwrap_or_else(|p| p.into_inner());
        st.quit = true;
        pipe.work.notify_all();
        pipe.room.notify_all();
    }
    for h in readers {
        let _ = h.join();
    }
    ticker_stop.store(true, Ordering::Relaxed);
    if let Some(t) = ticker {
        let _ = t.join();
    }
    let mut st = pipe.state.lock().unwrap_or_else(|p| p.into_inner());
    st.send(true);
}

/// Most candidates waiting between the walker and the readers (the memory of a whole-computer search stays bounded).
const QUEUE_MAX: usize = 2000;
/// Reader threads for the costly part (at most 3, like the facts pool).
const READERS: usize = 3;
/// The status line moves at least this often while candidates are opened.
const PROGRESS_EVERY: Duration = Duration::from_millis(300);
/// Hits in one message at most.
const BATCH_HITS: usize = 200;

/// What the walker, the readers and the window share.
struct Pipe {
    state: Mutex<PipeState>,
    /// The walker waits here for room in the queue.
    room: Condvar,
    /// The readers wait here for candidates.
    work: Condvar,
}

struct PipeState {
    queue: VecDeque<filesearch::Entry>,
    /// No more candidates will come: the readers end when the queue is empty.
    quit: bool,
    pending: Vec<Entry>,
    last_send: Instant,
    folders: u64,
    unreadable: u64,
    current: PathBuf,
    found: usize,
    hidden: usize,
    online: u64,
    capped: bool,
    show: Show,
    /// Does the Show filter apply to the hits? Not when the criteria names types or extensions.
    filter_show: bool,
    gen: u64,
    tx: mpsc::Sender<Msg>,
    wake: Arc<dyn Fn() + Send + Sync>,
    cancel: Arc<AtomicBool>,
}

impl PipeState {
    fn send(&mut self, done: bool) {
        let hits = std::mem::take(&mut self.pending);
        let _ = self.tx.send(Msg::SearchHits {
            gen: self.gen,
            hits,
            folders: self.folders,
            unreadable: self.unreadable,
            current: self.current.clone(),
            found: self.found,
            hidden: self.hidden,
            online: self.online,
            capped: self.capped,
            done,
        });
        (self.wake)();
        self.last_send = Instant::now();
    }

    /// Send what is due: a full batch, the progress after a while, or everything (`force`).
    fn maybe_send(&mut self, force: bool) {
        if force || self.pending.len() >= BATCH_HITS || self.last_send.elapsed() >= PROGRESS_EVERY {
            self.send(false);
        }
    }

    /// One candidate passed the criteria: count it (or count it as hidden by Show) and keep the cap.
    fn accept(&mut self, e: Entry) {
        if self.capped {
            return;
        }
        if self.filter_show && !e.is_dir() && !self.show.accepts(&e) {
            self.hidden += 1;
        }
        self.found += 1;
        self.pending.push(e);
        if self.found >= MAX_HITS {
            self.capped = true;
            self.cancel.store(true, Ordering::Relaxed);
        }
    }
}

/// A reader thread: opens the candidates that need facts / the rating sidecar, one at a time, and lists the Yes.
fn reader(pipe: &Pipe, crit: &Criteria) {
    let needs_facts = crit.needs_facts();
    let needs_meta = crit.needs_meta();
    loop {
        let job = {
            let mut st = pipe.state.lock().unwrap_or_else(|p| p.into_inner());
            loop {
                if let Some(e) = st.queue.pop_front() {
                    pipe.room.notify_one();
                    break Some(e);
                }
                if st.quit {
                    break None;
                }
                st.maybe_send(false);
                let (guard, _) = pipe.work.wait_timeout(st, Duration::from_millis(100)).unwrap_or_else(|p| p.into_inner());
                st = guard;
            }
        };
        let Some(e) = job else { break };
        let cancel = pipe.state.lock().unwrap_or_else(|p| p.into_inner()).cancel.clone();
        // Stopped or capped: the rest of the queue is dropped without opening a file.
        if cancel.load(Ordering::Relaxed) {
            continue;
        }
        {
            // The status line says which folder is being read now.
            let mut st = pipe.state.lock().unwrap_or_else(|p| p.into_inner());
            st.current = e.path.parent().map(|p| p.to_path_buf()).unwrap_or_default();
            st.maybe_send(false);
        }
        if is_online_only(e.attributes) {
            let mut st = pipe.state.lock().unwrap_or_else(|p| p.into_inner());
            st.online += 1;
            st.maybe_send(false);
            continue;
        }
        // A decoder may panic on a broken file: that candidate is simply no hit, the reader lives on.
        let yes = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let facts = if needs_facts { read_facts(&e.path) } else { nv_core::facts::Facts::default() };
            let meta = if needs_meta { xmp::read_within(&e.path, XMP_LOOK) } else { xmp::Meta::default() };
            crit.matches(&Item::from_entry(&e), Some(&facts), Some(&meta)).is_yes()
        }))
        .unwrap_or(false);
        if cancel.load(Ordering::Relaxed) {
            continue;
        }
        if yes {
            let mut st = pipe.state.lock().unwrap_or_else(|p| p.into_inner());
            st.accept(to_entry(&e));
            st.maybe_send(false);
        }
    }
}

impl App {
    fn search_roots(&self, scope: Scope) -> Vec<PathBuf> {
        match scope {
            Scope::Folder => Vec::new(),
            Scope::Subfolders => vec![self.real_dir().unwrap_or_else(|| self.listing.dir.clone())],
            Scope::Computer => computer_roots(),
        }
    }

    /// The criteria the walk tests: the advanced ones plus every word in the search box.
    pub fn search_criteria_in_force(&self) -> Criteria {
        let mut c = self.search.criteria.clone();
        c.name.extend(self.listing.search.split_whitespace().map(|w| w.to_string()));
        c
    }

    /// Put the criteria in force on the listing: as the live filter of a folder, or as a fresh walk.
    fn apply_search(&mut self) {
        match self.search.scope {
            Scope::Folder => {
                self.sync_criteria();
                self.rearrange_keeping_focus();
            }
            _ => self.start_walk(self.search.scope),
        }
    }

    /// The one place criteria change: `search.criteria` (what the chip and the dialog say) and `listing.criteria`
    /// (what really filters) are set together, so they can never disagree.
    pub fn set_search_criteria(&mut self, c: Criteria) {
        self.listing.criteria = (!c.is_empty()).then(|| c.clone());
        self.search.criteria = c;
        // A criteria that needs facts (a width, a codec ...) must start the details reader in every view.
        self.sync_facts();
    }

    /// Put `search.criteria` on the listing again (after something dropped `listing.criteria`).
    pub fn sync_criteria(&mut self) {
        let c = self.search.criteria.clone();
        self.set_search_criteria(c);
    }

    /// A scope chosen (the scope button, the menu, the dialog): saved, and put to work when there is something to look for.
    pub fn choose_scope(&mut self, scope: Scope) {
        self.search.scope = scope;
        self.persist.search_scope = scope;
        self.persist.save();
        if scope == Scope::Folder {
            if self.listing.is_search() {
                // The folder comes back with the words and criteria still working as its live filter.
                self.leave_search(true, true);
            }
            self.sync_criteria();
            self.rearrange_keeping_focus();
        } else if !self.listing.search.trim().is_empty() || !self.search.criteria.is_empty() {
            self.start_walk(scope);
        }
        nv_win::invalidate(self.hwnd);
    }

    /// Start (or start over) the walk of `scope` from the folder on screen.
    pub fn start_walk(&mut self, scope: Scope) {
        if scope == Scope::Folder {
            return;
        }
        // The 400 ms typing rest is over: this walk is the one the user asked for.
        nv_win::kill_timer(self.hwnd, crate::app::TIMER_SEARCH);
        let roots = self.search_roots(scope);
        if roots.is_empty() {
            self.toast("There is no folder to search here");
            return;
        }
        if !self.listing.is_search() {
            self.search.origin = Some(self.nav_point());
        }
        if let Some(old) = self.search.cancel.take() {
            old.store(true, Ordering::Relaxed); // a walk that was still running stops now
        }
        self.search.gen += 1;
        let gen = self.search.gen;
        let cancel = Arc::new(AtomicBool::new(false));
        self.search.cancel = Some(cancel.clone());
        self.search.running = true;
        self.search.done = false;
        self.search.stopped = false;
        self.search.capped = false;
        self.search.found = 0;
        self.search.listed = 0;
        self.search.folders = 0;
        self.search.unreadable = 0;
        self.search.online = 0;
        self.search.hidden = 0;
        self.search.facts_known = 0;
        self.search.gone.clear();
        self.search.show = self.listing.show;
        self.search.sort_at = None;
        self.search.sort_waiting = false;
        self.search.current = roots.first().cloned().unwrap_or_default();
        // The folder's own watcher has nothing to say about a listing from many folders: off until it is back.
        self.stop_watch(crate::watch::WatchState::Off);
        // A folder read still on its way must not replace the results.
        self.scan_gen += 1;
        self.loading = None;
        self.listing.kind = ListingKind::Search;
        self.listing.collection = None;
        self.listing.missing.clear();
        self.listing.search_root = self.listing.dir.clone();
        self.listing.search_relative = scope == Scope::Subfolders;
        self.listing.clear_entries();
        self.sync_criteria(); // the walk tests it and the listing shows the same
        self.sel = model::Selection::default();
        self.scroll = 0.0;
        let crit = self.search_criteria_in_force();
        // When the criteria names types or extensions, Show does not apply to the hits (a document asked for must
        // not be hidden by "pictures only").
        let filter_show = crit.kinds.is_empty() && crit.extensions.is_empty();
        let (show, hidden) = (self.listing.show, self.persist.hidden);
        let (tx, wake) = (self.tx.clone(), self.wake.clone());
        std::thread::spawn(move || walk(gen, roots, crit, show, filter_show, hidden, cancel, tx, wake));
        self.update_title();
        nv_win::invalidate(self.hwnd);
    }

    /// Esc in the box or in the list: stop a running walk (the hits stay), or leave the results.
    pub fn search_escape(&mut self) {
        if self.search.running {
            self.stop_search();
        } else if self.listing.is_search() {
            self.leave_search(true, false);
        }
    }

    /// Stop the walk, keeping what was found.
    pub fn stop_search(&mut self) {
        if !self.search.running {
            return;
        }
        nv_win::kill_timer(self.hwnd, crate::app::TIMER_SEARCH); // no typing rest may start it again
        if let Some(c) = &self.search.cancel {
            c.store(true, Ordering::Relaxed);
        }
        self.search.running = false;
        self.search.stopped = true;
        self.update_title();
        nv_win::invalidate(self.hwnd);
    }

    /// Forget the search (its walk is cancelled), without touching the listing. The criteria and the words are the
    /// caller's business (`set_search_criteria` keeps them in step).
    pub(crate) fn end_search(&mut self) {
        if let Some(c) = &self.search.cancel {
            c.store(true, Ordering::Relaxed);
        }
        self.search.gen += 1; // late batches are for an older search now
        self.search.cancel = None;
        self.search.origin = None;
        self.search.clear_results();
        self.listing.kind = ListingKind::Folder;
        self.listing.search_root.clear();
        self.listing.search_relative = false;
    }

    /// Leave the results and show the folder again (Esc, Back, a cleared box). `restore_view` puts the scroll and
    /// the selection back the way they were; `keep_filters` keeps the words and the criteria working as the
    /// folder's live filter (choosing "This folder" does, Esc and Back do not).
    pub fn leave_search(&mut self, restore_view: bool, keep_filters: bool) {
        if !self.listing.is_search() {
            return;
        }
        let dir = self.listing.dir.clone();
        let origin = self.search.origin.take();
        let words = std::mem::take(&mut self.listing.search);
        self.end_search();
        if keep_filters {
            self.listing.search = words;
        } else {
            self.listing.search.clear();
            self.set_search_criteria(Criteria::default());
        }
        self.active = None;
        self.start_scan(dir, Vec::new(), false);
        if restore_view {
            self.restore = origin;
        }
        self.update_title();
    }

    /// A batch of hits from the walk.
    #[allow(clippy::too_many_arguments)]
    pub fn on_search_hits(&mut self, gen: u64, hits: Vec<Entry>, folders: u64, unreadable: u64, current: PathBuf, found: usize, hidden: usize, online: u64, capped: bool, done: bool) {
        if gen != self.search.gen {
            return;
        }
        self.search.folders = folders;
        self.search.unreadable = unreadable;
        if !current.as_os_str().is_empty() {
            self.search.current = current;
        }
        self.search.found = found;
        self.search.hidden = hidden;
        self.search.online = online;
        self.search.capped |= capped;
        let any_hits = !hits.is_empty();
        if any_hits {
            let had_focus = self.sel.cursor.is_some();
            self.listing.all.extend(hits);
            // Batches already on their way when the cap stopped the walk can be a few over: the cap holds.
            if self.listing.all.len() > MAX_HITS {
                self.listing.all.truncate(MAX_HITS);
            }
            self.search.listed = self.listing.all.len();
            if !had_focus && !self.listing.all.is_empty() {
                self.sel.cursor = Some(0);
                self.sel.anchor = Some(0);
            }
            self.sort_hits(false);
            self.request_thumbs();
            self.restart_facts_if_needed();
            self.sync_facts();
            nv_win::invalidate(self.hwnd);
        }
        if done {
            self.search.running = false;
            self.search.done = true;
            self.sort_hits(true);
            self.start_ratings();
            self.start_hashes();
            self.restart_facts_if_needed();
            self.sync_facts();
        }
        if done || any_hits {
            self.update_title();
        }
    }

    /// The facts pass finished what it knew and more hits came: start it over (the run's cache makes the known
    /// files cheap), so hits that arrived later get their facts too.
    fn restart_facts_if_needed(&mut self) {
        if self.facts.done && self.listing.all.len() > self.search.facts_known {
            self.search.facts_known = self.listing.all.len();
            self.facts = Default::default();
        }
    }

    /// Put the hits in order, at most every [`SORT_EVERY`] (or now when `force`): the focused item and the scroll stay.
    /// The wait grows with the work: never more often than once per 5 times the time the last sort took.
    fn sort_hits(&mut self, force: bool) {
        let every = SORT_EVERY.max(self.search.last_cost.saturating_mul(5));
        let due = force || self.search.sort_at.map(|t| t.elapsed() >= every).unwrap_or(true);
        if !due {
            self.search.sort_waiting = true;
            return;
        }
        self.search.sort_at = Some(Instant::now());
        self.search.sort_waiting = false;
        let focused = self.sel.cursor.and_then(|c| self.listing.get(c)).map(|e| e.id);
        let scroll = self.scroll;
        let t0 = Instant::now();
        self.listing.rearrange();
        self.search.last_cost = t0.elapsed();
        if let Some(id) = focused {
            if let Some(pos) = self.listing.position_of(id) {
                self.sel.cursor = Some(pos);
                self.sel.anchor = Some(pos);
            }
        }
        // The focused item may be gone (another filter cut it): keep the focus inside the list.
        self.sel.cursor = match (self.listing.len(), self.sel.cursor) {
            (0, _) => None,
            (n, Some(c)) => Some(c.min(n - 1)),
            (_, None) => None,
        };
        self.scroll = scroll;
        self.clamp_scroll();
        self.queue_new_facts();
    }

    /// A hit was renamed: its line follows the new path (the search does not have to run again).
    pub fn rename_hit(&mut self, old: &Path, new: &Path) {
        let old_id = model::path_id(old);
        for e in &mut self.listing.all {
            if e.path == old {
                e.path = new.to_path_buf();
                e.name = new.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                e.ext = new.extension().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default();
                e.kind = model::kind_of_ext(&e.ext);
                e.id = model::path_id(new);
            }
        }
        if self.sel.ids.remove(&old_id) {
            self.sel.ids.insert(model::path_id(new));
        }
        self.rearrange_keeping_focus();
    }

    /// F5 / the Refresh command: a folder is read again; a search runs again (the operations only re-check, see
    /// `refresh_search`, and never start a walk).
    pub fn refresh_all(&mut self) {
        if self.listing.is_search() {
            self.start_walk(self.search.scope);
        } else {
            self.refresh(Vec::new());
        }
    }

    /// A listed entry checked again: `None` means the file is gone.
    pub fn refresh_search(&mut self, select: Vec<PathBuf>) {
        if !self.listing.is_search() {
            return;
        }
        // What can have changed: the paths given, and everything in the folders of the picked entries (a delete
        // or move takes them away, an undo may put them back).
        let mut check: HashSet<PathBuf> = select.into_iter().collect();
        let mut folders: HashSet<PathBuf> = check.iter().filter_map(|p| p.parent().map(|d| d.to_path_buf())).collect();
        for e in self.sel.entries(&self.listing) {
            check.insert(e.path.clone());
            if let Some(d) = e.path.parent() {
                folders.insert(d.to_path_buf());
            }
        }
        let mut paths: Vec<PathBuf> = self
            .listing
            .all
            .iter()
            .filter(|e| check.contains(&e.path) || e.path.parent().map(|d| folders.contains(d)).unwrap_or(false))
            .map(|e| e.path.clone())
            .collect();
        // An undo can bring back a hit that left the list: it is checked too.
        paths.extend(self.search.gone.iter().cloned());
        paths.sort();
        paths.dedup();
        if paths.is_empty() {
            return;
        }
        let gen = self.search.gen;
        if paths.len() <= 200 {
            let items = paths.iter().map(|p| (p.clone(), stat_file(p))).collect();
            self.on_search_checked(gen, items);
        } else {
            // Many entries in the folders concerned: the disk is read off the UI thread.
            let (tx, wake) = (self.tx.clone(), self.wake.clone());
            std::thread::spawn(move || {
                let items: Vec<(PathBuf, Option<(u64, i64)>)> = paths.iter().map(|p| (p.clone(), stat_file(p))).collect();
                let _ = tx.send(Msg::SearchChecked { gen, items });
                wake();
            });
        }
    }

    /// The stat results of `refresh_search`: gone hits leave the list (the next one gets the focus), changed ones
    /// take their new size and date, and an undone one comes back. Nothing is added that was not there.
    pub fn on_search_checked(&mut self, gen: u64, items: Vec<(PathBuf, Option<(u64, i64)>)>) {
        if gen != self.search.gen || !self.listing.is_search() {
            return;
        }
        // The view as it is now: its indices are stale the moment `all` changes, so the ids in view order and the
        // cursor's place in it are taken first.
        let view_ids: Vec<u64> = self.listing.view.iter().map(|&k| self.listing.all[k].id).collect();
        let cursor_pos = self.sel.cursor.filter(|c| *c < view_ids.len());
        let mut gone_paths: HashSet<PathBuf> = HashSet::new();
        let mut changed_paths: Vec<PathBuf> = Vec::new();
        let mut readd: Vec<(PathBuf, u64, i64)> = Vec::new();
        for (path, now) in items {
            match now {
                Some((size, modified)) => match self.listing.all.iter_mut().find(|e| e.path == path) {
                    Some(e) => {
                        if e.size != size || e.modified != modified {
                            e.size = size;
                            e.modified = modified;
                            changed_paths.push(path);
                        }
                    }
                    // An undo can bring back a hit that left the list: it is listed again.
                    None => {
                        if self.search.gone.contains(&path) {
                            readd.push((path, size, modified));
                        }
                    }
                },
                None => {
                    if self.listing.all.iter().any(|e| e.path == path) {
                        gone_paths.insert(path);
                    }
                }
            }
        }
        if gone_paths.is_empty() && changed_paths.is_empty() && readd.is_empty() {
            return;
        }
        if !gone_paths.is_empty() {
            // One pass over `all` for every gone path (a whole-computer search has 100 000 entries): never a
            // search and a remove per path.
            for p in &gone_paths {
                self.sel.ids.remove(&model::path_id(p));
            }
            self.listing.all.retain(|e| !gone_paths.contains(&e.path));
            self.search.gone.extend(gone_paths);
        }
        for (path, size, modified) in readd {
            self.search.gone.remove(&path);
            let mut e = model::entry_of_path(&path);
            e.size = size;
            e.modified = modified;
            self.listing.all.push(e);
        }
        // The view is made again before anything reads it by an old index.
        self.listing.rearrange();
        // The focus: the first entry at or after the old place that still exists, else the last one that does.
        if let Some(pos) = cursor_pos {
            let at: HashMap<u64, usize> = self.listing.view.iter().enumerate().map(|(i, &k)| (self.listing.all[k].id, i)).collect();
            let target = view_ids[pos..].iter().find(|id| at.contains_key(id)).or_else(|| view_ids[..pos].iter().rev().find(|id| at.contains_key(id)));
            if let Some(id) = target {
                self.sel.cursor = at.get(id).copied();
                self.sel.anchor = self.sel.cursor;
            }
        }
        if !changed_paths.is_empty() {
            // The pass starts over for them: the run's cache answers for every other hit.
            self.facts = Default::default();
        }
        for p in changed_paths {
            // What was read about it (facts, thumbnail, preview) is stale now.
            self.forget_rewritten(&[p]);
        }
        self.restart_facts_if_needed();
        self.sync_facts();
        self.request_thumbs();
        self.update_title();
        nv_win::invalidate(self.hwnd);
    }

    /// The 400 ms rest after typing in a "subfolders" search: start the walk when there are at least 2 letters.
    pub fn search_typing_timer(&mut self) {
        if self.search.scope != Scope::Subfolders {
            return;
        }
        let Some(a) = self.active.as_ref().filter(|a| a.focus == crate::app::Focus::Search) else { return };
        if a.ti.text().trim().chars().count() >= 2 {
            self.start_walk(Scope::Subfolders);
        }
    }

    /// The search box's Enter: a folder search filters at once; the other scopes start the walk (an empty box
    /// there means everything).
    pub fn search_commit(&mut self) {
        if self.search.scope == Scope::Folder && self.listing.search.trim().is_empty() && self.search.criteria.is_empty() {
            return;
        }
        self.apply_search();
    }

    /// The ✕ on the criteria line: no criteria any more.
    pub fn clear_criteria(&mut self) {
        self.search.last_criteria = Criteria::default();
        self.set_search_criteria(Criteria::default());
        if self.listing.is_search() {
            self.start_walk(self.search.scope);
        } else {
            self.rearrange_keeping_focus();
        }
        nv_win::invalidate(self.hwnd);
    }

    /// "Clear search": the box empty, no criteria, and the folder back (its view as it was).
    pub fn clear_search(&mut self) {
        self.active = None;
        self.listing.search.clear();
        self.search.last_criteria = Criteria::default();
        self.set_search_criteria(Criteria::default());
        if self.listing.is_search() {
            self.leave_search(true, false);
        } else {
            self.rearrange_keeping_focus();
        }
        nv_win::invalidate(self.hwnd);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Kind;

    #[test]
    fn counts_read_like_people_write_them() {
        assert_eq!(thousands(0), "0");
        assert_eq!(thousands(999), "999");
        assert_eq!(thousands(1234), "1,234");
        assert_eq!(thousands(100000), "100,000");
        assert_eq!(thousands(1234567), "1,234,567");
    }

    #[test]
    fn scopes_round_trip_and_say_where_they_look() {
        for s in Scope::ALL {
            assert_eq!(Scope::from_id(s.id()), Some(s));
            assert!(!s.label().is_empty() && !s.short().is_empty() && !s.placeholder().is_empty());
        }
        assert_eq!(Scope::from_id("somewhere"), None);
        assert_eq!(Scope::default(), Scope::Folder);
    }

    #[test]
    fn a_walk_entry_becomes_a_real_gallery_entry() {
        let e = filesearch::Entry { path: PathBuf::from(r"C:\pics\a\b.JPG"), name: "b.JPG".into(), is_dir: false, size: 7, modified: Some(1_700_000_000), attributes: 0 };
        let g = to_entry(&e);
        assert_eq!((g.name.as_str(), g.ext.as_str(), g.kind, g.size, g.modified), ("b.JPG", "jpg", Kind::Picture, 7, 1_700_000_000));
        assert_eq!(g.id, model::path_id(&e.path));
        let d = filesearch::Entry { is_dir: true, path: PathBuf::from(r"C:\pics\a"), name: "a".into(), size: 0, modified: None, attributes: 0 };
        let g = to_entry(&d);
        assert!(g.is_dir() && g.ext.is_empty() && g.modified == 0);
    }

    #[test]
    fn the_status_line_follows_the_walk() {
        let mut st = SearchState::default();
        assert!(st.status().is_none(), "no search, no line");
        assert!(!st.active());
        st.running = true;
        st.folders = 1234;
        st.found = 56;
        st.current = PathBuf::from(r"C:\Users\me");
        // The words come from the language files (not edited here): the line is there and grows with what it says.
        let running = st.status().expect("a line while walking");
        assert!(!running.is_empty());
        st.unreadable = 12;
        let with_unreadable = st.status().unwrap();
        assert!(with_unreadable.len() > running.len(), "an unreadable folder count is added: {with_unreadable}");
        st.running = false;
        st.stopped = true;
        assert!(st.status().is_some());
        st.stopped = false;
        st.done = true;
        let line = st.status().unwrap();
        assert!(!line.is_empty());
        assert!(st.active(), "the results stay");
        st.done = false;
        assert!(st.status().is_none(), "nothing of it stays once it is gone");
    }

    #[test]
    fn online_only_files_are_recognised_by_their_attributes() {
        assert!(is_online_only(0x1000));
        assert!(is_online_only(0x40000));
        assert!(is_online_only(0x400000));
        assert!(!is_online_only(0x20));
    }
}
