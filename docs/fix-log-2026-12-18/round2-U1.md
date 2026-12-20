# U1 - e2e-upscale fails; e2e-fixes kills every NuGallery on the machine

My id: U1. No Rust code was changed (no build needed, no warning can come from these files).
Test exes: copied from `target\debug` to `target\round2\U1tmp\bin` and every script run on that copy
(settings / state / tasks / work folders under `target\round2\U1tmp`).

## 1. e2e-upscale.ps1 - before: 16 passed, 10 failed; after: **26 passed, 0 failed, twice**

### "three pictures are selected" (title: 3 items - 2 selected)

- Cause: the test clicked fixed points `(175,180)`, Ctrl+click `(407,180)` and `(639,180)`
  (`e2e-upscale.ps1:64-66` of the old file). Measured on this machine: client area 1264x761, dpi 96,
  thumbnail cell 176 px (default), gap 10, margin 16 -> 6 columns starting at x=79, pitch 186:
  col0 79..255, col1 265..441, col2 451..627, col3 637..813. So 175 selects a.png, 407 selects b.png,
  but **639 falls in the empty 4th column** (only 3 items) and selects nothing -> 2 selected.
  The layout is fine (grid.rs / app.rs `grid()`); only the test's points are stale.
- Change: the click on the first tile stays, then Ctrl+A (the gallery's select all) is sent through the
  gallery's own test hook `WM_NV_INJECT_KEY` (WM_APP+1 = 0x8001, wParam = vk | mods<<16), the same one
  e2e-fixes.ps1 uses (`Inject`). The check is kept unchanged.

### "the gallery menu has "Quick upscale (3x Nearest)""

- Cause: since the menu grouping (`nugallery/src/menus.rs:480-485`, round2-R3.md) Quick upscale and
  Upscale model are inside the "Upscale" submenu, not at the first level.
- Change: the check reads the lines of the "Upscale" submenu (GetSubMenu of the MN_GETHMENU handle) and
  matches `Quick upscale (3× Nearest)` there; the item is chosen by Down to "Upscale", Right, then
  Down + Enter in the submenu window. The item was not moved back.

### The rest were cascades

a_x3 / b_x3 / the failed line / "without F5" / NuTasks stays / the window's end text / the per-picture
lines all failed only because no upscale job was ever started. After the two fixes above they pass
(they are part of the 26).

### Making the menu choice reliable (measured)

- The old `Menu-Choose` posted WM_KEYDOWN to the owner window; the menu's message loop picks those up
  only sometimes: nueditor quick upscale made the file in **3 of 6 runs**.
- Sending the keys straight to the menu window (SendMessage) is handled by its window procedure at
  once: **6 of 6** runs made the file. Submenu: Right on the parent menu, then Down + Enter to the
  submenu window: **3 of 3** (sending the keys to the parent instead: 0 of 3).
- Found on the way: a local `$sub` collides with the `[switch]$Sub` parameter (PowerShell names are
  case-insensitive) and threw "Cannot convert IntPtr to SwitchParameter"; the local is `$subMenu` now.

## 2. e2e-fixes.ps1 - it killed every NuGallery on the machine

- Cause: `Get-Process nugallery | Stop-Process -Force` at the old lines 91 and 256: it would also
  close a NuGallery the user opened while the test runs.
- Change: every gallery this script starts goes through `Start-Ours`, which records the process in
  `$script:ours` (Start-Gallery and the hand-over start in section 2). `Stop-Ours` stops only those,
  by their ids; lines 91 and 256 use it. The rest of the script was checked: the only other
  `Get-Process nugallery` is the guard at line 25 that refuses to run when a gallery is already open
  (by design, not changed).
- Check: e2e-fixes run twice on my exe copy: **40 passed, 0 failed, skipped 0** both times.
- The cleanup itself, on real processes: a harness with the same `Stop-Ours` body started two
  galleries (one recorded, one copied to another folder and not recorded) -> the recorded one was
  stopped, the other kept running (**2 of 2 checks pass**).
- Not possible: a proof with the user's NuGallery open at the same time - NuGallery is single
  instance per session, so the script refuses to start next to one.

## Needs another file

Nothing.
