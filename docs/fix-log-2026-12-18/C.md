# Fix log - Agent C (NuGallery) - 2026-12-18

Package: `nugallery`. Zone: `nugallery/src/**`, `tools/test/e2e-gallery*.ps1`.
Build: `$env:CARGO_PROFILE_DEV_DEBUG='0'; cargo build -j 2 -p nugallery` -> Finished, no warning.
Unit tests: `cargo test -j 2 -p nugallery` -> **140 passed, 0 failed** (was 136; 5 new tests, 1 old help test replaced).
Exe for the e2e runs: copied to `%TEMP%\nv-agent-c\bin` and `-Dir` pointed there (never target\debug directly).
Screenshots: `docs/fix-log-2026-12-18/shots/C/`.

## Results per item

### #3 [important] Several archives selected, only the first unpacked - FIXED
- Cause: `extract_selected` kept only `archives.first()`.
- Fix: `nugallery/src/tools.rs:312` (`extract_selected`) now starts an `ExtractQueue`
  (`ExtractQueue` at tools.rs:22, `extract_next` :338, `extract_summary` :361, `extract_archive` :374).
  Archives are unpacked one at a time on the single job slot; each one asks for its password
  (`archive_done` handles a wrong password and a cancelled dialog per archive), a cancelled/stopped one
  is counted and the queue goes on with the next, and a final toast sums up
  ("Unpacked 2 of 3 archives (1 cancelled)" ...). Picking more archives while a queue runs joins its end.
  A single archive keeps the old behaviour and messages.
- Test: `tools/test/e2e-gallery-archives.ps1` section [6] (3 zips selected, Ctrl+A + Unpack here ->
  3 folders with 2 pictures each) and [7] (locked zip in the middle: Cancel its password dialog ->
  the archive after it is still unpacked, the cancelled one makes no folder).
- Run: **19 passed, 0 failed** (sections [6] and [7] all PASS).

### #7 Help page (F1) hard to read - FIXED
- Fix: `nugallery/src/draw.rs:578` (`draw_help`) is now an opaque full-window page in the skin's panel colour,
  with a `key | what` table grouped into Mouse / Selecting / Files / View / Culling / Other
  (`HELP_GROUPS` at draw.rs:723), descriptions folded by `wrap` instead of running off the page.
  Credits are a single footer line; **C** switches to the full credit block (all libraries, website /
  support / feedback links still clickable through `help_links`), **C** again goes back.
- Keys while it is open: `nugallery/src/app.rs:2103` (`on_key`) swallows every key except Esc/F1 (close) and C;
  `on_char` ignores typing, wheel / right / middle / double click do nothing, and the F10/Alt menu keys no
  longer reach the menu bar while help is open (`app.rs` `Event::Key` / `Event::AltTap`).
- Test: `tools/test/e2e-gallery-help.ps1` (new): F1 opens, Delete shows no question and keeps the files,
  F2 + typing + Enter renames nothing, Ctrl+X / Ctrl+V copies nothing, C toggles the credits (their link
  rectangles are counted in the title: `links=6`), Esc closes; then the same page with `language = th`.
- Run: **12 passed, 0 failed**. Screenshots: `help-en.png`, `help-credits.png`, `help-th.png` (1280x800).

### #8 Menu still says "(NuImporter, mock-up)" - FIXED
- `nugallery/src/menus.rs:784` and `:853` now say `Import photos… (NuImporter)`; the stale "(a mock-up for now)"
  doc comment in `ops.rs:868` is corrected too.
- The new EN/TH pair is in `docs/lang-staging/C.txt` (Z merges it; the old key can then be dropped).
- Test: covered by reading the label; no e2e menu-text check was added (the menu text is drawn through
  `nv_text::tr`, and the language files are Z's).

### #10 Azure (light) skin: dark toolbar buttons, grey-on-grey first hint - FIXED
- Toolbar buttons (`draw.rs`, `draw_toolbar`): rest = `pal::tile()`, hover = `pal::hover()`, on = full
  `pal::accent()` with the label in `skin.on_accent()` instead of hard-coded `0x2B2E33 / 0x3A3E44`.
- The first-run hint, the toast, the job line, the rename box, the status line and the help page now use
  `pal::overlay()` (= the skin's panel) with `pal::text()` / `pal::dim()` (`gfx.rs:59`, `hints.rs` `draw_box`),
  instead of a near-black box that hid dark text in a light skin.
- Pin buttons (`panels.rs:86,408`) and the details stripe (`draw.rs`) use the skin too.
- Test: `tools/test/e2e-gallery-skins.ps1` (new) prints the measured colours and contrast per skin:
  - nu-dark: toolbar `#2A2C30`/`#F0F0F0` **12.27**, hint `#202225`/`#F0F0F0` **13.99**
  - nu-light: toolbar `#FFFFFF`/`#1B1D21` **16.88**, hint `#F7F8FA`/`#1B1D21` **15.74**
  - azure: toolbar `#FFFFFF`/`#1A1A1A` **17.40**, hint `#F3F3F3`/`#1A1A1A` **15.55**
  - marigold: toolbar `#FFFFFF`/`#231A0A` **17.16**, hint `#FFFBE6`/`#231A0A` **16.37**
  All >= 4.5, and the light skins really have a light toolbar / hint box.
  Also `gfx.rs` unit test `floating_boxes_and_toolbar_labels_read_in_every_skin` (all 11 skins, WCAG).
- Run: **16 passed, 0 failed**. Screenshots: `10-gallery-nu-dark.png`, `10-gallery-nu-light.png`,
  `10-gallery-azure.png`, `10-gallery-marigold.png`.
- Note: `tools/test/e2e-ux-menu.ps1` [5] is agent B's file, untouched.

### #11 Broken / empty files shown as ordinary "JPG" / "PNG" cards - FIXED
- `thumb_failed` is now `HashMap<u64, String>` keeping the decoder's message with its NV code
  (`app.rs:246`; filled at the same place as before, `drain_thumbs`). Nothing is decoded again on a draw:
  the result is remembered with the existing cache and cleared only when the folder is re-read.
- The tile draws a red warning badge `⚠` in its corner (`draw.rs:192`, `draw_warning_badge`), and the card
  itself uses the skin's error colours (`draw.rs:178`, `draw_card`). The CPU-painted first frames mark it too
  (`cpu.rs:209`). The hover hint adds the code and the advice from the error table (`hints.rs:90`),
  e.g. `NV-3001  The file is damaged or incomplete`.
- Test: `tools/test/e2e-gallery-thumbs.ps1` (new): folder with `broken.jpg` (9 bytes), `zero.png` (0 bytes)
  and a good picture -> both failures reported (`BROKEN[2]`), 303 sampled red warning pixels; a folder of
  only good pictures -> 0; hovering the broken tile gives a hint with `NV-nnnn`.
- Run: **5 passed, 0 failed**. Screenshots: `11-mix.png`, `11-hint.png`.

### #16 Key override clashing with another command's default is dropped silently - FIXED
- `nugallery/src/keys.rs:145` (`GalleryKeys::new`): overrides are laid down first, then the remaining
  defaults, so a user override wins and the default that lost its chord is gone. A broken override still
  falls back to the built-in key.
- Test: `keys.rs` unit tests `an_override_wins_over_another_commands_default` (:388) and
  `an_override_also_wins_over_an_earlier_commands_default` (:401): remap Rename to Delete ->
  Delete runs Rename, Delete has no chord, F2 is free, the menu hints follow.
- Run: in the 140.

## Regression runs
- `tools/test/e2e-gallery.ps1`: **48 passed, 0 failed** (the batch convert wait now passes; the wait line is D's).
- `tools/test/e2e-gallery-archives.ps1`: **19 passed, 0 failed**.
- `tools/test/e2e-gallery-link.ps1`: **18 passed, 0 failed**.
- Note: one run of `e2e-gallery-skins.ps1` found no window within 15 s while another agent's process was on this shared machine; the waits in the new scripts are 25 s now and the rerun passed 16/16.

## Files changed
- `nugallery/src/app.rs` (thumb error map, help key/mouse swallowing, `toggle_help`, test title hooks)
- `nugallery/src/cpu.rs`
- `nugallery/src/draw.rs`
- `nugallery/src/gfx.rs`
- `nugallery/src/hints.rs`
- `nugallery/src/keys.rs`
- `nugallery/src/menus.rs`
- `nugallery/src/ops.rs` (doc comment only)
- `nugallery/src/panels.rs`
- `nugallery/src/tools.rs`
- `tools/test/e2e-gallery-archives.ps1` (sections [6], [7])
- `tools/test/e2e-gallery-help.ps1` (new)
- `tools/test/e2e-gallery-skins.ps1` (new)
- `tools/test/e2e-gallery-thumbs.ps1` (new)
- `docs/lang-staging/C.txt` (new)
- `docs/fix-log-2026-12-18/C.md` (this file) and `docs/fix-log-2026-12-18/shots/C/*.png`

No `crates/nv-text/lang/*.txt`, no `crates/nv-core/src/about.rs`, no commit / branch.

## For Z
- Merge `docs/lang-staging/C.txt` into `en.txt` / `th.txt`; after that the old key
  `Import photos… (NuImporter, mock-up)` is unused and can be removed.
- The Thai help screenshot is made with `NUVIEWER_LANG_DIR` pointing at a temp copy of `th.txt`
  with the staging pairs appended (`e2e-gallery-help.ps1` does it), so it shows the real Thai layout
  before the merge.
- Nothing outside my zone had to be touched.
