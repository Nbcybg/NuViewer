# F1 - a test run must never reach the user's (or another test's) NuViewer / NuGallery (round 2)

Build: `$env:CARGO_PROFILE_DEV_DEBUG='0'; $env:CARGO_INCREMENTAL='0'; cargo build -j 2 -p nv-win` and
`... cargo build -j 2 -p nuviewer -p nugallery` -> Finished, 0 warnings.

## What happened and why

NuViewer / NuGallery are single-instance per Windows session: a named mutex (`Local\NuGallery.SingleInstance.v1`) plus a
hand-over through `FindWindowW(class, null)` + `WM_COPYDATA` (`crates/nv-win/src/instance.rs`). The mutex and the window class
were the same for every process on the machine, so a test that isolated its settings with `NUVIEWER_SETTINGS` /
`NUGALLERY_STATE` still claimed or drove the first window of that class - another run's window, or the user's.

## Changes

### crates/nv-win/src/instance.rs

- The single-instance name now depends on the isolation the process runs under: when `NUVIEWER_SETTINGS` or
  `NUGALLERY_STATE` is set, a short stable hash of the variable names and values is appended to both the mutex name and
  the window class name.
  - `:123` `isolation_key(settings, state)`: None when both are unset; otherwise FNV-1a (64 bit) over the UTF-16 code
    units of `NAME`, `0`, value, `0` for each set variable, formatted as 16 hex digits (`:139` `units` hashes an OsStr
    exactly, also for paths that are not valid Unicode).
  - `:115` `key()`: reads the two variables once per process (`OnceLock`; the values are fixed before the program starts).
  - `:35` `base_mutex`, `:44` `base_class_name`, `:53` `base_class`: the old names, unchanged.
  - `:63` `mutex_name()`: base mutex + `#<key>` when keyed; `:241` `claim_or_forward_as` uses it for `CreateMutexW`.
  - `:71` `class_for()` (cached per program) / `:90` `class()` / `:98` `class_name()`: base class + `#<key>` when keyed.
    `run_as` in `crates/nv-win/src/lib.rs:744` registers this class, so `FindWindowW` in `send_to` / `is_running` /
    `close_window` / the claim loop only ever finds a window of the same key. No signature changed, so no caller had to
    be edited.
- Portable mode is not affected: `portable.rs` sets `APPDATA` / `LOCALAPPDATA` / `NUVIEWER_PORTABLE`, never these two
  variables, so a portable copy keeps the default key (the behaviour of today).
- With neither variable set nothing changes: same mutex name, same class names, hand-over to the running window.
- Unit tests (`:345`, `:357`): same values -> same key; other settings/state value -> other key; which variable holds a
  value matters; a second variable changes the key; none -> `None` and the old mutex / class names; keyed names are
  `NuGalleryWindow#abc` / `Local\NuGallery.SingleInstance.v1#abc`; wide strings are null terminated.

### tools/test/lib.ps1

- `:26-47` the `In` type now also has `PidOf(hwnd)` and `ParentOf(pid)` (Toolhelp process snapshot; no WMI).
- `:105-124` the guard: `Test-OwnedPid` walks up to 8 ancestors of the window's process and accepts it only when it
  reaches this PowerShell process (`$PID`); `Assert-Owned` throws `refusing to send input to window ... : it was not
  started by this script run` otherwise. The result is cached per process id. A zero window handle is left alone
  (PostMessage to 0 does nothing), so scripts that send before a window exists behave as before.
- `:126-134` `Key`, `Wheel`, `Btn-Down`, `Btn-Move`, `Btn-Up` (and so `Click`) call `Assert-Owned $script:win` first.
  No script was rewritten: processes started by a script are descendants of its PowerShell process, grandchildren
  included (a viewer started by a gallery).

## How I checked it

All exes were copies from `target\debug` in `target\round2\F1tmp\bin` (and `bin-viewer-only`), all settings / state /
LOCALAPPDATA under `target\round2\F1tmp`.

- Isolation, gallery: started `nugallery.exe` on a scratch folder with its own `NUGALLERY_STATE` /
  `NUVIEWER_SETTINGS` (window class `NuGalleryWindow#9f2d176b0bd53c7b`, pid 7360), then ran
  `tools\test\e2e-gallery.ps1 -Dir ...\bin`: at most **2** NuGallery processes at once, `pass=48 fail=0`, the first
  gallery still alive, its folder unchanged (`a1.png,a2.png,a3.png`).
- Isolation, viewer: started `nuviewer.exe` with its own `NUVIEWER_SETTINGS` (class `NuViewerWindow#e34f1a1f8a646bff`,
  pid 18564), then `tools\test\e2e-view-lock.ps1 -Exe ...\bin\nuviewer.exe`: **3** viewer processes at once,
  `passed 9, failed 0`, the first viewer still alive on its picture.
- Hand-over itself (a direct test, since the viewer scripts open with `--new-window`, which skips the hand-over):
  - same key: a second launch with the same variables exits and the first window changes to its picture
    (`p1.png` -> `p2.png`) -> handed over: True;
  - another key: a second launch opens its own window (class/picture `p3.png`), the first window keeps `p2.png`;
  - no variables (scratch APPDATA / LOCALAPPDATA): two launches still hand over to one window (second exits, first
    shows `p2.png`), 1 window running. The no-variable window's class is still exactly `NuViewerWindow`.
- Guard: with lib.ps1 loaded, `Assert-Owned` on the shell's tray window (pid 11632, not a descendant of the run)
  throws; on the window of a viewer the run started it passes.
- Unit tests: `cargo test -j 1 -p nv-win -p nuviewer -p nugallery` -> nv-win **64 passed, 1 ignored**, nuviewer
  **28 passed** + formats **1 passed**, nugallery **140 passed**, 0 failed. The two new tests also run alone:
  `cargo test -p nv-win -- isolation` -> `2 passed`.

## e2e scripts (one at a time, my exe copies)

| script | result |
|---|---|
| e2e-gallery.ps1 (with another keyed gallery running) | 48 passed, 0 failed |
| e2e-fixes.ps1 | 40 passed, 0 failed |
| e2e-cbz-gallery.ps1 | 5 passed, 0 failed |
| e2e-view-lock.ps1 (with another keyed viewer running) | 9 passed, 0 failed |
| e2e-missing-file.ps1 (folder with only nuviewer.exe) | 12 passed, 0 failed |

## Not done / notes

- The guard covers the lib.ps1 helpers only; scripts that define their own `Inject` / `Typed` and post directly (e.g.
  e2e-gallery.ps1, e2e-fixes.ps1) are not covered, as the task asked not to rewrite every script.
- A zero window handle is not refused (nothing can be sent to it); only a real foreign window throws.
- e2e-fixes.ps1 and e2e-cbz-gallery.ps1 still refuse to run while any NuGallery is open and e2e-fixes kills all
  NuGallery processes at lines 91 and 256 - outside my files; I ran them only when none was running.
- NuViewer's `--tasks` helper process can outlive its parent (seen once after e2e-view-lock); I stopped the ones from
  my own bin copy by pid and excluded them from the window counts.
