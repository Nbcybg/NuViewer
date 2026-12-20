# Agent R2 - NuViewer e2e failures (round 2)

Sources: `P:\Project_Code\NuViewer-main` (no git). Builds: debug (`$env:CARGO_PROFILE_DEV_DEBUG='0'`, `CARGO_INCREMENTAL='0'`,
`cargo build -j 2 -p nuviewer`), tests from a copy of the exes in `%TEMP%\bin` (`target\round2\R2tmp\bin`) with
`NUVIEWER_SETTINGS` / `LOCALAPPDATA` / `NUGALLERY_STATE` under the same temp folder. No real mouse or keyboard: only
`PostMessage` / `SendMessage` and `PrintWindow`, as `tools\test\lib.ps1` does. No commit, no branch.

## 1. Real bug: a video's player was never opened when its poster arrived last

**Cause.** `App::after_ingest` (`nuviewer\src\main.rs`) is what runs after a decode lands. `media_sync()` (the one place
that opens the `nv_media::Player` for the current file) ran at the start of `on_user` and in `refresh`, but not after the
current picture was ingested and shown. For HEVC the poster comes from an ffmpeg subprocess (Windows has no HEVC decoder
here: `Get-AppxPackage *HEVC*` is empty, and `mfprobe` says
`Windows has no decoder for this video's format`), so by the time it arrives every neighbouring file is already loaded.
No wake-up followed, `media_sync` never ran again, the player was never opened, and the window kept showing the poster:
no frames, no error, so no playable-copy fallback either.

**Fix.** `nuviewer\src\main.rs:1243` - `self.media_sync();` right after `self.evict();` in `if shown_new { ... }`.

**Checked.** HEVC (`testsrc2` re-encoded with libx265, 4:2:0): before the fix 0 changed of 7169 samples for 40 s and no
proxy was made; after it, 3 of 3 runs play within ~3 s and the ffmpeg playable copy appears in the proxy cache
(`%LOCALAPPDATA%\NuViewer\proxy`). `e2e-video.ps1` hevc check: FAIL `changed 0 of 7169` -> PASS. The same fix makes
`e2e-session15.ps1` [2] pass (`.` steps, `Ctrl+Shift+S` snapshot), which needs an open player.

## 2. e2e-layers.ps1 - 15/3 -> 21/0 (the panel's layout changed, the test was written for the old one)

**Cause.** The layer panel is now the square panel layout for every content (`layers_ui.rs`: `panel_ui()` is true,
`layers_layout_new`): row height `30*d`, the opacity slider ends 8 px before the opacity box at the list's right edge,
the top row has three square buttons (All on, All off, Reset at the right) and Save is the wide button at the foot.
The test still used `row_h/26`, the old 88 px slider span ending at `panel[2]-14d`, and a four-button row.
**Change** (`tools\test\e2e-layers.ps1:44,50,132-140`): `D = row_h/30`, slider from `list[2]`, Reset at the panel's
right, Save at the foot. The checks themselves are unchanged (same colours, same expectations).
**Failing checks before:** "slider at half: blue mixed with the red behind it" (got pure blue: the click landed on the
opacity box), "Reset: all three layers are back", "Save writes a PNG next to the file".
`e2e-layers-ui.ps1` already tests this layout (`Reset (right)`), which is how I know it is the intended one.

## 3. e2e-session14.ps1 - 23/2 -> 25/0 (hard-coded playback-bar offsets)

**Cause.** The bar gained frame back / forward buttons (video) and mark in / out (video and sound) and the time text is
124 px wide (`controls.rs` `bar_layout`); the test's fixed offsets (3 buttons before the track for the WAV, 5 for the
video, `124d` time, `36d` buttons) predate that. "it is playing: the start of the track is the accent colour" read the
mark-out icon (177,178,180) instead of the track, and the video check read a button.
**Change** (`tools\test\e2e-session14.ps1:124-131,173-179`): the geometry is computed from the real client size
(`Client-Size`) with the same numbers as `controls.rs`: 5 buttons before the track for a WAV, 7 for a video.

## 4. e2e-session8.ps1 - 53/2 -> 55/0

**RTL (real test change).** `read.rs:315-333` (Japanese reading, `Ctrl+B`) puts the first page of a pair on the right
**and makes Left the next page**. The test pressed Right after `Ctrl+B`, which is "previous" then, and stayed on the cover.
`tools\test\e2e-session8.ps1:197-199` now presses Left (with a comment). The direction being saved still passes.
**[6] wide scan** failed once in my first run (the 700 ms after Right was too short for the first paint) and passed in
the runs after; no change made.

## 5. e2e-document-detail.ps1 - 5/1 -> 6/0 (measurement tolerance, not a layout change)

**Cause.** The first render is deliberately coarse (`NV_RENDER_LONG=512`): the green square's detected box is 510x260
there, and exactly 512x256 once the sharp page arrives - fuzzy edges of the upscaled first render. The page itself does
not move: the marker-centre check passes and `document.rs` compensates the zoom by the width ratio (unit test
`replacing_the_raster_keeps_the_apparent_size`).
**Change** (`tools\test\e2e-document-detail.ps1:61-66`): width / height may differ by 8 px (a real jump would be
hundreds), and the box centre must stay within 4 px - stricter on the position than before.

## 6. e2e-session16.ps1 - died in [4] -> 2/0, 5 skipped

**Cause.** [4] used `e_after.png`, which is only made when `NV_PYTHON` is a python with Pillow. Without it `Open-Viewer`
fails and the next `PostMessage` / `Grab` on an empty window handle throws ("Parameter is not valid", the reported death).
`NV_PYTHON` is empty on this machine (`py` updated itself to a 3.15 without Pillow during the run).
**Change** (`tools\test\e2e-session16.ps1:113`): [4] is `Skip`ped when the picture is missing, like [1] [2] [3].
Also `:52`: the HTML check waits up to 30 s for a title (the viewer gives the headless browser 25 s by design;
Edge here needed up to ~12 s under load) instead of `Open-Viewer`'s 12 s.
The 5 skips are the python/Pillow test files (damaged jpeg, pdf paging, ping-pong, raw look, swf) - machine-only.

## 7. e2e-session7.ps1 - died in [5] -> 63/0

**Cause.** Agent B removed the in-viewer editor mock-up on purpose (`docs\fix-log-2026-12-18\B.md`, QA #8): `E` now
starts `nueditor.exe` on the picture and the viewer closes (or a toast when the editor is missing,
`nuviewer\src\editor_ui.rs`). The test still drove the mock-up (`]`, `Ctrl+Z`, `Esc`) and then measured a 0x0 window.
**Change** (`tools\test\e2e-session7.ps1:230-250`): [5] presses `E`, waits for a **new** `nueditor` process (ids recorded
before), checks its title carries `a.png`, checks the viewer exited, and kills only that process. Nothing of the old
mock-up is tested any more.
**Flaky [2]**: "the Next button goes to c.png" and 3 more failed in one run and passed on the next (bar / toast timing);
not changed.

## 8. e2e-ux-menu.ps1 - 19/8 -> 27/0 (fixed wait)

**Cause.** The submenu window is made on demand; a fixed 500 ms after Right was too short here - all 8 groups read as
"not opened" although Down / Right do work (verified: 8x Down then Right gives 2 menu windows).
**Change** (`tools\test\e2e-ux-menu.ps1:123-126`): wait up to 3 s for the second menu window, then check it.

## Final results (same binary, `bin\nuviewer.exe` from the final build)

| Script | Before (as reported / seen) | After |
|---|---|---|
| e2e-layers | 15 passed, 3 failed | **21 passed, 0 failed** |
| e2e-session14 | 23 passed, 2 failed | **25 passed, 0 failed** |
| e2e-session15 | 2 failed (then the script died) | **38 passed, 0 failed** |
| e2e-video | 9 passed, 1 failed (hevc) | **10 passed, 0 failed** |
| e2e-session8 | 1-2 failed | **55 passed, 0 failed** |
| e2e-document-detail | 5 passed, 1 failed | **6 passed, 0 failed** |
| e2e-session16 | [4] failed, script died | **2 passed, 0 failed, 5 skipped** (no python / Pillow) |
| e2e-session7 | died in [5] | **63 passed, 0 failed** |
| e2e-help | must stay green | **20 passed, 0 failed** |
| e2e-missing-file | must stay green | **12 passed, 0 failed** (bin with only nuviewer.exe) |
| e2e-mouse | must stay green | **50 passed, 0 failed, 2 skipped** (pre-existing skips) |
| e2e-ux-menu | must stay green | **27 passed, 0 failed** |

Unit tests: `cargo test -j 1 -p nuviewer -p nv-media` -> nuviewer 28 + formats 1, nv-media 8, all passed, 0 failed.
`cargo build -j 2 -p nuviewer -p nv-media` -> 0 warnings.

## Files changed

- `nuviewer\src\main.rs:1243` (one line: `media_sync()` after an ingest)
- `tools\test\e2e-layers.ps1`, `e2e-session14.ps1`, `e2e-session8.ps1`, `e2e-document-detail.ps1`, `e2e-session16.ps1`,
  `e2e-session7.ps1`, `e2e-ux-menu.ps1`

No other file was needed (`crates\nv-media`, `crates\nv-render` and `crates\nv-core` are unchanged).

## Not done / notes

- e2e-session16's python sections and the SWF check stay skipped: `NV_PYTHON` is empty here and the `py` launcher
  updated itself to a 3.15 without Pillow during the run.
- `cargo test -p nv-media` builds its examples and shows 2 pre-existing warnings in `examples\steptest.rs`
  (`W` / `H` not snake case); not touched by me, and `cargo build` has none.
- Many failures like these come from the viewer's single-instance hand-over when an old test viewer is still alive
  (the new process exits and the window belongs to the old one): I killed only my own leftover `nuviewer` processes
  before each run.
