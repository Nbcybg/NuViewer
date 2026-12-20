# Agent E - fix log 2026-12-18

Package built: **nunote** (`cargo build -j 2 -p nunote`, `CARGO_PROFILE_DEV_DEBUG=0`) - no warnings.
E2E used the current `target\debug\nuviewer.exe` copied to `%TEMP%\nv-agent-e\bin` (never release, never the shared exe in place).

## #6 - docs\error-codes.md in the package

**Status: แก้แล้ว for the portable package / แก้บางส่วน for the installer** (see below).

- `tools/package.ps1:104-105` - the portable stage now copies `docs\error-codes.md` into `<stage>\docs\`.
- `tools/package.ps1:154` - the zip check (`$needed`) now also requires `docs\error-codes.md`, so a package
  missing it fails loudly instead of shipping without it.
- Installer: read `setup\` only, changed nothing there. The installer does **not** use the portable stage: it
  embeds its own payload list in `setup\build.rs` (lang files, LICENSE, README.md, CHANGELOG.md, upscale, gphoto2,
  zadig) and `setup\src\install.rs` unpacks that. `docs\error-codes.md` is not in it (neither are the other docs
  files the portable copy carries). Fixing the installer needs `setup\build.rs` - **outside my zone**, see the
  "For Z" list at the end.

Acceptance without a release build (forbidden: not enough disk): `tools\package.ps1` starts with
`cargo build --release`, so it cannot run here. Verified instead:
1. Parser: `[Parser]::ParseFile('tools\package.ps1')` -> **0 errors**.
2. Dry run of the real docs-copy block (the 10 lines from `New-Item ... 'docs'` up to the `docs\third-party`
   copy) executed with `$root` set to the repo and `$stage` a temp folder -> `docs\error-codes.md` present
   (`Test-Path` True) next to addons.md, formats.csv, plugins.md, TRUST.md, plugin-examples and third-party.

## #12 - NuNote: light system menu bar over the dark editor

**Status: แก้แล้ว.** `nunote/src/main.rs` only (the one file of mine in that crate).

What the other programs do: NuViewer / NuGallery / NuEditor draw their own menu bar and popups through
`crates\nv-win\src\menubar.rs` + `menu.rs` with each program's own text renderer. NuNote is a plain Win32 window
with a native `HMENU` bar and no renderer, so that route would mean rebuilding its window; the task's fallback
(Windows dark mode) was taken.

- `main.rs:1295` `app_mode(dark)` before any window is made: uxtheme ordinals **135** (`SetPreferredAppMode`:
  2 = force dark, 3 = force light) and **136** (`FlushMenuThemes`) - the same ordinals `nv-win/menu.rs` uses. This
  turns the popup menus and the system-drawn parts dark or light to follow the skin (`nv_text::skin::current()`).
- `main.rs:1072-1096` `frame_colours(hwnd, dark)`: ordinal **133** (`AllowDarkModeForWindow`),
  `SetWindowTheme(hwnd, "DarkMode_Explorer" / "Explorer")`, `DwmSetWindowAttribute(hwnd, 20 /* immersive dark */)`
  for the title bar, then `DrawMenuBar`.
- `main.rs:1098-1290` the menu bar itself: Windows offers no owner-draw for the bar, so every top-level label is
  an owner-drawn menu item (`MF_POPUP | MF_OWNERDRAW`, label kept as item data, `main.rs:288-298`) painted in the
  skin colours in `WM_MEASUREITEM` / `WM_DRAWITEM` (`main.rs:1160-1203`); `WM_NCPAINT` / `WM_NCACTIVATE`
  (`main.rs:916-920`, `paint_menu_bar_gaps` at `main.rs:1207`) paint the strip around the labels and the light line
  the default procedure leaves under the bar; `WM_SYSCHAR` (`main.rs:937-946`) opens the menu on Alt+letter
  (`open_bar_menu` `main.rs:1239`, `bar_mnemonic` `main.rs:1259`) because an owner-drawn bar has no text for
  Windows to match, and `WM_MENUCHAR` (`main.rs:947-956`) does the same for a letter typed while the bar is active.
- `crates\nv-win\src\menu.rs` was **not** changed (no bug there for this item).

Test: new unit test `menu_labels_drop_the_marker_but_keep_real_ampersands` (`cargo test -p nunote`: **26 passed**,
0 failed - was 25). Alt+F opens the File menu (message-driven check, no real input). Screenshot repro:
start `nunote.exe` with `NUVIEWER_SETTINGS` pointing at a temp ini (`skin = nu-dark` / `nu-light`), `PrintWindow`
the window, read the pixels:
- dark: menu strip = `0x202225` (32,34,37 - the skin's panel), title bar 32,32,32, File popup 44,44,44;
- light: menu strip = `0xF7F8FA` (247,248,250), title bar 243,243,243, File popup 249,249,249.
Screenshots: `E-shots\nunote-nu-dark.png`, `E-shots\nunote-nu-light.png`, `E-shots\nunote-nu-dark-filemenu.png`,
`E-shots\nunote-nu-light-filemenu.png`.

## #13 - e2e-ux-extra [3]: submenu does not open at NV_MENU_SCALE 1.5 / 2.0

**Status: แก้แล้ว - it was the test, not `menu.rs`; the cause is proven.**

Cause: the menu is anchored at the right-click point (the window centre), and the *real* pointer can be anywhere
over it - it stays where the user left it. When the pointer is over the open menu, Windows selects the row under
it; eight Down presses then start from that row, so they land on any line but Zoom. Proof without real input
(PostMessage + SetWindowPos only): the window was moved so the stationary pointer lay inside the menu, then the
MSAA-selected row was read after every key:
- scale 1.0: first selected "Help F1", after 8 Down -> "Go to", Right -> 2 menus;
- scale 1.5: first selected "Close Ctrl+Q", after 8 Down -> still "Close", Right -> **0 menus** (the reported failure);
- scale 2.0: first selected "Tools", after 8 Down -> "Open with", Right -> 2 menus.
Typing `z` then Right opened the real Zoom submenu (lines "Zoom in", "2×" ...) at all three scales even with the
pointer over the menu.

Fix in `tools/test/e2e-ux-extra.ps1:135-143` (section [3]): the eight Down presses are replaced by
`Menu-Char 'z'` (as section [2] does), and the check now verifies the opened submenu is Zoom by its lines
("Zoom in" and a line starting with "2") instead of only counting menu windows.

Runs: `-Only 3` -> **5 passed, 0 failed**; full `-Only 1,2,3,4,5` -> **19 passed, 0 failed, 0 skipped**
(logs: `%TEMP%\nv-agent-e\e2e-3-after2.log`, `e2e-12345-final.log`). Section [3] screenshots:
`E-shots\03-scale-*.png`, `E-shots\03-scale-*-zoom.png`.

## #20 - website shows 0.9.0-alpha1

**Status: แก้แล้ว.**
- `website/index.html:564` - "Version 0.10.0-alpha1, 17 December 2026" (the version in `Cargo.toml` /
  `CHANGELOG.md`, date from the 0.10.0-alpha1 section of CHANGELOG.md).
- `website/changelog.html:89-110` - a new 0.10.0-alpha1 entry with the "Latest" tag; the tag is removed from
  0.9.0-alpha1 (`changelog.html:112`).

Version from one source (proposal, not done): `website\build-formats.ps1` only rebuilds the formats table from
`docs\formats.csv`, it knows nothing about the version. A small `website\build-site.ps1` could read the version
from `Cargo.toml` and rewrite the `Version ...` span in `index.html` (and print it for the changelog entry).
The changelog entry itself is prose, so it stays hand-written; automating only the download line is the useful
part and is small.

## MAP.md

**Status: ทำแล้ว.** New `MAP.md` at the repo root: every program and crate with a one-line purpose, a table of
topics (settings, jobs/NuTasks, convert, decoders, render, i18n, skins, help/about, menus, error codes, e2e,
packaging) with the file to start in, and the documents to read first (not a summary of HANDOFF.md). Every
path-like reference was checked with `Test-Path` against the repo - all exist.

## Files changed

- `tools/package.ps1` (#6)
- `nunote/src/main.rs` (#12)
- `tools/test/e2e-ux-extra.ps1` (#13)
- `website/index.html`, `website/changelog.html` (#20)
- `MAP.md` (new)
- `docs/fix-log-2026-12-18/E.md` (this file) and `docs/fix-log-2026-12-18/E-shots/*.png`

No language files or staging entries: no new user-visible text was added (the menu labels already exist).

## For Z / outside my zone

- `setup\build.rs` (not mine): the installer payload does not include `docs\error-codes.md` (nor the other docs
  files). If the installed app's error card must point at it, add it there, e.g. after the LICENSE/README block:
  ```rust
  let p = root.join("docs/error-codes.md");
  println!("cargo:rerun-if-changed={}", p.display());
  if let Ok(b) = std::fs::read(&p) { extras.push(("docs/error-codes.md".to_string(), b)); }
  ```
  (check `setup/src/install.rs` creates the `docs` sub-folder from the name - it already splits on `/` for `lang`).
- Not part of #12 but seen: NuNote's status bar is still drawn by the system in the light colour. It was not in
  the QA item; a follow-up could theme it too.
