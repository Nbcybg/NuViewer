# Round 2, agent R1 - NuEditor e2e failures

Build: `$env:CARGO_PROFILE_DEV_DEBUG='0'; $env:CARGO_INCREMENTAL='0'; cargo build -j 2 -p nueditor` → Finished, 0 warnings.
Tests: `cargo test -j 1 -p nv-editor -p nueditor` → nv-editor **160 passed / 0 failed / 2 ignored**, nueditor **10 passed / 0 failed**, extreme **2 passed / 0 failed**.

| script | before | after |
|---|---|---|
| tools/test/e2e-editor-more.ps1 | 11 passed, 9 failed | **20 passed, 0 failed** (run twice) |
| tools/test/e2e-editor-tools.ps1 | 13 passed, 1 failed | **14 passed, 0 failed** (run twice) |
| tools/test/e2e-editor.ps1 | 52 passed, 0 failed | 52 passed, 0 failed |
| tools/test/e2e-session19.ps1 | 14 passed, 0 failed | 14 passed, 0 failed |
| tools/test/e2e-editor-chrome.ps1 | 13 passed, 0 failed | 13 passed, 0 failed |

## 1. Clone tool could never be started with its documented key K - real bug, fixed in code

- Cause: `nueditor/src/app/tools.rs:238` takes K for the colour picker (added in session 19, `docs/session19.md:52-56`),
  before `heal_key` runs (`tools.rs:246`). So `RetouchKind::Clone => 0x4B` in `nueditor/src/app/heal.rs` was dead code:
  K always toggled the picker, mode stayed `None`. The hint bar and the Retouch menu also said "K clone".
- The colour picker on K is the newer, intended behaviour: `e2e-session19.ps1:111` checks it and passes, and the
  viewer and gallery use K for the same picker. So the clone tool moved to the free key L:
  - `nueditor/src/app/heal.rs:72` `RetouchKind::Clone => 0x4C` (and the module comment at `heal.rs:1` K → L)
  - `nueditor/src/app/panel.rs:84` `(RetouchKind::Clone, "Clone", "L")` (the strip and the Retouch menu label)
  - `nueditor/src/app/chrome.rs:76` hint line "K clone" → "L clone"
- Check: `e2e-editor-more.ps1` "L turns the clone tool on" passes, and the stroke / copied colour / undo checks
  after it pass too (they were cascades of this).

## 2. e2e-editor-more: header indices and row coordinates were one section stale

- Header 9 stopped being Presets when session 19 added the "Hue curves" section at 9 (`docs/session19.md:57`;
  `nueditor/src/app/tools.rs:12-15`, `nueditor/src/app/panel.rs:15-18`): Presets is 10 and Export is 11 now.
  The test clicked 9 (Hue curves) and 10 (Presets) instead: `presets=0` and the Export clicks hit the wrong rows.
- The panel also scrolls itself when a section opens (`reveal_section`, `nueditor/src/app.rs:1318-1328`), and the test
  used absolute y for the Presets row, the Pitch track and the Format row. The Export part already subtracted it; the
  other two did not, so the Pitch click missed its track and the "close Composition" click hit the Crop… button
  (mode became `Crop`, which is why the two Format clicks then did nothing).
- Fix in `tools/test/e2e-editor-more.ps1` (test only, at least as strict as before - same checks, exact targets):
  - `:56` `Header-Y` now subtracts the `scroll` shown in the title;
  - `:81-86` Presets header 10, first row `(56 + 30 * 11 + 14) * $d - scroll`;
  - `:130` Pitch track minus the scroll;
  - `:144` Export header 11; `:147` Format row `(56 + 30 * 12 + 14) * $d - scroll`.

## 3. e2e-editor-tools: hue wheel clicks were moved by the panel scroll

- Same cause: opening the Curves section scrolls the panel by ~40 px, so the following "collapse Curves" click
  landed on the Hue wheel header, the next click opened Hue curves, and the saturation click never reached the
  wheel's slider (red stayed R=200,G=30,B=30).
- Fix in `tools/test/e2e-editor-tools.ps1` (test only): `:48-50` read `scroll` from the title (`State` / `Scroll`),
  `:134` the curve area top minus the scroll (so the added point really is at 50%, 25% up), `:148` collapse Curves
  at `281 - scroll`, `:150-155` the wheel's top and rows minus the scroll after it opens.
- Result: "red band at -100 saturation drains the red background" passes.

## Needs another file

- `docs/nueditor.md`: `:102` and `:203` still say "keys K clone" - should be L clone (K is the colour picker since
  session 19). Not one of my files, so not edited.

## Could not do

- `tools/test/e2e-editor-link.ps1` refuses to run ("a NuViewer or NuEditor is running"): another NuEditor from the QA
  harness (pid 18884, not started by me) is alive. I stopped the editors I started by their own pids and left that
  one alone; the script is not part of my required set.
