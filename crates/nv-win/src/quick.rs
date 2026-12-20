//! Talking to the NuQuick agent (`nuquick.exe`, the Space-bar preview) from the other programs: is it running, start it,
//! stop it, and the "start with Windows" entry. Used by NuViewer's Settings window and by NuQuick itself.
//!
//! "Start with Windows" is the Run key of HKCU in an ordinary copy. In a Microsoft Store package HKCU writes are private
//! to the package (Windows would never see the Run entry), so there the package's startup task ("NuQuickStartup", declared
//! in the manifest) is used instead: Windows.ApplicationModel.StartupTask. Its calls are async and this code runs on STA
//! threads (the window's), so every WinRT wait happens on a worker thread and the caller waits at most a few seconds.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, PostMessageW, WM_APP};

/// Window class of the agent's hidden window (it is also how a second start finds the first).
pub const AGENT_CLASS: PCWSTR = w!("NuQuickAgent");
/// Posted to the agent window: exit.
pub const MSG_QUIT: u32 = WM_APP + 11;
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_NAME: &str = "NuQuick";
pub const EXE_NAME: &str = "nuquick.exe";
/// The startup task the package's manifest declares for NuQuick.
pub const STARTUP_TASK_ID: &str = "NuQuickStartup";

pub fn agent_window() -> Option<HWND> {
    unsafe { FindWindowW(AGENT_CLASS, PCWSTR::null()).ok() }
}

pub fn is_running() -> bool {
    agent_window().is_some()
}

/// `nuquick.exe` in the folder of the running program, if it is there.
pub fn exe_next_to_us() -> Option<PathBuf> {
    let p = std::env::current_exe().ok()?.parent()?.join(EXE_NAME);
    p.exists().then_some(p)
}

/// Start the agent (nothing happens if it already runs). Waits up to 3 s for its window so the caller can show the truth.
pub fn start() -> Result<(), String> {
    if is_running() {
        return Ok(());
    }
    let exe = exe_next_to_us().ok_or_else(|| format!("{EXE_NAME} is not in the same folder as this program"))?;
    {
        use std::os::windows::process::CommandExt;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        std::process::Command::new(&exe).arg("--silent").creation_flags(DETACHED_PROCESS).spawn().map_err(|e| format!("couldn't start {}: {e}", exe.display()))?;
    }
    wait_for(true, Duration::from_secs(3)).then_some(()).ok_or_else(|| "NuQuick did not start (it shows up as an icon near the clock)".to_string())
}

/// Ask the agent to exit and wait (up to 2 s) until it has.
pub fn stop() -> bool {
    let Some(h) = agent_window() else { return true };
    unsafe {
        let _ = PostMessageW(Some(h), MSG_QUIT, WPARAM(0), LPARAM(0));
    }
    wait_for(false, Duration::from_secs(2))
}

fn wait_for(running: bool, limit: Duration) -> bool {
    let t = Instant::now();
    while t.elapsed() < limit {
        if is_running() == running {
            return true;
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    is_running() == running
}

// ---------------------------------------------------------------------------------------------------- start with Windows

/// The "will start with Windows" state, as Windows reports it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum StartupState {
    /// On (the Run key is there, or the package's startup task is enabled).
    Enabled,
    /// Off, and this program may switch it on.
    Disabled,
    /// Off because the user turned it off in Windows' Startup apps: only they can turn it back on there.
    DisabledByUser,
    /// Off because of a group policy.
    DisabledByPolicy,
}

impl StartupState {
    pub fn is_on(self) -> bool {
        matches!(self, StartupState::Enabled)
    }

    /// The nv-text key of the line to show when Windows, not this program, decides (None when it is simply on or off).
    pub fn note_key(self) -> Option<&'static str> {
        match self {
            StartupState::DisabledByUser => Some("store.startup_by_user"),
            StartupState::DisabledByPolicy => Some("store.startup_by_policy"),
            _ => None,
        }
    }

    /// Windows keeps it off until the user (or an administrator) changes it there: Startup apps is the only help.
    pub fn locked(self) -> bool {
        self.note_key().is_some()
    }
}

/// Map StartupTaskState's number (0 Disabled, 1 DisabledByUser, 2 Enabled, 3 DisabledByPolicy, 4 EnabledByPolicy). Pure, tested.
pub fn startup_state_from_code(code: i32) -> StartupState {
    match code {
        1 => StartupState::DisabledByUser,
        2 | 4 => StartupState::Enabled,
        3 => StartupState::DisabledByPolicy,
        _ => StartupState::Disabled,
    }
}

/// How long a remembered state may be reused. It only saves a second WinRT query while one menu or one
/// Settings page asks several times; NuQuick runs for days, so a change made in Windows' Startup apps
/// (or a state that was "locked" once) must be seen again a moment later.
const REMEMBER_FOR: Duration = Duration::from_secs(2);

// The last state Windows gave and when it did (a query costs a WinRT round trip).
static TASK_STATE: Mutex<Option<(Instant, StartupState)>> = Mutex::new(None);

fn remember(state: StartupState) {
    *TASK_STATE.lock().unwrap_or_else(|e| e.into_inner()) = Some((Instant::now(), state));
}

fn remembered() -> Option<StartupState> {
    let stored = *TASK_STATE.lock().unwrap_or_else(|e| e.into_inner());
    fresh(stored, Instant::now(), REMEMBER_FOR)
}

/// The remembered state if it is younger than `max_age` (pure, tested): the expiry decision.
fn fresh(stored: Option<(Instant, StartupState)>, now: Instant, max_age: Duration) -> Option<StartupState> {
    stored.filter(|(when, _)| now.saturating_duration_since(*when) < max_age).map(|(_, state)| state)
}

/// The state now. Outside a package that is the Run key; inside one the startup task, asked once and remembered.
pub fn startup_state() -> StartupState {
    if !crate::package::is_packaged() {
        return if run_key_present() { StartupState::Enabled } else { StartupState::Disabled };
    }
    if let Some(s) = remembered() {
        return s;
    }
    let got = packaged_startup_state(Duration::from_millis(1500));
    if let Some(s) = got {
        remember(s);
    }
    got.unwrap_or(StartupState::Disabled)
}

/// Is `nuquick.exe` in the Run key (per user)?
fn run_key_present() -> bool {
    crate::registry::read_string(RUN_KEY, Some(RUN_NAME)).is_some()
}

pub fn startup_enabled() -> bool {
    startup_state().is_on()
}

/// A line about why it can't be switched on here, when Windows decides (the Startup apps setting).
pub fn startup_note() -> Option<&'static str> {
    startup_state().note_key().map(nv_text::t)
}

/// Can this program not switch it on (the user or a policy turned it off)?
pub fn startup_locked() -> bool {
    startup_state().locked()
}

/// Add / remove the entry that starts `exe` when the user signs in: the Run key, or in a package the startup task
/// (Windows' own list of start-up apps then shows it).
pub fn set_startup(on: bool, exe: &Path) -> Result<(), String> {
    if crate::package::is_packaged() {
        return set_packaged_startup(on);
    }
    if on {
        crate::registry::set_string(RUN_KEY, Some(RUN_NAME), &format!("\"{}\" --silent", exe.display()))
    } else {
        crate::registry::delete_value(RUN_KEY, RUN_NAME);
        Ok(())
    }
}

fn packaged_startup_state(limit: Duration) -> Option<StartupState> {
    use windows::ApplicationModel::StartupTask;
    // Started here, awaited on a worker: see `set_packaged_startup`.
    let get = StartupTask::GetAsync(&windows::core::HSTRING::from(STARTUP_TASK_ID)).ok()?;
    let task = wait_joined(limit, move || get.join().map_err(|e| e.to_string())).ok()?;
    Some(startup_state_from_code(task.State().ok()?.0))
}

fn set_packaged_startup(on: bool) -> Result<(), String> {
    use windows::ApplicationModel::{StartupTask, StartupTaskState};
    // The calls are started on this thread (the UI thread: RequestEnableAsync asks for it) and their
    // results awaited on a worker (MTA): waiting there never needs this thread's message pump.
    let get = StartupTask::GetAsync(&windows::core::HSTRING::from(STARTUP_TASK_ID)).map_err(|e| format!("Start with Windows: {e}"))?;
    let task = wait_joined(Duration::from_secs(10), move || get.join().map_err(|e| e.to_string()))?;
    let state = task.State().map_err(|e| e.to_string())?;
    let code = if on {
        if state == StartupTaskState::Enabled {
            // Asking again for one that is already on could raise a prompt for nothing.
            state.0
        } else {
            let enable = task.RequestEnableAsync().map_err(|e| e.to_string())?;
            wait_joined(Duration::from_secs(10), move || enable.join().map_err(|e| e.to_string()))?.0
        }
    } else {
        task.Disable().map_err(|e| e.to_string())?;
        task.State().map_err(|e| e.to_string())?.0
    };
    let state = startup_state_from_code(code);
    remember(state);
    if on && !state.is_on() {
        Err(nv_text::t(state.note_key().unwrap_or("store.startup_failed")).to_string())
    } else {
        Ok(())
    }
}

/// Wait for a WinRT operation's result on a worker thread (an MTA), never on this one; `limit` bounds the wait.
fn wait_joined<T: Send + 'static>(limit: Duration, join: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<T, String> {
    run_winrt(limit, join).unwrap_or_else(|| Err(nv_text::t("store.startup_timeout").to_string()))
}

/// Run a WinRT call on a worker thread and wait at most `limit` for its answer. The worker is an MTA, where a WinRT
/// completion never needs the calling thread's message pump: an STA thread (the window's) can wait without deadlocking.
/// None when Windows did not answer in time (the worker is left behind and its answer dropped).
fn run_winrt<T: Send + 'static>(limit: Duration, f: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
        }
        let _ = tx.send(f());
    });
    rx.recv_timeout(limit).ok()
}

/// Open Settings > Apps > Startup, where the user can turn NuQuick on again (or off) when Windows keeps it off.
pub fn open_startup_apps() {
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    unsafe {
        ShellExecuteW(None, w!("open"), w!("ms-settings:startupapps"), None, None, SW_SHOWNORMAL);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_task_states_are_mapped() {
        assert_eq!(startup_state_from_code(0), StartupState::Disabled);
        assert_eq!(startup_state_from_code(1), StartupState::DisabledByUser);
        assert_eq!(startup_state_from_code(2), StartupState::Enabled);
        assert_eq!(startup_state_from_code(3), StartupState::DisabledByPolicy);
        assert_eq!(startup_state_from_code(4), StartupState::Enabled);
        assert_eq!(startup_state_from_code(99), StartupState::Disabled, "an unknown number is treated as off");
    }

    #[test]
    fn only_plain_off_can_be_turned_on_here() {
        assert!(StartupState::Enabled.is_on() && StartupState::Disabled.note_key().is_none());
        assert!(!StartupState::Disabled.locked(), "a plain off is switched on by RequestEnableAsync");
        for s in [StartupState::DisabledByUser, StartupState::DisabledByPolicy] {
            assert!(!s.is_on() && s.locked());
            assert!(s.note_key().is_some());
        }
    }

    #[test]
    fn a_remembered_state_expires() {
        let t0 = Instant::now();
        let stored = Some((t0, StartupState::DisabledByUser));
        assert_eq!(fresh(stored, t0 + Duration::from_millis(500), REMEMBER_FOR), Some(StartupState::DisabledByUser), "young enough");
        assert_eq!(fresh(stored, t0 + Duration::from_secs(5), REMEMBER_FOR), None, "stale: Windows is asked again");
        assert_eq!(fresh(None, t0, REMEMBER_FOR), None, "nothing remembered yet");
    }
}
