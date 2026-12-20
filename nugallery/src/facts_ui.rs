//! Reading what the files of the folder are (dimensions, length, fps, frames, codec, tags) in the background, for the
//! details view's columns and for sorting by them. A small pool of threads reads files one at a time; the rows on the
//! screen go first, the rest of the folder follows in view order. Nothing here blocks the window: results arrive as
//! messages (`Msg::Facts`) and are put in the listing in chunks.
//!
//! A file read once is not read again while its size and date stay the same (`facts_cache`, kept for the run); a file
//! that changed is read again (a new folder read gives new sizes and dates, and `forget_rewritten` drops it at once).
//! Online-only OneDrive files are never opened: their facts stay unknown.

use crate::app::{App, Msg};
use crate::columns::Col;
use crate::model::Kind;
use crate::state::ViewMode;
use nv_core::facts::Facts;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// How many files go into one result chunk at most ...
const CHUNK_FILES: usize = 100;
/// ... or how long a chunk may take to fill, whichever comes first (the window never waits for a big folder).
const CHUNK_MS: u128 = 100;
/// Reading threads: a slow or stuck file must not stop the others, and a hard disk likes a short queue.
const THREADS: usize = 3;
/// The most entries the run's cache keeps (id -> size, date, facts): past it the oldest reads are forgotten.
const CACHE_MAX: usize = 50_000;
/// How often the list is re-sorted at most while facts arrive for a sort by a fact column.
const SORT_EVERY: Duration = Duration::from_millis(333);
/// Windows' file attribute bits of a file whose data is only online (OneDrive): reading it would download it.
const ATTR_OFFLINE: u32 = 0x0000_1000;
const ATTR_RECALL_ON_OPEN: u32 = 0x0004_0000;
const ATTR_RECALL_ON_DATA_ACCESS: u32 = 0x0040_0000;

/// The state of the background reading for the folder on screen.
pub struct FactsState {
    /// The scan generation it belongs to (0 = none started).
    pub gen: u64,
    pub done: bool,
    /// Files whose facts are known (from the cache at the start, then one per result).
    pub read: usize,
    /// Files in the folder that can have facts.
    pub total: usize,
    /// Set when the folder changes: the readers drop what they were doing.
    pub cancel: Arc<AtomicBool>,
    /// Entry ids given to the readers for this folder (so none is read twice).
    pub requested: HashSet<u64>,
    /// Every id this pass has taken in (queued or handed to a reader): what `queue_new_facts` checks so a file
    /// that comes into view later is added exactly once.
    pub queued: HashSet<u64>,
    /// When the list was last re-sorted for arriving facts.
    sort_at: Option<Instant>,
    /// Facts arrived while the list could not be re-sorted (too soon, or the user is dragging).
    sort_waiting: bool,
}

impl Default for FactsState {
    fn default() -> Self {
        FactsState { gen: 0, done: false, read: 0, total: 0, cancel: Arc::new(AtomicBool::new(false)), requested: HashSet::new(), queued: HashSet::new(), sort_at: None, sort_waiting: false }
    }
}

impl FactsState {
    /// Is detail text still being read for the folder on screen?
    pub fn running(&self) -> bool {
        self.gen != 0 && !self.done
    }
}

/// One file for a reader.
#[derive(Clone)]
pub struct Job {
    pub gen: u64,
    pub id: u64,
    pub path: PathBuf,
}

/// One file's facts on their way to the window.
pub struct FactItem {
    pub id: u64,
    /// The size and date the reader found; None when the file is gone (a collection may hold paths that are not there).
    pub meta: Option<(u64, i64)>,
    pub facts: Facts,
}

/// The shared queue between the window and the reading threads.
struct PoolInner {
    queue: Mutex<Queues>,
    cond: Condvar,
    /// The cancel flag of the run in the queue (one per folder read).
    cancel: Mutex<Arc<AtomicBool>>,
    /// The folder read the queued files belong to.
    gen: AtomicU64,
    tx: mpsc::Sender<Msg>,
    wake: Arc<dyn Fn() + Send + Sync>,
}

#[derive(Default)]
struct Queues {
    /// Rows on the screen: read before anything else (the newest ones at the front).
    priority: VecDeque<Job>,
    rest: VecDeque<Job>,
    /// Ids already handed to a reader for this folder read: a file that sat in both queues is read once.
    claimed: HashSet<u64>,
}

impl Queues {
    fn start(&mut self, priority: Vec<Job>, rest: Vec<Job>) {
        self.priority = priority.into();
        self.rest = rest.into();
        self.claimed.clear();
    }

    /// The next file to read: the rows on the screen first; a copy of a file already handed out is skipped.
    fn pop(&mut self) -> Option<Job> {
        while let Some(j) = self.priority.pop_front().or_else(|| self.rest.pop_front()) {
            if self.claimed.insert(j.id) {
                return Some(j);
            }
        }
        None
    }

    /// Rows that just came on screen go in FRONT of what is queued (the user has scrolled away from the older ones),
    /// in their own order.
    fn push_priority(&mut self, jobs: &[Job]) {
        for j in jobs.iter().rev() {
            self.priority.push_front(j.clone());
        }
    }
}

/// The reading threads. Made once, on the first need; they wait while there is nothing to do.
pub struct FactsPool {
    inner: Arc<PoolInner>,
}

impl FactsPool {
    pub fn new(tx: mpsc::Sender<Msg>, wake: Arc<dyn Fn() + Send + Sync>) -> FactsPool {
        let inner = Arc::new(PoolInner {
            queue: Mutex::new(Queues::default()),
            cond: Condvar::new(),
            cancel: Mutex::new(Arc::new(AtomicBool::new(false))),
            gen: AtomicU64::new(0),
            tx,
            wake,
        });
        for _ in 0..THREADS {
            let inner = inner.clone();
            let _ = std::thread::Builder::new().name("facts".into()).spawn(move || work(inner));
        }
        FactsPool { inner }
    }

    /// Drop what the old folder left and read these files instead: `priority` (the rows on screen) first.
    pub fn start(&self, gen: u64, priority: Vec<Job>, rest: Vec<Job>, cancel: Arc<AtomicBool>) {
        {
            let mut c = self.inner.cancel.lock().unwrap();
            c.store(true, Ordering::Release);
            *c = cancel;
        }
        self.inner.gen.store(gen, Ordering::Release);
        let mut q = self.inner.queue.lock().unwrap();
        q.start(priority, rest);
        drop(q);
        self.inner.cond.notify_all();
    }

    /// Put rows that just came on screen in front of the rest.
    pub fn push_priority(&self, jobs: Vec<Job>) {
        if jobs.is_empty() {
            return;
        }
        let mut q = self.inner.queue.lock().unwrap();
        q.push_priority(&jobs);
        drop(q);
        self.inner.cond.notify_all();
    }

    /// More files for the pass `gen`. The readers may still be on an older pass (this one started with nothing to
    /// read, so `start` was never called for it): then it begins here, else they would drop the files as outdated.
    pub fn add(&self, gen: u64, jobs: Vec<Job>, cancel: Arc<AtomicBool>) {
        let same = self.inner.gen.load(Ordering::Acquire) == gen && Arc::ptr_eq(&self.inner.cancel.lock().unwrap(), &cancel);
        if same {
            self.push_priority(jobs);
        } else {
            self.start(gen, jobs, Vec::new(), cancel);
        }
    }

    /// Stop: the readers drop what they have queued (the folder is gone or changed).
    pub fn cancel(&self) {
        self.inner.cancel.lock().unwrap().store(true, Ordering::Release);
        let mut q = self.inner.queue.lock().unwrap();
        q.priority.clear();
        q.rest.clear();
    }
}

fn work(inner: Arc<PoolInner>) {
    let mut buf: Vec<FactItem> = Vec::new();
    let mut buf_gen = 0u64;
    let mut last = Instant::now();
    loop {
        let job = {
            let mut q = inner.queue.lock().unwrap();
            loop {
                if let Some(j) = q.pop() {
                    break Some(j);
                }
                if !buf.is_empty() {
                    // Nothing queued: send the last few now rather than when the next file comes.
                    break None;
                }
                q = inner.cond.wait(q).unwrap();
            }
        };
        let Some(job) = job else {
            flush(&inner, &mut buf, buf_gen);
            last = Instant::now();
            continue;
        };
        if buf_gen != job.gen {
            flush(&inner, &mut buf, buf_gen);
            buf_gen = job.gen;
            last = Instant::now();
        }
        let cancel = inner.cancel.lock().unwrap().clone();
        if cancel.load(Ordering::Acquire) || inner.gen.load(Ordering::Acquire) != job.gen {
            continue;
        }
        let item = read_job(&job);
        if cancel.load(Ordering::Acquire) {
            continue;
        }
        buf.push(item);
        if buf.len() >= CHUNK_FILES || last.elapsed().as_millis() >= CHUNK_MS {
            flush(&inner, &mut buf, buf_gen);
            last = Instant::now();
        }
    }
}

fn flush(inner: &PoolInner, buf: &mut Vec<FactItem>, gen: u64) {
    if buf.is_empty() {
        return;
    }
    let items = std::mem::take(buf);
    if inner.tx.send(Msg::Facts { gen, items }).is_ok() {
        (inner.wake)();
    }
}

/// Reads one file: its size and date (the metadata is read anyway, to see whether its data is only online) and its
/// facts. A panic inside a decoder is caught here: one broken file gives empty facts, the reader thread lives on.
fn read_job(job: &Job) -> FactItem {
    use std::os::windows::fs::MetadataExt;
    let meta = std::fs::metadata(&job.path).ok();
    let stat = meta.as_ref().map(|m| (m.len(), m.modified().map(nv_core::batch::unix_of).unwrap_or(0)));
    let facts = match &meta {
        // A file whose data is only online (OneDrive and the like): opening it would download it, so it is not opened.
        Some(m) if m.file_attributes() & (ATTR_OFFLINE | ATTR_RECALL_ON_DATA_ACCESS | ATTR_RECALL_ON_OPEN) != 0 => Facts::default(),
        Some(_) => std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| read(&job.path))).unwrap_or_default(),
        None => Facts::default(),
    };
    FactItem { id: job.id, meta: stat, facts }
}

/// What one file is, with Windows' "Tags" as its keywords (the shell property store is nv-win's).
fn read(path: &Path) -> Facts {
    nv_core::facts::read(path, &|p| windows_tags(p))
}

fn windows_tags(path: &Path) -> Vec<String> {
    nv_win::props::read(path)
        .map(|fields| {
            fields
                .into_iter()
                .filter(|(f, _)| *f == nv_win::props::Field::Keywords)
                .flat_map(|(_, v)| v.split(';').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect::<Vec<_>>())
                .collect()
        })
        .unwrap_or_default()
}

impl App {
    /// Start, keep or stop the background reading to match what is on screen and how it is sorted. Cheap when
    /// nothing changed: called on every folder change and focus move.
    pub fn sync_facts(&mut self) {
        if self.facts.gen != 0 && self.facts.gen != self.scan_gen {
            // Another folder: the readers stop at once.
            self.facts.cancel.store(true, Ordering::Release);
            if let Some(p) = &self.facts_pool {
                p.cancel();
            }
            self.facts = FactsState::default();
        }
        if self.facts.gen != self.scan_gen && self.facts_needed() && self.loading.is_none() {
            self.start_facts();
        }
    }

    /// Is detail text wanted: the details view with a column that needs it, a sort by one, or a criteria that asks
    /// it (a criteria filters a folder in every view; a search listing's hits were already tested by the walk)?
    fn facts_needed(&self) -> bool {
        (self.mode == ViewMode::Details && Col::ALL.iter().any(|c| c.needs_facts() && self.persist.columns.has(*c)))
            || self.listing.fact_sort.is_some_and(|c| c.needs_facts())
            || (!self.listing.is_search() && self.listing.criteria.as_ref().is_some_and(|c| c.needs_facts()))
    }

    fn start_facts(&mut self) {
        let gen = self.scan_gen;
        self.facts = FactsState { gen, ..Default::default() };
        let visible = {
            let g = self.grid();
            g.visible(g.clamp(self.scroll))
        };
        let mut priority: Vec<Job> = Vec::new();
        let mut rest: Vec<Job> = Vec::new();
        let mut total = 0;
        let mut known = 0;
        for (pos, &k) in self.listing.view.iter().enumerate() {
            let e = &self.listing.all[k];
            if !Self::reads_facts(e.kind) {
                continue;
            }
            total += 1;
            match self.facts_cache.get(e.id) {
                Some((size, modified, f)) if *size == e.size && *modified == e.modified => {
                    self.listing.facts.insert(e.id, f.clone());
                    known += 1;
                }
                _ => {
                    let job = Job { gen, id: e.id, path: e.path.clone() };
                    self.facts.queued.insert(e.id);
                    if visible.contains(&pos) {
                        // Only the rows on the screen are marked as asked for: a row scrolled into view later
                        // must still be able to jump the queue (`facts_visible_first`).
                        self.facts.requested.insert(e.id);
                        priority.push(job);
                    } else {
                        rest.push(job);
                    }
                }
            }
        }
        self.facts.total = total;
        self.facts.read = known;
        if priority.is_empty() && rest.is_empty() {
            self.facts.done = true;
            return;
        }
        if self.facts_pool.is_none() {
            self.facts_pool = Some(FactsPool::new(self.tx.clone(), self.wake.clone()));
        }
        let cancel = self.facts.cancel.clone();
        if let Some(p) = &self.facts_pool {
            p.start(gen, priority, rest, cancel);
        }
    }

    /// Rows came on screen (scrolling): give their files to the readers before the rest of the folder.
    pub fn facts_visible_first(&mut self) {
        if !self.facts.running() || self.facts.gen != self.scan_gen {
            return;
        }
        let gen = self.facts.gen;
        let ids: Vec<(u64, PathBuf)> = {
            let g = self.grid();
            let vis = g.visible(g.clamp(self.scroll));
            vis.filter_map(|i| self.listing.get(i))
                .filter(|e| !e.is_dir() && !self.facts.requested.contains(&e.id) && !self.listing.facts.contains_key(&e.id) && !self.facts_cache.get(e.id).is_some_and(|(s, m, _)| *s == e.size && *m == e.modified))
                .map(|e| (e.id, e.path.clone()))
                .collect()
        };
        if ids.is_empty() {
            return;
        }
        let jobs: Vec<Job> = ids
            .into_iter()
            .map(|(id, path)| {
                self.facts.requested.insert(id);
                Job { gen, id, path }
            })
            .collect();
        if let Some(p) = &self.facts_pool {
            p.push_priority(jobs);
        }
    }

    /// Entries that came into the view after the pass started (a Show filter cleared, a word cleared, a rating
    /// filter off, the details view opened) are queued now: readable kind, no facts, not taken in by this pass,
    /// not in the run's cache. The pass goes on (total grows, done = false) and the readers wake up.
    /// Cheap - O(view) - so `rearrange_keeping_focus` may call it after every rearrange.
    pub fn queue_new_facts(&mut self) {
        if self.facts.gen == 0 || self.facts.gen != self.scan_gen || !self.facts_needed() || self.loading.is_some() {
            return;
        }
        let gen = self.facts.gen;
        let mut jobs: Vec<Job> = Vec::new();
        let mut cached: Vec<(u64, Facts)> = Vec::new();
        {
            let (queued, requested, known, cache) = (&mut self.facts.queued, &mut self.facts.requested, &self.listing.facts, &self.facts_cache);
            for &k in &self.listing.view {
                let e = &self.listing.all[k];
                if !Self::reads_facts(e.kind) || known.contains_key(&e.id) || queued.contains(&e.id) {
                    continue;
                }
                match cache.get(e.id) {
                    // Read before in this run: no read, the entry takes the facts it already has.
                    Some((size, modified, f)) if *size == e.size && *modified == e.modified => cached.push((e.id, f.clone())),
                    _ => {
                        queued.insert(e.id);
                        requested.insert(e.id);
                        jobs.push(Job { gen, id: e.id, path: e.path.clone() });
                    }
                }
            }
        }
        let from_cache = !cached.is_empty();
        for (id, f) in cached {
            self.listing.facts.insert(id, f);
        }
        if !jobs.is_empty() {
            self.facts.total += jobs.len();
            self.facts.done = false;
            if self.facts_pool.is_none() {
                self.facts_pool = Some(FactsPool::new(self.tx.clone(), self.wake.clone()));
            }
            if let Some(p) = &self.facts_pool {
                p.add(gen, jobs, self.facts.cancel.clone());
            }
        }
        // No reader will report the cached ones: filter / sort with them now. It ends after one more round, because
        // they are known from here on.
        if from_cache {
            self.facts.sort_at = None;
            self.facts_sort_tick(false);
        }
    }

    /// A chunk of facts arrived for the folder on screen (from the reading threads).
    pub fn on_facts(&mut self, gen: u64, items: Vec<FactItem>) {
        if gen != self.scan_gen || items.is_empty() {
            return;
        }
        for it in items {
            match it.meta {
                Some((size, modified)) => {
                    self.facts.read += 1;
                    // What the reader saw on disk is the cache's key (a collection entry has no size or date of
                    // its own), so a file that changed is read again instead of being served stale.
                    self.facts_cache.put(it.id, size, modified, it.facts.clone());
                    if self.listing.facts.get(&it.id) != Some(&it.facts) {
                        self.listing.facts.insert(it.id, it.facts);
                    }
                }
                None => {
                    // The file is gone (a collection may list paths that are not there any more): it leaves the
                    // count, so "read n / n" still ends.
                    self.facts.total = self.facts.total.saturating_sub(1);
                    self.facts_cache.remove(it.id);
                }
            }
        }
        if self.facts.read >= self.facts.total {
            self.facts.done = true;
        }
        self.facts_sort_tick(true);
        if self.test_mode {
            self.update_title();
        }
        nv_win::invalidate(self.hwnd);
    }

    /// The file was rewritten (turned, flipped, burned in ...): what was read about it is stale.
    pub fn forget_facts(&mut self, ids: &[u64]) {
        for id in ids {
            self.facts_cache.remove(*id);
            self.listing.facts.remove(id);
            self.facts.requested.remove(id);
        }
    }

    /// While sorted by a details column: put the list in its new order as facts arrive, at most every `SORT_EVERY`,
    /// keeping the focused item, and never while the user is dragging (the drag's end asks again).
    fn facts_sort_tick(&mut self, arrived: bool) {
        // A criteria that needs facts follows the reader like a sort by a fact column does (same 3-times-a-second rule).
        if self.listing.fact_sort.is_none() && !self.listing.criteria.as_ref().is_some_and(|c| c.needs_facts()) {
            return;
        }
        if self.drag.is_some() || self.rubber.is_some() {
            self.facts.sort_waiting = true;
            return;
        }
        let due = self.facts.sort_at.map(|t| t.elapsed() >= SORT_EVERY).unwrap_or(true);
        if due || (arrived && self.facts.done) {
            self.facts.sort_at = Some(Instant::now());
            self.facts.sort_waiting = false;
            self.rearrange_keeping_focus();
        } else {
            self.facts.sort_waiting = true;
        }
    }

    /// The drag is over: a sort that was held back can run now.
    pub fn facts_sort_after_drag(&mut self) {
        if self.facts.sort_waiting {
            self.facts.sort_at = None;
            self.facts_sort_tick(false);
        }
    }

    /// The focused row's facts in a compact form, for the test line: `size=1920x1080 len=0:05 fps=29.97 frames=150
    /// codec=H.264 tags=one,two` (only what is known).
    pub fn focused_facts_text(&self) -> String {
        use nv_core::facts::{fmt_duration, fmt_fps};
        let Some(e) = self.sel.cursor.and_then(|c| self.listing.get(c)) else { return String::new() };
        let Some(f) = self.listing.facts.get(&e.id) else { return String::new() };
        let mut parts: Vec<String> = Vec::new();
        if let (Some(w), Some(h)) = (f.width, f.height) {
            parts.push(format!("size={w}x{h}"));
        }
        if let Some(ms) = f.duration_ms {
            parts.push(format!("len={}", fmt_duration(ms)));
        }
        if let Some(fps) = f.fps {
            let t = fmt_fps(fps);
            if !t.is_empty() {
                parts.push(format!("fps={t}"));
            }
        }
        if let Some(n) = f.frames {
            parts.push(format!("frames={n}"));
        }
        if let Some(c) = &f.codec {
            parts.push(format!("codec={c}"));
        }
        if !f.tags.is_empty() {
            parts.push(format!("tags={}", f.tags.join(",")));
        }
        parts.join(" ")
    }

    /// How many files of the folder have their facts (for the test line).
    pub fn facts_read(&self) -> (usize, usize, bool) {
        (self.facts.read, self.facts.total, self.facts.done)
    }

    /// The kinds of entry the readers are given: every file (a folder has nothing to read).
    pub fn reads_facts(kind: Kind) -> bool {
        kind != Kind::Folder
    }
}

/// What was read in this run, by entry id: the size and date it was read at, and the facts. A file is only read again
/// when its size or date changed; past `CACHE_MAX` entries the oldest read is forgotten.
#[derive(Default)]
pub struct FactsCache {
    map: HashMap<u64, (u64, i64, Facts)>,
    order: VecDeque<u64>,
}

impl FactsCache {
    pub fn get(&self, id: u64) -> Option<&(u64, i64, Facts)> {
        self.map.get(&id)
    }

    pub fn put(&mut self, id: u64, size: u64, modified: i64, f: Facts) {
        if self.map.insert(id, (size, modified, f)).is_none() {
            self.order.push_back(id);
            while self.order.len() > CACHE_MAX {
                if let Some(old) = self.order.pop_front() {
                    self.map.remove(&old);
                }
            }
        }
    }

    /// Forget one file (it was rewritten): it is read again on the next folder read.
    pub fn remove(&mut self, id: u64) {
        if self.map.remove(&id).is_some() {
            self.order.retain(|x| *x != id);
        }
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.map.len()
    }
}

/// A length for the Length column: the same as the tooltip's `fmt_duration`, but a clip under a second keeps its
/// tenth after "0:00" instead of switching to "0.3 s", so the seconds of every row end at the same x (the column
/// lines them up there). The tooltip keeps `fmt_duration`.
pub fn fmt_length(ms: u64) -> String {
    if ms < 1000 {
        format!("0:00.{}", ((ms + 50) / 100).min(9))
    } else {
        nv_core::facts::fmt_duration(ms)
    }
}

/// What a details column shows for an entry (empty text = not known, never a guess). A free function so the drawing can
/// ask it while it holds the renderer (it borrows only the listing).
pub fn column_text(l: &crate::model::Listing, e: &crate::model::Entry, col: Col) -> String {
    use nv_core::facts::fmt_fps;
    let f = l.facts.get(&e.id);
    match col {
        Col::Name => e.name.clone(),
        Col::Folder => l.folder_text(e),
        Col::Size => {
            if e.is_dir() || l.is_collection() {
                String::new()
            } else {
                crate::draw::fmt_bytes(e.size)
            }
        }
        Col::Type => crate::draw::type_label(e),
        Col::Modified => {
            if l.is_collection() {
                if l.missing_of(&e.path) { nv_text::tr("missing").into_owned() } else { String::new() }
            } else if e.modified > 0 {
                crate::draw::fmt_date(e.modified)
            } else {
                String::new()
            }
        }
        Col::Dimensions => match f.and_then(|f| match (f.width, f.height) {
            (Some(w), Some(h)) => Some(format!("{w} × {h}")),
            _ => None,
        }) {
            Some(s) => s,
            None => String::new(),
        },
        Col::Length => f.and_then(|f| f.duration_ms).map(fmt_length).unwrap_or_default(),
        Col::Fps => f.and_then(|f| f.fps).map(fmt_fps).unwrap_or_default(),
        Col::Frames => f.and_then(|f| f.frames).map(|n| n.to_string()).unwrap_or_default(),
        Col::Codec => f.and_then(|f| f.codec.clone()).unwrap_or_default(),
        Col::Rating => l.ratings.get(&e.id).map(|m| m.stars_text()).unwrap_or_default(),
        Col::Tags => f.map(|f| f.tags.join(", ")).unwrap_or_default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Read a file the way the workers do, with no Windows tags.
    fn read_plain(path: &Path) -> Facts {
        nv_core::facts::read(path, &|_| Vec::new())
    }

    fn job(id: u64) -> Job {
        Job { gen: 1, id, path: PathBuf::new() }
    }

    #[test]
    fn a_row_scrolled_into_view_goes_next_and_nothing_is_read_twice() {
        let mut q = Queues::default();
        q.start(Vec::new(), (0..1000u64).map(job).collect());
        // Five rows come on screen: they go in front, in their own order, though the rest was queued first.
        let visible: Vec<Job> = [500u64, 501, 502, 503, 504].iter().map(|&id| job(id)).collect();
        q.push_priority(&visible);
        // Another scroll over the same rows must not read them again.
        q.push_priority(&visible);
        let mut out = Vec::new();
        while let Some(j) = q.pop() {
            out.push(j.id);
        }
        assert_eq!(&out[..5], &[500, 501, 502, 503, 504], "the rows on the screen come next");
        assert_eq!(out.len(), 1000, "every file once: the copies left in the rest are skipped");
        assert_eq!(out.iter().copied().collect::<HashSet<u64>>().len(), 1000);
    }

    #[test]
    fn a_read_file_gives_what_the_columns_show() {
        let d = std::env::temp_dir().join(format!("nv_facts_ui_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        // A 6x4 PNG (stored, not compressed: the header is all that is read).
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        let mut ihdr = Vec::new();
        ihdr.extend(6u32.to_be_bytes());
        ihdr.extend(4u32.to_be_bytes());
        ihdr.extend([8, 6, 0, 0, 0]);
        png.extend((ihdr.len() as u32).to_be_bytes());
        png.extend(b"IHDR");
        png.extend(&ihdr);
        png.extend([0, 0, 0, 0]);
        let p = d.join("a.png");
        std::fs::write(&p, &png).unwrap();
        let f = read_plain(&p);
        assert_eq!((f.width, f.height), (Some(6), Some(4)));
        // A broken file gives empty facts, never a guess.
        let bad = d.join("bad.mp4");
        std::fs::write(&bad, [1u8, 2, 3, 4]).unwrap();
        let f = read_plain(&bad);
        assert_eq!((f.width, f.height, f.codec), (None, None, None));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_length_under_a_second_keeps_its_tenth_after_the_seconds() {
        assert_eq!(fmt_length(0), "0:00.0");
        assert_eq!(fmt_length(340), "0:00.3");
        assert_eq!(fmt_length(999), "0:00.9", "never a tenth of 10");
        assert_eq!(fmt_length(1000), "0:01", "from a second on it is the tooltip's text");
        assert_eq!(fmt_length(2_000), nv_core::facts::fmt_duration(2_000));
        assert_eq!(fmt_length(62_000), "1:02");
        assert_eq!(fmt_length(3_723_000), "1:02:03");
    }

    #[test]
    fn the_cache_is_bounded_and_forgets_only_the_oldest() {
        let mut c = FactsCache::default();
        for id in 0..CACHE_MAX as u64 + 2 {
            c.put(id, 1, 0, Facts::default());
        }
        assert_eq!(c.len(), CACHE_MAX);
        assert!(c.get(CACHE_MAX as u64 + 1).is_some(), "the newest read stays");
        assert!(c.get(0).is_none() && c.get(1).is_none(), "the oldest two were forgotten");
        // A file that is put again keeps one place; one that is removed is gone and can come back fresh.
        c.put(10, 2, 0, Facts::default());
        assert_eq!(c.len(), CACHE_MAX, "putting a known file does not grow the cache");
        c.remove(10);
        assert!(c.get(10).is_none());
        c.put(10, 2, 0, Facts::default());
        assert_eq!(c.get(10).map(|(s, _, _)| *s), Some(2));
    }
}
