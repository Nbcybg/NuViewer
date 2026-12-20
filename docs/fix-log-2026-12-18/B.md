# Agent B — NuViewer (QA #2, #6, #7, #8)

Package: `nuviewer`. Built with `$env:CARGO_PROFILE_DEV_DEBUG='0'; cargo build -j 2 -p nuviewer` (no warnings).
Tests ran from a copy of the exe in `%TEMP%\nv-agent-B\bin`, with scratch `NUVIEWER_SETTINGS` / `LOCALAPPDATA`
(and `NUGALLERY_STATE` for the gallery suite): the real settings and files were never touched.
No commit, no branch.

## Test results

| Suite | Result | QA round |
|---|---|---|
| `cargo test -j 2 -p nuviewer` | 27 + 1 (formats) passed, 0 failed | — |
| `e2e-fit.ps1` | 7 passed / 0 failed | 7 / 0 |
| `e2e-mouse.ps1` | 50 passed / 0 failed / 2 skipped | 50 / 0 / 2 |
| `e2e-ux-menu.ps1` | 27 passed / 0 failed | 27 / 0 |
| `e2e-view-lock.ps1` | 9 passed / 0 failed | 9 / 0 |
| `e2e-compare.ps1` | 11 passed / 0 failed | 11 / 0 |
| `e2e-gallery.ps1` | 48 passed / 0 failed (includes the tail: "NuViewer with no picture opens NuGallery", "a missing last folder falls back to Pictures") | 46 / 1 |
| **new** `e2e-missing-file.ps1` | 12 passed / 0 failed | — |
| **new** `e2e-help.ps1` | 18 passed / 0 failed | — |

## #2 — a file that is not there opened a black window

Status: **fixed**.

- `nuviewer/src/main.rs:2021` `list_target()`: when the command line names a path that is gone, its folder is listed
  instead (the path is kept for the card). Unit test `a_missing_file_is_listed_from_its_folder`
  (`main.rs:2349`, in `mod tests`).
- `nuviewer/src/main.rs:412` / `1832` / `1989`: `missing_file` carried from `main()` through `Boot` into `App`.
- `nuviewer/src/loading.rs:233` `draw_error()`: a missing file gets the same card as a broken one
  ("Can't open …" + "Not found: …"), reusing the existing translated keys `viewer.cant_open` / `toast.not_found`.
- `nuviewer/src/main.rs:923` and `ops.rs` (`replace_folder`): the card goes away on the next picture change;
  `main.rs:1355`: the next key press also takes it away.
- `nuviewer/src/hud.rs:207` `no_images_title()` + `draw_empty_state()` (`hud.rs:438`): an empty folder is no longer a
  black window but a centred card "No pictures here / Drag pictures onto this window, or press Ctrl+O to open one /
  G opens NuGallery".
- `nuviewer/src/main.rs:631`, `:804`, `nuviewer/src/gallery.rs:80`, `nuviewer/src/ops.rs:250`: the title goes through
  `nv_text` (`no images` is a staged phrase, English fallback "no images").

Design choice for (a): the folder opens on its **first picture** and the error card names the missing file, instead
of adding a phantom entry for it to the list. `folder.files` is what every file action (target, delete, rename, copy)
works from, so an entry that is not a real file would make those act on nothing. The card says
"Next / Previous carry on", and any key (←/→ included) dismisses it; this is what the new e2e checks.

Screenshot: `shots/B/missing-file-card.png`, `shots/B/empty-folder.png`.

## #6 — the error card pointed at docs/error-codes.md that users don't have

Status: **fixed** (message side; shipping the file is agent E's part).

- `nuviewer/src/loading.rs:278` `error_card_hint()`: the line is now "Next / Previous carry on · I info" and it adds
  "error codes: docs\error-codes.md in the program folder" **only when that file really exists next to the exe**
  (`error_codes_path()` at `loading.rs:306`). A build folder has no such file, so nothing points at it there.
- Test: `loading::tests::the_error_codes_reference_is_only_there_when_the_file_is` (makes a temp program folder,
  checks the reference appears only after `docs\error-codes.md` is written).
- Needs E/Z: `tools/package.ps1` must copy `docs\error-codes.md` next to the exe (E owns it) for the line to show in
  the installed app.

## #7 — the Help page (F1) was hard to read and let keys through

Status: **fixed**.

- `nuviewer/src/hud.rs:12` `HELP` is now categories of `key | what it does` rows (moving & zooming, view & compare,
  menus & window, editing, 3D, gallery & order, rating & labels, video & sound, read mode, files, plug-ins/settings/help).
- `nuviewer/src/hud.rs:~500` drawing: the panel is **fully opaque** (`ui::panel(1.0)`), every line is `ui::text`
  (the skin test guarantees text-on-panel contrast ≥ 7:1), keys sit on a `ui::tile` cap; two columns, wrapping,
  scrollbar, search box. `help_rows()` (`hud.rs:272`) filters on both the key and the action.
- Credits and licences are a **second page of the help** (`Tab`), not a footer: every line of
  `nv_core::about::credit_lines()` is shown there and the links stay clickable (same `hud.links` mechanism).
  `crates/nv-core/src/about.rs` was not touched.
- `nuviewer/src/hud.rs:330` `help_key()`: only Esc/F1 (close), Tab (keys ⇄ credits), arrows/Page/Home/End, Backspace and
  typed characters are handled; **every other key is swallowed**, so Delete, F2, Ctrl+X/V … never reach the picture.
- `nuviewer/src/actions.rs` (`Action::Help`): opening resets the page to keys, top, empty search.
- Tests: `e2e-help.ps1` (new) proves the page is opaque (identical pixels over two different pictures), Delete does
  not delete and opens no `#32770` box, arrows do not change the picture, End/Home scroll, the search filters and
  Backspace clears it, Tab goes to the credits page and back, Esc closes it; plus Thai run. Unit test
  `help_is_grouped_and_the_search_keeps_only_what_matches`.
- Screenshots at 1280x800: `shots/B/help-en-1280x800.png`, `shots/B/help-th-1280x800.png`, `shots/B/help-credits.png`.

## #8 — E opened a useless editor mock-up when nueditor.exe is absent

Status: **fixed**.

- `nuviewer/src/editor_ui.rs` now only hands the picture over to the real `nueditor.exe`; when it is not next to the
  viewer, `toggle_editor()` shows the toast "NuEditor (nueditor.exe) was not found next to this program" (`:24`)
  instead of opening the mock-up.
- The mock-up was removed (it had no other way in): `editor_ui::Editor` and its drawing / hit-testing are gone, and the
  `editor` field plus its `!self.editor.open` guards were removed from `main.rs`, `hud.rs`, `sidebar.rs`, `strip.rs`,
  `layers_ui.rs`, `live2d.rs`, `spine.rs`, `gallery.rs` and `actions.rs`.
- Test: `e2e-missing-file.ps1` section [2] (no mock-up pixel over the picture, toast drawn, no editor started).

## Files changed

- `nuviewer/src/main.rs`
- `nuviewer/src/hud.rs`
- `nuviewer/src/loading.rs`
- `nuviewer/src/editor_ui.rs`
- `nuviewer/src/actions.rs`
- `nuviewer/src/sidebar.rs`
- `nuviewer/src/strip.rs`
- `nuviewer/src/layers_ui.rs`
- `nuviewer/src/live2d.rs`
- `nuviewer/src/spine.rs`
- `nuviewer/src/gallery.rs`
- `nuviewer/src/ops.rs`
- `docs/lang-staging/B.txt` (new: 158 EN/TH pairs)
- `tools/test/e2e-missing-file.ps1` (new)
- `tools/test/e2e-help.ps1` (new)
- `docs/fix-log-2026-12-18/B.md` and `docs/fix-log-2026-12-18/shots/B/*.png` (new)

## For Z / notes

- Merge `docs/lang-staging/B.txt`. Nearly all help text is a new phrase; the rows whose exact English already exists
  in `en.txt` were left out of staging (their Thai already exists too, checked). "Search:" in the search line has no
  entry in the language files, so it stays English until someone adds it.
- `docs/error-codes.md` must be in the package next to the exe for #6's line to appear (E).
- No file outside my zone had to be touched.
