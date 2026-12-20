# R3 - NuGallery e2e failures (round 2)

Build: `$env:CARGO_PROFILE_DEV_DEBUG='0'; $env:CARGO_INCREMENTAL='0'; cargo build -j 2 -p nugallery`
-> Finished, 0 warnings.
Unit tests: `cargo test -j 1 -p nugallery` -> **140 passed, 0 failed**.
e2e exes: copied from `target\debug` into `target\round2\R3tmp\bin` and every script run with `-Dir` on that copy
(settings / state / LOCALAPPDATA / shots under `target\round2\R3tmp`).

## 1. e2e-fixes.ps1: "the first level of the gallery menu is short" (33 lines)

- Cause: the right-click menu in `nugallery/src/menus.rs` (`App::context_menu`) had grown to 33 lines at the first level
  (counted with one picture selected: separators included).
- Fix, grouping only (no command removed), `nugallery/src/menus.rs`:
  - `:480-485`: "Quick upscale" and "Upscale model" are now one "Upscale" submenu.
  - `:490-501`: "Copy file" and "Cut" moved into the existing "Copy & move" submenu; "Paste" stays at the first level.
  - `:561-565`: "Show only" is a submenu inside "View", and "Refresh" moved to the end of "View" (the menu bar's View
    already has it there).
- After: **28 lines** at the first level. `tools/test/e2e-fixes.ps1:168` now checks `-le 28` (it was `-le 32` while its
  own name already said "at most 28 lines"); this tightens the check, it is not weakened.
- Run: 33 -> 28; the check passes. Whole script: **passed 40, failed 0**.
- Also seen twice under load: a single unrelated flake. `:200-201` now waits up to 3 s for the drop target
  (`Wait-Until`) instead of checking right after the last move, because the target is computed on a timer
  (keeps the same check). One flaky "pictures.zip opens as a folder" run was not changed: it passed in all later runs.

## 2. e2e-duplicates.ps1: "picking a row by hand switches to Manual" (rule=0)

- Cause: `nugallery/src/dupes.rs:318-325` - a list pick only switches the rule to Manual when the picked row is not
  the keeper. The script always picked row 0, so when the keeper happened to be row 0 the rule stayed Balanced (0).
- Proof: a copy of the script that picks the keeper row on purpose (`$pick = $sel`) gives exactly the reported
  `FAIL picking a row by hand switches to Manual  rule=0` (12 passed, 1 failed); the normal script passed 13/13
  every time in my own runs because the group order put the keeper elsewhere.
- Fix: `tools/test/e2e-duplicates.ps1:71-74` picks `($sel + 1) % $rows`, a row that is not the keeper.
- Run after: **pass=13 fail=0**, three times in a row.

## 3. e2e-cbz-gallery.ps1: "NuViewer started" and "damaged CBZ opens through the archive-folder fallback"

- Cause: the script's `Inject` helper is `Inject($vk, $mods = 0, $wait = 400)` (`tools/test/e2e-cbz-gallery.ps1:58`),
  but it was called with two arguments, e.g. `Inject 0x08 700`: PowerShell binds 700 to `$mods`, so the Backspace was
  sent with Alt held (`700 & 4`) and the gallery ignores it (`nugallery/src/app.rs:2187`, `0x08 if !ctrl && !alt`).
  The next search then filtered the still-open plain.zip to "0 items", so nothing was selected and the damaged CBZ
  never opened. `Inject 0x20 150` opened the CBZ with Shift+Alt held, which does not match the "Space" chord
  (`nugallery/src/keys.rs:83`), so NuViewer was never asked to start.
- Fix: `tools/test/e2e-cbz-gallery.ps1:60,65,87,91,93` pass the modifiers explicitly (`Inject 0x08 0 700`,
  `Inject 0x20 0 150`, ...), so the intended wait is a wait again.
- Also `:66-71`: the viewer is found by a NuViewer window that shows `page 1/2` instead of "a new process", because
  NuViewer keeps one window per session and a second launch is handed to the running one (StartTime before $t0);
  `:78-82` only closes the viewer when this run started it, never another test's or the user's.
- Run before: 2 passed, 2 failed. After: **5 passed, 0 failed**, twice.
- Note: NuViewer and NuGallery are single-instance per session, so two e2e suites must not run at the same time;
  when I ran two at once both got the other's window (rerun one at a time: all green).

## Regression runs (my exe copy, one script at a time)

| script | result |
|---|---|
| e2e-fixes.ps1 | 40 passed, 0 failed |
| e2e-duplicates.ps1 | 13 passed, 0 failed (x3) |
| e2e-cbz-gallery.ps1 | 5 passed, 0 failed (x2) |
| e2e-gallery.ps1 | 48 passed, 0 failed |
| e2e-gallery-help.ps1 | 12 passed, 0 failed |
| e2e-gallery-skins.ps1 | 16 passed, 0 failed |
| e2e-gallery-thumbs.ps1 | 5 passed, 0 failed |
| e2e-gallery-archives.ps1 | 19 passed, 0 failed |
| e2e-gallery-link.ps1 (extra) | 18 passed, 0 failed |

## Files changed

- `nugallery/src/menus.rs` (context menu grouped, no command lost)
- `tools/test/e2e-fixes.ps1` (drag-target wait; menu limit 28)
- `tools/test/e2e-duplicates.ps1` (pick a non-keeper row)
- `tools/test/e2e-cbz-gallery.ps1` (Inject arguments; viewer found by title, closed only when ours)
- `docs/fix-log-2026-12-18/round2-R3.md` (this log)

Nothing outside my files was needed. I could not make concurrent e2e suites independent of each other (the
single-instance mutex in `crates/nv-win/src/instance.rs` is shared by every test on the machine); I ran the
scripts one at a time instead.
