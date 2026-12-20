//! The graphics device going away (a driver restart, a driver update, a TDR): the renderer remembers it,
//! watches for it without a frame having to be drawn, and can make a new device on the same window.

use super::*;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{CloseHandle, HANDLE, RECT, WAIT_OBJECT_0};
use windows::Win32::Graphics::Direct3D11::ID3D11Device4;
use windows::Win32::System::Threading::{CreateEventW, SetEvent, WaitForMultipleObjects};
use windows::Win32::UI::WindowsAndMessaging::GetClientRect;

/// Two losses closer together than this (while the floating-point buffer is in use) turn HDR off.
pub const HDR_LOSS_WINDOW: Duration = Duration::from_secs(600);

/// How long a new device must live before the retry count starts over: a driver that keeps resetting must not
/// make a busy loop (nor a toast per try).
pub const STABLE_AFTER: Duration = Duration::from_secs(5);

/// How long to wait before trying to make a new device again: 250 ms, 500 ms, 1 s, then every 2 s.
pub fn recovery_delay(attempt: u32) -> Duration {
    match attempt {
        0 => Duration::from_millis(250),
        1 => Duration::from_millis(500),
        2 => Duration::from_millis(1000),
        _ => Duration::from_millis(2000),
    }
}

/// The attempt number for the next try after a loss at `now` of a device made at `made_at` that had `attempts`
/// tries behind it: a device that lived `STABLE_AFTER` starts over at 0, one that died sooner keeps counting.
pub fn attempts_after_loss(attempts: u32, made_at: Option<Instant>, now: Instant) -> u32 {
    match made_at {
        Some(t) if now.checked_duration_since(t).is_some_and(|d| d >= STABLE_AFTER) => 0,
        Some(_) => attempts,
        None => 0,
    }
}

/// Should HDR output be given up: is this (at `now`) the second loss within ten minutes, both while the
/// floating-point buffer was in use? `earlier` holds (when, float was in use) of the losses before this one.
pub fn hdr_should_stop(earlier: &[(Instant, bool)], now: Instant, float_in_use: bool) -> bool {
    float_in_use && earlier.iter().any(|&(t, float)| float && now.checked_duration_since(t).is_some_and(|d| d <= HDR_LOSS_WINDOW))
}

/// The bookkeeping of recovering from a loss, shared by every program so they all retry the same way: when the
/// loss was noticed, how many tries have run, when the next may, when the device in use was made, the losses of
/// the run (the HDR rule counts them) and whether the driver keeps resetting right after a device was made.
/// Pure: the caller owns the timer and the window.
pub struct Recovery {
    /// When the loss was noticed (None: nothing being recovered).
    since: Option<Instant>,
    /// How many times a new device was tried for this loss (the retry times back off with it).
    attempts: u32,
    /// When the next try may run (never in a busy loop).
    next_at: Option<Instant>,
    /// When the device in use was made (None: never, or it is the first one).
    made_at: Option<Instant>,
    /// Every loss of this run and whether the floating-point buffer was in use then.
    losses: Vec<(Instant, bool)>,
    /// The last loss came less than `STABLE_AFTER` after the device was made.
    repeat: bool,
}

/// What the first sight of a loss decided (the caller acts on it: the HDR output, the toast, a timer).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Seen {
    /// The device died again within `STABLE_AFTER`: keep the retry count (the waits back off) and do not
    /// announce the loss again.
    pub repeat: bool,
    /// This is the second floating-point loss within `HDR_LOSS_WINDOW`: give up the HDR output.
    pub hdr_off: bool,
    /// A try is already due after this wait (the repeat case schedules one at once with the backoff).
    pub wait: Option<Duration>,
}

impl Recovery {
    pub fn new() -> Recovery {
        Recovery { since: None, attempts: 0, next_at: None, made_at: None, losses: Vec::new(), repeat: false }
    }

    /// Is a loss being recovered from (its first sight already counted)?
    pub fn active(&self) -> bool {
        self.since.is_some()
    }

    /// First sight of a loss at `now`: count it, apply the HDR rule and, for a driver that keeps resetting,
    /// keep the retry count and schedule the next try at once.
    pub fn seen(&mut self, now: Instant, float: bool) -> Seen {
        self.since = Some(now);
        self.repeat = self.made_at.is_some_and(|t| now.checked_duration_since(t).is_some_and(|d| d < STABLE_AFTER));
        self.attempts = attempts_after_loss(self.attempts, self.made_at, now);
        let wait = if self.repeat {
            let wait = recovery_delay(self.attempts);
            self.attempts += 1; // making the device worked, so nothing else counts this try
            self.next_at = Some(now + wait);
            Some(wait)
        } else {
            None
        };
        let hdr_off = hdr_should_stop(&self.losses, now, float);
        self.losses.push((now, float));
        Seen { repeat: self.repeat, hdr_off, wait }
    }

    /// May a new device be tried at `now`?
    pub fn may_try(&self, now: Instant) -> bool {
        self.next_at.is_none_or(|t| now >= t)
    }

    /// A try failed: how long until the next one may run (the caller sets its timer).
    pub fn failed(&mut self, now: Instant) -> Duration {
        let wait = recovery_delay(self.attempts);
        self.attempts += 1;
        self.next_at = Some(now + wait);
        wait
    }

    /// A new device works at `now`. Returns whether this was a repeat (a driver that keeps resetting): the
    /// caller then says nothing. The retry count is kept: a device that dies again within `STABLE_AFTER` keeps
    /// backing off (see `seen`).
    pub fn made(&mut self, now: Instant) -> bool {
        self.since = None;
        self.next_at = None;
        self.made_at = Some(now);
        std::mem::take(&mut self.repeat)
    }
}

impl Default for Recovery {
    fn default() -> Self {
        Self::new()
    }
}

/// Is this HRESULT one of the ones that mean the device is gone (not a mistake in what was asked for)?
pub(crate) fn is_device_gone(hr: i32) -> bool {
    [DXGI_ERROR_DEVICE_REMOVED, DXGI_ERROR_DEVICE_RESET, DXGI_ERROR_DEVICE_HUNG, DXGI_ERROR_DRIVER_INTERNAL_ERROR].iter().any(|c| c.0 == hr)
}

/// `ID3D11Device4::RegisterDeviceRemovedEvent` plus a thread waiting on it: the app is woken the moment the
/// driver takes the device away, whether or not it is drawing. Dropping it ends the wait first.
pub(crate) struct LossWatch {
    device: ID3D11Device4,
    cookie: u32,
    removed: HANDLE,
    stop: HANDLE,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl LossWatch {
    /// Start watching `device`; `gone` is set before `wake` is called. None if this Windows or device is too
    /// old for the interface (the renderer then goes on without the early warning).
    pub(crate) fn start(device: &ID3D11Device, gone: Arc<AtomicBool>, wake: Arc<dyn Fn() + Send + Sync>) -> Option<LossWatch> {
        unsafe {
            let device: ID3D11Device4 = device.cast().ok()?;
            let removed = match CreateEventW(None, false, false, None) {
                Ok(h) => h,
                Err(_) => return None,
            };
            let stop = match CreateEventW(None, false, false, None) {
                Ok(h) => h,
                Err(_) => {
                    let _ = CloseHandle(removed);
                    return None;
                }
            };
            let cookie = match device.RegisterDeviceRemovedEvent(removed) {
                Ok(c) => c,
                Err(_) => {
                    let _ = CloseHandle(removed);
                    let _ = CloseHandle(stop);
                    return None;
                }
            };
            // Handles are not Send: the thread gets their values and rebuilds them.
            let (h_removed, h_stop) = (removed.0 as isize, stop.0 as isize);
            let thread = std::thread::Builder::new().name("device-removed".into()).spawn(move || {
                let handles = [HANDLE(h_removed as *mut c_void), HANDLE(h_stop as *mut c_void)];
                let r = WaitForMultipleObjects(&handles, false, u32::MAX);
                // The removed event first; the stop event (or an abandoned wait) means "say nothing".
                if r == WAIT_OBJECT_0 {
                    gone.store(true, Ordering::Release);
                    wake();
                }
            });
            let Ok(thread) = thread else {
                device.UnregisterDeviceRemoved(cookie);
                let _ = CloseHandle(removed);
                let _ = CloseHandle(stop);
                return None;
            };
            Some(LossWatch { device, cookie, removed, stop, thread: Some(thread) })
        }
    }
}

impl Drop for LossWatch {
    fn drop(&mut self) {
        unsafe {
            let _ = SetEvent(self.stop);
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        unsafe {
            self.device.UnregisterDeviceRemoved(self.cookie);
            let _ = CloseHandle(self.removed);
            let _ = CloseHandle(self.stop);
        }
    }
}

impl Renderer {
    /// Has the graphics device gone away? Set by a failed call, or by the driver itself (see `LossWatch`).
    pub fn is_lost(&self) -> bool {
        self.lost.is_some() || self.loss_signal.load(Ordering::Acquire)
    }

    /// Why the device is gone (an HRESULT such as DXGI_ERROR_DEVICE_REMOVED), for the log or the title.
    pub fn lost_reason(&self) -> Option<i32> {
        self.lost.or_else(|| {
            if !self.loss_signal.load(Ordering::Acquire) {
                return None;
            }
            self.device_removed_reason().or(Some(DXGI_ERROR_DEVICE_REMOVED.0))
        })
    }

    /// For tests only: behave exactly as if the driver had taken the device away. One frame cleared to
    /// white is presented first (a real loss leaves the window white and nothing new can be drawn), then
    /// the loss flag is set and the wake closure is called.
    pub fn simulate_loss(&mut self) {
        if !self.is_lost() {
            let white = [1.0, 1.0, 1.0, 1.0];
            if self.begin(white) {
                let _ = self.end();
            }
        }
        self.mark_lost(DXGI_ERROR_DEVICE_REMOVED.0);
        if let Some(wake) = self.wake.clone() {
            wake();
        }
    }

    /// Wake `wake` (from another thread) when the driver takes the device away. Called again after `recreate`.
    pub fn watch_loss(&mut self, wake: Arc<dyn Fn() + Send + Sync>) {
        self.wake = Some(wake.clone());
        if self.loss_watch.is_none() {
            self.loss_watch = LossWatch::start(&self.device, self.loss_signal.clone(), wake);
        }
    }

    /// The picture of an upload that was in progress when the device was lost, kept by `recreate` so the
    /// caller can upload it again instead of losing it.
    pub fn take_recovered_upload(&mut self) -> Option<(u64, Image, f64)> {
        self.recovered_upload.take()
    }

    /// Make a new device, swap chain, shaders and state on the same window, at its size now. Everything on
    /// the old card is gone afterwards (the caller uploads it again); background, exposure and the HDR
    /// choice stay. On failure the renderer stays "lost" and may be asked again.
    pub fn recreate(&mut self, hwnd: HWND) -> Result<(), String> {
        let (bg, exposure, hdr_choice) = (self.bg, self.exposure, self.hdr_choice);
        if let Some(p) = self.pending.take() {
            self.recovered_upload = Some((p.id, p.img, p.tag));
        }
        // Kept across the assignment below (the fresh renderer starts empty).
        let recovered = self.recovered_upload.take();
        let wake = self.wake.clone();
        // The old device and everything it made must be gone before the window can hold a new swap chain:
        // first the wait (it must not call back any more), then unbind, drop the views and the chain, and
        // only then flush - destroying a flip-model swap chain is deferred until the context is flushed.
        self.loss_watch = None;
        unsafe {
            self.ctx.ClearState();
        }
        self.release_targets();
        self.swapchain = None;
        self.textures.clear();
        self.live.clear();
        self.thumbs.clear();
        self.overlays.clear();
        self.mesh = None;
        self.spine = None;
        self.pano = None;
        self.current = None;
        unsafe {
            self.ctx.Flush();
        }
        let (w, h) = client_size(hwnd);
        let gpu = match create_device() {
            Ok(g) => g,
            Err(e) => {
                self.recovered_upload = recovered;
                return Err(e);
            }
        };
        let fresh = match Renderer::from_device(gpu, hwnd, w, h) {
            Ok(f) => f,
            Err(e) => {
                self.recovered_upload = recovered;
                return Err(e);
            }
        };
        *self = fresh;
        self.recovered_upload = recovered;
        self.bg = bg;
        self.exposure = exposure;
        self.hdr_choice = hdr_choice;
        if let Some(choice) = hdr_choice {
            // The output set up again for the choice (colour space included); a screen that can't do it
            // falls back to the 8-bit output by itself, which is no reason to call the device lost.
            let _ = self.set_hdr(hwnd, choice);
        }
        if let Some(wake) = wake {
            self.watch_loss(wake);
        }
        Ok(())
    }

    /// Remember that the device is gone. The first reason is kept.
    pub(crate) fn mark_lost(&mut self, hr: i32) {
        if self.lost.is_none() {
            self.lost = Some(hr);
        }
    }

    /// After a call failed: was it because the device went away? The HRESULT is checked first; for another
    /// error the device itself is asked (`GetDeviceRemovedReason`), which knows after a driver reset.
    pub(crate) fn note_error(&mut self, e: &windows::core::Error) {
        let hr = e.code().0;
        if is_device_gone(hr) {
            self.mark_lost(hr);
        } else if let Some(reason) = self.device_removed_reason() {
            self.mark_lost(reason);
        }
    }

    /// The failure message for the caller, after remembering whether the device is gone.
    pub(crate) fn fail(&mut self, e: windows::core::Error, what: &'static str) -> String {
        self.note_error(&e);
        format!("{what}: {e}")
    }

    /// Ask the device whether it is still there (after an error that did not name the device).
    pub(crate) fn check_device_removed(&mut self) {
        if self.lost.is_none() {
            if let Some(reason) = self.device_removed_reason() {
                self.mark_lost(reason);
            }
        }
    }

    fn device_removed_reason(&self) -> Option<i32> {
        unsafe { self.device.GetDeviceRemovedReason() }.err().map(|e| e.code().0)
    }
}

/// The window's client size now (the swap chain must be made for it).
fn client_size(hwnd: HWND) -> (u32, u32) {
    let mut rc = RECT::default();
    unsafe {
        let _ = GetClientRect(hwnd, &mut rc);
    }
    (((rc.right - rc.left).max(1)) as u32, ((rc.bottom - rc.top).max(1)) as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retries_back_off_and_then_keep_trying_every_two_seconds() {
        let ms: Vec<u64> = (0..6).map(|n| recovery_delay(n).as_millis() as u64).collect();
        assert_eq!(ms, [250, 500, 1000, 2000, 2000, 2000]);
    }

    #[test]
    fn a_device_that_dies_quickly_keeps_the_backoff() {
        let t0 = Instant::now();
        assert_eq!(attempts_after_loss(3, Some(t0), t0 + Duration::from_secs(1)), 3, "died straight away: keep counting");
        assert_eq!(attempts_after_loss(3, Some(t0), t0 + STABLE_AFTER), 0, "lived five seconds: start over");
        assert_eq!(attempts_after_loss(3, None, t0), 0, "no device made yet");
    }

    #[test]
    fn recovery_retries_back_off_and_wait_between_tries() {
        let t0 = Instant::now();
        let mut r = Recovery::new();
        assert!(!r.active());
        let seen = r.seen(t0, false);
        assert!(r.active() && !seen.repeat && !seen.hdr_off && seen.wait.is_none());
        assert!(r.may_try(t0), "the first try is due at once");
        let mut waits = Vec::new();
        for i in 0..5 {
            let now = t0 + Duration::from_secs(i);
            let wait = r.failed(now);
            waits.push(wait.as_millis() as u64);
            assert!(!r.may_try(now) && r.may_try(now + wait), "not before the wait, yes at its end");
        }
        assert_eq!(waits, [250, 500, 1000, 2000, 2000]);
    }

    #[test]
    fn a_device_that_dies_again_soon_is_a_repeat_and_keeps_the_backoff() {
        let t0 = Instant::now();
        let mut r = Recovery::new();
        let _ = r.seen(t0, false);
        let _ = r.failed(t0);
        assert!(!r.made(t0 + Duration::from_millis(300)), "a device made, not a repeat");
        // It died 1 s later: a repeat, with the count kept (500 ms now, not 250).
        let seen = r.seen(t0 + Duration::from_millis(1300), false);
        assert!(seen.repeat);
        assert_eq!(seen.wait, Some(Duration::from_millis(500)));
        // A device that lived five seconds starts the count over.
        assert!(r.made(t0 + Duration::from_secs(2)));
        let seen = r.seen(t0 + Duration::from_secs(8), false);
        assert!(!seen.repeat && seen.wait.is_none());
        assert_eq!(r.failed(t0 + Duration::from_secs(8)), Duration::from_millis(250));
    }

    #[test]
    fn the_two_float_losses_rule_comes_from_the_recovery() {
        let t0 = Instant::now();
        let mut r = Recovery::new();
        assert!(!r.seen(t0, true).hdr_off, "one loss keeps HDR");
        assert!(!r.seen(t0 + Duration::from_secs(5), false).hdr_off, "the first loss was not with float");
        assert!(r.seen(t0 + Duration::from_secs(10), true).hdr_off, "two float losses within ten minutes");
        // Eleven minutes after the first float loss, a new pair is two separate accidents.
        let mut r = Recovery::new();
        assert!(!r.seen(t0, true).hdr_off);
        assert!(!r.seen(t0 + Duration::from_secs(660), true).hdr_off);
    }

    #[test]
    fn hdr_stops_only_on_a_second_loss_soon_after_the_first_with_float() {
        let t0 = Instant::now();
        let min = Duration::from_secs(60);
        let early = [(t0, true)];
        assert!(hdr_should_stop(&early, t0 + 5 * min, true), "two within ten minutes, both float");
        assert!(!hdr_should_stop(&early, t0 + 11 * min, true), "eleven minutes apart is two separate accidents");
        assert!(!hdr_should_stop(&early, t0 + 5 * min, false), "the 8-bit output is not what the rule is about");
        assert!(!hdr_should_stop(&[(t0, false)], t0 + 5 * min, true), "the first loss was not with float");
        assert!(!hdr_should_stop(&[], t0, true), "one loss keeps HDR");
    }
}
