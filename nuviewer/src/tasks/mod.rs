//! NuTasks: runs the queue of `nv_core::jobs` (quick upscale and upscale by model), one picture at a time, in the
//! background.
//!
//! It is started by the program that hands it work and leaves by itself some minutes after the last picture. While it
//! runs there is an icon near the clock: its hint says how far the work is, a click opens the window (the list, pause,
//! cancel, retry), and a Windows notification says when a batch is over. Closing the other programs changes nothing.
//! "Quit" keeps what is not finished; the next start asks whether to resume it.
//!
//! NuTasks is not a program file of its own: it is `nuviewer.exe --tasks`, a second process. The viewer already holds
//! every decoder, so a separate .exe would have added about 16 MB to the download for the same code.
//!
//! `nuviewer.exe --tasks` (works and shows only the icon) | `... --tasks --show` (also opens the window).
//! Tests: `NUVIEWER_TASKS_DIR` (own queue), `NUTASKS_TEST=1` (no questions: unfinished work is resumed, no notification),
//! `NUTASKS_IDLE_SECS` (how long it stays after the last picture).

mod view;

use nv_core::ai_upscale;
use nv_core::jobs::{self, Queue, State, Task, Work};
use nv_core::power::AfterAction;
use nv_core::upscale::{self, Failure};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::System::JobObjects::{AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Power::{SetThreadExecutionState, ES_CONTINUOUS, ES_SYSTEM_REQUIRED};
use windows::Win32::System::Threading::{GetCurrentProcess, SetPriorityClass, BELOW_NORMAL_PRIORITY_CLASS};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const AGENT_CLASS: PCWSTR = w!("NuTasksAgent");
const WM_TRAY: u32 = WM_APP + 1;
/// Sent by Windows (to the tray window) when the notification itself is clicked.
const NIN_BALLOON_CLICK: u32 = WM_USER + 5;
const TIMER: usize = 1;
const TICK_MS: u32 = 250;
const IDLE_SECS: u64 = 180;

const MENU_OPEN: usize = 1;
const MENU_PAUSE: usize = 2;
const MENU_CANCEL: usize = 3;
const MENU_QUIT: usize = 4;

// The window's controls.
const ID_TICK: u16 = 100;
const ID_HEAD: u16 = 101;
const ID_BAR: u16 = 102;
const ID_TIME: u16 = 103;
const ID_LIST: u16 = 104;
const ID_DETAIL: u16 = 105;
const ID_CANCEL_ONE: u16 = 106;
const ID_CANCEL_ALL: u16 = 107;
const ID_PAUSE: u16 = 108;
const ID_RETRY: u16 = 109;
const ID_OPEN_FOLDER: u16 = 110;
const ID_CLEAR: u16 = 111;
/// The program is leaving: close the window.
const ID_LEAVE: u16 = 112;

struct Running {
    work: Work,
    cancel: Arc<AtomicBool>,
    /// How far an AI model is with the picture, in thousandths (stays 0 for a quick upscale).
    permille: Arc<AtomicU32>,
    since: Instant,
}

/// What a tick found worth a Windows notification.
enum Notice {
    /// A batch is over: `summary` says how it went.
    BatchEnded { summary: String, failed: bool },
    /// The queue stopped itself (a full disk, an engine that can't work): the reason, for the user.
    Paused(String),
    /// §8: the after-job power action was scheduled (the agent window thread then shows the
    /// countdown dialog, outside the tick's borrow of the agent).
    Power { after: AfterAction, delay_s: u32 },
}

/// §8: a convert batch's pending power action and how its batch ended, held until the
/// queue is empty. `Batch::after` is cleared when the trigger decision is made, so a
/// restart can tell a still-pending action from one already fired or blocked.
#[derive(Clone, Copy, PartialEq, Debug)]
struct PendingPower {
    batch: u64,
    after: AfterAction,
    delay_s: u32,
    even_on_failure: bool,
    failed: usize,
}

/// §7: one running convert batch's log with its counters, kept in the agent until the batch
/// is terminal and its after-action (if any) has been decided. The counters live here (not
/// read back from the queue) so finishing still works if the batch leaves the queue first.
struct BatchLog {
    log: nv_core::convert_log::ConvertLog,
    started: Instant,
    total: usize,
    ok: usize,
    failed: usize,
}

impl PendingPower {
    /// The §8 trigger rule: not Nothing, and either nothing failed or the user asked for it even so.
    fn should_run(self) -> bool {
        self.after != AfterAction::Nothing && (self.failed == 0 || self.even_on_failure)
    }
}

/// The pending power action of the last terminal convert batch in `q` whose `Batch::after`
/// is still set — the value serialized in the convert batch line (§5.1/§8), so it survives
/// a restart even if the batch was already reported while other work was still queued.
/// None when no such batch has ended.
fn pending_power(q: &Queue) -> Option<PendingPower> {
    let mut found = None;
    for b in &q.batches {
        if b.items.is_empty() || b.items.iter().any(|i| i.state.is_open()) {
            continue;
        }
        if let Some((after, delay_s, even_on_failure)) = b.after {
            found = Some(PendingPower { batch: b.id, after, delay_s, even_on_failure, failed: b.items.iter().filter(|i| matches!(i.state, State::Failed(_))).count() });
        }
    }
    found
}

struct Agent {
    hwnd: HWND,
    dir: PathBuf,
    queue: Queue,
    running: Option<Running>,
    tx: mpsc::Sender<(u64, usize, std::result::Result<PathBuf, Failure>, Option<nv_core::convert::Outcome>, Duration)>,
    rx: mpsc::Receiver<(u64, usize, std::result::Result<PathBuf, Failure>, Option<nv_core::convert::Outcome>, Duration)>,
    /// Time spent on the pictures made, and how many: what the guess of the time left is made from.
    spent: Duration,
    made: usize,
    /// When the work that is going on now began (None while idle).
    working_since: Option<Instant>,
    idle_since: Instant,
    /// The window's handle while it is open, as a number (0 = closed).
    form: isize,
    /// Failures that happened while the window was closed and have not been looked at: the program stays until they are.
    unseen_failures: bool,
    leaving: bool,
    /// The list on disk is behind: it is written again on the next tick.
    unsaved: bool,
    /// §8: a finished convert batch's power action, held until the queue is empty (no
    /// Waiting/Running picture anywhere), then fired once and cleared.
    power_pending: Option<PendingPower>,
    /// §7: open convert logs by batch id (created when a batch's first picture starts,
    /// finished and removed when the batch is terminal and its after-action is decided).
    convert_logs: HashMap<u64, BatchLog>,
    leash: Arc<Leash>,
    hint: String,
    taskbar_created: u32,
    quiet: bool,
    idle_for: Duration,
}

thread_local! {
    static AGENT: RefCell<Option<Agent>> = const { RefCell::new(None) };
}

/// Run `f` on the agent. Never keep this across anything that runs a message loop (a menu, a window, a message box).
fn with<R>(f: impl FnOnce(&mut Agent) -> R) -> Option<R> {
    AGENT.with(|a| a.borrow_mut().as_mut().map(f))
}

impl Agent {
    /// Write the list. Without the file a crash would lose it, so while it can't be written no new picture is started
    /// (`start_next`); every tick tries again, and the work goes on by itself once it succeeds.
    fn save(&mut self) {
        self.unsaved = jobs::store(&self.dir, &self.queue).is_err();
    }

    fn on_current(&self) -> Duration {
        self.running.as_ref().map(|r| r.since.elapsed()).unwrap_or_default()
    }

    /// 0..=1000 of the picture in hand.
    fn permille(&self) -> u32 {
        self.running.as_ref().map(|r| r.permille.load(Ordering::Relaxed)).unwrap_or(0)
    }

    /// Tell the worker to give up on the picture in hand if the queue no longer wants it.
    fn stop_unwanted(&mut self) {
        if let Some(r) = &self.running {
            let wanted = self.queue.batches.iter().find(|b| b.id == r.work.batch).and_then(|b| b.items.get(r.work.index)).is_some_and(|i| i.state == State::Running);
            if !wanted {
                r.cancel.store(true, Ordering::Relaxed);
            }
        }
    }

    fn start_next(&mut self) {
        if self.running.is_some() || self.leaving || self.unsaved {
            return;
        }
        let Some(work) = self.queue.start_next() else { return };
        self.save();
        // §7: open this batch's log before its first file (once per batch; a log that cannot
        // be opened never fails the conversion, as in the gallery job).
        if let Task::Convert(spec) = &work.task {
            if spec.write_log && !self.convert_logs.contains_key(&work.batch) {
                if let Ok(log) = nv_core::convert_log::ConvertLog::create(&spec.summary(), nv_core::convert_log::ffmpeg_description().as_deref()) {
                    let total = self.queue.batches.iter().find(|b| b.id == work.batch).map(|b| b.items.len()).unwrap_or(0);
                    self.convert_logs.insert(work.batch, BatchLog { log, started: Instant::now(), total, ok: 0, failed: 0 });
                }
            }
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let permille = Arc::new(AtomicU32::new(0));
        let (tx, job, flag, far) = (self.tx.clone(), work.clone(), cancel.clone(), permille.clone());
        let leash = self.leash.clone();
        std::thread::spawn(move || {
            unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED) }; // the PC does not fall asleep under the work
            let started = Instant::now();
            let (result, outcome) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run_task(&job, &flag, &far, &leash)))
                .unwrap_or_else(|_| (Err(Failure::Picture(nv_codecs::errors::tag(6001, "decoder panicked"))), None));
            unsafe { SetThreadExecutionState(ES_CONTINUOUS) };
            let _ = tx.send((job.batch, job.index, result, outcome, started.elapsed()));
        });
        self.running = Some(Running { work, cancel, permille, since: Instant::now() });
    }

    /// Everything that happens on the timer. Returns what to say in a notification.
    fn tick(&mut self) -> Vec<Notice> {
        let paused_before = self.queue.paused;
        let mut changed = false;
        while let Ok((batch, index, result, outcome, elapsed)) = self.rx.try_recv() {
            if let Some(r) = self.running.take() {
                if result.is_ok() {
                    self.spent += r.since.elapsed();
                    self.made += 1;
                }
            }
            if matches!(result, Err(Failure::Picture(_) | Failure::DiskFull(_) | Failure::NoEngine(_))) && self.form == 0 {
                self.unseen_failures = true;
            }
            // §7: this file's log line (convert batches only; a cancelled picture gets none,
            // it is counted as skipped in the summary). Path/total are read before `finish`.
            if self.convert_logs.contains_key(&batch) {
                let lookup = self.queue.batches.iter().find(|b| b.id == batch).and_then(|b| b.items.get(index).map(|i| (b.items.len(), i.path.clone())));
                match (&result, &outcome) {
                    (Ok(_), Some(done)) if done.skipped => {
                        // P5: the exact destination already existed and nothing was written:
                        // a SKIP line, and the summary counts it through total - ok - failed.
                        if let Some((total, path)) = &lookup {
                            self.convert_logs.get_mut(&batch).unwrap().log.file_skip(index + 1, *total, path, &done.dest);
                        }
                    }
                    (Ok(_), Some(done)) => {
                        let bl = self.convert_logs.get_mut(&batch).unwrap();
                        bl.ok += 1;
                        if let Some((total, path)) = &lookup {
                            bl.log.file_line(index + 1, *total, path, done, elapsed);
                        }
                    }
                    (Ok(_), None) => {
                        self.convert_logs.get_mut(&batch).unwrap().ok += 1;
                    }
                    (Err(Failure::Cancelled), _) => {}
                    (Err(e), _) => {
                        let text = failure_text(e);
                        let bl = self.convert_logs.get_mut(&batch).unwrap();
                        bl.failed += 1;
                        if let Some((total, path)) = &lookup {
                            let plain = nv_codecs::errors::plain(&text);
                            bl.log.file_error(index + 1, *total, path, &plain);
                        }
                    }
                }
            }
            self.queue.finish(batch, index, result);
            changed = true;
        }
        if !self.leaving && jobs::take_requests(&self.dir, &mut self.queue) {
            changed = true;
        }
        // §8: capture a finished convert batch's pending power action. It is held (not
        // fired) below while any picture is still open.
        if let Some(p) = pending_power(&self.queue) {
            self.power_pending = Some(p);
        }
        let ended = self.queue.take_ended();
        if changed || ended.is_some() || self.unsaved {
            self.save();
        }
        self.start_next();
        if self.running.is_some() || (self.queue.has_open() && !self.queue.paused) {
            self.working_since.get_or_insert_with(Instant::now);
            self.idle_since = Instant::now();
        } else {
            self.working_since = None;
        }
        if self.form != 0 || self.queue.has_open() {
            self.idle_since = Instant::now();
        }
        let hint = view::tray_hint(&self.queue);
        if hint != self.hint {
            self.hint = hint;
            tray(self.hwnd, NIM_MODIFY, &self.hint, None);
        }
        let mut notices = Vec::new();
        // The queue stopped itself on a disk that is full or an engine that can't work: say why, at once, instead of
        // leaving it to the tiny hint over the tray icon.
        if !paused_before && self.queue.paused && !self.queue.pause_reason.is_empty() {
            notices.push(Notice::Paused(self.queue.pause_reason.clone()));
        } else if let Some(c) = ended {
            notices.push(Notice::BatchEnded { summary: c.summary(), failed: c.failed > 0 });
        }
        // §8 trigger (Phase 2 site): the queue is empty — nothing running, nothing waiting
        // anywhere — after having contained a convert batch with an after-action. Fire it
        // once (the pending action is taken here however the rule decides), using the
        // after/delay/even-on-failure values serialized on that batch. The countdown
        // dialog itself is shown by the window procedure, after this borrow is released.
        if self.running.is_none() && !self.queue.has_open() {
            if let Some(p) = self.power_pending.take() {
                // The decision is made now, whatever it is: clear the pending action on
                // every convert batch and persist that before spawning anything, so a
                // restart cannot fire it twice (a retry re-arms it in `retry_failed`).
                let ids: Vec<u64> = self.queue.batches.iter().filter(|b| matches!(b.task, Task::Convert(_))).map(|b| b.id).collect();
                for id in ids {
                    self.queue.clear_convert_after(id);
                }
                self.save();
                if p.should_run() {
                    match nv_core::power::schedule(p.after, p.delay_s) {
                        Ok(()) => {
                            if self.quiet {
                                eprintln!("NuTasks: power {:?} scheduled in {}s", p.after, p.delay_s);
                            }
                            if let Some(bl) = self.convert_logs.get_mut(&p.batch) {
                                bl.log.power_line(&format!("power: {:?} scheduled in {}s", p.after, p.delay_s));
                            }
                            notices.push(Notice::Power { after: p.after, delay_s: p.delay_s });
                        }
                        Err(e) => {
                            eprintln!("NuTasks: power {:?} scheduling failed: {e}", p.after);
                            if let Some(bl) = self.convert_logs.get_mut(&p.batch) {
                                bl.log.power_line(&format!("power: scheduling failed: {e}"));
                            }
                        }
                    }
                } else {
                    if self.quiet {
                        eprintln!("NuTasks: power {:?} not scheduled ({} failed)", p.after, p.failed);
                    }
                    if let Some(bl) = self.convert_logs.get_mut(&p.batch) {
                        bl.log.power_line(&format!("power: not scheduled ({} failed)", p.failed));
                    }
                }
            }
        }
        // §7: finish the log of every convert batch that is terminal and whose after-action
        // has been decided (or never existed); a batch still carrying its action keeps its
        // log so the decision above could write its power line into it first.
        let finished_logs: Vec<u64> = self.convert_logs.iter().filter(|(id, _bl)| {
            match self.queue.batches.iter().find(|b| b.id == **id) {
                None => true,
                Some(b) => b.after.is_none() && !b.items.is_empty() && b.items.iter().all(|i| !i.state.is_open()),
            }
        }).map(|(id, _)| *id).collect();
        for id in finished_logs {
            if let Some(mut bl) = self.convert_logs.remove(&id) {
                let skipped = bl.total.saturating_sub(bl.ok + bl.failed);
                bl.log.finish(bl.ok, bl.failed, skipped, bl.started.elapsed());
            }
        }
        notices
    }

    fn may_leave(&self) -> bool {
        self.running.is_none() && self.form == 0 && !self.queue.has_open() && !self.unseen_failures && !jobs::has_requests(&self.dir) && self.idle_since.elapsed() >= self.idle_for
    }
}

// ---- the work -----------------------------------------------------------------------------------------------------

/// Ties the AI engine to this process: however NuTasks ends (also when it is killed), Windows ends the engine with it,
/// so none is ever left holding the graphics card.
struct Leash(Option<HANDLE>);

// A job object may be used from any thread.
unsafe impl Send for Leash {}
unsafe impl Sync for Leash {}

impl Leash {
    fn new() -> Leash {
        unsafe {
            let Ok(job) = CreateJobObjectW(None, PCWSTR::null()) else { return Leash(None) };
            let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let set = SetInformationJobObject(job, JobObjectExtendedLimitInformation, &info as *const _ as *const core::ffi::c_void, std::mem::size_of_val(&info) as u32);
            Leash(set.is_ok().then_some(job))
        }
    }

    fn hold(&self, child: &std::process::Child) {
        use std::os::windows::io::AsRawHandle;
        if let Some(job) = self.0 {
            unsafe {
                let _ = AssignProcessToJobObject(job, HANDLE(child.as_raw_handle()));
            }
        }
    }
}

/// Plain wording of a failed item for its log line (§7).
fn failure_text(e: &Failure) -> String {
    match e {
        Failure::Cancelled => "cancelled".into(),
        Failure::DiskFull(s) | Failure::NoEngine(s) | Failure::Picture(s) => s.clone(),
    }
}

/// Do what the batch asks with one picture. Runs on a worker thread. The returned outcome
/// (convert only) is what the agent writes into the batch log (§7).
fn run_task(work: &Work, cancel: &AtomicBool, permille: &AtomicU32, leash: &Leash) -> (std::result::Result<PathBuf, Failure>, Option<nv_core::convert::Outcome>) {
    match &work.task {
        Task::Quick(spec) => (upscale::upscale_file(&work.path, spec, cancel), None),
        Task::Model(spec) => {
            let engine = match ai_upscale::Engine::find() {
                Ok(e) => e,
                Err(e) => return (Err(Failure::NoEngine(e)), None),
            };
            let progress = |p: f32| permille.store((p * 1000.0) as u32, Ordering::Relaxed);
            let started = |child: &std::process::Child| leash.hold(child);
            (ai_upscale::upscale_file(&work.path, spec, &engine, &ai_upscale::work_dir(), &ai_upscale::Watch { cancel, progress: &progress, started: &started }), None)
        }
        Task::Convert(spec) => {
            // §5.2: the cancel flag is wired through; `convert_one_core` reports no
            // progress of its own, so `permille` stays 0 for a convert (as for a quick
            // upscale). Its failures already are `upscale::Failure`, ready for `Queue::finish`.
            let mut core = spec.core_spec();
            // The watermark text travels on the wire; rendering it needs `nv_win`, which
            // this process has and nv-core must not depend on (the gallery renders its own).
            if let Some(text) = &spec.watermark {
                if let Some((w, h, rgba)) = nv_win::text::watermark_bitmap(text) {
                    core.watermark_mark = Some(nv_editor::export::Mark { image: nv_editor::Pixels::new(w, h, rgba), place: nv_editor::watermark::Place::BottomRight, width_frac: 0.25, opacity: 0.7 });
                }
            }
            match nv_core::convert::convert_one_core(&work.path, &core, cancel) {
                Ok(outcome) => {
                    // P5: a skipped file wrote nothing, so its original is never recycled.
                    if spec.delete_originals && !outcome.skipped {
                        // §5.2 decision, recorded: the latter option. `convert_one_core`
                        // never touches the original (INV-2, and the Recycle Bin is not
                        // reachable from nv-core), so the runner recycles it here,
                        // immediately after this file's copy succeeded — through
                        // `nv_win::files::run(Op::Recycle)`, which NuTasks (a nuviewer
                        // process) can call, from this worker thread with no owner window,
                        // as the gallery's job thread does. A failure is ignored, as in
                        // the gallery: the original then simply stays, never hard-deleted
                        // and never dropped silently.
                        let _ = nv_win::files::run(HWND(std::ptr::null_mut()), nv_win::files::Op::Recycle, std::slice::from_ref(&work.path), None, false);
                    }
                    (Ok(outcome.dest.clone()), Some(outcome))
                }
                Err(e) => (Err(e), None),
            }
        }
    }
}

/// §8 countdown question after a delayed power action was scheduled (Phase 2 site: the
/// NuTasks window thread, called from the window procedure once the tick's borrow of the
/// agent has been released): **Cancel** runs `power::cancel()`, **Now** cancels and
/// reschedules with no delay, closing the window leaves Windows' own countdown running
/// (cancel it there with `shutdown /a`).
fn power_countdown(after: AfterAction, delay_s: u32) {
    let action = match after {
        AfterAction::Shutdown => nv_text::tr("Shutdown"),
        AfterAction::Restart => nv_text::tr("Restart"),
        _ => return,
    };
    let title = nv_text::t("power.countdown_title").to_string();
    let Ok(form) = nv_win::ui::Form::new(&title, 420, 190) else { return };
    form.label_id(40, 14, 16, 392, 54, &nv_text::tf("power.scheduled", &[&action, &delay_s.to_string()]));
    form.label(14, 76, 392, 36, "Windows also counts down \u{2014} cancel there with: shutdown /a");
    form.button(41, 180, 128, 100, 28, nv_text::t("power.cancel"), false);
    form.button(42, 292, 128, 100, 28, nv_text::t("power.now"), false);
    form.run(&mut |_f: &nv_win::ui::Form, id: u16| match id {
        41 => {
            let _ = nv_core::power::cancel();
            true
        }
        42 => {
            let _ = nv_core::power::cancel();
            let _ = nv_core::power::schedule(after, 0);
            true
        }
        nv_win::ui::ID_CANCEL => true,
        _ => false,
    });
}

// ---- the tray -----------------------------------------------------------------------------------------------------

fn put(dst: &mut [u16], text: &str) {
    let n = dst.len() - 1;
    for (d, c) in dst.iter_mut().zip(text.encode_utf16().take(n).chain(std::iter::once(0))) {
        *d = c;
    }
}

/// Add, change or remove the icon. `balloon` = (title, text, is a warning) shows a notification.
fn tray(hwnd: HWND, what: NOTIFY_ICON_MESSAGE, hint: &str, balloon: Option<(&str, &str, bool)>) {
    let mut nid = NOTIFYICONDATAW { cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32, hWnd: hwnd, uID: 1, uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP, uCallbackMessage: WM_TRAY, ..Default::default() };
    nid.hIcon = {
        let small = nv_win::app_icons().1;
        if small.is_invalid() { unsafe { LoadIconW(None, IDI_APPLICATION).unwrap_or_default() } } else { small }
    };
    put(&mut nid.szTip, hint);
    if let Some((title, text, warning)) = balloon {
        nid.uFlags |= NIF_INFO;
        nid.dwInfoFlags = if warning { NIIF_WARNING } else { NIIF_INFO };
        put(&mut nid.szInfoTitle, title);
        put(&mut nid.szInfo, text);
    }
    unsafe {
        let _ = Shell_NotifyIconW(what, &nid);
    }
}

fn tray_menu(hwnd: HWND) {
    let (paused, open) = with(|a| (a.queue.paused, a.queue.has_open())).unwrap_or_default();
    let cmd = unsafe {
        let Ok(menu) = CreatePopupMenu() else { return };
        let _ = AppendMenuW(menu, MF_STRING, MENU_OPEN, w!("Open NuTasks"));
        let grey = if open { MF_STRING } else { MF_STRING | MF_GRAYED };
        let _ = AppendMenuW(menu, grey, MENU_PAUSE, if paused { w!("Resume") } else { w!("Pause") });
        let _ = AppendMenuW(menu, grey, MENU_CANCEL, w!("Cancel all"));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, MF_STRING, MENU_QUIT, w!("Quit NuTasks"));
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(hwnd); // so the menu closes when the user clicks elsewhere
        let cmd = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, pt.x, pt.y, None, hwnd, None);
        let _ = DestroyMenu(menu);
        cmd.0 as usize
    };
    match cmd {
        MENU_OPEN => open_window(),
        MENU_PAUSE => {
            with(|a| {
                if a.queue.paused { a.queue.resume() } else { a.queue.pause() }
                a.save();
            });
        }
        MENU_CANCEL => cancel_all(),
        MENU_QUIT => quit(),
        _ => {}
    }
}

fn ask(text: &str) -> bool {
    let t: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe { MessageBoxW(None, PCWSTR(t.as_ptr()), w!("NuTasks"), MB_YESNO | MB_ICONQUESTION | MB_SETFOREGROUND) == IDYES }
}

/// Tell the user something that went wrong at start, when there is no window yet.
fn say(text: &str) {
    let t: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        MessageBoxW(None, PCWSTR(t.as_ptr()), w!("NuTasks"), MB_OK | MB_ICONWARNING | MB_SETFOREGROUND);
    }
}

fn cancel_all() {
    let open = with(|a| a.queue.counts().open()).unwrap_or(0);
    if open > 1 && !ask(&format!("Cancel the {open} pictures that are not finished?")) {
        return;
    }
    with(|a| {
        a.queue.cancel_all();
        a.stop_unwanted();
        a.save();
    });
}

fn quit() {
    let (open, quiet) = with(|a| (a.queue.counts().open(), a.quiet)).unwrap_or_default();
    if open > 0 && !quiet && !ask(&format!("{open} pictures are not finished. Quit now?\n\nThey are kept: NuTasks asks about them the next time it starts.")) {
        return;
    }
    let form = with(|a| {
        a.leaving = true;
        if let Some(r) = &a.running {
            r.cancel.store(true, Ordering::Relaxed); // the queue still says "running": it will be made again
        }
        a.form
    })
    .unwrap_or(0);
    if form != 0 {
        let _ = nv_win::post_command(form, ID_LEAVE);
    }
}

// ---- the window ---------------------------------------------------------------------------------------------------

fn open_window() {
    let (open_form, paused) = with(|a| (a.form, a.queue.paused)).unwrap_or_default();
    if open_form != 0 {
        unsafe {
            let h = HWND(open_form as *mut core::ffi::c_void);
            let _ = ShowWindow(h, SW_RESTORE);
            let _ = SetForegroundWindow(h);
        }
        return;
    }
    let Ok(form) = nv_win::ui::Form::new("NuTasks", 760, 470) else { return };
    form.label_id(ID_HEAD, 16, 12, 728, 36, "");
    form.progress(ID_BAR, 16, 52, 728, 18);
    form.label_id(ID_TIME, 16, 76, 728, 20, "");
    form.list(ID_LIST, 16, 100, 728, 240);
    form.label_id(ID_DETAIL, 16, 348, 728, 54, "");
    form.button(ID_CANCEL_ONE, 16, 412, 118, 30, "Cancel selected", false);
    form.button(ID_CANCEL_ALL, 140, 412, 90, 30, "Cancel all", false);
    form.button(ID_PAUSE, 236, 412, 90, 30, if paused { "Resume" } else { "Pause" }, false);
    form.button(ID_RETRY, 332, 412, 100, 30, "Retry failed", false);
    form.button(ID_OPEN_FOLDER, 438, 412, 100, 30, "Open folder", false);
    form.button(ID_CLEAR, 544, 412, 104, 30, "Clear finished", false);
    form.button(nv_win::ui::ID_CANCEL, 654, 412, 90, 30, "Hide", false);
    let handle = form.hwnd.0 as isize;
    with(|a| {
        a.form = handle;
        a.unseen_failures = false;
    });
    let _ = nv_win::post_command(handle, ID_TICK);

    let mut shown: Vec<view::Row> = Vec::new();
    let mut detail = String::new();
    form.run(&mut |f, id| {
        let selected = f.list_index(ID_LIST).and_then(|i| shown.get(i)).map(|r| (r.batch, r.index));
        match id & !nv_win::ui::SELECTION_CHANGED {
            nv_win::ui::ID_CANCEL | ID_LEAVE => return true,
            ID_CANCEL_ONE => {
                if let Some((b, i)) = selected {
                    with(|a| {
                        a.queue.cancel_item(b, i);
                        a.stop_unwanted();
                        a.save();
                    });
                }
            }
            ID_CANCEL_ALL => cancel_all(),
            ID_PAUSE => {
                with(|a| {
                    if a.queue.paused { a.queue.resume() } else { a.queue.pause() }
                    a.save();
                });
            }
            ID_RETRY => {
                with(|a| {
                    if a.queue.retry_failed() > 0 {
                        a.queue.resume();
                        a.save();
                    }
                });
            }
            ID_CLEAR => {
                with(|a| {
                    a.queue.clear_finished();
                    a.save();
                });
            }
            ID_OPEN_FOLDER => {
                // The selected result (or its original); with nothing selected, the newest result there is.
                let target = with(|a| {
                    let of = |i: &jobs::Item| match &i.state {
                        State::Done(p) => p.clone(),
                        _ => i.path.clone(),
                    };
                    match selected {
                        Some((b, i)) => a.queue.batches.iter().find(|x| x.id == b).and_then(|x| x.items.get(i)).map(of),
                        None => a.queue.batches.iter().flat_map(|b| &b.items).filter(|i| matches!(i.state, State::Done(_))).last().map(of),
                    }
                })
                .flatten();
                if let Some(p) = target {
                    nv_win::shell::reveal_in_explorer(&p);
                }
            }
            _ => {}
        }
        // Bring the window up to date (after a button as much as on the timer).
        let Some((rows, head, counts, times, paused, permille)) = with(|a| {
            a.unseen_failures = false;
            let c = a.queue.counts();
            let mut times = String::new();
            if let Some(t) = a.working_since {
                times = format!("Elapsed {}", view::clock(t.elapsed()));
                if let Some(left) = view::time_left(a.spent, a.made, c.open(), a.on_current()) {
                    times += &format!("   \u{b7}   about {} left", view::clock(left));
                }
            }
            (view::rows(&a.queue, a.on_current(), a.permille()), view::headline(&a.queue), c, times, a.queue.paused, a.permille())
        }) else {
            return false;
        };
        f.set_text(ID_HEAD, &head);
        f.set_text(ID_TIME, &times);
        f.progress_set(ID_BAR, counts.finished() * 1000 + permille as usize, counts.total() * 1000);
        f.set_text(ID_PAUSE, if paused { "Resume" } else { "Pause" });
        f.enable(ID_PAUSE, counts.open() > 0);
        f.enable(ID_CANCEL_ALL, counts.open() > 0);
        f.enable(ID_RETRY, counts.failed > 0);
        f.enable(ID_CLEAR, counts.finished() > 0);
        let keep = f.list_index(ID_LIST).and_then(|i| shown.get(i)).map(|r| (r.batch, r.index));
        if rows != shown {
            let texts: Vec<String> = rows.iter().map(|r| r.text.clone()).collect();
            let at = keep.and_then(|k| rows.iter().position(|r| (r.batch, r.index) == k));
            let top = list_top(f);
            f.list_set(ID_LIST, &texts, at);
            set_list_top(f, top);
            shown = rows;
        }
        // The whole line of the selected picture (a reason can be longer than the list is wide).
        let now = f.list_index(ID_LIST).and_then(|i| shown.get(i)).map(|r| r.text.clone()).unwrap_or_default();
        if now != detail {
            f.set_text(ID_DETAIL, &now);
            detail = now;
        }
        false
    });
    with(|a| {
        a.form = 0;
        a.idle_since = Instant::now();
    });
}

fn list_handle(f: &nv_win::ui::Form) -> Option<HWND> {
    unsafe { GetDlgItem(Some(f.hwnd), ID_LIST as i32).ok() }
}

/// The first line the list shows, kept while its lines are replaced so it does not jump back to the top.
fn list_top(f: &nv_win::ui::Form) -> isize {
    list_handle(f).map(|h| unsafe { SendMessageW(h, 0x018E /* LB_GETTOPINDEX */, None, None).0 }).unwrap_or(0)
}

fn set_list_top(f: &nv_win::ui::Form, top: isize) {
    if let Some(h) = list_handle(f) {
        unsafe {
            SendMessageW(h, 0x0197 /* LB_SETTOPINDEX */, Some(WPARAM(top.max(0) as usize)), None);
        }
    }
}

// ---- the agent ----------------------------------------------------------------------------------------------------

unsafe extern "system" fn agent_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_TIMER => {
            let said = with(|a| a.tick()).unwrap_or_default();
            let (form, quiet, leave, leaving, busy, hint) = with(|a| (a.form, a.quiet, a.may_leave(), a.leaving, a.running.is_some(), a.hint.clone())).unwrap_or_default();
            for notice in said {
                match notice {
                    // The borrow of the agent is released by now, so the modal countdown
                    // form (§8) can run here. Sleep already fired in the tick; only a
                    // delayed shutdown/restart gets the Cancel/Now dialog.
                    Notice::Power { after, delay_s } => {
                        if !quiet && delay_s > 0 && matches!(after, AfterAction::Shutdown | AfterAction::Restart) {
                            power_countdown(after, delay_s);
                        }
                    }
                    other => {
                        if !quiet {
                            let (title, text, warning) = match other {
                                Notice::BatchEnded { summary, failed } => ("Upscaling finished".to_string(), if failed { format!("{summary}. Click here to see why.") } else { format!("{summary}. Click here to open the list.") }, failed),
                                Notice::Paused(reason) => {
                                    let (title, text) = view::paused_notice(&reason);
                                    (title, text, true)
                                }
                                Notice::Power { .. } => unreachable!("handled above"),
                            };
                            tray(hwnd, NIM_MODIFY, &hint, Some((&title, &text, warning)));
                        }
                    }
                }
            }
            if form != 0 {
                let _ = nv_win::post_command(form, ID_TICK);
            }
            // Leaving waits for the worker (it gives up at its next step) and for the window to be gone.
            if (leaving && !busy && form == 0) || leave {
                let _ = DestroyWindow(hwnd);
            }
            LRESULT(0)
        }
        WM_TRAY => {
            match lp.0 as u32 & 0xFFFF {
                WM_LBUTTONUP | NIN_BALLOON_CLICK => open_window(),
                WM_RBUTTONUP => tray_menu(hwnd),
                _ => {}
            }
            LRESULT(0)
        }
        WM_ENDSESSION if wp.0 != 0 => {
            with(|a| a.save()); // Windows is shutting down: what is not finished is on disk
            LRESULT(0)
        }
        WM_DESTROY => {
            tray(hwnd, NIM_DELETE, "", None);
            PostQuitMessage(0);
            LRESULT(0)
        }
        m if with(|a| a.taskbar_created == m).unwrap_or(false) => {
            let hint = with(|a| a.hint.clone()).unwrap_or_default();
            tray(hwnd, NIM_ADD, &hint, None); // Explorer restarted
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

/// The file only one NuTasks can hold open: whoever has it is the one that works. Windows lets go of it when the process
/// ends, however it ends.
fn take_lock(dir: &std::path::Path) -> Option<std::fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    std::fs::OpenOptions::new().create(true).truncate(false).read(true).write(true).share_mode(0).open(dir.join("agent.lock")).ok()
}

/// The whole life of the background process (`main` hands over to this for `--tasks`).
pub fn run(show: bool) {
    let dir = jobs::dir();
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let ask_show = dir.join("show.request");
    let Some(lock) = take_lock(&dir) else {
        // Already running: it finds the request in the inbox by itself.
        if show {
            let _ = std::fs::write(&ask_show, b"");
        }
        return;
    };
    let settings = nv_core::settings::Settings::load();
    crate::colour::apply_at_startup(&settings);
    nv_core::plugins::load(settings.plugins);
    let quiet = std::env::var_os("NUTASKS_TEST").is_some();

    // A list that cannot be read is not an empty list: starting from empty and saving would throw the old work away.
    // Nothing is started then, and the file is left untouched.
    let mut queue = match jobs::load_checked(&dir) {
        Ok(loaded) => {
            if let Some(bad) = &loaded.kept_bad {
                let text = format!("{}\n\n{}", nv_text::tr("The task list was damaged and could not be read. It was kept under another name and a new list was started."), bad.display());
                if quiet { eprintln!("NuTasks: {text}") } else { say(&text) }
            }
            loaded.queue
        }
        Err(e) => {
            let text = format!("{}\n\n{}\n\n({e})", nv_text::tr("NuTasks could not read its task list. Nothing was started and the list was left as it is, so no work is lost."), dir.join("queue.txt").display());
            if quiet { eprintln!("NuTasks: {text}") } else { say(&text) }
            return;
        }
    };
    queue.recover();
    // §8: capture a convert batch's still-pending power action (its `Batch::after` is only
    // cleared when the trigger decision is made) before `drop_settled` can take a settled
    // batch off the list. It fires only once the queue is empty (in the agent, below), and
    // is dropped again if the user declines to resume what was left.
    let mut power_pending = pending_power(&queue);
    queue.take_ended(); // what ended before is not news
    let left = queue.counts().open();
    if left > 0 && !quiet {
        if ask(&format!("{left} pictures were not finished last time.\n\nResume them? \"No\" takes them off the list.")) {
            queue.resume();
        } else {
            queue.cancel_all();
            power_pending = None;
            for b in &mut queue.batches {
                b.after = None;
            }
        }
    } else if left > 0 {
        queue.resume();
    }
    queue.drop_settled();
    // Pictures left from a time the work was cut off. Nobody else uses the folder: this process holds the lock.
    let _ = std::fs::remove_dir_all(ai_upscale::work_dir());

    unsafe {
        // The other programs stay quick while the pictures are made.
        let _ = SetPriorityClass(GetCurrentProcess(), BELOW_NORMAL_PRIORITY_CLASS);
        let Ok(module) = GetModuleHandleW(None) else { return };
        let hinst = HINSTANCE(module.0);
        let wc = WNDCLASSEXW { cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32, lpfnWndProc: Some(agent_proc), hInstance: hinst, lpszClassName: AGENT_CLASS, ..Default::default() };
        RegisterClassExW(&wc);
        // A hidden top-level window (not message-only: it has to receive "TaskbarCreated" and the end of the session).
        let Ok(hwnd) = CreateWindowExW(WS_EX_TOOLWINDOW, AGENT_CLASS, w!("NuTasks agent"), WS_POPUP, 0, 0, 0, 0, None, None, Some(hinst), None) else { return };
        let (tx, rx) = mpsc::channel();
        let idle_for = std::env::var("NUTASKS_IDLE_SECS").ok().and_then(|s| s.parse().ok()).unwrap_or(IDLE_SECS);
        let hint = view::tray_hint(&queue);
        let mut agent = Agent {
            hwnd,
            dir: dir.clone(),
            queue,
            running: None,
            tx,
            rx,
            spent: Duration::ZERO,
            made: 0,
            working_since: None,
            idle_since: Instant::now(),
            form: 0,
            unseen_failures: false,
            leaving: false,
            unsaved: false,
            power_pending,
            convert_logs: HashMap::new(),
            leash: Arc::new(Leash::new()),
            hint: hint.clone(),
            taskbar_created: RegisterWindowMessageW(w!("TaskbarCreated")),
            quiet,
            idle_for: Duration::from_secs(idle_for),
        };
        agent.save();
        AGENT.with(|a| *a.borrow_mut() = Some(agent));
        tray(hwnd, NIM_ADD, &hint, None);
        SetTimer(Some(hwnd), TIMER, TICK_MS, None);
        let _ = std::fs::remove_file(&ask_show);
        if show {
            let _ = std::fs::write(&ask_show, b"");
        }
        // A second timer looks for "--show" from a later start.
        SetTimer(Some(hwnd), 2, 400, Some(show_timer));
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    drop(lock);
    // A request that came in while this one was on its way out would otherwise wait for the next one.
    let leaving = AGENT.with(|a| a.borrow().as_ref().is_some_and(|a| a.leaving));
    if !leaving && jobs::has_requests(&dir) {
        if let Ok(exe) = std::env::current_exe() {
            let _ = std::process::Command::new(exe).arg("--tasks").spawn();
        }
    }
}

unsafe extern "system" fn show_timer(_: HWND, _: u32, _: usize, _: u32) {
    let Some(file) = with(|a| a.dir.join("show.request")) else { return };
    if file.exists() {
        let _ = std::fs::remove_file(&file);
        open_window();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nv_core::convert::ConvertFormat;
    use nv_core::jobs::ConvertSpec;

    #[test]
    fn pending_power_uses_the_batches_serialized_after() {
        // The after/delay values are taken from the batch itself (§8), serialized in the
        // convert batch line: they survive the round trip through queue.txt.
        let spec = ConvertSpec { after: AfterAction::Shutdown, after_delay_s: 30, ..Default::default() };
        let mut q = Queue::default();
        q.add(spec, vec!["C:\\a b.png".into()]);
        assert_eq!(q.batches[0].after, Some((AfterAction::Shutdown, 30, false)));
        let mut q = Queue::parse(&q.serialize());
        assert_eq!(q.batches[0].after, Some((AfterAction::Shutdown, 30, false)), "the serialized after_id/after_delay_s came back");
        let w = q.start_next().unwrap();
        q.finish(w.batch, w.index, Err(Failure::Picture("broken".into())));
        let p = pending_power(&q).expect("a terminal convert batch with an after-action");
        assert_eq!((p.after, p.delay_s, p.failed), (AfterAction::Shutdown, 30, 1));
        assert!(!p.should_run(), "a failure blocks the power action by default (§8)");
        // With even-on-failure ticked, the same failure lets it run.
        let spec = ConvertSpec { after: AfterAction::Sleep, after_even_on_failure: true, ..Default::default() };
        let mut q = Queue::default();
        q.add(spec, vec!["C:\\a.png".into()]);
        let w = q.start_next().unwrap();
        q.finish(w.batch, w.index, Err(Failure::Picture("broken".into())));
        assert!(pending_power(&q).unwrap().should_run());
        // A blocked action is cleared by the trigger decision, but retrying the failed
        // picture re-arms it from the spec (jobs::Queue::retry_failed).
        let spec = ConvertSpec { after: AfterAction::Shutdown, after_delay_s: 30, ..Default::default() };
        let mut q = Queue::default();
        q.add(spec, vec!["C:\\a.png".into()]);
        let w = q.start_next().unwrap();
        q.finish(w.batch, w.index, Err(Failure::Picture("broken".into())));
        q.batches[0].after = None; // as the tick does when the trigger is blocked by the failure
        assert_eq!(pending_power(&q), None);
        assert_eq!(q.retry_failed(), 1);
        assert_eq!(q.batches[0].after, Some((AfterAction::Shutdown, 30, false)), "retrying re-arms the pending action");
        let w = q.start_next().unwrap();
        q.finish(w.batch, w.index, Ok("C:\\a_out.png".into()));
        let p = pending_power(&q).unwrap();
        assert_eq!(p.failed, 0);
        assert!(p.should_run());
        // Nothing pending: no after-action, and an upscale batch never carries one.
        let mut q = Queue::default();
        q.add(ConvertSpec::default(), vec!["C:\\a.png".into()]);
        assert_eq!(q.batches[0].after, None);
        let w = q.start_next().unwrap();
        q.finish(w.batch, w.index, Ok("C:\\a_out.png".into()));
        assert_eq!(pending_power(&q), None);
        let mut q = Queue::default();
        q.add(nv_core::upscale::Spec::default(), vec!["C:\\a.jpg".into()]);
        assert_eq!(q.batches[0].after, None, "upscale batches always carry Nothing (§8)");
    }

    #[test]
    fn convert_arm_copies_a_picture_and_keeps_the_original() {
        let d = std::env::temp_dir().join(format!(
            "nv_tasks_convert_{}_{}",
            std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
        ));
        std::fs::create_dir_all(&d).unwrap();
        let src = d.join("in put.png");
        let rgba: Vec<u8> = (0..12usize).flat_map(|i| [((i * 20) % 256) as u8, ((i * 37) % 256) as u8, ((i * 53) % 256) as u8, 255]).collect();
        let pixels = nv_editor::Pixels::new(4, 3, rgba);
        std::fs::write(&src, nv_editor::convert::encode(&pixels, nv_editor::convert::Out::Png, [255; 3], None).unwrap()).unwrap();
        let spec = ConvertSpec { format: ConvertFormat::Builtin(nv_editor::convert::Out::Jpeg(90)), ..Default::default() };
        let work = Work { batch: 1, index: 0, path: src.clone(), task: Task::Convert(spec) };
        let leash = Leash::new();
        let (out, converted) = run_task(&work, &AtomicBool::new(false), &AtomicU32::new(0), &leash);
        let out = out.unwrap();
        assert!(converted.is_some(), "a convert reports its outcome for the log");
        assert!(out.is_file(), "{}", out.display());
        assert_eq!(out.extension().unwrap(), "jpg");
        assert_ne!(out, src);
        assert!(src.is_file(), "delete_originals is off: the original stays (INV-2)");
        assert!(!d.read_dir().unwrap().flatten().any(|e| e.file_name().to_string_lossy().ends_with(".part")), "no .part left behind");
        let _ = std::fs::remove_dir_all(&d);
    }
}
