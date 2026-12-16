//! After-job power action (convert-plan §8): nothing / shutdown / restart / sleep, scheduled with the
//! Windows `shutdown` tool — never `/f`, so running programs get their usual chance to ask before closing —
//! and cancelled with `shutdown /a`. `shutdown_args` is a pure builder (unit-tested without spawning
//! anything); `schedule`/`cancel` spawn by arg array only, with `CREATE_NO_WINDOW` like `ffmpeg::quiet()`.
//! With `NUVIEWER_POWER_DRYRUN=1` nothing is spawned and both return `Ok`, so tests and dry runs can never
//! shut down or sleep the machine.

use std::process::{Command, Stdio};

/// What to do once a batch is terminal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AfterAction {
    Nothing,
    Shutdown,
    Restart,
    Sleep,
}

/// The command (program first) for `action` after `delay_s` seconds, or `None` for `Nothing`.
/// Never contains `/f`. Pure: spawns nothing, reads no environment.
pub fn shutdown_args(action: AfterAction, delay_s: u32) -> Option<Vec<String>> {
    match action {
        AfterAction::Nothing => None,
        AfterAction::Shutdown => Some(vec!["shutdown".into(), "/s".into(), "/t".into(), delay_s.to_string()]),
        AfterAction::Restart => Some(vec!["shutdown".into(), "/r".into(), "/t".into(), delay_s.to_string()]),
        // No countdown for sleep: `SetSuspendState(suspend=false, force=true, wake=false)` runs at once,
        // so `delay_s` is ignored.
        AfterAction::Sleep => Some(vec!["rundll32.exe".into(), "powrprof.dll,SetSuspendState".into(), "0,1,0".into()]),
    }
}

fn dry_run() -> bool {
    std::env::var("NUVIEWER_POWER_DRYRUN").is_ok_and(|v| v.trim() == "1")
}

/// Run `args` (program first) quietly and report the tool's own complaint on failure.
fn run(args: &[String]) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    let (prog, rest) = args.split_first().ok_or("no program to run")?;
    let mut c = Command::new(prog);
    c.args(rest).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).creation_flags(0x0800_0000); // CREATE_NO_WINDOW, as in ffmpeg::quiet()
    let out = c.output().map_err(|e| format!("{prog}: {e}"))?;
    if out.status.success() {
        return Ok(());
    }
    let err = String::from_utf8_lossy(&out.stderr);
    let last = err.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("failed");
    let code = out.status.code().map(|c| c.to_string()).unwrap_or_else(|| "?".into());
    Err(format!("{} {} failed (exit {code}): {last}", prog, rest.join(" ")))
}

/// Schedule `action` after `delay_s` seconds. `Nothing` is a no-op. With `NUVIEWER_POWER_DRYRUN=1` nothing
/// is spawned and this returns `Ok`.
pub fn schedule(action: AfterAction, delay_s: u32) -> Result<(), String> {
    if action == AfterAction::Nothing || dry_run() {
        return Ok(());
    }
    let args = shutdown_args(action, delay_s).ok_or("nothing to schedule")?;
    run(&args)
}

/// Cancel a shutdown/restart already scheduled with `shutdown /a`. Fails (that is fine, the caller decides)
/// when Windows says no shutdown is in progress. With `NUVIEWER_POWER_DRYRUN=1` nothing is spawned and this
/// returns `Ok`.
pub fn cancel() -> Result<(), String> {
    if dry_run() {
        return Ok(());
    }
    run(&["shutdown".into(), "/a".into()])
}

// `SetThreadExecutionState` verified present in the vendored windows 0.62.2 crate (cargo registry):
// `Windows/Win32/System/Power/mod.rs:507` — linked from kernel32.dll, with `ES_CONTINUOUS = 0x8000_0000`
// (line 965) and `ES_SYSTEM_REQUIRED = 1` (line 967). nv-core does not depend on the `windows` crate and
// adding one is out of scope here, so the kernel32 entry point is declared directly (same signature:
// there `EXECUTION_STATE` is a `u32` newtype).
extern "system" {
    fn SetThreadExecutionState(es_flags: u32) -> u32;
}

const ES_CONTINUOUS: u32 = 0x8000_0000;
const ES_SYSTEM_REQUIRED: u32 = 0x0000_0001;

/// While held, the machine does not sleep (`ES_CONTINUOUS | ES_SYSTEM_REQUIRED` via
/// `SetThreadExecutionState`); dropping it restores `ES_CONTINUOUS` alone. The state is per-thread, so
/// create the guard and drop it on the thread that runs the batch (the runner), also on panic paths.
/// Guards do not stack: dropping an inner guard clears the requirement for the thread, so hold exactly one.
pub struct AwakeGuard {
    thread: std::thread::ThreadId,
}

impl AwakeGuard {
    pub fn new() -> AwakeGuard {
        unsafe {
            SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED);
        }
        AwakeGuard { thread: std::thread::current().id() }
    }
}

impl Drop for AwakeGuard {
    fn drop(&mut self) {
        // On another thread this would rewrite that thread's state, not the creator's: leave it alone.
        if std::thread::current().id() == self.thread {
            unsafe {
                SetThreadExecutionState(ES_CONTINUOUS);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    // `schedule`/`cancel` are only ever called here under `NUVIEWER_POWER_DRYRUN=1` (the lock makes the
    // global env change safe against parallel tests): nothing is spawned, for real, ever.
    static DRYRUN_LOCK: Mutex<()> = Mutex::new(());

    fn v(xs: &[&str]) -> Vec<String> {
        xs.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn args_for_every_action_and_never_force() {
        assert_eq!(shutdown_args(AfterAction::Nothing, 60), None);
        assert_eq!(shutdown_args(AfterAction::Shutdown, 60), Some(v(&["shutdown", "/s", "/t", "60"])));
        assert_eq!(shutdown_args(AfterAction::Shutdown, 0), Some(v(&["shutdown", "/s", "/t", "0"])));
        assert_eq!(shutdown_args(AfterAction::Restart, 10), Some(v(&["shutdown", "/r", "/t", "10"])));
        assert_eq!(shutdown_args(AfterAction::Sleep, 60), Some(v(&["rundll32.exe", "powrprof.dll,SetSuspendState", "0,1,0"])));
        // Sleep has no countdown: the delay must not change its args.
        assert_eq!(shutdown_args(AfterAction::Sleep, 0), shutdown_args(AfterAction::Sleep, 999));
        for (action, delay) in [(AfterAction::Nothing, 0), (AfterAction::Shutdown, 0), (AfterAction::Shutdown, 600), (AfterAction::Restart, 10), (AfterAction::Sleep, 60)] {
            if let Some(args) = shutdown_args(action, delay) {
                assert!(!args.iter().any(|a| a == "/f"), "forced shutdown sneaked in: {args:?}");
                assert!(args.iter().all(|a| !a.starts_with("/f")), "forced shutdown sneaked in: {args:?}");
            }
        }
    }

    #[test]
    fn dry_run_spawns_nothing() {
        let _turn = DRYRUN_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let prev = std::env::var_os("NUVIEWER_POWER_DRYRUN");
        std::env::set_var("NUVIEWER_POWER_DRYRUN", "1");
        assert_eq!(schedule(AfterAction::Shutdown, 60), Ok(()));
        assert_eq!(schedule(AfterAction::Restart, 0), Ok(()));
        assert_eq!(schedule(AfterAction::Sleep, 0), Ok(()));
        assert_eq!(schedule(AfterAction::Nothing, 0), Ok(()));
        assert_eq!(cancel(), Ok(()));
        match prev {
            Some(v) => std::env::set_var("NUVIEWER_POWER_DRYRUN", v),
            None => std::env::remove_var("NUVIEWER_POWER_DRYRUN"),
        }
    }

    #[test]
    fn awake_guard_sets_and_restores() {
        let thread = std::thread::spawn(|| {
            let guard = AwakeGuard::new();
            drop(guard);
        });
        thread.join().unwrap();
    }
}
