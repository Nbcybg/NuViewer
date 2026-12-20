//! Auto refresh: the folder on screen is watched (`nv_win::watch`, ReadDirectoryChangesW on its own
//! thread) and read again once the changes have stopped for a moment. Nothing polls, and a burst
//! (unpacking thousands of files) ends as one refresh because every event restarts the debounce.
//!
//! What this program writes itself (rating sidecars, thumbnails) is drained before a refresh it
//! starts, so it can never make the gallery read the folder again in a circle. The refresh itself
//! keeps the selection, the focused item and the scroll position (see `App::on_scanned`).

use crate::app::{same_dir, App};
use nv_win::watch::{WatchEvent, WatchStop};
use nv_win::{invalidate, kill_timer, set_timer};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub const TIMER_WATCH: u32 = 11;
/// Act after this much quiet: a file still being copied is not read half-done, and a burst is one refresh.
const DEBOUNCE_MS: u32 = 300;
/// How long a file this program wrote stays "ours" (its watcher report is not outside news).
const SELF_WRITE: Duration = Duration::from_secs(2);

/// Files this program wrote a moment ago: a rating's XMP sidecar (and the temporary file it is written through).
/// The watcher reports them like any other change, and reading the whole folder again for our own write would be
/// wasted work. A change from another program is never in here.
#[derive(Default)]
pub struct SelfWrites(Vec<(PathBuf, Instant)>);

impl SelfWrites {
    pub fn note(&mut self, path: &Path) {
        let now = Instant::now();
        self.0.retain(|(_, at)| now.duration_since(*at) < SELF_WRITE);
        let path = path.to_path_buf();
        match self.0.iter_mut().find(|(p, _)| same_path(p, &path)) {
            Some(e) => e.1 = now, // written again: it stays ours a little longer
            None => self.0.push((path, now)),
        }
    }

    /// Does this event name a file written here a moment ago (either side of a rename)?
    pub fn matches(&self, ev: &WatchEvent) -> bool {
        let now = Instant::now();
        let fresh = |p: &Path| self.0.iter().any(|(q, at)| now.duration_since(*at) < SELF_WRITE && same_path(p, q));
        fresh(&ev.path) || ev.old.as_deref().is_some_and(fresh)
    }
}

/// Path equality the way Windows means it (case-insensitive).
fn same_path(a: &Path, b: &Path) -> bool {
    a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
}

/// How the folder on screen is being watched.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum WatchState {
    /// Watching is off (the setting, a collection, an archive).
    #[default]
    Off,
    /// The folder is watched: changes appear by themselves.
    On,
    /// The folder can't be watched (a network share that does not report changes, a drive that went away):
    /// turned off quietly; F5 still reads the folder.
    Unavailable,
}

impl WatchState {
    pub fn id(self) -> &'static str {
        match self {
            WatchState::Off => "off",
            WatchState::On => "on",
            WatchState::Unavailable => "unavailable",
        }
    }
}

impl App {
    /// Watch `dir` (the folder being opened), or stop when it is not a folder that can be watched.
    /// Called when a folder is opened and when one has been read; a refresh of the same folder keeps
    /// the running watcher (and the events it has already reported).
    pub fn sync_watch(&mut self, dir: &Path) {
        // A search lists files from many folders: the watcher of one folder would only start the search over.
        let allowed = self.settings.more.watch_folder && self.archive.is_none() && !self.listing.is_collection() && !self.listing.is_search() && !dir.as_os_str().is_empty();
        if !allowed {
            self.stop_watch(WatchState::Off);
            return;
        }
        if self.watch.is_some() && same_dir(&self.watch_dir, dir) {
            return;
        }
        self.stop_watch(WatchState::Off);
        let wake = self.wake.clone();
        let watcher = nv_win::watch::FolderWatch::start(dir, move || wake());
        self.watch_dir = dir.to_path_buf();
        self.watch = Some(watcher);
        self.watch_state = WatchState::On; // until the thread says it could not (then Unavailable)
    }

    /// Stop watching (the folder changed, the window closes, the setting was turned off).
    pub fn stop_watch(&mut self, state: WatchState) {
        self.watch = None; // dropping it signals the watcher thread
        self.watch_dir.clear();
        self.watch_pending = false;
        self.watch_state = state;
        kill_timer(self.hwnd, TIMER_WATCH);
    }

    /// Take what the watcher reported (from the window's wake-up): arm the debounce, or turn watching off
    /// when it ended. Cheap when nothing happened.
    pub fn watch_pump(&mut self) {
        let mut waiting = Vec::new();
        let (overflow, stop, dir_gone) = match self.watch.as_ref() {
            Some(w) => {
                while let Some(ev) = w.try_recv() {
                    waiting.push(ev);
                }
                (w.take_overflow(), w.stop_reason(), w.dir_gone())
            }
            None => return,
        };
        let mut outside = overflow;
        for ev in waiting {
            if self.self_writes.matches(&ev) {
                self.watch_own += 1;
            } else {
                self.watch_events += 1;
                outside = true;
            }
        }
        if overflow {
            self.watch_overflow += 1;
        }
        if outside {
            self.watch_changed();
        }
        if let Some(reason) = stop {
            self.watch = None;
            self.watch_dir.clear();
            self.watch_state = if matches!(reason, WatchStop::Cancelled) { WatchState::Off } else { WatchState::Unavailable };
            kill_timer(self.hwnd, TIMER_WATCH); // nothing more comes from it
            // The folder itself is gone (deleted, or its drive unplugged): leave it, as the up key would.
            if dir_gone && !self.listing.is_collection() && !self.listing.is_search() {
                self.go_up();
            }
            invalidate(self.hwnd);
        }
    }

    /// Something changed: refresh after a quiet moment (every new event pushes the moment out).
    pub fn watch_changed(&mut self) {
        self.watch_pending = true;
        set_timer(self.hwnd, TIMER_WATCH, DEBOUNCE_MS);
    }

    /// The debounce timer fired: read the folder again, once.
    pub fn watch_tick(&mut self) {
        kill_timer(self.hwnd, TIMER_WATCH);
        if !self.watch_pending {
            return;
        }
        if self.loading.is_some() {
            // A scan is already reading the folder: its result is what was wanted, look again after it.
            set_timer(self.hwnd, TIMER_WATCH, DEBOUNCE_MS);
            return;
        }
        self.watch_pending = false;
        self.watch_refreshes += 1;
        self.refresh(Vec::new());
    }

    /// A file this program just wrote (a rating's sidecar): the watcher's report of it is not outside news.
    pub fn note_self_write(&mut self, path: &Path) {
        self.self_writes.note(path);
        // The sidecar is written to a temporary name and renamed over it: both names are ours.
        let mut tmp = path.as_os_str().to_os_string();
        tmp.push(".nutmp");
        self.self_writes.note(Path::new(&tmp));
    }

    /// Our own writes (a rating's .xmp, a thumbnail) are not external changes: before a refresh this
    /// program starts itself, forget what the watcher has waiting so it is not read back as news.
    pub fn watch_absorb(&mut self) {
        let Some(w) = self.watch.as_ref() else { return };
        let mut n = 0u32;
        while w.try_recv().is_some() {
            n += 1;
        }
        let _ = w.take_overflow();
        self.watch_events += n;
        self.watch_pending = false;
        kill_timer(self.hwnd, TIMER_WATCH);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn watch_states_have_ids_of_their_own() {
        let ids: Vec<&str> = [WatchState::Off, WatchState::On, WatchState::Unavailable].iter().map(|s| s.id()).collect();
        assert_eq!(ids, ["off", "on", "unavailable"]);
    }

    #[test]
    fn our_own_writes_are_not_outside_news() {
        use nv_win::watch::WatchAction;
        let ev = |path: &str, old: Option<&str>| WatchEvent { action: WatchAction::Modified, path: PathBuf::from(path), old: old.map(PathBuf::from) };
        let mut s = SelfWrites::default();
        s.note(Path::new(r"D:\Pics\a.jpg.xmp"));
        assert!(s.matches(&ev(r"d:\pics\A.JPG.XMP", None)), "Windows paths compare without case");
        assert!(!s.matches(&ev(r"D:\Pics\b.jpg", None)));
        // The rename from the temporary file to the sidecar matches through the old name.
        s.note(Path::new(r"D:\Pics\a.jpg.xmp.nutmp"));
        assert!(s.matches(&ev(r"D:\Pics\a.jpg.xmp", Some(r"D:\Pics\a.jpg.xmp.nutmp"))));
        // A write from long ago is no longer ours.
        s.0.clear();
        s.0.push((PathBuf::from(r"D:\Pics\c.jpg"), Instant::now() - Duration::from_secs(5)));
        assert!(!s.matches(&ev(r"D:\Pics\c.jpg", None)));
    }
}
