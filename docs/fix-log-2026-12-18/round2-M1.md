# M1 - e2e-upscale-model.ps1 is stale after the gallery menu was grouped

My id: M1. Only `tools/test/e2e-upscale-model.ps1` was changed (no Rust code, no build).
The package was used where it is (the engine is in it): every run was

    tools\test\e2e-upscale-model.ps1 -Bin <scratchpad>\dist-ai\NuViewer-0.10.0-alpha1-portable-win64 -Work P:\Project_Code\NuViewer-main\target\round2\M1tmp\workN

(settings / state / tasks / LOCALAPPDATA / results under that Work folder; nothing was written into the package).

## Final result: 34 passed, 0 failed, twice in a row (work10, work11)

## What was stale and what I changed

1. **The gallery submenu** - `nugallery/src/menus.rs:480-485` (`Item::sub("Upscale", ...)`): "Quick upscale" and
   "Upscale by model" are now inside the "Upscale" submenu. The script looked for "Upscale by model" at the first
   level and chose it there.
   Change (`:160-172`): like the fixed `e2e-upscale.ps1`, the check reads the lines of the "Upscale" submenu
   (`Menu-SubLines`, `GetSubMenu` of the `MN_GETHMENU` handle) and `Menu-Choose 'Upscale' -Sub -Item 2` picks the
   **second** item ("Upscale by model."; the first is "Quick upscale"). The check names are unchanged.
   NuViewer and NuEditor have no such submenu (`nuviewer/src/mouse.rs:493,641`, `nueditor/src/app/chrome.rs:197,277`
   add it at the first level), so their part (`:290-296`) still looks at the first level.

2. **`language = en` in the settings file** (`:54-55`): the menu label the test matches comes from `lang\en.txt`
   (`menu.upscale_model = Upscale by model.`); the package has `lang\` next to the programs, and without this a PC
   with another display language would show another label.

3. **No null conversion error** (`:172`, `:218`, `:269`): after `Model-Window` the script now reports FAIL and stops
   with a clear message when the window did not open (before: `[In]::Children($null)` threw at the first `Kid`).

## Other staleness / flakiness found and fixed (checks kept as strict)

Every number below was measured with probe scripts under `M1tmp`, one script at a time.

- **Keys to the menu** (`Menu-Key`, `Menu-Choose`): as in `e2e-upscale.ps1`, keys are sent to the menu window itself.
  New: the wanted line is reached in a closed loop (`Menu-Hilite` reads `MF_HILITE` through `GetMenuState`,
  `Menu-Highlight` presses Down until that line is highlighted). Counting Downs from "nothing selected" is wrong when
  the menu opens under the real mouse cursor and already has a line highlighted: 2 of 2 section-7 apps chose nothing in
  one run (work9: form=False), and these were green in other runs of the same build.
- **The submenu window** is waited for (up to 5 s) instead of a fixed 400 ms: measured 1 of 6 rounds (probe8) where it
  was not there after 400 ms, and the script then pressed Escape.
- **Gallery ready before clicking** (`:157-158`): waits until the title no longer says "opening..." instead of a blind
  1500 ms sleep. While a folder is read, clicks land on nothing and the following right-click opens no menu at all
  (one run: Menu-Window timed out, work1/run5).
- **The second preview** (`:189-191`): after `Push Preview` the status still holds the *first* preview's
  "Preview made..." text, so the old `Wait-Status 'Preview made*'` returned at once and the result line was still the
  old one (1 failed run: "animevideo v3 previews too"). It now waits for "Running *" first, like the first preview.
- **Text reads are polled, not read once** (`:272`, `:294-296`): a cross-process text read can come back empty
  while the window's thread is busy - measured 1 of 6 rounds (probe9) with ID_ABOUT empty although the status was
  already "Ready" (1 failed run: "without the engine..."). The conditions are the same, only the read is repeated up
  to 5 s / 30 s.
- **Waits under load**: the resumed x4plus job (1600x1200 at 4x, shared graphics card) was still running after
  240 s + 20 s in one run -> now 600 s (`:258`). The NuEditor upscale window took more than 15 s on its first
  launch once (probe7: round 1 form=False at 19 s, rounds 2-3 in ~3.7 s) -> `Model-Window` waits 30 s (`:138`).

No check was removed, renamed or weakened; the exit code and the "passed/failed" summary are unchanged.

## Runs, in order

| Work | Result |
|---|---|
| work1 | died at Menu-Lines on a null menu (the original staleness) |
| work2 | 33 passed, 1 failed (second-preview text race) |
| work3 | 34 passed, 0 failed |
| work4 | 31 passed, 3 failed (model job not done in 240 s + work file left; NuEditor window > 15 s) |
| work5 | stopped: submenu window not up after 400 ms |
| work6 | 34 passed, 0 failed |
| work7 | 32 passed, 2 failed (empty text read; NuViewer window) |
| work8 | 34 passed, 0 failed |
| work9 | 32 passed, 2 failed (both section-7 menu choices) |
| work10 | **34 passed, 0 failed** |
| work11 | **34 passed, 0 failed** |

## Needs another file

Nothing. No real bug in a program was found: every failure was input delivery, a text read or a wait in the test.

