//! The SD / External transfer planner: paste-to destinations, the frozen checklist plan and its start / pause / cancel state (the copy worker itself is in `transfer_job`).

use super::*;
use super::transfer_job::{dest_exists_differs, dest_matches, read_checklist, run_transfer_job, TransferJob};

/// What one paste-to location takes: everything, one kind of media, an extension list to
/// take, or an extension list to leave out (the card-to-disk transfer filters).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DestFilter {
    All,
    Pictures,
    Video,
    Audio,
    Include,
    Exclude,
}

impl DestFilter {
    pub(super) const CYCLE: [DestFilter; 6] = [
        DestFilter::All,
        DestFilter::Pictures,
        DestFilter::Video,
        DestFilter::Audio,
        DestFilter::Include,
        DestFilter::Exclude,
    ];

    pub(super) fn id(self) -> &'static str {
        match self {
            DestFilter::All => "all",
            DestFilter::Pictures => "pictures",
            DestFilter::Video => "video",
            DestFilter::Audio => "audio",
            DestFilter::Include => "include",
            DestFilter::Exclude => "exclude",
        }
    }

    pub(super) fn from_id(s: &str) -> DestFilter {
        DestFilter::CYCLE.iter().copied().find(|f| f.id() == s).unwrap_or(DestFilter::All)
    }

    pub(super) fn next(self) -> DestFilter {
        let i = DestFilter::CYCLE.iter().position(|f| *f == self).unwrap_or(0);
        DestFilter::CYCLE[(i + 1) % DestFilter::CYCLE.len()]
    }

    pub(super) fn key(self) -> &'static str {
        match self {
            DestFilter::All => "transfer.filter_all",
            DestFilter::Pictures => "transfer.filter_pictures",
            DestFilter::Video => "transfer.filter_video",
            DestFilter::Audio => "transfer.filter_audio",
            DestFilter::Include => "transfer.filter_include",
            DestFilter::Exclude => "transfer.filter_exclude",
        }
    }

    pub(super) fn uses_exts(self) -> bool {
        matches!(self, DestFilter::Include | DestFilter::Exclude)
    }
}

/// How a transfer spreads over its destinations: finish one location at a time, run all
/// locations at once, or one file at a time to every location.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum TransferMode {
    ByLocation,
    Parallel,
    ByFile,
}

impl TransferMode {
    pub(super) const CYCLE: [TransferMode; 3] = [TransferMode::ByLocation, TransferMode::Parallel, TransferMode::ByFile];

    pub(super) fn id(self) -> &'static str {
        match self {
            TransferMode::ByLocation => "location",
            TransferMode::Parallel => "parallel",
            TransferMode::ByFile => "file",
        }
    }

    pub(super) fn from_id(s: &str) -> TransferMode {
        TransferMode::CYCLE.iter().copied().find(|m| m.id() == s).unwrap_or(TransferMode::ByLocation)
    }

    pub(super) fn next(self) -> TransferMode {
        let i = TransferMode::CYCLE.iter().position(|m| *m == self).unwrap_or(0);
        TransferMode::CYCLE[(i + 1) % TransferMode::CYCLE.len()]
    }

    pub(super) fn key(self) -> &'static str {
        match self {
            TransferMode::ByLocation => "transfer.mode_location",
            TransferMode::Parallel => "transfer.mode_parallel",
            TransferMode::ByFile => "transfer.mode_file",
        }
    }
}

/// One paste-to location as configured in the window (the editable form).
#[derive(Clone)]
pub(super) struct DestCfg {
    pub(super) path_ti: TextInput,
    pub(super) filter: DestFilter,
    pub(super) ext_ti: TextInput,
    pub(super) enabled: bool,
}

impl DestCfg {
    pub(super) fn new(path: &str) -> DestCfg {
        DestCfg { path_ti: TextInput::new(path), filter: DestFilter::All, ext_ti: TextInput::new(""), enabled: true }
    }

    pub(super) fn root(&self) -> PathBuf {
        PathBuf::from(self.path_ti.text().trim())
    }

    pub(super) fn exts(&self) -> Vec<String> {
        importer::parse_ext_list(&self.ext_ti.text())
    }
}

/// One paste-to location as frozen into a checklist (what the worker copies to).
#[derive(Clone)]
pub struct TransferDestCfg {
    pub(super) root: PathBuf,
    pub(super) filter: DestFilter,
    pub(super) exts: Vec<String>,
    pub(super) enabled: bool,
}

/// A destination's state in the current run, painted on its card and kept in the checklist header.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DestRunState {
    Idle,
    Running,
    Paused,
    Done,
    Failed,
    Cancelled,
}

impl DestRunState {
    pub(super) fn key(self) -> &'static str {
        match self {
            DestRunState::Idle => "transfer.state_idle",
            DestRunState::Running => "transfer.state_running",
            DestRunState::Paused => "transfer.state_paused",
            DestRunState::Done => "transfer.state_done",
            DestRunState::Failed => "transfer.state_failed",
            DestRunState::Cancelled => "transfer.state_cancelled",
        }
    }
}

/// One checklist cell. `Conflict` is a file that already exists at the destination with
/// different size or time — never silently treated as done or overwritten (unless the
/// overwrite switch is on).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CheckState {
    Pending,
    Done,
    Failed,
    Conflict,
}

/// One folder of the card: its relative path and, per destination, whether it already
/// existed there when the checklist was built (a folder that did not is a new folder).
#[derive(Clone, Debug)]
pub struct PlanFolder {
    pub(super) rel: String,
    pub(super) existed: Vec<bool>,
}

/// The frozen transfer plan: the card's files, the destinations, and per destination per
/// file whether it has been copied. This is what the checklist file on disk mirrors.
pub(super) struct TransferPlan {
    pub(super) source: PathBuf,
    pub(super) dests: Vec<TransferDestCfg>,
    pub(super) entries: Vec<importer::CardFile>,
    pub(super) folders: Vec<PlanFolder>,
    pub(super) states: Vec<Vec<CheckState>>,
    /// Per destination per file, where it stood at build time: 0 new here, 1 already
    /// identical here, 2 different file already here (drives the checklist's new/old dots).
    pub(super) origin: Vec<Vec<u8>>,
    /// Files already identical at their destination when the plan was built/loaded: the
    /// "skipped" count ROBOCOPY would also report.
    pub(super) skipped_at_start: usize,
    /// Per destination per file: when its copy started / finished (`HH:MM:SS`, from the
    /// ROBOCOPY log timestamps when available), shown in the checklist's time column.
    pub(super) file_start: Vec<Vec<Option<String>>>,
    pub(super) file_finish: Vec<Vec<Option<String>>>,
    /// The file each destination is copying right now (its % comes from the size landing).
    pub(super) current: Vec<Option<String>>,
    /// Wall-clock stamps shown in the summary (`2026-12-14 22:33:43` shaped).
    pub(super) started_wall: Option<String>,
    pub(super) finished_wall: Option<String>,
    pub(super) dest_started_wall: Vec<Option<String>>,
    pub(super) dest_finished_wall: Vec<Option<String>>,
    pub(super) run_states: Vec<DestRunState>,
    pub(super) created: String,
    /// Wall-clock timing (this run segment; a resumed plan starts its clocks afresh):
    /// per destination and overall — when it started, how long it has spent paused
    /// (excluded from the rates), and when it finished.
    pub(super) dest_started: Vec<Option<std::time::Instant>>,
    pub(super) dest_paused_total: Vec<std::time::Duration>,
    pub(super) dest_pause_since: Vec<Option<std::time::Instant>>,
    pub(super) dest_finished: Vec<Option<std::time::Instant>>,
    pub(super) started: Option<std::time::Instant>,
    pub(super) paused_total: std::time::Duration,
    pub(super) pause_since: Option<std::time::Instant>,
    pub(super) finished: Option<std::time::Instant>,
}

/// Whether `dest` takes the file `entry` (its category and extension against the filter).
pub(super) fn dest_takes(dest: &TransferDestCfg, entry: &importer::CardFile) -> bool {
    if !dest.enabled {
        return false;
    }
    let ext = entry.rel.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match dest.filter {
        DestFilter::All => true,
        DestFilter::Pictures => importer::file_category(&ext) == importer::FileCat::Pictures,
        DestFilter::Video => importer::file_category(&ext) == importer::FileCat::Video,
        DestFilter::Audio => importer::file_category(&ext) == importer::FileCat::Audio,
        DestFilter::Include => dest.exts.contains(&ext),
        DestFilter::Exclude => !dest.exts.contains(&ext),
    }
}

impl TransferPlan {
    pub(super) fn dest_total(&self, d: usize) -> usize {
        match self.dests.get(d) {
            Some(dest) if dest.enabled => self.entries.iter().filter(|e| dest_takes(dest, e)).count(),
            _ => 0,
        }
    }

    pub(super) fn dest_done(&self, d: usize) -> usize {
        self.states.get(d).map(|row| row.iter().filter(|s| **s == CheckState::Done).count()).unwrap_or(0)
    }

    pub(super) fn dest_bytes(&self, d: usize) -> u64 {
        match self.dests.get(d) {
            Some(dest) if dest.enabled => self.entries.iter().filter(|e| dest_takes(dest, e)).map(|e| e.size).sum(),
            _ => 0,
        }
    }

    pub(super) fn total_to_copy(&self) -> usize {
        (0..self.dests.len()).map(|d| self.dest_total(d)).sum()
    }

    pub(super) fn total_done(&self) -> usize {
        (0..self.dests.len()).map(|d| self.dest_done(d)).sum()
    }

    pub(super) fn is_complete(&self) -> bool {
        (0..self.dests.len()).all(|d| !self.dests[d].enabled || self.dest_done(d) >= self.dest_total(d))
    }

    pub(super) fn dest_done_bytes(&self, d: usize) -> u64 {
        match (self.dests.get(d), self.states.get(d)) {
            (Some(dest), Some(row)) => self
                .entries
                .iter()
                .zip(row.iter())
                .filter(|(e, s)| **s == CheckState::Done && dest_takes(dest, e))
                .map(|(e, _)| e.size)
                .sum(),
            _ => 0,
        }
    }

    pub(super) fn total_done_bytes(&self) -> u64 {
        (0..self.dests.len()).map(|d| self.dest_done_bytes(d)).sum()
    }

    pub(super) fn total_bytes(&self) -> u64 {
        (0..self.dests.len()).map(|d| self.dest_bytes(d)).sum()
    }

    /// Active copying time of one destination (paused spans excluded, frozen at its finish).
    pub(super) fn dest_elapsed(&self, d: usize, now: std::time::Instant) -> Option<std::time::Duration> {
        let started = self.dest_started.get(d).copied().flatten()?;
        let end = self.dest_finished.get(d).copied().flatten().unwrap_or(now);
        let mut paused = self.dest_paused_total.get(d).copied().unwrap_or_default();
        if let Some(since) = self.dest_pause_since.get(d).copied().flatten() {
            paused += end.saturating_duration_since(since);
        }
        Some(end.saturating_duration_since(started).saturating_sub(paused))
    }

    /// Active copying time of the whole operation (all locations).
    pub(super) fn overall_elapsed(&self, now: std::time::Instant) -> Option<std::time::Duration> {
        let started = self.started?;
        let end = self.finished.unwrap_or(now);
        let mut paused = self.paused_total;
        if let Some(since) = self.pause_since {
            paused += end.saturating_duration_since(since);
        }
        Some(end.saturating_duration_since(started).saturating_sub(paused))
    }

    pub(super) fn mark(&mut self, dest: usize, rel: &str, state: CheckState) {
        if let Some(i) = self.entries.iter().position(|e| e.rel == rel) {
            if let Some(row) = self.states.get_mut(dest) {
                if i < row.len() {
                    row[i] = state;
                }
            }
        }
    }
}

/// Pause/stop signals and the ROBOCOPY child pids, shared between the window and the
/// transfer worker thread (pausing kills the running copy; ROBOCOPY resumes by skipping
/// what is already identical at the destination).
pub(super) struct TransferShared {
    pub(super) pause: AtomicBool,
    pub(super) stop: AtomicBool,
    pub(super) done: AtomicBool,
    pub(super) children: std::sync::Mutex<Vec<u32>>,
}

impl TransferShared {
    pub(super) fn new() -> TransferShared {
        TransferShared { pause: AtomicBool::new(false), stop: AtomicBool::new(false), done: AtomicBool::new(false), children: std::sync::Mutex::new(Vec::new()) }
    }

    pub(super) fn register(&self, pid: u32) {
        if let Ok(mut v) = self.children.lock() {
            v.push(pid);
        }
    }

    pub(super) fn unregister(&self, pid: u32) {
        if let Ok(mut v) = self.children.lock() {
            v.retain(|p| *p != pid);
        }
    }

    pub(super) fn kill_children(&self) {
        let pids: Vec<u32> = self.children.lock().map(|v| v.clone()).unwrap_or_default();
        for pid in pids {
            use std::os::windows::process::CommandExt;
            let _ = std::process::Command::new("taskkill.exe").args(["/PID", &pid.to_string(), "/F"]).creation_flags(0x0800_0000).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status();
        }
    }
}

/// One drive of the SD / External tab: its letter, what Windows calls it, what kind it is, how
/// much room is free and how many pictures `importer::drive_picture_files` would take from it.
#[derive(Clone, Debug)]
pub struct DriveInfo {
    pub(super) root: PathBuf,
    pub(super) kind: nv_win::files::DriveKind,
    pub(super) label: Option<String>,
    pub(super) free_gb: Option<f32>,
    pub(super) pics: usize,
    pub(super) readable: bool,
}

impl DriveInfo {
    pub(super) fn kind_key(&self) -> &'static str {
        match self.kind {
            nv_win::files::DriveKind::Removable => "importer.drive_kind_removable",
            nv_win::files::DriveKind::Fixed => "importer.drive_kind_fixed",
            nv_win::files::DriveKind::Network => "importer.drive_kind_network",
            nv_win::files::DriveKind::Optical => "importer.drive_kind_optical",
            nv_win::files::DriveKind::Other => "importer.drive_kind_other",
        }
    }
}

impl App {
    /// Enumerate the drives on a thread (labels, free space and a shallow picture count all
    /// touch the disk — a sleeping external disk or an empty card slot must never stall the
    /// window). Removable drives come first, then fixed ones that are not the system drive,
    /// then network, the system drive and optical ones. A finished list is kept for the
    /// session; `Refresh` asks again (a card may have been swapped meanwhile).
    pub(super) fn ensure_drives(&mut self, force: bool) {
        if self.drives_loading || (self.drives_loaded && !force) {
            return;
        }
        self.drives_loading = true;
        self.drives_loaded = false;
        let (tx, wake) = (self.tx.clone(), self.wake.clone());
        std::thread::spawn(move || {
            use nv_win::files::DriveKind;
            let system = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into()).to_ascii_lowercase();
            let rank = |root: &Path, kind: DriveKind| -> u8 {
                let letter = root.to_string_lossy().to_ascii_lowercase();
                match kind {
                    DriveKind::Removable => 0,
                    DriveKind::Fixed if !letter.starts_with(&system) => 1,
                    DriveKind::Network => 2,
                    DriveKind::Fixed => 3,
                    DriveKind::Optical => 4,
                    DriveKind::Other => 5,
                }
            };
            let mut found: Vec<DriveInfo> = nv_win::files::drives()
                .into_iter()
                .map(|(root, kind)| {
                    let readable = root.is_dir();
                    DriveInfo {
                        pics: if readable { importer::drive_picture_files(&root, 1000).len() } else { 0 },
                        free_gb: nv_codecs::resources::free_disk(&root).map(|b| b as f32 / 1_000_000_000.0),
                        label: nv_win::files::volume_label(&root),
                        root,
                        kind,
                        readable,
                    }
                })
                .collect();
            found.sort_by_key(|d| (rank(&d.root, d.kind), d.root.clone()));
            let _ = tx.send(Msg::Drives(found));
            wake();
        });
        invalidate(self.hwnd);
    }

    /// The drive the SD / External tab acts on (the selected row, if any).
    pub(super) fn selected_drive(&self) -> Option<DriveInfo> {
        self.drive_sel.and_then(|i| self.drives.get(i)).cloned()
    }
}

impl App {
    // ---------------------------------------------------------------------------------------------- card-to-disk transfer
    //
    // The SD / External tab is a transfer planner, not a picture importer: pick the card, add
    // paste-to locations (each with its own filter), build a checklist, then let ROBOCOPY copy.
    // The checklist (`transfers\current-transfer.tsv`) is rewritten as files finish, so a pause,
    // a crash or a full disk keeps track of what is done and Resume continues from there. The
    // destinations / order / strategy persist apart from the shared settings in
    // `transfers\card-transfer.ini`.

    /// The transfer source: the folder typed/browsed in the source field when there is one
    /// (any folder — a drive root or a folder inside a drive), else the selected drive row.
    pub(super) fn transfer_source(&self) -> Option<PathBuf> {
        let t = self.src_ti.text();
        let t = t.trim();
        if !t.is_empty() {
            return Some(PathBuf::from(t));
        }
        self.selected_drive().map(|d| d.root)
    }

    /// Point the source at `path` (typed, browsed, or a drive row clicked): the field shows
    /// it, the matching drive row (if the path is a drive root) becomes the selection, and
    /// the frozen plan no longer matches.
    pub(super) fn set_source_path(&mut self, path: PathBuf) {
        self.src_ti = TextInput::new(&path.display().to_string());
        self.transfer_src_pref = Some(path.clone());
        self.drive_sel = self.drives.iter().position(|d| d.root == path);
        self.invalidate_plan();
        self.save_transfer_cfg();
    }

    /// Leaving the source field: take its text as the source (an emptied field goes back to
    /// the selected drive instead of meaning "nowhere").
    pub(super) fn sync_source_from_field(&mut self) {
        let t = self.src_ti.text();
        let t = t.trim();
        if t.is_empty() {
            if let Some(d) = self.selected_drive() {
                self.src_ti = TextInput::new(&d.root.display().to_string());
            }
            return;
        }
        let path = PathBuf::from(t);
        if self.transfer_src_pref.as_ref() != Some(&path) || self.transfer_source().as_ref() != Some(&path) {
            self.set_source_path(path);
        }
    }

    /// Show the selected drive in the source field (drive row click, fresh enumeration).
    pub(super) fn sync_src_field_from_selection(&mut self) {
        if let Some(d) = self.selected_drive() {
            self.src_ti = TextInput::new(&d.root.display().to_string());
        }
    }

    pub(super) fn load_transfer_cfg(&mut self) {
        let dir = transfers_dir();
        let _ = std::fs::create_dir_all(&dir);
        let mut dests: Vec<DestCfg> = Vec::new();
        if let Ok(text) = std::fs::read_to_string(transfer_cfg_path()) {
            let mut by_index: std::collections::BTreeMap<usize, DestCfg> = std::collections::BTreeMap::new();
            for line in text.lines() {
                let Some((k, v)) = line.split_once('=') else { continue };
                match k {
                    "src" if !v.trim().is_empty() => self.transfer_src_pref = Some(PathBuf::from(v.trim())),
                    "order" => self.transfer_order = importer::TransferOrder::from_id(v.trim()),
                    "overwrite" => self.overwrite = v.trim() == "1",
                    "mode" => self.transfer_mode = TransferMode::from_id(v.trim()),
                    _ => {
                        // dest.<n>.<field>
                        let parts: Vec<&str> = k.split('.').collect();
                        if parts.len() == 3 && parts[0] == "dest" {
                            if let Ok(n) = parts[1].parse::<usize>() {
                                let d = by_index.entry(n).or_insert_with(|| DestCfg::new(""));
                                match parts[2] {
                                    "path" => d.path_ti = TextInput::new(v),
                                    "filter" => d.filter = DestFilter::from_id(v.trim()),
                                    "ext" => d.ext_ti = TextInput::new(v),
                                    "enabled" => d.enabled = v.trim() == "1",
                                    _ => {}
                                }
                            }
                        }
                    }
                }
            }
            dests = by_index.into_values().collect();
        }
        if dests.is_empty() {
            dests.push(DestCfg::new(""));
        }
        self.dests = dests;
        // A checklist left by an interrupted run is the plan to resume: take its destinations
        // back into the editors so there is only one truth, and offer Resume.
        if let Some((plan, order)) = read_checklist(&transfer_checklist_path()) {
            self.transfer_order = order;
            self.transfer_src_pref = Some(plan.source.clone());
            if !plan.dests.is_empty() {
                self.dests = plan
                    .dests
                    .iter()
                    .map(|d| {
                        let mut c = DestCfg::new(&d.root.display().to_string());
                        c.filter = d.filter;
                        c.ext_ti = TextInput::new(&d.exts.join(", "));
                        c.enabled = d.enabled;
                        c
                    })
                    .collect();
            }
            self.status_bottom = nv_text::t(if plan.is_complete() { "transfer.plan_ready" } else { "transfer.resumed_ready" }).to_string();
            self.plan = Some(plan);
        }
        if let Some(p) = &self.transfer_src_pref {
            self.src_ti = TextInput::new(&p.display().to_string());
        }
    }

    pub(super) fn save_transfer_cfg(&self) {
        let mut s = String::new();
        let src = self.transfer_source().or_else(|| self.transfer_src_pref.clone());
        if let Some(p) = src {
            s.push_str(&format!("src={}\n", p.display()));
        }
        s.push_str(&format!("order={}\nmode={}\noverwrite={}\n", self.transfer_order.id(), self.transfer_mode.id(), if self.overwrite { 1 } else { 0 }));
        for (i, d) in self.dests.iter().enumerate() {
            s.push_str(&format!("dest.{i}.path={}\n", d.path_ti.text()));
            s.push_str(&format!("dest.{i}.filter={}\n", d.filter.id()));
            s.push_str(&format!("dest.{i}.ext={}\n", d.ext_ti.text()));
            s.push_str(&format!("dest.{i}.enabled={}\n", if d.enabled { 1 } else { 0 }));
        }
        let _ = write_text_atomic(&transfer_cfg_path(), &s);
    }

    /// Any edit to the source, a destination, a filter or the order unfreezes the plan: the
    /// checklist no longer matches the settings, so it must be built again before copying.
    pub(super) fn invalidate_plan(&mut self) {
        if self.transfer_running {
            return;
        }
        if self.plan.is_some() {
            self.plan = None;
            self.checklist_scroll = 0.0;
            self.set_status(nv_text::t("transfer.config_changed"));
        }
    }

    pub(super) fn checklist_text(&self) -> Option<String> {
        let plan = self.plan.as_ref()?;
        let mut s = String::new();
        s.push_str("# NuViewer card transfer checklist v1\n");
        s.push_str(&format!("# source\t{}\n", plan.source.display()));
        s.push_str(&format!("# created\t{}\n", plan.created));
        s.push_str(&format!("# order\t{}\n", self.transfer_order.id()));
        if let Some(w) = &plan.started_wall {
            s.push_str(&format!("# started\t{w}\n"));
        }
        if let Some(w) = &plan.finished_wall {
            s.push_str(&format!("# finished\t{w}\n"));
        }
        for (i, d) in plan.dests.iter().enumerate() {
            s.push_str(&format!(
                "# dest\t{}\t{}\t{}\t{}\t{}\n",
                i,
                if d.enabled { 1 } else { 0 },
                d.filter.id(),
                d.exts.join(","),
                d.root.display()
            ));
        }
        for f in &plan.folders {
            let mask: String = f.existed.iter().map(|b| if *b { '1' } else { '0' }).collect();
            s.push_str(&format!("# folder\t{mask}\t{}\n", f.rel));
        }
        for (di, dest) in plan.dests.iter().enumerate() {
            if !dest.enabled {
                continue;
            }
            for (ei, e) in plan.entries.iter().enumerate() {
                if !dest_takes(dest, e) {
                    continue;
                }
                let word = match plan.states[di][ei] {
                    CheckState::Pending => "PENDING",
                    CheckState::Done => "DONE",
                    CheckState::Failed => "FAILED",
                    CheckState::Conflict => "CONFLICT",
                };
                let fs = plan.file_start[di][ei].as_deref().unwrap_or("");
                let ff = plan.file_finish[di][ei].as_deref().unwrap_or("");
                s.push_str(&format!("{di}\t{word}\t{}\t{}\t{}\t{fs}\t{ff}\n", e.size, e.modified_secs, e.rel));
            }
        }
        Some(s)
    }

    /// Write the checklist file (throttled unless forced): this file is the crash/pause memory.
    pub(super) fn write_checklist(&mut self, force: bool) {
        if self.plan.is_none() {
            return;
        }
        if !force && self.last_checklist_write.elapsed() < std::time::Duration::from_millis(1500) {
            return;
        }
        if let Some(text) = self.checklist_text() {
            let _ = write_text_atomic(&transfer_checklist_path(), &text);
            self.last_checklist_write = std::time::Instant::now();
        }
    }

    /// A finished transfer becomes history: move checklist + log into `transfers\history\`
    /// with a timestamp, so the current files start clean for the next card.
    pub(super) fn archive_history(&self) {
        let hist = transfers_dir().join("history");
        if std::fs::create_dir_all(&hist).is_err() {
            return;
        }
        let stamp = stamp_file();
        let cur = transfer_checklist_path();
        if cur.is_file() {
            let _ = std::fs::rename(&cur, hist.join(format!("transfer-{stamp}.tsv"))).or_else(|_| std::fs::copy(&cur, hist.join(format!("transfer-{stamp}.tsv"))).map(|_| ()).map_err(|e| e));
            let _ = std::fs::remove_file(&cur);
        }
        let log = transfer_log_path();
        if log.is_file() {
            // Copied, not moved: the summary's log tail keeps showing this run until the
            // next checklist build truncates the current log.
            let _ = std::fs::copy(&log, hist.join(format!("transfer-{stamp}.log")));
        }
    }

    pub(super) fn transfer_snapshot(&self) -> Vec<TransferDestCfg> {
        self.dests
            .iter()
            .map(|d| TransferDestCfg { root: d.root(), filter: d.filter, exts: d.exts(), enabled: d.enabled })
            .collect()
    }

    /// Freeze the current source + destinations + order into a checklist (the card is scanned
    /// on a thread; its files become the rows).
    pub(super) fn build_transfer_plan(&mut self) {
        if self.transfer_running || self.plan_building {
            return;
        }
        let Some(source) = self.transfer_source() else {
            return self.set_status(nv_text::t("transfer.no_source"));
        };
        if !source.is_dir() {
            return self.set_status(nv_text::t("importer.drive_unreadable"));
        }
        let dests = self.transfer_snapshot();
        if !dests.iter().any(|d| d.enabled && !d.root.as_os_str().is_empty()) {
            return self.set_status(nv_text::t("transfer.no_dest"));
        }
        self.commit_field(false);
        self.save_transfer_cfg();
        self.plan_gen += 1;
        let gen = self.plan_gen;
        self.plan_building = true;
        self.set_status(nv_text::t("transfer.building"));
        let (tx, wake) = (self.tx.clone(), self.wake.clone());
        let order = self.transfer_order;
        let overwrite_at_build = self.overwrite;
        std::thread::spawn(move || {
            let files = importer::scan_card_files(&source, order);
            // Preflight each destination: an identical file there is already done (a
            // resumed copy), a different file at the same path is a conflict to surface
            // now — not a silent overwrite later.
            let initial: Vec<Vec<CheckState>> = dests
                .iter()
                .map(|d| {
                    files
                        .iter()
                        .map(|e| {
                            if !dest_takes(d, e) {
                                CheckState::Pending
                            } else if dest_matches(e, &d.root) {
                                CheckState::Done
                            } else if dest_exists_differs(e, &d.root) && !overwrite_at_build {
                                CheckState::Conflict
                            } else {
                                CheckState::Pending
                            }
                        })
                        .collect()
                })
                .collect();
            let folders: Vec<PlanFolder> = importer::scan_card_folders(&source)
                .into_iter()
                .map(|rel| PlanFolder {
                    existed: dests.iter().map(|d| d.root.join(&rel).is_dir()).collect(),
                    rel,
                })
                .collect();
            let _ = tx.send(Msg::TransferPlanBuilt { gen, source, dests, files, initial, folders });
            wake();
        });
        invalidate(self.hwnd);
    }

    /// Start (or resume) copying the frozen plan with ROBOCOPY on a worker thread.
    pub(super) fn start_transfer(&mut self) {
        if self.transfer_running {
            if self.transfer_shared.as_ref().is_some_and(|s| s.pause.load(Ordering::Relaxed)) {
                self.resume_transfer();
            }
            return;
        }
        self.commit_field(false);
        let Some(plan) = self.plan.as_ref() else {
            let why = if self.transfer_source().is_none() {
                "transfer.no_source"
            } else if !self.dests.iter().any(|d| d.enabled && !d.path_ti.text().trim().is_empty()) {
                "transfer.no_dest"
            } else {
                "transfer.config_changed"
            };
            return self.set_status(nv_text::t(why));
        };
        if plan.is_complete() {
            return self.set_status(&nv_text::tf("transfer.done_all", &[&plan.total_done(), &plan.dests.iter().filter(|d| d.enabled).count()]));
        }
        if !plan.source.is_dir() {
            return self.set_status(nv_text::t("importer.drive_unreadable"));
        }
        for d in plan.dests.iter().filter(|d| d.enabled) {
            if d.root.as_os_str().is_empty() {
                return self.set_status(nv_text::t("transfer.no_dest"));
            }
            if std::fs::create_dir_all(&d.root).is_err() {
                return self.set_status(&nv_text::tf("importer.read_failed", &[&d.root.display()]));
            }
        }
        self.save_transfer_cfg();
        self.transfer_gen += 1;
        let gen = self.transfer_gen;
        let shared = Arc::new(TransferShared::new());
        self.transfer_shared = Some(shared.clone());
        self.transfer_running = true;
        let (job_source, job_dests, job_entries, job_states, done_n, total_n) = (plan.source.clone(), plan.dests.clone(), plan.entries.clone(), plan.states.clone(), plan.total_done(), plan.total_to_copy());
        if let Some(p) = self.plan.as_mut() {
            for s in p.run_states.iter_mut().filter(|s| **s != DestRunState::Done) {
                *s = DestRunState::Idle;
            }
            if p.started.is_none() {
                p.started = Some(std::time::Instant::now());
                p.started_wall = Some(now_stamp());
            }
            p.finished = None;
            p.finished_wall = None;
        }
        self.set_status(&nv_text::tf("transfer.running", &[&0, &done_n, &total_n]));
        let job = TransferJob {
            gen,
            source: job_source,
            dests: job_dests,
            entries: Arc::new(job_entries),
            states: Arc::new(job_states),
            overwrite: self.overwrite,
            mode: self.transfer_mode,
            order: self.transfer_order,
            shared,
            tx: self.tx.clone(),
            wake: self.wake.clone(),
            log_path: transfer_log_path(),
        };
        std::thread::spawn(move || run_transfer_job(&job));
        // Heartbeat for the elapsed/ETA clocks (they are computed from the wall clock at
        // draw time, so this only repaints).
        let (tick_shared, tick_tx, tick_wake) = (self.transfer_shared.clone().unwrap(), self.tx.clone(), self.wake.clone());
        std::thread::spawn(move || {
            while !tick_shared.done.load(Ordering::Relaxed) {
                std::thread::sleep(std::time::Duration::from_millis(500));
                if tick_shared.done.load(Ordering::Relaxed) {
                    break;
                }
                let _ = tick_tx.send(Msg::TransferTick { gen });
                tick_wake();
            }
        });
        invalidate(self.hwnd);
    }

    pub(super) fn pause_transfer(&mut self) {
        if let Some(s) = &self.transfer_shared {
            s.pause.store(true, Ordering::Relaxed);
            s.kill_children();
        }
        if let Some(p) = self.plan.as_mut() {
            if p.pause_since.is_none() && p.started.is_some() {
                p.pause_since = Some(std::time::Instant::now());
            }
        }
        self.set_status(nv_text::t("transfer.paused_run"));
    }

    pub(super) fn resume_transfer(&mut self) {
        if let Some(s) = &self.transfer_shared {
            s.pause.store(false, Ordering::Relaxed);
        }
        if let Some(p) = self.plan.as_mut() {
            if let Some(since) = p.pause_since.take() {
                p.paused_total += std::time::Instant::now().saturating_duration_since(since);
            }
        }
        invalidate(self.hwnd);
    }

    pub(super) fn toggle_pause_transfer(&mut self) {
        let paused = self.transfer_shared.as_ref().is_some_and(|s| s.pause.load(Ordering::Relaxed));
        if paused {
            self.resume_transfer();
        } else {
            self.pause_transfer();
        }
    }

    pub(super) fn cancel_transfer(&mut self) {
        if let Some(s) = &self.transfer_shared {
            s.stop.store(true, Ordering::Relaxed);
            s.pause.store(false, Ordering::Relaxed);
            s.kill_children();
        }
    }

    /// Refresh the cached last log lines for the summary panel (only re-reads when the log
    /// file changed size or time; reads at most the last 64 KB).
    pub(super) fn refresh_log_tail(&mut self) {
        if self.active_tab != SrcTab::Drive {
            return;
        }
        let path = transfer_log_path();
        let Ok(md) = std::fs::metadata(&path) else {
            if !self.log_tail.is_empty() {
                self.log_tail.clear();
                self.log_tail_key = (0, 0);
            }
            return;
        };
        let modified = md.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64).unwrap_or(0);
        let key = (md.len(), modified);
        if key == self.log_tail_key {
            return;
        }
        self.log_tail_key = key;
        use std::io::{Read, Seek, SeekFrom};
        let Ok(mut f) = std::fs::File::open(&path) else { return };
        let start = md.len().saturating_sub(65_536);
        if f.seek(SeekFrom::Start(start)).is_err() {
            return;
        }
        let mut buf = Vec::new();
        if f.read_to_end(&mut buf).is_err() {
            return;
        }
        let text = String::from_utf8_lossy(&buf);
        let mut lines: Vec<String> = text.lines().skip(if start > 0 { 1 } else { 0 }).map(|s| s.to_string()).collect();
        if lines.len() > 16 {
            lines.drain(..lines.len() - 16);
        }
        self.log_tail = lines;
    }

    /// Export the checklist and the log to a folder of the user's choice (for checking a job
    /// afterwards, or when something went wrong).
    pub(super) fn export_transfer(&mut self) {
        let Some(folder) = nv_win::shell::pick_folder(self.hwnd, nv_text::t("transfer.export"), Some(&transfers_dir())) else { return };
        let stamp = stamp_file();
        let mut wrote = String::new();
        if let Some(text) = self.checklist_text() {
            let p = folder.join(format!("card-transfer-{stamp}.tsv"));
            if write_text_atomic(&p, &text).is_ok() {
                wrote = p.display().to_string();
            }
        }
        let log = transfer_log_path();
        if log.is_file() {
            let p = folder.join(format!("card-transfer-{stamp}.log"));
            if std::fs::copy(&log, &p).is_ok() && wrote.is_empty() {
                wrote = p.display().to_string();
            }
        }
        if wrote.is_empty() {
            self.set_status(nv_text::t("importer.no_pictures"));
        } else {
            self.set_status(&wrote);
        }
    }
}

// ---- card-to-disk transfer: files, checklist, ROBOCOPY worker ---------------------------------------------------

/// A byte count for humans: `1.23 GB`, `456 MB`, else `78 B`.
pub(super) fn fmt_bytes(b: u64) -> String {
    if b >= 1_000_000_000 {
        format!("{:.2} GB", b as f64 / 1_000_000_000.0)
    } else if b >= 1_000_000 {
        format!("{:.1} MB", b as f64 / 1_000_000.0)
    } else {
        format!("{b} B")
    }
}

/// The time part of a `now_stamp` stamp (`2026-12-14 22:33:43` -> `22:33:43`).
pub(super) fn time_only(s: &str) -> String {
    s.rsplit(' ').next().unwrap_or(s).to_string()
}

/// A duration as a clock: `1:23:45` over an hour, else `12:34`, else `0:07`.
pub(super) fn fmt_duration(d: std::time::Duration) -> String {
    let s = d.as_secs();
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, (s % 3600) / 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

/// Remaining-time estimate from the copying rate so far: nothing honest to show until some
/// bytes have actually moved for at least a second.
pub(super) fn eta_for(done_bytes: u64, total_bytes: u64, elapsed: std::time::Duration) -> Option<std::time::Duration> {
    if total_bytes > 0 && done_bytes >= total_bytes {
        return Some(std::time::Duration::ZERO);
    }
    if done_bytes == 0 || total_bytes == 0 || elapsed.as_secs() < 1 {
        return None;
    }
    let rate = done_bytes as f64 / elapsed.as_secs_f64();
    if rate <= 0.0 {
        return None;
    }
    Some(std::time::Duration::from_secs_f64((total_bytes - done_bytes) as f64 / rate))
}

/// `%LOCALAPPDATA%\NuViewer\transfers` (else the temp folder): the transfer ini, the current
/// checklist + log, and `history\` for finished runs.
pub(super) fn transfers_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    base.join("NuViewer").join("transfers")
}

pub(super) fn transfer_cfg_path() -> PathBuf {
    transfers_dir().join("card-transfer.ini")
}

pub(super) fn transfer_checklist_path() -> PathBuf {
    transfers_dir().join("current-transfer.tsv")
}

pub(super) fn transfer_log_path() -> PathBuf {
    transfers_dir().join("current-transfer.log")
}

pub(super) fn now_stamp() -> String {
    let (y, mo, d, h, m, s) = nv_core::batch::civil_from_unix(nv_core::batch::unix_of(std::time::SystemTime::now()), utc());
    format!("{y:04}-{mo:02}-{d:02} {h:02}:{m:02}:{s:02}")
}

pub(super) fn stamp_file() -> String {
    let (y, mo, d, h, m, s) = nv_core::batch::civil_from_unix(nv_core::batch::unix_of(std::time::SystemTime::now()), utc());
    format!("{y:04}{mo:02}{d:02}-{h:02}{m:02}{s:02}")
}

/// Write `text` to `path` via a sibling temp file + rename, so a crash mid-write cannot leave
/// a half checklist behind.
pub(super) fn write_text_atomic(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path)
}
