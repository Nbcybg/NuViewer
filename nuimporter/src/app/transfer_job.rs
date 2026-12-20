//! The transfer worker: the checklist file on disk and the ROBOCOPY copies it drives (one location at a time, all at once, or file by file).

use super::*;
use super::transfer::*;

/// Read a checklist file back into a plan (for Resume after a pause or a crash). Rows are
/// `<dest>\t<state>\t<size>\t<rel with />`; the `# dest` header lines carry the destinations,
/// `# source` / `# created` / `# order` the rest.
pub(super) fn read_checklist(path: &Path) -> Option<(TransferPlan, importer::TransferOrder)> {
    let text = std::fs::read_to_string(path).ok()?;
    let mut source: Option<PathBuf> = None;
    let mut created = String::new();
    let mut order = importer::TransferOrder::Card;
    let mut dest_map: std::collections::BTreeMap<usize, TransferDestCfg> = std::collections::BTreeMap::new();
    let mut entries: Vec<importer::CardFile> = Vec::new();
    let mut entry_index: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let mut marks: Vec<(usize, usize, CheckState)> = Vec::new();
    let mut file_times: Vec<(usize, usize, String, String)> = Vec::new();
    let mut folder_rows: Vec<(String, Vec<bool>)> = Vec::new();
    let mut started_wall: Option<String> = None;
    let mut finished_wall: Option<String> = None;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("# dest\t") {
            let f: Vec<&str> = rest.splitn(5, '\t').collect();
            if f.len() == 5 {
                if let Ok(i) = f[0].parse::<usize>() {
                    dest_map.insert(
                        i,
                        TransferDestCfg {
                            enabled: f[1] == "1",
                            filter: DestFilter::from_id(f[2]),
                            exts: importer::parse_ext_list(f[3]),
                            root: PathBuf::from(f[4]),
                        },
                    );
                }
            }
        } else if let Some(rest) = line.strip_prefix("# source\t") {
            source = Some(PathBuf::from(rest));
        } else if let Some(rest) = line.strip_prefix("# created\t") {
            created = rest.to_string();
        } else if let Some(rest) = line.strip_prefix("# order\t") {
            order = importer::TransferOrder::from_id(rest.trim());
        } else if let Some(rest) = line.strip_prefix("# started\t") {
            started_wall = Some(rest.to_string());
        } else if let Some(rest) = line.strip_prefix("# finished\t") {
            finished_wall = Some(rest.to_string());
        } else if let Some(rest) = line.strip_prefix("# folder\t") {
            // `# folder\t<existed mask per destination>\t<rel>`
            if let Some((mask, rel)) = rest.split_once('\t') {
                folder_rows.push((rel.to_string(), mask.chars().map(|c| c == '1').collect()));
            }
        } else if !line.starts_with('#') && !line.is_empty() {
            // Current rows: dest, state, size, modified secs, rel, start time, finish time.
            // Older rows stop at rel (or at modified secs): the missing times stay empty.
            let f: Vec<&str> = line.splitn(7, '\t').collect();
            if f.len() >= 4 {
                let (mtime_s, rel) = if f.len() >= 5 { (f[3], f[4]) } else { ("0", f[3]) };
                if let (Ok(di), Ok(size)) = (f[0].parse::<usize>(), f[2].parse::<u64>()) {
                    let state = match f[1] {
                        "DONE" => CheckState::Done,
                        "FAILED" => CheckState::Failed,
                        "CONFLICT" => CheckState::Conflict,
                        _ => CheckState::Pending,
                    };
                    let modified_secs = mtime_s.parse::<i64>().unwrap_or(0);
                    let idx = *entry_index.entry(rel.to_string()).or_insert_with(|| {
                        entries.push(importer::CardFile { rel: rel.to_string(), size, modified_secs });
                        entries.len() - 1
                    });
                    marks.push((di, idx, state));
                    let st = f.get(5).copied().unwrap_or("");
                    let ft = f.get(6).copied().unwrap_or("");
                    if !st.is_empty() || !ft.is_empty() {
                        file_times.push((di, idx, st.to_string(), ft.to_string()));
                    }
                }
            }
        }
    }
    let source = source?;
    let dests: Vec<TransferDestCfg> = dest_map.into_values().collect();
    let mut states = vec![vec![CheckState::Pending; entries.len()]; dests.len()];
    let mut run_states = vec![DestRunState::Idle; dests.len()];
    for (di, ei, st) in marks {
        if di < states.len() && ei < entries.len() {
            states[di][ei] = st;
        }
    }
    for (di, d) in dests.iter().enumerate() {
        if d.enabled && entries.iter().enumerate().all(|(ei, e)| !dest_takes(d, e) || states[di][ei] == CheckState::Done) {
            run_states[di] = DestRunState::Done;
        }
    }
    let nd = dests.len();
    let folders: Vec<PlanFolder> = folder_rows
        .into_iter()
        .map(|(rel, mut existed)| {
            existed.resize(nd, false);
            PlanFolder { rel, existed }
        })
        .collect();
    let origin: Vec<Vec<u8>> = states
        .iter()
        .map(|row| {
            row.iter()
                .map(|s| match s {
                    CheckState::Done => 1,
                    CheckState::Conflict => 2,
                    _ => 0,
                })
                .collect()
        })
        .collect();
    let skipped_at_start = origin.iter().flat_map(|r| r.iter()).filter(|o| **o == 1).count();
    let mut file_start: Vec<Vec<Option<String>>> = vec![vec![None; entries.len()]; nd];
    let mut file_finish: Vec<Vec<Option<String>>> = vec![vec![None; entries.len()]; nd];
    for (di, ei, st, ft) in file_times {
        if di < nd && ei < entries.len() {
            if !st.is_empty() {
                file_start[di][ei] = Some(st);
            }
            if !ft.is_empty() {
                file_finish[di][ei] = Some(ft);
            }
        }
    }
    Some((
        TransferPlan {
            source,
            dests,
            entries,
            folders,
            states,
            origin,
            skipped_at_start,
            file_start,
            file_finish,
            current: vec![None; nd],
            started_wall,
            finished_wall,
            dest_started_wall: vec![None; nd],
            dest_finished_wall: vec![None; nd],
            run_states,
            created,
            dest_started: vec![None; nd],
            dest_paused_total: vec![std::time::Duration::ZERO; nd],
            dest_pause_since: vec![None; nd],
            dest_finished: vec![None; nd],
            started: None,
            paused_total: std::time::Duration::ZERO,
            pause_since: None,
            finished: None,
        },
        order,
    ))
}

/// What the worker thread runs: the frozen plan plus the pause/stop signals. Cheap to build,
/// everything in it is owned by the thread.
pub(super) struct TransferJob {
    pub(super) gen: u64,
    pub(super) source: PathBuf,
    pub(super) dests: Vec<TransferDestCfg>,
    pub(super) entries: Arc<Vec<importer::CardFile>>,
    pub(super) states: Arc<Vec<Vec<CheckState>>>,
    pub(super) overwrite: bool,
    pub(super) mode: TransferMode,
    pub(super) order: importer::TransferOrder,
    pub(super) shared: Arc<TransferShared>,
    pub(super) tx: mpsc::Sender<Msg>,
    pub(super) wake: Arc<dyn Fn() + Send + Sync>,
    pub(super) log_path: PathBuf,
}

pub(super) fn tlog(log: &Arc<std::sync::Mutex<std::fs::File>>, line: &str) {
    use std::io::Write;
    if let Ok(mut f) = log.lock() {
        let _ = writeln!(f, "{line}");
    }
}

pub(super) fn tsend(job: &TransferJob, msg: Msg) {
    let _ = job.tx.send(msg);
    (job.wake)();
}

/// Wait out a pause (the window cleared it to resume). Returns false when stopped.
pub(super) fn wait_paused(shared: &TransferShared) -> bool {
    while shared.pause.load(Ordering::Relaxed) && !shared.stop.load(Ordering::Relaxed) {
        std::thread::sleep(std::time::Duration::from_millis(80));
    }
    !shared.stop.load(Ordering::Relaxed)
}

/// The ROBOCOPY file arguments for a destination's filter: pictures/video/audio become their
/// extension patterns, an include list its patterns, an exclude list goes to /XF.
pub(super) fn robocopy_filter_args(dest: &TransferDestCfg) -> (Vec<String>, Vec<String>) {
    let pats = |exts: &[&str]| exts.iter().map(|e| format!("*.{e}")).collect::<Vec<String>>();
    match dest.filter {
        DestFilter::All => (vec![], vec![]),
        DestFilter::Pictures => {
            let exts: Vec<&str> = nv_codecs::supported_extensions().into_iter().filter(|e| importer::file_category(e) == importer::FileCat::Pictures).collect();
            (pats(&exts), vec![])
        }
        DestFilter::Video => {
            let mut exts: Vec<&str> = nv_codecs::media::VIDEO_EXTS.to_vec();
            exts.extend(nv_codecs::media::PRO_EXTS);
            (pats(&exts), vec![])
        }
        DestFilter::Audio => (pats(nv_codecs::media::AUDIO_EXTS), vec![]),
        DestFilter::Include => (dest.exts.iter().map(|e| format!("*.{e}")).collect(), vec![]),
        DestFilter::Exclude => (vec![], dest.exts.iter().map(|e| format!("*.{e}")).collect()),
    }
}

/// Run ROBOCOPY once, streaming its output to the log and calling `on_file` with the card-
/// relative path of each file it copies (parsed out of the /FP lines by finding the source
/// root in them, which works whatever language the output is in). Returns the exit code
/// (0-7 is success for ROBOCOPY, 8+ failure); a pause/stop kills the child.
pub(super) fn run_robocopy(args: &[String], shared: &TransferShared, log: &Arc<std::sync::Mutex<std::fs::File>>, source_root: &Path, on_file: &mut dyn FnMut(&str)) -> i32 {
    use std::io::{BufRead, BufReader};
    use std::os::windows::process::CommandExt;
    let mut cmd = std::process::Command::new("robocopy");
    cmd.args(args).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).creation_flags(0x0800_0000);
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            tlog(log, &format!("ROBOCOPY could not start: {e}"));
            return 99;
        }
    };
    let pid = child.id();
    shared.register(pid);
    let root_s = source_root.display().to_string();
    let root_lower = root_s.to_ascii_lowercase();
    let err_log = log.clone();
    let err_thread = child.stderr.take().map(|err| {
        std::thread::spawn(move || {
            for line in BufReader::new(err).lines().flatten() {
                tlog(&err_log, &line);
            }
        })
    });
    let mut killed = false;
    if let Some(out) = child.stdout.take() {
        for line in BufReader::new(out).lines().flatten() {
            tlog(log, &line);
            if (shared.pause.load(Ordering::Relaxed) || shared.stop.load(Ordering::Relaxed)) && !killed {
                killed = true;
                shared.kill_children();
            }
            let lower = line.to_ascii_lowercase();
            if let Some(at) = lower.find(&root_lower) {
                let rel = line[at + root_s.len()..].trim_start_matches(['\\', '/', ' ', '\t']);
                if !rel.is_empty() {
                    on_file(&rel.replace('\\', "/"));
                }
            }
        }
    }
    let code = child.wait().map(|s| s.code().unwrap_or(99)).unwrap_or(99);
    shared.unregister(pid);
    if let Some(t) = err_thread {
        let _ = t.join();
    }
    code
}

pub(super) fn mtime_secs_of(md: &std::fs::Metadata) -> i64 {
    md.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// Whether the destination already holds this file exactly as the card has it (same size
/// and same modification time — what a finished ROBOCOPY `/COPY:DAT` leaves behind). A
/// same-size file with a different time is a different file, not a copy.
pub(super) fn dest_matches(entry: &importer::CardFile, dest_root: &Path) -> bool {
    match std::fs::metadata(dest_root.join(&entry.rel)) {
        Ok(m) => m.len() == entry.size && (entry.modified_secs == 0 || mtime_secs_of(&m) == entry.modified_secs),
        Err(_) => false,
    }
}

/// Whether something (different) already sits at this file's destination path.
pub(super) fn dest_exists_differs(entry: &importer::CardFile, dest_root: &Path) -> bool {
    dest_root.join(&entry.rel).is_file() && !dest_matches(entry, dest_root)
}

/// After a whole-tree copy: which of this destination's files are actually there as the
/// card has them (done), which are missing (failed — e.g. the card file could not be read),
/// and which exist but differ (conflicts — left untouched unless overwriting is on).
pub(super) fn verify_dest(job: &TransferJob, di: usize, dest: &TransferDestCfg) -> (Vec<String>, Vec<String>, Vec<String>) {
    let mut done = Vec::new();
    let mut failed = Vec::new();
    let mut conflicts = Vec::new();
    for (ei, e) in job.entries.iter().enumerate() {
        if !dest_takes(dest, e) {
            continue;
        }
        if job.states[di][ei] == CheckState::Done {
            continue;
        }
        if dest_matches(e, &dest.root) {
            done.push(e.rel.clone());
        } else if dest_exists_differs(e, &dest.root) {
            conflicts.push(e.rel.clone());
        } else {
            failed.push(e.rel.clone());
        }
    }
    (done, failed, conflicts)
}

/// Copy one destination with a single whole-tree ROBOCOPY (pausing kills and restarts it;
/// ROBOCOPY then skips what already landed identical, which is the resume).
pub(super) fn copy_one_dest(job: &TransferJob, log: &Arc<std::sync::Mutex<std::fs::File>>, di: usize) {
    let dest = &job.dests[di];
    tsend(job, Msg::TransferDestState { gen: job.gen, dest: di, state: DestRunState::Running });
    loop {
        if job.shared.stop.load(Ordering::Relaxed) {
            tsend(job, Msg::TransferDestState { gen: job.gen, dest: di, state: DestRunState::Cancelled });
            return;
        }
        if job.shared.pause.load(Ordering::Relaxed) {
            tsend(job, Msg::TransferDestState { gen: job.gen, dest: di, state: DestRunState::Paused });
            if !wait_paused(&job.shared) {
                tsend(job, Msg::TransferDestState { gen: job.gen, dest: di, state: DestRunState::Cancelled });
                return;
            }
            tsend(job, Msg::TransferDestState { gen: job.gen, dest: di, state: DestRunState::Running });
        }
        let (patterns, xf) = robocopy_filter_args(dest);
        let mut args: Vec<String> = vec![job.source.display().to_string(), dest.root.display().to_string()];
        args.extend(patterns.iter().cloned());
        args.extend(["/S", "/COPY:DAT", "/DCOPY:DAT", "/R:2", "/W:2", "/XJ", "/V", "/TS", "/FP", "/NP"].iter().map(|s| s.to_string()));
        if !job.overwrite {
            // Never overwrite a destination file that differs (newer or older than the
            // card's): those stay conflicts for the user to decide on, not silent losses.
            args.extend(["/XN", "/XO"].iter().map(|s| s.to_string()));
        }
        if !xf.is_empty() {
            args.push("/XF".to_string());
            args.extend(xf.iter().cloned());
        }
        for junk in ["$RECYCLE.BIN", "System Volume Information"] {
            let p = job.source.join(junk);
            if p.is_dir() {
                args.push("/XD".to_string());
                args.push(p.display().to_string());
            }
        }
        tlog(log, &format!("--- ROBOCOPY {} -> {} (location {})", job.source.display(), dest.root.display(), di + 1));
        let tx = job.tx.clone();
        let wake_done = job.wake.clone();
        let gen = job.gen;
        // ROBOCOPY names a file as it starts it: the previous file is done by then, this
        // one is current (its live % is the size landing at the destination).
        let last_started: std::cell::RefCell<Option<String>> = std::cell::RefCell::new(None);
        let mut on_file = |rel: &str| {
            let prev = last_started.borrow_mut().take();
            if let Some(prev) = prev {
                let _ = tx.send(Msg::TransferProgress { gen, dest: di, done: vec![prev], failed: vec![], conflicts: vec![] });
            }
            let _ = tx.send(Msg::TransferCurrent { gen, dest: di, rel: rel.to_string() });
            *last_started.borrow_mut() = Some(rel.to_string());
            wake_done();
        };
        let code = run_robocopy(&args, &job.shared, log, &job.source, &mut on_file);
        if let Some(prev) = last_started.borrow_mut().take() {
            let _ = tx.send(Msg::TransferProgress { gen, dest: di, done: vec![prev], failed: vec![], conflicts: vec![] });
        }
        let _ = tx.send(Msg::TransferCurrent { gen, dest: di, rel: String::new() });
        wake_done();
        if job.shared.stop.load(Ordering::Relaxed) {
            tsend(job, Msg::TransferDestState { gen: job.gen, dest: di, state: DestRunState::Cancelled });
            return;
        }
        if job.shared.pause.load(Ordering::Relaxed) {
            // Killed mid-copy by Pause: loop round (state + wait happen at the top, then
            // ROBOCOPY runs again and skips what landed).
            continue;
        }
        let (done, failed, conflicts) = verify_dest(job, di, dest);
        if !done.is_empty() || !failed.is_empty() || !conflicts.is_empty() {
            tsend(job, Msg::TransferProgress { gen: job.gen, dest: di, done, failed: failed.clone(), conflicts: conflicts.clone() });
        }
        let state = if code < 8 && failed.is_empty() && conflicts.is_empty() { DestRunState::Done } else { DestRunState::Failed };
        tlog(log, &format!("--- location {} finished: ROBOCOPY exit {code}, {state:?}", di + 1));
        tsend(job, Msg::TransferDestState { gen: job.gen, dest: di, state });
        return;
    }
}

/// File by file: each file ROBOCOPYd to every location that takes it, in checklist order —
/// slow (a ROBOCOPY start per file) but every tick is exact, and a pause lands between files.
pub(super) fn copy_by_file(job: &TransferJob, log: &Arc<std::sync::Mutex<std::fs::File>>) {
    let enabled: Vec<usize> = job.dests.iter().enumerate().filter(|(_, d)| d.enabled).map(|(i, _)| i).collect();
    for &di in &enabled {
        tsend(job, Msg::TransferDestState { gen: job.gen, dest: di, state: DestRunState::Running });
    }
    let mut any_failed = vec![false; job.dests.len()];
    let mut any_conflict = vec![false; job.dests.len()];
    'outer: for (ei, e) in job.entries.iter().enumerate() {
        if job.shared.stop.load(Ordering::Relaxed) {
            break;
        }
        if job.shared.pause.load(Ordering::Relaxed) {
            for &di in &enabled {
                tsend(job, Msg::TransferDestState { gen: job.gen, dest: di, state: DestRunState::Paused });
            }
            if !wait_paused(&job.shared) {
                break 'outer;
            }
            for &di in &enabled {
                tsend(job, Msg::TransferDestState { gen: job.gen, dest: di, state: DestRunState::Running });
            }
        }
        let src_path = job.source.join(&e.rel);
        let (Some(src_dir), Some(src_name)) = (src_path.parent().map(|p| p.to_path_buf()), src_path.file_name().map(|n| n.to_string_lossy().into_owned())) else { continue };
        for &di in &enabled {
            if job.shared.stop.load(Ordering::Relaxed) {
                break 'outer;
            }
            let dest = &job.dests[di];
            if !dest_takes(dest, e) || job.states[di][ei] == CheckState::Done {
                continue;
            }
            let dst_dir = dest.root.join(src_path.parent().and_then(|p| p.strip_prefix(&job.source).ok()).unwrap_or(Path::new("")));
            // Already there exactly: tick it off without copying. There but different:
            // a conflict — left untouched unless overwriting is on.
            if dest_matches(e, &dest.root) {
                tsend(job, Msg::TransferProgress { gen: job.gen, dest: di, done: vec![e.rel.clone()], failed: vec![], conflicts: vec![] });
                continue;
            }
            if dest_exists_differs(e, &dest.root) && !job.overwrite {
                any_conflict[di] = true;
                tlog(log, &format!("--- CONFLICT {} at {} (left untouched)", e.rel, dest.root.display()));
                tsend(job, Msg::TransferProgress { gen: job.gen, dest: di, done: vec![], failed: vec![], conflicts: vec![e.rel.clone()] });
                continue;
            }
            let _ = std::fs::create_dir_all(&dst_dir);
            let args: Vec<String> = vec![
                src_dir.display().to_string(),
                dst_dir.display().to_string(),
                src_name.clone(),
                "/COPY:DAT".into(),
                "/DCOPY:DAT".into(),
                "/R:2".into(),
                "/W:2".into(),
                "/XJ".into(),
                "/NP".into(),
                "/NJH".into(),
                "/NJS".into(),
            ];
            tlog(log, &format!("--- {} -> {} ({})", e.rel, dest.root.display(), di + 1));
            tsend(job, Msg::TransferCurrent { gen: job.gen, dest: di, rel: e.rel.clone() });
            let mut no_op = |_: &str| {};
            let code = run_robocopy(&args, &job.shared, log, &job.source, &mut no_op);
            tsend(job, Msg::TransferCurrent { gen: job.gen, dest: di, rel: String::new() });
            let dst_file = dst_dir.join(&src_name);
            let ok = code < 8 && dest_matches(e, &dest.root) || (code < 8 && std::fs::metadata(&dst_file).map(|m| m.len() == e.size).unwrap_or(false) && e.modified_secs == 0);
            if ok {
                tsend(job, Msg::TransferProgress { gen: job.gen, dest: di, done: vec![e.rel.clone()], failed: vec![], conflicts: vec![] });
            } else {
                any_failed[di] = true;
                tsend(job, Msg::TransferProgress { gen: job.gen, dest: di, done: vec![], failed: vec![e.rel.clone()], conflicts: vec![] });
            }
        }
    }
    for &di in &enabled {
        let state = if job.shared.stop.load(Ordering::Relaxed) {
            DestRunState::Cancelled
        } else if any_failed[di] || any_conflict[di] {
            DestRunState::Failed
        } else {
            DestRunState::Done
        };
        tsend(job, Msg::TransferDestState { gen: job.gen, dest: di, state });
    }
}

/// The transfer worker: opens the log, runs the chosen strategy, reports the end.
pub(super) fn run_transfer_job(job: &TransferJob) {
    let _ = std::fs::create_dir_all(transfers_dir());
    let log_file = std::fs::OpenOptions::new().create(true).append(true).open(&job.log_path);
    let log = Arc::new(std::sync::Mutex::new(match log_file {
        Ok(f) => f,
        Err(_) => {
            let _ = job.tx.send(Msg::TransferDone { gen: job.gen, cancelled: false });
            (job.wake)();
            return;
        }
    }));
    tlog(&log, &format!("=== transfer {} : {} (order {}, strategy {})", now_stamp(), job.source.display(), job.order.id(), job.mode.id()));
    for (i, d) in job.dests.iter().enumerate() {
        tlog(&log, &format!("--- location {}: {} filter={} exts={} enabled={}", i + 1, d.root.display(), d.filter.id(), d.exts.join(","), d.enabled));
    }
    match job.mode {
        TransferMode::ByLocation => {
            for di in 0..job.dests.len() {
                if job.shared.stop.load(Ordering::Relaxed) {
                    break;
                }
                if job.dests[di].enabled {
                    copy_one_dest(job, &log, di);
                }
            }
        }
        TransferMode::Parallel => {
            std::thread::scope(|scope| {
                for di in 0..job.dests.len() {
                    if job.dests[di].enabled {
                        let job_ref = job;
                        let log_ref = &log;
                        scope.spawn(move || copy_one_dest(job_ref, log_ref, di));
                    }
                }
            });
        }
        TransferMode::ByFile => copy_by_file(job, &log),
    }
    let cancelled = job.shared.stop.load(Ordering::Relaxed);
    tlog(&log, &format!("=== transfer ended {} ({})", now_stamp(), if cancelled { "cancelled" } else { "finished" }));
    job.shared.done.store(true, Ordering::Relaxed);
    tsend(job, Msg::TransferDone { gen: job.gen, cancelled });
}
