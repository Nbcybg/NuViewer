# T1 - NuNote menu bar labels invisible, status bar light in the dark skin

Files: `nunote/src/main.rs`, new `tools/test/e2e-nunote-menu.ps1`. No other file was touched or needed.

## Bug 1: the menu bar labels were drawn 1 pixel tall

`menu_font()` got `lfMenuFont.lfHeight` (a NEGATIVE character height, -12 here) and scaled it with `.max(1)`,
so -12 became 1: a 1-pixel font for both WM_MEASUREITEM and WM_DRAWITEM.

- `nunote/src/main.rs:1131` `scaled_font_height(height, dpi)`: a small pure function that scales from 96 dpi and keeps
  the sign (-12 at 96 dpi = -12, at 144 = -18; a positive cell height stays positive; 0 stays 0). Never returns 0
  for a non-zero input, so the old `.max(1)` trap is gone.
- `nunote/src/main.rs:1144` `menu_font()` uses it.
- `nunote/src/main.rs:1451` unit test `the_menu_font_scales_with_the_dpi_and_keeps_its_sign` (-12/96, -12/144, -12/120,
  10/144, -1, 1, 0, and dpi 0 falling back to 96).

(This edit was already in the file from the earlier attempt; I reviewed it, kept it, and fixed the build error it had:
`DT_LEFT` was used in `draw_status_part` but not imported - added to the Gdi import list at `main.rs:20`.)

## Bug 2: the status bar stayed light in the dark skin

- `nunote/src/main.rs:406` (`update_status`): the three part texts are kept in `STATUS_PARTS` (UTF-16, alive while
  the bar refers to them) and each part is set with `SB_SETTEXTW | SBT_OWNERDRAW`; text and parts are the same as before.
- `nunote/src/main.rs:1225` `draw_status_part()` (called from WM_DRAWITEM at `main.rs:934`): fills the part with the
  skin's `panel`, a 1 px `edge` line on top (and on the left of parts 1 and 2), and draws the part text in the skin's
  `text` colour with the status bar's own font.
- `nunote/src/main.rs:1368`: `SB_SETBKCOLOR` set to the skin's `panel` for the strip behind the parts and the grip.
- Removed two dead lines in `update_status` (`let widths = [0i32.max(0)]; let _ = widths;`).

Both skins are covered: the colours come from `nv_text::skin::current()` (same source as the menu bar).

## Checks

Build (rules command, -j 1 because of the low RAM):

```
$env:CARGO_PROFILE_DEV_DEBUG='0'; $env:CARGO_INCREMENTAL='0'; cargo build -j 1 -p nunote
-> Finished `dev` profile [optimized] target(s) in 8.47s     (0 warnings)
```

Unit tests:

```
cargo test -j 2 -p nunote
-> test result: ok. 27 passed; 0 failed; 0 ignored
   (includes the_menu_font_scales_with_the_dpi_and_keeps_its_sign)
```

New e2e script `tools/test/e2e-nunote-menu.ps1` (style of the other tools/test scripts, lib.ps1): it runs a copy of
nunote.exe with scratch `NUVIEWER_SETTINGS` / `NUGALLERY_STATE` / `LOCALAPPDATA` under `%TEMP%`, `skin = nu-dark`
then `skin = nu-light`, PrintWindow-captures the window, takes the menu bar strip from `GetMenuBarInfo` and counts
pixels that differ clearly (sum of channel differences > 120) from the bar background; for the status bar it finds the
`msctls_statusbar32` child, takes its most common colour as the background and counts the differing pixels; then it
posts WM_SYSKEYDOWN + WM_SYSCHAR (context bit set, as Windows sends Alt+F) and checks that a `#32768` popup appears
aligned with the File item and goes away on WM_CANCELMODE. No real mouse or keyboard input.

Before the fix (I temporarily put `.max(1)` back in `scaled_font_height`, rebuilt, ran, then restored the fix and
rebuilt - as allowed by the task):

```
[1] nu-dark   FAIL  the menu labels are drawn as text, not 1-pixel dots  30 text pixels
[2] nu-light  FAIL  the menu labels are drawn as text, not 1-pixel dots  24 text pixels
    (everything else passed)  -> passed 13, failed 2
```

After the fix:

```
[1] nu-dark   PASS ... 769 text pixels, bar 32,34,37, status bg 32,34,37, status text 5635 px
[2] nu-light  PASS ... 769 text pixels, bar 247,248,250, status bg 247,248,250, status text 1109 px
[3] PASS Alt+F opens a menu / it is the File menu / the menu goes away again
-> passed 15, failed 0, skipped 0
```

The check for the labels needs >= 200 text pixels: the buggy font gives 24-30, the fix 769.

## Not done

- The 150% (dpi 144) case could not be checked on screen: the monitor's DPI cannot be changed from a test. It is
  covered by the unit test (-12 -> -18, 10 -> 15), and the e2e measures the bar at the machine's own DPI
  (WM_MEASUREITEM drives the strip height, and the labels are counted as real glyph pixels).
- Screenshots of both runs are in `target\round2\T1tmp\shots` (after), `shots-before` (before) and `shots-final`.

# Round 3

## What was still wrong

The parts were owner-drawn, but the system status bar itself still painted its own frame around them: a 3 px
light strip above the parts (215/240/240), a 240 line under them, and 4 px light vertical separators at the part
edges (plus the bar's own left/right edges), 23 px tall. Measured in the dark capture: every row of the bar had
8-10 light pixels, the top 3 rows and the bottom row were 1084 px of light.

The light strip just above the parts is inside the status bar's own window rect (the strengthened test measures a
full-width 1084 px run while only looking at the status bar's rectangle), so it belonged to the status bar, not to
the edit control's border - nothing to change on the edit side.

## Fix: the status bar is painted by nunote now

- `nunote/src/main.rs:1394`: `SetWindowSubclass(status, status_proc, 0, 0)` after the bar is created.
- `nunote/src/main.rs:1218` `status_proc()`: takes over `WM_PAINT` (BeginPaint / paint / EndPaint),
  `WM_PRINTCLIENT` (PrintWindow, the capture the test uses, comes through here) and `WM_ERASEBKGND`; every other
  message still goes to the control (`DefSubclassProc`), so its size, parts and text handling is unchanged.
- `nunote/src/main.rs:1241` `paint_status_bar()`: fills the whole bar with the skin's `panel`, draws a 1 px `edge`
  line on top and at each part's left edge, the part texts (`SB_GETTEXTW`) in the skin's `text`, and the size grip
  (three rows of 2x2 dots in `edge`). Same text, same part edges as before.
- `nunote/src/main.rs:423` (`update_status`): the parts are plain `SB_SETTEXTW` texts again (the control copies
  them, and screen readers can read them back), so the `STATUS_PARTS` buffers, `draw_status_part()` and the
  `SB_SETBKCOLOR` call are gone (`main.rs:928` WM_DRAWITEM now only serves the menu bar).
- Imports: `BeginPaint`, `EndPaint`, `PAINTSTRUCT` (`main.rs:20`), `DefSubclassProc`, `SetWindowSubclass`
  (`main.rs:28`).

## Test strengthened

`tools/test/e2e-nunote-menu.ps1`:
- `Off` (`:98`): a pixel that stands out from the bar's background by more than 60 in a channel.
- `Status-Pixels` (`:103`): per row and per column the longest run of stand-out pixels, plus the text band (rows
  with many stand-out pixels and no long run) and the stand-out pixels more than 4 rows outside it. Thresholds
  scale with the window DPI.
- New checks (`:157`-`:159`): no row run >= 30 (a frame line is 1084, a glyph at most 16), no column run >= 14 (a
  separator is 23, a glyph stem at most 11), no stray pixels outside the text rows.
- `:174`: the dark and light text pixel counts must agree within 3x.

## Checks

Build:

```
$env:CARGO_PROFILE_DEV_DEBUG='0'; $env:CARGO_INCREMENTAL='0'; cargo build -j 1 -p nunote
-> Finished `dev` profile [optimized] target(s) in 8.57s     (0 warnings)
```

Unit tests (the first try hit an LLVM out-of-memory while building dependencies with debug info; retried with the
low-memory settings above):

```
cargo test -j 2 -p nunote
-> test result: ok. 27 passed; 0 failed; 0 ignored
```

The e2e, on the round-2 exe (kept from the earlier run) - it must fail:

```
FAIL  no frame line crosses the status bar  longest row run 1084 px
FAIL  no separator line runs down the status bar  longest column run 23 px
FAIL  no stray pixels outside the status bar text  4356 px outside the text rows 8..16
FAIL  the dark and light text pixel counts agree (within 3x)  dark 5635, light 1109 (ratio 5.08)
-> passed 18, failed 4, skipped 0
```

and on the new build - it must pass:

```
-> passed 22, failed 0, skipped 0
```

Same metrics from the captures, before -> after, dark skin: longest row run 1084 -> 16, longest column run
23 -> 11, stand-out pixels in the bar 5977 -> 1427 (light after: 1427 as well - the same text, so the two skins
agree). Screenshots: `target\round2\T1tmp\shots-r3-before-final` and `shots-r3-after-final`.

Only `nunote/src/main.rs` and `tools/test/e2e-nunote-menu.ps1` were touched.

