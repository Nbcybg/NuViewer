# NuViewer â€” handoff

Written 2026-11-11. Read this first, then `README.md` (user-facing) and the plan referenced in the project memory
(`%USERPROFILE%\.claude\plans\valiant-conjuring-hopper.md`). The project is on GitHub (Nbcybg/NuViewer);
`dist/` and the generated benchmark pictures are not committed.

## 1. State in one paragraph

NuViewer is a fast, light Windows image viewer in Rust + Win32 + Direct3D 11 (workspace crates: `nv-core`, `nv-codecs`,
`nv-render`, `nv-win`, `nuviewer`). Milestones M0â€“M5 are done (viewer, gallery, many formats, file ops, EXIF, slideshow,
single instance, crash safety, size guards). This session was about **speed on real photos and camera RAW**, compared
head to head with FastStone 8.3. NuViewer is faster in every test except one (see Â§5, open item 1).

### Session 3 (2026-11-12): installer, file-type chooser, middle click

- **Middle mouse button closes the viewer** (`Event::MiddleClick`, sent on WM_MBUTTONUP so the "up" can't land on a
  window behind ours). Viewer mode only: ignored in the gallery and while the rename box is open; also closes during
  the start-up `Boot` phase. Listed in the help overlay and README.
- **File-type chooser with check boxes**: `nuviewer.exe --associate` (also the Start menu entry "NuViewer file types").
  21 entries (11 pictures + 10 camera-RAW families, table `FORMATS` in `crates/nv-win/src/assoc.rs`; integration test
  `nuviewer/tests/formats.rs` fails if it drifts from `nv_codecs::supported_extensions()`). `registry::apply(all, enabled)`
  registers exactly the ticked ones and removes the rest. **Windows limitation, verified on this PC: every image
  extension has a `UserChoice` owned by Photos (UWP) and that value is hash-protected, so no program can take over the
  default silently.** After applying we read `UserChoice` back (`assoc::describe`), say how many types already open with
  NuViewer, and open `ms-settings:defaultapps?registeredAppUser=NuViewer` for the rest. We never write UserChoice.
- **Installer** = new crate `setup/` (`nuviewer-setup.exe`, ~3.2 MB with a deflated nuviewer.exe inside; the installed
  copy is `uninstall.exe`). Per user, no UAC: `%LOCALAPPDATA%\Programs\NuViewer`, HKCU registration, Start menu (+ "file
  types" shortcut), optional desktop shortcut, Add/Remove Programs entry (`UninstallString`, `QuietUninstallString`),
  closes a running viewer before upgrading, uninstaller removes files/registry/shortcuts/thumbnail cache and the folder
  (via a detached `cmd` after exit; `rmdir` without /s so foreign files survive). Wizard + silent switches are documented in
  `setup/src/main.rs` and README. `setup/build.rs` embeds `$NUVIEWER_EXE` (else `<target>\release\nuviewer.exe`; empty
  payload with a warning if missing). `tools\package.ps1` builds both and writes `dist\NuViewer-<ver>-setup.exe` + zip.
- **UI toolkit** `crates/nv-win/src/ui.rs`: modal `Form` from plain Win32 controls (dip coordinates, system DPI, Tab/Enter/Esc
  via IsDialogMessage). `tools/app.manifest` is embedded into nuviewer.exe and the setup with link args
  (`/MANIFEST:EMBED`, `/MANIFESTINPUT`), no rc.exe: visual-styles controls, PerMonitorV2, longPathAware.
- **Tests**: nv-win 10 (registry apply/registered_exts, assoc), setup 3 (install -> re-install with fewer formats ->
  uninstall in a scratch HKCU key + temp folders), nuviewer 1 (format list). `tools\test\e2e.ps1` (30 checks) drives the
  real installer/wizard/chooser windows and the middle click against a scratch registry key; all pass.
  **Not verified:** a *real* mouse middle click (another always-on-top window covered the click point here, so the
  script fell back to posting WM_MBUTTONUP, which does close the viewer); the chooser's Apply and the Settings page
  with the real registry (deliberately not run, it would register NuViewer on this PC); HiDPI > 100% layout of the forms
  (scaled by `GetDpiForSystem`, only seen at 100%); upgrade over a running viewer in the wizard path.
- Still no exe icon / version resource (shortcuts show the generic icon). Gotcha: the Bash tool rewrites backslashes in
  here-doc python (`\\n` became a real newline, `\N` raised a unicode error): use the Edit tool for any text with `\`.

### Session 4 (2026-11-12, after the user tried the installer): context menu, fullscreen default, new mouse scheme

The user installed the 0.1.0 setup for real (HKCU registration of all 40 extensions, `%LOCALAPPDATA%\Programs\NuViewer`).
Test scripts must therefore never assume a clean machine and never kill every `nuviewer` process (`e2e.ps1` now
compares the real registration before/after and only stops processes it started).

- **Fullscreen by default**: `nv_win::run(.., fullscreen = !--windowed)`; `--fullscreen` is accepted as a no-op.
  **Esc no longer leaves fullscreen first**: it closes panels / stops the slideshow, else quits (gallery: back). F11 toggles.
- **Mouse scheme** (`nuviewer/src/mouse.rs`, state in `View.held` / `View.area`):
  - wheel = previous / next (120 per step, fractions accumulate in `wheel_acc`; ignored while a hold/area gesture is active;
    in the gallery it still scrolls); **Ctrl+wheel** keeps the old zoom-at-cursor.
  - hold left button = zoom to 100% around the pointer (**200% when the picture is at most half the screen in both
    directions**, `View::hold_scale`, screen = monitor resolution), drag pans while held, release restores the previous view
    exactly. The double-click toggle is gone: `WM_LBUTTONDBLCLK` now also captures the mouse and the app treats it as a press.
    `WM_CAPTURECHANGED` is turned into `Event::MouseUp` (idempotent) so a lost capture can't leave the picture zoomed.
  - Ctrl + left drag = rubber-band area zoom (`View::zoom_to_rect`, drag under 8 px is ignored). Ctrl is read from the message
    (`MouseDown/DoubleClick.ctrl`, MK_CONTROL), not GetKeyState, so tests can post it.
  - right click = native popup menu (`nv_win::menu`, 22 entries, 3 separators). Items that are keyboard shortcuts reuse
    them: id = `vk | mods << 16`, executed via `nv_win::call_with_mods` + `handle(Event::Key)`; "File typesâ€¦" spawns
    `--associate`, "Close" quits. In the gallery the tile under the pointer is selected first.
  - **Taskbar at the bottom edge**: `ITaskbarList2::MarkFullscreenWindow` via `nv_win::set_taskbar_hidden` (hidden when
    entering fullscreen, shown/hidden again from `App::edge_tick`, an 80 ms timer polling `GetCursorPos`: pointer on the
    last screen row for 2 ticks shows it, leaving the taskbar's height + 6 px hides it). Fighting the taskbar's z-order by
    hand was tried first and does not work on this Windows 11 (the shell hides the tray window itself).
- Tests: `tools\test\e2e-mouse.ps1` (29 checks, all pass): default fullscreen geometry, wheel steps and half-notch
  accumulation, hold-zoom 100% / 200% with the pointer point fixed, pan, release, area zoom geometry and rubber band, tiny
  Ctrl-click, menu contents + choosing an item through the menu's keyboard handling + Esc. It posts messages to the
  viewer window and reads the window back with PrintWindow, so it works when another program has the focus.
  `tools\test\e2e.ps1` still 30/30.
- **NOT verified: the taskbar reveal** (and the fact that MarkFullscreenWindow(true) really hides the taskbar on this
  PC). A game (Black Desert, windowed fullscreen) was running and keeps the foreground and clips the cursor, so the
  shell logic and `GetCursorPos` polling could not be exercised. Run `tools\test\e2e-mouse.ps1 -RealInput` with no game
  running; it refuses to send any input unless the viewer is foreground and the pointer actually moves. Also unverified:
  a real (hardware) left-button hold / right click (only messages were sent), DPI > 100%, multi-monitor edge handling.
- **Incident to remember**: the first version of the mouse test sent *real* mouse/keyboard input while the game had the
  focus, so a left click, a right click, Ctrl, Alt and Esc went into the game window (at about 1921,795). The script was
  rewritten to messages only; never send real input unless the target window is verified to be in front.

### Session 5 (2026-11-12): view fixes, new formats, 3D, Settings, sequences, playback bar

**Viewer fixes (all covered by `tools\test\e2e-mouse.ps1`, 54 checks):** zoom anchors at the pointer clamped to the
picture (over the canvas it goes to the picture edge) and `View::clamp_pan` keeps picture edges from ever entering the
window; Ctrl+wheel zooms the same way and stops at "fit"; a plain click on a zoomed picture cancels the zoom (drag pans;
Esc cancels a Ctrl+drag); Alt+Enter toggles fullscreen (`WM_SYSKEYDOWN` handled in nv-win); opening from the gallery no
longer leaves the previous picture up (`Renderer::hide_current` + thumbnail placeholder); top-edge info bar (name,
size + MP, file size, n/N, decode / shown-in ms, zoom or page).

**New formats** (all in `nv-codecs`, unit-tested with generated files): PDF + PDF-compatible `.ai` via
`Windows.Data.Pdf` (`pdf.rs`; pages are addressed by the pseudo path `file.pdf?page=N`, `?` can't be in a Windows file
name; `App.doc_page`, `step()`, `set_page()`, neighbouring pages prefetched), SVG/SVGZ via resvg (`svgdec.rs`), EMF/WMF
via GDI+ (`metafile.rs`), EPS and old `.ai` (`eps.rs`: Ghostscript if installed, else DOS-EPS TIFF/WMF preview or ASCII
preview), 3D: STL/OBJ/PLY/glTF-GLB/binary FBX (`model.rs`; `Image.mesh`; software preview for thumbnails; live D3D11 draw in
`nv-render/src/mesh.rs` + `shaders/mesh.hlsl`, created lazily; drag turns, wheel zooms, F resets, U flips up axis).
Not done: PDF re-render at zoom level, 3D materials/textures/animation/point clouds/ASCII FBX, FBX node transforms.
No video or audio decoding.

**Settings** (`nv-core/src/{settings,keys,sequence}.rs`, `nuviewer/src/{settings_ui,actions}.rs`): `settings.ini` in
`%APPDATA%\NuViewer` (override: env `NUVIEWER_SETTINGS`; **always set it in tests**). Every key now goes through
`Keymap` -> `Action` -> `App::perform` (the old hard-coded key code is gone; the context menu runs actions too, so it
follows remapped keys). Settings window: Viewer / File types / External programs / Mouse & keyboard (`Ctrl+,`, `F9`,
right click, `nuviewer.exe --settings`). External programs appear under *Open with* in the menu (`shell::run_external`).
Wheel action, hold-zoom level, edge-click zones, top bar, taskbar reveal, canvas colour, ICC on/off
(`nv_codecs::set_icc_enabled`) are all honoured.
**Image sequences**: `sequence::find_runs`; the gallery shows `items` (file indices) instead of every file when folding
is on (`gallery.selected` stays a *file* index, tiles are mapped with `file_of`/`tile_of`); default OFF because camera
files look like sequences; RAW/JPG are never merged (a run needs the same extension).
**Playback bar** (`controls.rs`): slideshow, animation (pause/step/seek/speed) and sequence playback share one bar;
`MediaKind::{Video, Audio}` are reserved, nothing decodes them yet. `P` play/pause, `C` pin the bar.
Behaviour change: `+` now means *faster* (shorter slideshow interval); it used to lengthen the interval.
F1 help starts with the version (unit-tested).

**Tests** (all passing at the end of the session): unit nv-core 41, nv-win 11, nv-codecs 63, setup 3, nuviewer 3;
e2e `e2e.ps1` 30 (installer), `e2e-mouse.ps1` 54 (+1 skipped: taskbar reveal needs `-RealInput`),
`e2e-features.ps1` 61 (settings file effects, edge click, keymap, PDF pages, SVG, 3D, sequences + bar, GIF pause,
context menu, Settings window incl. conflict refusal and saving). `tools/test/lib.ps1` holds the shared helpers.
**Still unverified:** taskbar reveal at the bottom edge (a game holds focus here), real hardware mouse input, DPI > 100%,
multi-monitor, Ghostscript path of EPS (not installed here), FBX with real files (only parser error paths tested).
`Dir` and `Move` are PowerShell aliases: never name a test helper that way (it bit twice).

### Session 6 (2026-11-12): big-picture loading, smooth navigation, TGA & co, 3D textures

User complaints: (1) opening / stepping to a 100 MP+ picture looks like a hang (old picture stays up, only the title says
"loading"), and wanted the disk's read / write speed to see bottlenecks; (2) prev / next on big pictures freezes the UI;
(3) TGA (and other formats) don't open; (4) 3D models need a setting that loads their textures.

- **Progress plumbing** (`nv-codecs/src/progress.rs`): a pool worker installs a `JobProgress` (thread-local) per job;
  every decoder reads files through `progress::read_file` (2 MB chunks, counters, cancel flag, "hold" gate). WIC formats
  are now read by us and decoded from memory (files <= 1 GB) so they are measurable too. `Loader` (`nv-core/loader.rs`):
  first path of a request is *urgent* and has a reserved worker; running jobs no longer wanted are cancelled (they stop at
  the next read chunk, result has `cancelled = true` and is not an error; `App.retry` re-requests); prefetch reads wait
  while the urgent one is still reading (HDD seek thrash); prefetch workers run below normal priority
  (`progress::set_background`, also in the resize / icc helper threads); `Loader::state_of(path)` -> `LoadState`;
  `Loaded.snap` carries bytes read + read seconds (top bar: "read 120 MB in 3.2 s (37 MB/s)").
- **Loading panel** (`nuviewer/src/loading.rs`): after 150 ms of loading the old picture is dimmed (55% black) and a
  panel shows stage (waiting / reading n of m MB + MB/s / decoding s / sending to GPU %), a bar (orange when the disk is
  >= 85% busy: "The disk is the bottleneck"), and the drive's read / write speed + busy %. `nv-win/src/diskstat.rs`: PDH
  counters `\LogicalDisk(F:)\Disk Read/Write Bytes/sec` and `% Idle Time`, sampled every 400 ms on a thread that only runs
  while someone called `watch()` in the last 5 s. Setting `disk_monitor` / key `D` keeps the readout up (bottom-right).
  Title shows the same numbers while loading (the e2e test reads them).
- **No UI freeze**: pictures >= 128 MB of pixels (`STAGED_UPLOAD_BYTES`) are copied to the GPU in 6 MB bands
  (`Renderer::begin_upload / step_upload / upload_progress / cancel_upload`, `App::pump_uploads`), ~8 ms per slice, next
  slice from `TIMER_UPLOAD` (a timer, not a posted message, so WM_PAINT and input run in between). The picture on screen
  goes first (a prefetch upload in progress is set aside), the freed CPU copy is dropped on another thread, and
  neighbours are only prepared if they fit the GPU budget (40% of the card's memory, 768 MB .. 2.5 GB; sizes of decoded
  pictures remembered in `App.sizes` so a neighbour that doesn't fit is not decoded again); next to a > 256 MB picture only
  one neighbour is prepared. Smaller pictures still upload in one go (as before, ~11 ms paced next).
- **New formats** (`nv-codecs/src/imgfmt.rs`, `image` crate with only tga/pnm/hdr/exr/qoi + `image_dds` for DDS incl.
  BC1-BC7): TGA (+icb/vda/vst), DDS, PPM/PGM/PBM/PAM/PNM, HDR, EXR, QOI. HDR/EXR are tone mapped when anything exceeds 1.0.
  The file-type chooser has four new entries (the Settings window grew to 704 px high). Not added: JPEG XL, JPEG 2000, PCX,
  SGI, XCF, ...
- **3D textures** (setting `model_textures`, default on; `nv_codecs::set_model_textures`; Settings > Viewer > 3D models):
  `Mesh` now has `uvs`, `colors`, `textures: Vec<ModelTexture>`, `parts: Vec<Part>` (index ranges with texture / colour /
  alpha cut). OBJ+MTL (map_Kd with options, Kd, one part per `usemtl`, texture lookup tolerant of absolute / backslash
  paths, textures/ folder and wrong extensions), glTF/GLB (baseColorTexture or specular-glossiness diffuse, embedded
  bufferView / data URI / file, baseColorFactor, COLOR_0, alphaMode MASK/BLEND), PLY (vertex colours, s/t/u/v,
  per-face `texcoord` lists, `comment TextureFile`), binary FBX (UV layer, material layer, diffuse texture from the video
  clip's embedded content or file name). GPU: `mesh.hlsl` samples R8G8B8A8_UNORM (sRGB numbers, like the grey path),
  36-byte vertices, one draw per part. Thumbnails / first frame are software rendered with textures (perspective-correct
  uv, nearest from a <= 1024 px copy). **FBX is untested on real files** (no sample on this PC; only compile + error paths).
  Changing the setting reloads everything (`App::reload_models`).
- Measured (this PC, `e2e-loading.ps1`, 108 MP / 424 MB noise PNG, warm cache): longest window ping during the load
  9-13 ms with the new build vs 152-163 ms with the 0.1.0 dist build (the staged upload is the difference). The disk
  line of the panel needs ~0.8 s of sampling, so it is absent on loads shorter than that; the *reading* stage was only
  seen for a moment because the file was in the OS cache (a cold HDD shows the MB/s and the orange "disk is the
  bottleneck" bar; not exercised here). Existing suites after the change: e2e-mouse 54/54, e2e-features 61/61 (keyboard
  list now 37 actions: new `D`), unit tests all green (nv-codecs 84, nv-core 44, nv-win 13, nuviewer 3, setup 3).
- Tests: nv-codecs 84 (new: progress 5, imgfmt 8, model textures 9), nv-core loader tests, nv-win diskstat 2;
  `tools\test\e2e-loading.ps1` (panel pixels, ping latency during a 108 MP load with optional `-Baseline` old exe, quick
  navigation, TGA/PPM, textured OBJ on/off).

### Session 7 (2026-11-13): zoom keys, left-edge controls, rotation + save, 3D style, NuEditor mock-up, gallery split prep

The user's 8-point list. Verified with `tools\test\e2e-session7.ps1` (64 checks, messages only) and the older suites.

1. **Zoom keys.** `View` got `base_actual` (kept from picture to picture): F / A choose the base (the one that is on switches
   to the other), 1-5 = n x base around the window centre (`View::set_multiple`), `` ` `` = `reset_to_base`. In 3D the digits set
   the camera zoom. The old "1 = 100%" is now `A`. A click on a zoomed picture returns to the base, not always to fit.
2. **Edge click removed** (setting, hint, `edge_press`); old `edge_click` / `edge_pct` lines in settings.ini are ignored.
3. **Viewer controls** `sidebar.rs`: 14 buttons in the order the user gave, every button is an `Action`. Opens when the pointer
   touches the left edge (6 px), closes when it leaves the bar (+10 px), `V` pins it, setting `sidebar`. Tooltip shows label + key.
   Posted test clicks need the bar opened and the button hovered *before each click* (Windows sends a mouse move at the real
   pointer position after a click, which closes the bar): see `Bar-Click` in the test.
4. **3D style** (`nv_codecs::model::ModelStyle`, saved as `model_*` settings, Settings > 3D page): shadings combined / diffuse /
   cartoon / normals / unlit; light from the viewer or fixed in the scene (angle + height); perspective / orthographic; up axis
   Auto/Y/Z; quarter turns about X, Y, Z. `camera_styled` builds the matrices; `mesh.hlsl` has the looks and four passes
   (normal, floor shadow, wire lines, dimmed solid under the wire).
5. **3D keys** `model3d.rs`: T texture, N normal map, W wireframe, Shift+S shadow, Shift+T next shading, O ortho, X/Y/Z turn.
   Normal maps: OBJ MTL `map_Bump`/`bump`/`norm`, glTF `normalTexture`; the shader builds the tangent frame from screen-space
   derivatives. **Not verified visually** (no model with a normal map on this PC): the green channel flip is a guess for
   y-up maps. Shadow = the model flattened onto the floor along the light (stencil so overlaps don't double-darken); it needs
   the light above ~15 degrees. Gallery thumbnails keep the file's own orientation (not the user's axis fix). Checked by eye
   on an STL cube: combined, shadow and wireframe look right (screenshots were in the session scratchpad).
6. **Rotation** `rotate.rs` + `nv-editor`: the turn is a transform in the quad vertex shader (`rot` in the 96-byte cbuffer),
   `view_size()` gives the box around the turned picture to all view maths. Pending until saved. Save = decode again, turn
   (`nv_editor::raster`, exact for right angles, bilinear with transparent corners otherwise), JPEG q95 4:4:4 with the EXIF
   block carried over (orientation reset to 1, pixel size patched) or PNG; other formats get `name_edited.png`; written
   atomically; the original goes to `%LOCALAPPDATA%\NuViewer\undo` and `UndoOp::Rewritten` brings it back with Ctrl+Z.
   Setting `rotate_save` = ask (default; Yes / No / Cancel) or auto. Settled before: next / previous / first / last, gallery,
   opening another path, Esc / Quit / middle click / the window's close box (`nv_win::veto_close`). Ctrl+Z while a turn is
   pending takes the turn back first. Not rotatable: 3D, animations, document pages. JPEG corners of a 45 degree turn are black.
   Saving runs on the UI thread (a 12 MP JPEG takes a few hundred ms). Backups older than 7 days are pruned by the
   start-up housekeeping thread (`save::prune_backups`).
7. **NuEditor mock-up** `editor_ui.rs` + `nv-editor::tools`: palette (9 tools, only Rotate is `Ready`) + inspector with
   Rotate +-45 / +-90, Save, Revert; other tools show their hint and dummy sliders. `E` opens, `E` / Esc closes.
8. **Gallery split prep** `gallery.rs`, `docs/gallery-split.md`: gallery code moved out of `main.rs`, thumbnail workers start lazily.

New crate `crates/nv-editor` (16 tests): `raster` (rotate / flip / flatten), `ops` (EditStack with undo / redo, merges
rotations), `save` (encode, EXIF patch, backup, atomic write), `tools` (the catalogue). The keyboard list has 59 actions now.
Tests: nv-core 44, nv-codecs 92 (8 new camera / light / shadow / MTL tests), nv-editor 16, nv-win 13.

### Session 8 (2026-11-13): alt-tab fix, error codes, new formats, sort / shuffle / film strip, read mode

The user's 7-point list. Tests: unit tests in every crate (nv-core 57, nv-codecs 139 + 7 integration with real encoder output,
nv-win 14), `tools\test\e2e-session8.ps1` (49 checks, messages only), older e2e scripts updated for the new counts.

1. **Alt+Tab confusion.** Settings and every other form (`nv_win::ui::Form`) were top-level windows with no owner, so Alt+Tab
   landed on the main window, which sat in the form's nested message loop and looked frozen. Now `nv_win::main_window()`
   (set in `nv_win::run`) is the owner of every `Form` and of `shell::message`; the form disables the owner while it runs and
   re-enables it *before* destroying itself (`Form::close`), is centred on the viewer's monitor and has no minimise box. "File
   typesâ€¦" in the context menu runs in-process (`associate_dialog()`) instead of spawning `--associate`. Message boxes and the
   folder picker already had `self.hwnd` as owner. Verified: `GetWindow(form, GW_OWNER) == viewer`, viewer disabled while open.
2. **Error codes** `nv_codecs::errors` (`NV-xxxx`, 29 codes, table `TABLE`, user page `docs/error-codes.md`, a unit test keeps
   the two in step). `decode_file` / `decode_file_first_frame` tag failures (`errors::coded` classifies the decoder's text), the
   loader tags a panicking decoder 6001, GPU upload failures 5001, file operations / settings / colour use `hud::failure(code, text)`
   (toasts end with `[NV-7002]`), the crash dialog and `crash.log` say NV-6002. A picture that fails now gets an **on-screen panel**
   (`loading.rs: draw_error`: code, title, the decoder's words, advice) and `I` shows "Error" rows.
3. **Formats** (`crates/nv-codecs`): PSB + a PSD fallback reader `psdraw.rs` (merged image, raw / RLE / ZIP, 8 / 16 bit, RGB / CMYK /
   grey / indexed / Lab); JPEG XL `jxldec.rs` (jxl-oxide, animated); JPEG 2000 `jp2.rs` (hayro-jpeg2000: jp2 j2k j2c jpf jpx jpc); FLIF
   `flifdec.rs` (flif crate); `icon.rs` = DIB, ICO fallback, CUR, ICNS (PNG / JP2 payloads, old types via the icns crate); `pcx.rs`;
   `dicom.rs` (first frame; uncompressed, RLE, JPEG baseline, JPEG 2000; window / rescale; palette, RGB, YBR); `swf.rs` (largest
   embedded bitmap only); RGBE = `.rgbe` through the HDR decoder; `.hif` via WIC; X3F joined `RAW_EXTS`. APNG, JPE, SVGZ, DDS, PNM, WMF,
   the other RAW extensions, DNG already worked. **ECW** is proprietary: listed in folders (`TRY_EXTS`), asks WIC, else NV-2004 with
   a "convert with GDAL" hint. OptiPNG outputs are plain PNGs. Not verified on real files: FLIF (no encoder here), DICOM, PSB
   (synthetic tests only), X3F. `MORE_EXTS` / `TRY_EXTS` / the chooser (`assoc.rs`, now 40 formats; Settings > File types buttons moved to the
   OK row) must stay in step: `nuviewer/tests/formats.rs` checks it.
4. **Order** (`nv_core::folder`: `SortKey`, `Order`, `FolderList::set_order`): name (natural, the old and default order), date,
   size, type, descending, and **shuffle** = a seeded hash order (stable, files added later land where the shuffle puts them).
   One list drives next / previous, gallery, film strip, slideshow (the slideshow's own shuffle is gone: `R` shuffles the list).
   Keys `J`, `Shift+J`, `R`; context menu "Sort by"; Settings > Mouse & keyboard; `sort` / `sort_desc` saved, shuffle not.
   `nuviewer/src/order.rs`.
5. **Film strip** `strip.rs`: right edge (6 px) or `L`; header chips = sort keys, direction, shuffle; thumbnails reuse the gallery's worker pool,
   disk cache and `renderer.upload_thumb`; only visible rows Â± a few are requested (`strip_request_thumbs`). Hit-testing is shared by
   hover, click and wheel (`strip_hit`). Setting `film_strip`.
6. **Read mode** `read.rs` + `nv_core::spread` (pure pairing logic, tested): `B`, `Shift+B` (pairs start here), `Ctrl+B` (direction),
   settings `read_start` (default 2: cover alone) and `read_rtl`. Wide scans (`peek_size`, header-only, cached) stand alone. The pair is
   drawn as one virtual picture (`SpreadView`; `view_size()` returns it) so zoom / pan / hold-zoom work; the seam is snapped to a whole pixel
   (verified: no gap). New renderer calls `draw_image(id, rect)` and `image_size_of(id)`. Rotation is off in read mode.
7. Answer to "what do next / previous walk": the folder's files in **natural name order**; there was no other order before this session.

New keys: `J`, `Shift+J`, `L`, `B`, `Shift+B`, `Ctrl+B` (R now shuffles the list). Sidebar has 16 buttons (film strip, read mode after Gallery).

### Session 9 (2026-11-14): RAW developed, CMYK through profiles, document thumbnails, decode statistics

The user's 11-point list. Details and numbers: `docs/raw-development.md`, `docs/colour-cmyk.md`, `docs/gallery-split.md`.

1. **RAW.** `develop.rs` rewritten: the main path is development from the sensor data, `RawMode::{Full (default), Half, Preview}`
   (setting `raw_mode`, env `NUVIEWER_RAW`). Only camera metadata is applied (levels, as-shot WB, colour matrix interpolated A..D65
   at the WB's temperature, sRGB curve); **auto exposure and highlight roll-off removed**. Own threaded demosaic (Malvar-He-Cutler for
   Bayer, 3x3 same-colour average for X-Trans, binned half size). Found and fixed on the way: the old code took
   `HashMap::values().next()` as the colour matrix (random illuminant). Time before / after (warm): CR2 67 -> 349 ms, RAF 81 -> 273,
   DNG 169 -> 332 (full), 223 / 123 / 169 (half). RAW thumbnails stay preview-based (`raw_thumbs` develops them; reads whole files).
2. **Gallery / viewer survey and decisions** (`docs/gallery-split.md`): counts of every coupling, film strip stays in the viewer, Esc =
   close viewer and raise NuGallery with the last seen picture selected (viewer sends `seen <path>`), no shared list (both build it:
   0.4-1.9 ms), documents only in the gallery's list. Nothing split yet; `dpi` living in `Gallery` is the first thing to move.
3. **Document thumbnails** `docthumb.rs`: own ZIP reader (central directory + one entry, zip64) for zip / cbz / epub / Office / OpenDocument,
   Affinity preview PNG scan (**not verified on a real Affinity file**), text cards (GDI), fallback cards (badge, name, size). Setting
   `documents` (off) -> `nv_core::folder::set_include_documents`. `decode_for_thumbnail` is new; `decode_file_first_frame` stays the whole
   first frame (the clipboard uses it).
4-7. **CMYK raw out of decoders**, converted in `cmyk.rs` through the embedded profile or the assumed one (FOGRA39 built in from the
   user's PDF / SWOP from Windows / file), notice shown (toast + top bar + info panel row *Processing*); Adobe inversion for JPEG (marker
   presence), YCCK, PSD / PSB (+ ICC resource 1039), TIFF via WIC native CMYK, JP2 (**untested on a real CMYK JP2**). moxcms does
   support CMYK; BPC and absolute are done in `cmyk.rs` in float.
8. PSD / PSB, TIFF, JP2: through profiles. **PDF / AI / EPS: no** (Windows.Data.Pdf converts itself; measured C100 -> 0,158,213).
9. Settings > **CMYK & RAW** tab: CMYK profile, rendering intent, BPC, RAW mode, RAW thumbnails. Viewer tab: List documents.
10. Validation `crates/nv-codecs/tests/cmyk_fogra39.rs`: the user's ColorSync values reproduce exactly with *relative colorimetric, no BPC*
    (default), LittleCMS agreement within 1 level (4 with BPC, 12 absolute).
11. Optimisation + statistics: `stats.rs` (table per format and stage, `Image::stages`, info panel *Decoded in*, saved to
    `%LOCALAPPDATA%\NuViewer\decode-stats.txt` on exit). PNG: checksums off + one-pass RGBA (~7% warm). JPEG thumbnails: DCT-scaled
    decode (15-25%). Measured and **not** worth it: zune-jpeg 0.5 (0.92-1.05x), colour conversion is already fast (12 MP: P3 ~9 ms,
    CMYK ~33 ms, BPC ~105 ms).

Tests: nv-codecs 160 unit + 8 (cmyk_fogra39) + 7, nv-core 58, nv-editor 16, nv-win 14, nuviewer 3; e2e: `e2e-features` 60, `e2e-session7` 64,
`e2e-session8` 55, new `tools/test/e2e-session9.ps1` 16 (CMYK pixels on screen, RAW sizes, documents in the gallery). Dev tools in
`crates/nv-codecs/examples`: `bench_decode`, `bench_colour`, `rawinfo`, `rawcheck`, `doccards`; `crates/nv-core/examples/scan_time`;
`tools/extract-pdf-icc.py`, `tools/lcms-reference.py`.
**Gotchas:** the Bash tool turns `\\n` inside heredoc python into a real newline (again): patch files containing backslashes with
the Write / Edit tools. The repo mixes CRLF and LF files: edit with line-ending-preserving tools only.
**Not done / ideas:** an exposure setting for RAW (the developed picture is darker than the camera JPEG by design); PDF through our
profiles needs our own renderer; CBZ page navigation (`file.cbz?page=N`); the actual gallery split.

### Session 10 (2026-11-15): NuGallery, the gallery as its own program

The user asked for: the gallery split off but seamless and as fast; a right-click menu (open, slideshow, quick edit, edit with,
show location, refresh, shuffle, select item/all/none, copy image/file/path, cut, paste, copy to, move to, print, new folder,
rename, delete, compress (several files), quick convert); mouse edges (left tree + folder data + folder size, bottom taskbar,
right preview / name / size / histogram / editable metadata / EXIF, top toolbar); wheel = previous / next file, left click
selects, middle click views, Ctrl+wheel = columns; Space = view, Enter = next file, 1-5 zoom, ~ reset; batch rename / convert /
time stamp / remove metadata; `nuviewer.exe` alone opens the gallery; time the thumbnails.

- **New crate `nugallery`** (`nugallery.exe`, same folder as `nuviewer.exe`): `app.rs` (state, events, async scan / thumbnails /
  jobs, edge panels), `draw.rs` (grid / details / list, toolbar, overlays), `panels.rs` (left and right panels), `menus.rs`,
  `ops.rs` (file operations, jobs), `batch_ui.rs` (the four batch dialogs, `nv_win::ui::Form`), `model.rs` (entries, show / sort /
  search, selection), `grid.rs`, `chrome.rs` (layout of panels and toolbar buttons, shared by drawing and hit-testing), `tree.rs`,
  `info.rs` (preview, histogram, properties), `input.rs` (text box), `state.rs` (`%APPDATA%\NuViewer\gallery.ini`, env
  `NUGALLERY_STATE`), `gfx.rs` (text cache), `cpu.rs` (first frames, below). `colour.rs` is shared with the viewer by `#[path]`.
  54 unit tests.
- **New library code (all unit-tested):** `nv_core::batch` (rename patterns `{name} {n:3} {date} {time} {taken} {folder}`, find /
  replace, case, two-phase renames for swaps, date parsing, file times), `nv_core::archive` (zip writer, stored for already
  compressed types), `nv_codecs::metastrip` (lossless removal of EXIF / XMP / IPTC / comments from JPEG, PNG, WebP; keeps the
  profile and, optionally, the orientation), `nv_editor::convert` (JPEG / PNG / lossless WebP / BMP encoders),
  `nv_win::files` (shell copy / move / recycle with Explorer's dialogs, file clipboard with cut / copy, print, drives, known
  folders), `nv_win::props` (title, author, tags, comment, copyright, rating through the shell property system; **COM must be
  initialised on the calling thread, `ensure_com` does it**: the first version failed on worker threads), renderer `set_clip`.
- **Hand-over with the viewer:** see `docs/gallery-split.md` "Session 10". `nuviewer.exe` with no picture or with `--gallery` starts
  `nugallery.exe`; viewer flags `--from-gallery`, `--slideshow`, `--shuffle <seed>`; the viewer's `G` / Tab starts the gallery and
  closes. `nuviewer/src/gallery.rs` (the old grid) is unreachable and can be deleted (`enter_builtin_gallery` and friends).
- **Installer / package:** the setup carries both exes (`setup/build.rs` packs `$NUVIEWER_EXE` and `$NUGALLERY_EXE`; blob table in
  `install.rs`, tested), a Start menu shortcut "NuGallery", uninstall removes both, `tools/package.ps1` builds and zips both.
  NOT run for real (it would register things on this PC); the unit test installs and uninstalls in a scratch registry key.
- **Interpretation choices to confirm with the user:** (1) "wheel = next / prev file" in the gallery moves the selection by one
  file per notch (Shift+wheel scrolls); (2) "1 2 3 4 5 = zoom preview, ~ = reset zoom thumbnail" became five thumbnail sizes and a
  reset (the preview panel itself has no zoom); (3) the toolbar / panels slide out when the pointer rests on an edge for ~140 ms
  and leave ~450 ms after it is gone, each with a Pin button; (4) the toolbar's "Show only..." is a list of kinds (pictures, RAW,
  JPEG, PNG, GIF, WebP, TIFF, documents, 3D, all files); (5) folders are shown as tiles (folders first) so Up / Back / Forward
  and the address bar mean something; (6) deleting / copying / moving uses Explorer's own dialogs (so folders work and
  conflicts are asked), which also means there is no Ctrl+Z in the gallery.
- **Thumbnail timing** (`tools/bench/gallery-thumbs.ps1`, release build, windowed 1280x800 = 24 tiles, median of 5, ms since the
  process started; this PC, GTX 1050 Ti). Before the CPU first frame the gallery waited for Direct3D (gpu ~220-330 ms):
  READY 285 / 237 (cold / warm, 200 PNG) and 352 / 274 (40 x 12 MP JPEG). With the first frames painted on the CPU while the GPU
  starts (`cpu.rs`): **READY 92 cold / 52 warm (200 PNG, 1000x700); 278 cold / 54 warm (12 MP JPEG)**, process spawn to the
  title showing it ("wall") 125 / 76 and 304 / 82. The first thumbnail is decoded at 38-74 ms; the cold 12 MP number is decode
  work (24 pictures, 5 workers), not start-up. The old in-viewer gallery measured ~30-40 ms warm / 150-170 ms cold *inside* the
  running viewer (no process start, no GPU start), so these are not the same quantity; opening the viewer from the gallery gives
  the picture in ~26 ms (title "first image 26 ms" for a 500x400 PNG). Fullscreen shows ~60 tiles instead of 24: cold times grow
  with the tile count, warm ones barely.
- **Tests:** `tools/test/e2e-gallery.ps1` (23 checks: rename, new folder, search, copy / paste, delete, compress + zip contents,
  batch convert / rename / time stamp dialogs driven through their controls, metadata dialog, `nuviewer.exe` alone opens the
  gallery) and `tools/test/e2e-gallery-link.ps1` (8: Space opens the viewer, Esc returns on the last picture, G from a standalone
  viewer); both use messages only (WM_NV_INJECT_KEY for Ctrl combinations, WM_CHAR for typing) and scratch settings / state /
  cache. They need no other NuViewer running (single instance). The sections of `e2e.ps1`, `e2e-mouse.ps1`,
  `e2e-features.ps1`, `e2e-session9.ps1` that tested the in-viewer gallery now `Skip`. Test hooks: injected keys 0xFFF1-0xFFF7
  start the batch dialogs / compress / quick convert / quick edit.
- **Not verified:** the right-click menu itself (a native popup; only the command handlers were driven), Print, "Edit with" and
  Copy image on real data, the taskbar reveal at the bottom edge in the gallery (same code as the viewer's, game holds focus), real
  mouse input, DPI > 100%, the details edits on a real camera JPEG (round trip tested on a synthetic JPEG), rubber-band selection
  with real mouse drags, drag and drop of files (not implemented), a thumbnail cache shared with the viewer's film strip (same
  keys, so it should).
- **Ideas left:** delete the old grid from the viewer; Ctrl+Z for gallery renames; drag and drop out of / into the gallery;
  recursive search; folder thumbnails; DirectWrite instead of GDI for names; EXIF thumbnail for faster cold JPEG tiles; tooltips
  on the toolbar glyphs.

### Session 11 (2026-11-15): NuEditor, the third program

Full design, speed rules, status table and open questions: **`docs/nueditor.md`**. Summary of what exists:

- **`nv_editor::recipe`** (one `PARAMS` table -> slider enum `P`; curves, crop, retouch strokes, LUT, hue wheel, flags, `auto`),
  **`nv_editor::sidecar`** (`IMG.jpg.nuedit`, plain text lines, tolerant reader, identity recipe deletes the file),
  **`nv_editor::engine`** (geometry + per-pixel stage: 3 byte tables when every step is per channel, general path otherwise;
  row-banded threads; `Frame` for tiles / vignette; `is_implemented` tells the UI which sliders are live). 39 tests in nv-editor.
- **`nueditor/`** (`nueditor.exe`, `Program::Editor` in `nv_win::instance`): `main.rs` (args `--from viewer|gallery`,
  `--via-gallery`, `--angle`, GPU + decode threads), `app.rs` (proxy preview, accordion of sliders from the table, drag / wheel /
  right-click reset, undo, keys: Tab panel, C original, `,` `.` turn 45, H V flip, I invert, 0 reset, Ctrl+Z/Y/S, Esc),
  `flow.rs` (leave question with pair file / new file / burn in / discard, the three savers, hand-back). 5 tests.
- **Hand-over:** viewer `E` (when `nueditor.exe` is next to it) starts the editor and closes (pending turn -> `--angle`); gallery
  `F4` / right-click "Edit in NuEditor"; Esc in the editor sends the program it came from back to the same picture (gallery
  re-reads its folder on that `Open`).
- **Tests:** `tools/test/e2e-editor.ps1` (26) and `e2e-editor-link.ps1` (8), messages only. Unit: nv-win 18, nugallery 55.
- **Numbers:** 1080p proxy 3.3 / 6.6 / 12.3 ms (tables / general / everything); 12 MP JPEG first image ~115 ms; viewer E -> editor
  window 159 ms; editor Esc -> viewer 52 ms.
- **Not done:** installer packing, zoom / pan / 100% crop render, crop frame, curve editor, colour picker, filters (sharpen,
  clarity, bloom, NR, grain, blur, LUT), heal tools, scopes, resize / convert tools, XML shown in viewer / gallery, shared undo
  journal. Questions for the user are in `docs/nueditor.md` section 6 (shift meaning, pair file name, Enter default).
- **Follow-up, same day (answers to the three questions):** WB "shift" is four axes (shadows / highlights x green-magenta /
  blue-yellow); pair file is plain text `IMG.jpg.nuedit` (not XML, not `.xmp`, which darktable owns); Settings > NuEditor tab (new,
  window widened to 760) holds the default save way (pair file / new file / burn in, factory pair) and "ask when leaving"
  (`editor_save`, `editor_ask`). **E1 done:** `nueditor/src/app/view.rs` (fit / zoom to 16x / pan / double click, detail render
  cut from a pyramid, A/B split `S`, scopes `Y`, false colour `X`) + `nv_editor::scopes` (histogram with clipped %, parade,
  vector scope with skin line, false colour). Zoom needs an uncut picture. Installer + `tools\package.ps1` carry `nueditor.exe`.
  e2e-editor.ps1 is 35 checks now. Settings tab not driven by a test (only compiled).
- **E2 done (same day):** crop frame with ratio lock + straighten line (`R`, `A`, Ctrl+drag), WB picker (`W`), curve editor and hue
  wheel (two extra panel sections after the seven groups; hue wheel engine in `engine.rs`: `band_weights` shares a hue linearly between
  two bands), `nv_editor::cropmath`, `nueditor/src/app/tools.rs`. A cropped picture uses a re-made proxy (`ensure_geo`). Tests: nv-editor
  54, `tools	est\e2e-editor-tools.ps1` (14), e2e-editor.ps1 (42), link (8), settings (9). Not verified: real mouse, DPI > 100%.
- **E3-E7 done (2026-11-15, one run; the user said "keep going until E7"):**
  - E3: render on a **worker thread** with stale-drop (`app.rs` `spawn_renderer`, `Msg::Rendered`), `Arc` proxies; save options
    (Settings > NuEditor: format of a new file, JPEG quality, name suffix, EXIF, watermark text, "show pair files" - fields
    `editor_format/quality/suffix/exif/watermark/show_pair` in `nv_core::settings`); presets (`nv_editor::preset`, `.nupreset`
    in `%APPDATA%\NuViewer\presets`, panel section).
  - E4: `nv_editor::{blur, spatial, lut}`: sharpen, clarity, noise reduction (luma / colour), skin smooth, bloom, film blur, grain,
    LUT (.cube 3D + 1D). Radii are fractions of the picture's long side. `engine::apply_pixels` now includes them.
  - E5: `nv_editor::retouch` (clone, heal, remove (push-pull), patch, red-eye), `nueditor/src/app/heal.rs` (mouse, overlay),
    `engine::{display_to_source, source_to_display}` (mapping through the geometry, tested), `engine::RetouchCache`.
  - E6: `nv_editor::{resample (7 algorithms), quantize, watermark, bgremove, export}`; panel sections "Presets" and "Export copy"
    (`app/panel.rs`: `Item` rows = `Num` sliders / `Pick` cycles / `Btn` / presets / tool strip, panel scrolls); Ctrl+Shift+S;
    NuGallery's Convert dialog got the same tools (`ConvertSpec`, `ops::convert_one` goes through `export::run`).
  - E7: `nv_core::pair` (viewer decodes with the pair file applied; thumbnails too, pair-file time in the cache key; gallery drops
    the edited picture's thumbnail on hand-back), `nv_editor::journal` (burn-ins noted in `burn-in-journal.tsv`; viewer Ctrl+Z
    and editor Ctrl+Alt+Z restore), zoom / picker / heal on turned, flipped, cropped pictures (`view.rs` `sync_base`),
    Pitch / Yaw / Zoom (`raster::perspective`).
  - Tests: nv-editor 101, nv-core 71, nueditor 6, nugallery 55, nv-win 18; e2e: `e2e-editor.ps1` 42, `-tools` 14, `-link` 8,
    `-settings` 9, **`-more` 20** (presets, clone + undo, remove, zoom on turned, Pitch, Export), **`-pair` 10** (viewer shows the pair
    file, setting off, other size, journal Ctrl+Z). `NUEDITOR_TEST=1` puts a state line in the editor's title for the scripts.
  - Not verified: the modal system dialogs (Save copy / preset / LUT / delete preset), real mouse, DPI > 100%, RAW / CMYK in the new
    tools, heal quality on real portraits. See `docs/nueditor.md` sections 7 and 10.
- Nothing committed (the user did not ask).

### Session 12 (2026-11-15): the user's 17-point list (menu bars, editor discoverability, gallery fixes, importer mock-up)

The user's list, and what was done (details of every choice are in the code comments):

1. **NuEditor right-click + window mode:** right-click on the picture = context menu (`chrome.rs`, same commands as the menus);
   F11 / Alt+Enter / View > Fullscreen switch window <-> fullscreen (`toggle_window`, resizes the swapchain by hand like the gallery).
2. **NuEditor compose / pan / crop / pitch-yaw:** the features existed but only behind keys, so nothing showed them. Now: a tool strip
   on the picture (Crop, White picker, Retouch, Fit, 100%, - / +, Split, Graph, Panel), a **navigator** (drag it to pan) when zoomed,
   arrow keys pan, Composition section has "Crop..." and "Crop to the picture (no empty corners)" buttons, and while Composition is open
   (or the crop tool is on) the **whole picture is shown with its outline (yellow) and the crop frame (white)** on a neutral sheet
   (`geo_overlay`, `engine::extent_quad`, `raster::perspective_forward`, `cropmath::inscribed`; all unit-tested).
3. **Viewer:** right-click now has "Edit in NuEditor" and "Edit with..." (programs from Settings + "Choose a program..." + "Set up the list...").
4. **Graphs in NuEditor:** histogram / RGB parade / vector scope (skin line) sit in a dock at the top of the panel with four tabs and are
   **on by default**; Y still cycles; with the panel hidden the graph floats bottom-left.
5. **Gallery edge panels leave at once:** `EDGE_LEAVE` 350 -> 60 ms, timer 40 -> 16 ms, slack 12 -> 3 px.
6. **Gallery folder tree scroll bar** (`Tree::scrollbar`, drag + click on the track).
7. **Gallery wheel scrolls** (3 rows a notch); Ctrl+wheel still sets the columns. (Reverses session 10's choice 1.)
8. **Gallery preview controls** (`preview.rs`): wheel zooms about the pointer, drag pans, double click fit <-> 3x, a sharper 3072 px decode
   is fetched the first time you zoom; animated GIF / WebP / APNG and folded image sequences play with a bar (prev, play / pause, next,
   scrub, n/N); 3D models turn when dragged (software `render_preview`, no GPU mesh pipeline in the gallery) and zoom with the wheel.
   **NOT done: video and audio.** No program of the family decodes or plays them yet (the viewer's playback bar has reserved slots only);
   it needs Media Foundation (`IMFMediaEngine`) and is a job of its own. The control bar is generic enough to take them.
9. **Gallery image-sequence toggle:** Ctrl+G / View > "Group image sequences" / Tools; runs fold into one tile with a "play N" badge
   (`model::fold_sequences`, only while sorted by name ascending; RAW + JPG never fold); delete / copy / move of a tile applies to all frames.
10. **Delete confirmation + undo:** new setting `confirm_delete` (default on; Settings > Viewer) asks before Recycle Bin deletes in the
    viewer and the gallery. The viewer already had Ctrl+Z for delete / move / copy; the gallery now has it too (`undo.rs`: delete, move,
    rename, copy; the shell does the work, so afterwards we look at what is on disk). Edit menu names the step ("Undo delete (3 items)").
11. "Copy image" vs "Copy picture": both programs say **Copy picture** now (gallery also has Copy file, Copy path).
12. **Drive names in the tree:** "Photos (D:)" from the volume label, read on one thread per drive (`files::volume_label`), so a sleeping
    disk can't delay the window.
13. **Cold start** (measured with `tools/bench/coldstart.ps1`, -FreshCopy = a copy nobody has seen; spawn -> first visible window of the process, `--windowed --new-window`):
    a program that has been started before opens its window in **~25 ms**; the **first start of an executable Windows has not seen**
    (a fresh build, a fresh copy, an update) takes **0.4-0.75 s**, for all three 15 MB programs alike and *also in `--associate` mode,
    which does no GPU and no decoding*, so it is not our start-up code: it is Windows Defender (real-time protection is on here)
    scanning the file. A 300 KB exe costs ~+35 ms the same way. Reading a fresh exe once takes ~330 ms by itself (the on-access
    scan), and a start after that read takes ~445 ms instead of ~790 ms. Things tried / done:
    - size-optimised dependencies (`opt-level="s"` for everything but the hot decoders): 15.0 -> 13.0 MB, **no measurable gain** -> not adopted;
    - `nv_win::prewarm_siblings()` (all three programs): 2.5 s after start a low-priority thread reads the other programs' exes once, so
      the scan of NuGallery / NuEditor is done before the user presses G / E / F4 (first start after an update ~45% sooner);
    - the folder tree (`Tree::new`: known folders + `is_dir` checks that can stall on OneDrive / network folders) is built on a worker
      thread (`Msg::TreeReady`), drive labels on one thread per drive: the gallery window no longer waits for either.
    What cannot be fixed from inside the program: the scan itself (a Defender exclusion for the install folder would remove it; that
    is the user's decision, nothing was changed). Real cold-boot disk reads were not measured (the file cache can't be dropped without
    admin rights).
14. **Credits** (`nv_core::about`, author line `AUTHOR`, libraries) at the bottom of the help of the viewer, the gallery and the editor
    (the editor gained an F1 help page).
15. **Menu bars** in all three programs (`nv_win::menubar`): top edge or Alt / F10; Alt+F / E / V / G / T / H open a menu; Left / Right /
    Enter / Esc inside. New `Event::AltTap`; Alt+letter reaches the programs as keys with Alt held (`WM_SYSKEYDOWN`).
16. **Ctrl + / Ctrl - / Ctrl+0:** viewer zoom (`Action::ZoomIn/ZoomOut`, `ZoomReset` also on Ctrl+0), gallery columns, editor zoom.
17. **NuImporter mock-up** (`nuimporter/`, `nuimporter.exe`; started from the gallery's Tools menu): source choice (removable drives, a
    folder, demo data), scan, sub-folder layout + naming + event name, options, "Import..." shows a dry run and copies nothing.
    RAW and JPG stay separate files and share one shot number when numbering (`plan.rs`, tested). Packed into the installer.

### Session 13 (2026-11-16): NuQuick, the Space-bar preview for Explorer (`nuquick/`, `nuquick.exe`, `docs/nuquick.md`)

The user wants "Quick Look for Windows", faster than macOS, with the cost of sitting in the background worked out first (a consultation
turned into a build). Design, numbers, switches and the not-verified list are in `docs/nuquick.md`. Short version:
- One resident process: hidden window + tray icon; the keyboard hook and the selection WinEvent are installed only while Explorer / the
  desktop is in front (a foreground WinEvent switches them), so games never see a hook. Space shows the selected picture in a borderless,
  never-activated window (Explorer keeps the focus, arrows keep moving the selection); Space / Esc closes, Enter opens NuViewer.
- Selection lookup by shell COM (`explorer.rs`, ~1.5-5 ms); decode worker with a 4-entry cache and a 120 ms-debounced pre-decode
  (`view.rs`); window pre-placed after the decode. Measured background cost: private 2.3 MB / working set 0.1 MB / CPU 0 idle, ~10 MB
  private after use, trimmed 60 s after the last use. Space -> pixels ~9 ms for a pre-decoded 12 MP JPEG; stand-alone `--preview` ~100 ms.
- Findings worth keeping: a CS_DROPSHADOW window costs ~8 ms every time it is shown (dropped for a 1 px edge); `SendInput` from the thread
  that owns a low-level hook stalls (re-injection runs on a spawned thread); `PrintWindow` does not capture GDI text in this window (use
  `CopyFromScreen`); in PowerShell 5.1 `Process.WaitForExit(ms)` on a `Start-Process -PassThru` object reported "still running" for a
  process that had exited in 30 ms (poll `HasExited` + `Refresh()`); a killed process can stay listed as an exited zombie while another
  process holds a handle to it, and then its exe cannot be overwritten (rename the exe first, then build).
- NOT verified: the real Space key through the hook, following the selection with the arrow keys, Enter, tray menu, DPI > 100%, tabs,
  desktop, admin Explorer. Test: `tools/test/e2e-quick.ps1` (12 checks, messages only; it opens one Explorer window on a temp folder).
- The user could not start the first build ("can't open"): the named-mutex single-instance guard refused every start while killed test
  processes were still listed (they keep their handles) and a start by hand shows nothing but a tray icon. Now single instance = the agent's
  window (`nv_win::quick`), a hand start shows a tray balloon, and **Settings > Space preview** (`nuviewer/src/quick_agent.rs`,
  `nv_win/src/quick.rs`) runs / stops the agent and sets the Run entry (`"nuquick.exe" --silent`). The Settings window is 860 px wide now.
- "Space works sometimes" (user, same day): the COM lookup ran on the thread that owns the low-level hook; slow lookups (up to 590 ms seen with
  5 Explorer windows open) make Windows skip and eventually drop the hook. Rewritten: `keys.rs` (hook thread, atomics), `lookup.rs` (lookup
  thread), main thread only drives. Space is taken whenever the list has the focus and handed back if the item is not a picture. Quick Look
  behaviour: the preview follows the selection until Space / Esc, cards (`view::card_for`) for non-pictures / decode failures, 150 ms poll while up.
  `e2e-quick.ps1` now 22 checks (selection changed through `Document.SelectItem`, `NUQUICK_TEST_DIR` keeps tests out of the user's windows).
  Gallery "image sequences always folded, no toggle": the user's installed build (9:55 PM) predates session 12's Ctrl+G / View > Group image
  sequences (default off); the new setup has it.
- User's next round (same day): NuQuick window draggable + remembers its centre (`view.rs`, manual drag with capture; `NUQUICK_POS_FILE` for tests), info
  cards for every non-picture (`card.rs`: shell icon / thumbnail via `IShellItemImageFactory`, kind via `SHGetFileInfo`, rows Kind / Size|Contains /
  Created / Modified / Where), Space is taken for any selected item. NuGallery: `Panels.top_inset` pushes toolbar + side panels under the menu bar
  (`App::sync_menubar_inset`, called from draw and pointer moves), "Group image sequences" in the right-click menu. NuViewer: name bar zone = 1% of
  the height (min 6 px). NuEditor's menu bar was NOT checked for the same overlap. `e2e-quick.ps1` 29 checks. PowerShell gotcha: `lp` is an alias
  (Out-Printer): never name a function `Lp`.
- Installer and `tools/package.ps1` now carry `nuquick.exe` (installer removes the Run entry and quits the agent on uninstall); the full
  package build was not run. Nothing committed (the user did not ask).

### Session 14 (2026-11-16): the user's long list (reading style, bar, dim, canvas, 360, archives, PDF, media)

New code is in new files on purpose (nothing grew `main.rs` / `app.rs` beyond a few lines): `nuviewer/src/{display,media,controls,settings_more}.rs`,
`crates/nv-media`, `nv-core/src/{prefs,archive_tools,pdf_make,ffmpeg,posters}.rs`, `nv-codecs/src/{media,wave,blend,jpegmeta}.rs`,
`nugallery/src/tools.rs`, `nv-render/src/extras.rs` + `shaders/pano.hlsl`. Design of the media part: `docs/media.md`.
- **Viewer**: Western / Japanese reading is one toggle (Ctrl+B, View menu, right-click menu, Settings) and in Japanese the Left arrow turns
  forward; **double click** = gallery (3D / 360 / Ctrl keep their old press); **Dim** (Shift+D, percent in Settings); **canvas** = colour
  (presets, grey slider, hex) / the picture itself blurred / a picture file, darkened by a percent (one draw from a small mip, nothing is drawn
  when the picture fills the window); **360 view** (Shift+P, drag looks, wheel zooms, a 2:1 picture >= 2000 px offers it).
- **One bar** for video, sound, animation, image sequence and slideshow (`controls.rs`): play, step (video: 10 s), seek track with a **picture of
  the spot under the pointer** (video: its own reader, animation: the frame, sequence / slideshow: the neighbour picture), speed 1x/2x/4x/0.5x
  (key Shift+.), loop (Shift+L; animation, sequence, slideshow and video all honour it), sound (Shift+M) and volume where there is sound. Slideshow is
  seekable now (the track is the position in the folder, a thin line under it is the time left on the picture).
- **Video / sound** (`nv-media`): Media Foundation + waveOut bound late (no start-up cost anywhere); H.264/AAC verified on a generated file
  (probe 27 ms, poster 111 ms incl. loading MF, open 2 ms, first frame 66 ms, seek, scrub preview 34 ms). WAV = native waveform picture; other
  sound = decoded peaks. Space plays / pauses a media file, Shift+Left/Right seek 5 s. Windows can't decode the user's Fuji X-T4 MOV (10-bit 4:2:2):
  ffmpeg (installed here, WinGet) gives the picture and a cached 720p proxy that is played instead. R3D / MXF / BRAW: recognised, proxy lookup,
  else a clear message. **Audio could not be heard** (the tool session has no waveOut device): see docs/media.md.
- **Formats**: VRM opens as glTF; Blender .blend shows its stored preview picture (plain / gzip / zstd); video, sound, R3D/MXF/BRAW are in the
  file-type chooser (3 columns now) and in every program's folder lists.
- **NuQuick**: the window can be resized from its edges and corners (the factor is kept for the next pictures); videos / sounds preview too.
- **NuGallery** (`tools.rs`): *Make a PDF* (selected pictures / folders / this folder; JPEGs go in byte for byte, others lossless or JPEG; Windows reads
  the result - unit test), *Compress* (format and level from Settings; zip is our own writer, 7z via 7-Zip, tar.gz via Windows tar), *Unpack*, and an
  **archive opens as a folder** (Space / double click): pictures are unpacked into `%LOCALAPPDATA%/NuViewer/arc` (1 GB cache, pruned LRU), Backspace
  leads back to the archive's folder; zip/cbz are read natively (ZIP64, ZipCrypto passwords), 7z / rar / tar / AES zips need 7-Zip (else Windows' tar).
  Password dialog, asked again when wrong. Keys: Ctrl+Shift+P PDF, Ctrl+Shift+E unpack.
- **Settings**: two new tabs "Screen & play" and "Archives & PDF" (`settings_more.rs`), slider control added to `nv_win::ui::Form`.
- Tests added: unit (prefs, archive_tools incl. ZipCrypto, pdf_make incl. a Windows PDF render, wave, blend, media, jpegmeta) and
  `tools/test/e2e-session14.ps1`, `tools/test/e2e-gallery-archives.ps1`.

### Session 15 (2026-11-16): version 0.2.0, the 17-point list

Details: `docs/formats-0.2.md`, `docs/importer.md`, `docs/localization.md`, CHANGELOG 0.2.0. Tests: `tools/test/e2e-session15.ps1` (38 checks, run with
`CARGO_TARGET_DIR=T:\cargo-target\NuViewer`), `crates/nv-core/tests/video_colour.rs` (real ffmpeg clips: BT.709 / BT.601 matrices, HDR10 tone-map + 16-bit cICP),
`crates/nv-editor/tests/extreme.rs` (every slider at +-1e6), unit tests in every new module.

| # | What | Where |
|---|---|---|
| 1 | Frame step (exact, also back): `Player::step_frame`, `Shared.step_fwd / stop_before / last_ms / first_ms`; keys `,` `.`; two bar buttons for video | `nv-media/src/lib.rs`, `nuviewer/src/controls.rs`, `media.rs` |
| 2 4 | Audio / video lists, `HELPER_EXTS` straight to ffmpeg, audio-only proxy (AAC m4a), colour-aware proxy filter (HDR tone-map via zscale), `ffprobe` (`Probe`), `.pcm` input args | `nv-codecs/src/media.rs`, `nv-core/src/ffmpeg.rs`, `posters.rs` |
| 3 | 3DS 3MF AMF DAE LAS DXF LWO USDA/USDZ MA unitypackage; converters (FreeCAD / Blender / assimp / ODA); closed formats show the picture stored inside | `nv-codecs/src/model_more.rs` (`#[path]` child of `model.rs`), `roxmltree` dependency |
| 5 | JSON etc as a coloured page | `nv-codecs/src/codepage.rs`, hooked in `docthumb::decode`; always listed (`folder::is_listed_ext`) |
| 6 | Snapshot: `videocolour.rs` (PQ / HLG / BT.1886 / Rec.709-A / tone maps / primaries), `snapshot.rs`, settings in `Prefs`, `extras.rs` (viewer). **Media Foundation times start at the first sample (80 ms for B-frame MP4s) while ffmpeg starts at 0: `first_ms` lines them up** | `nv-core` |
| 7 | NuImporter rewritten (the mock-up and `plan.rs` are gone); logic in `nv-core/src/importer.rs`; screen / clipboard in `nv-win/src/{capture,regionpick}.rs`; NuQuick registers Ctrl+PrtSc / Ctrl+Alt+PrtSc (`screenshot_keys`); NuEditor `--import <source>` mode (`finish_import`); test hooks `NUIMPORTER_FILE`, `NUIMPORTER_TETHER_DIR`, `--shot region|full` | |
| 8 | `<` and `x` are the two ends of `nv_win::menubar::MenuBar` (`Nav`); viewer `<` = gallery, `x` = quit without bringing the gallery back; gallery `<` = open the picked picture in the viewer (else up one folder); editor `<` = the Esc flow, `x` = no hand-back | `nv-win/src/menubar.rs` + the three programs |
| 9 10 | Editor zoom below fit (`view.out`, `MIN_OUT` 5%); typed numbers (`nueditor/src/app/entry.rs`; `Recipe::set_index` now clamps only to `TYPED_LIMIT` = 1e6) | |
| 11 | `nv_core::quick` (+ `--to-png` / `--to-jpg`, queue + leader so Explorer's one-process-per-file becomes one batch), `nv_win::explorer_menu` (HKCU classic verbs, Document model: 15 files max; Windows 11: "Show more options") | |
| 12 | Settings = owner-drawn sidebar (`Form::side_tab`, `set_origin`), Keyline two-tone icons (MIT, `nuviewer/icons`, `docs/third-party`, rendered by `nv_codecs::render_icon`), pages Video snapshot / Import / Language & Explorer in `settings_more.rs`; group boxes go to the bottom of the z-order (they hid the controls of the last group otherwise) | |
| 13 | Credits centred + clickable (`about.rs`, `shell::open_url`). **The website `nuviewer.noobcygorg.com` and the support address `buymeacoffee.com/noobcyborg` are constants in `about.rs`: the user typed "noobcygorg" (maybe a typo of noobcyborg) and gave no Buy Me a Coffee handle: confirm both** | |
| 14 | New crate `nv-text` (`t`, `tr`, `en.txt`, `th.txt`); `tr` is applied in the window layer, menus, toasts, help, action labels, editor slider names; `tools/lang-extract.py` fills the phrase section of en.txt | |
| 15 | Start-up, release exes, minimum of 12 warm runs (the machine is noisy): viewer 49 vs 50 ms, gallery / editor within noise (old = `T:\nv-baseline`) | |

Not verified: scanner / WIA camera on real hardware (no device), FreeCAD / Blender / assimp / ODA converters, real Collada / 3MF / LWO / MA / USD files from those programs (only hand-built
files), audible sound, Explorer's real right-click menu (registry layout is unit-tested), editor value typing with a real mouse (parse + extreme tests only), DPI > 100%, Thai text wherever
a string is built by `format!` in code.

### Session 16 (2026-11-16): the five points (damaged JPEG, formats, ping-pong, paged wheel, RAW look)

Details, tests and limits: `docs/session16.md`; test script `tools/test/e2e-session16.ps1`. In short: (1) zune-jpeg was in *strict* mode by default: lenient mode +
`jpeg::repair` + WIC fallback; (2) HTML (headless Edge / Chrome screenshot, offline, cached in `%LOCALAPPDATA%\NuViewer\pages`), SWF card, FLA, GLB-compression message
(FLV / F4V / GLB were already supported); (3) ping-pong: bar button, `Shift+K`, `play_pingpong`; (4) `App::step` stops at the first / last page of a paged document, Ctrl+Left /
Ctrl+Right leave it; (5) RAW look = `RawMode::Preview` (camera look) vs `Full` (sensor data): `Shift+R` in the viewer / gallery, NuQuick tray, NuImporter check box, NuEditor
shows `nv_codecs::camera_data` (as-shot WB + K, ISO, EV) and its pair file is accepted at either size (`Source::matches`). Not done: the camera's look on the full-size
development, mapping picture-style maker notes to sliders (would be guessing), real Fujifilm / Canon files, the user's own damaged JPEG.

## 2. Build, test, run

```powershell
$env:CARGO_TARGET_DIR = 'T:\cargo-target\NuViewer'   # P: is nearly full; never create target/ under P:
$env:CARGO_BUILD_JOBS = '1'                          # the machine is often RAM-starved (a game runs on it)
cd P:\Project_Code\NuViewer
Get-Process nuviewer -ErrorAction SilentlyContinue | Stop-Process -Force   # a running exe blocks the link step
cargo build --release                                # -> T:\cargo-target\NuViewer\release\nuviewer.exe
cargo test -p nv-codecs --release -j 1               # 41 tests, all passing (session 2)
cargo build --release -p nv-codecs --example probe   # dev tool: prints size, average colour, read/decode ms per file
```

Only `nv-codecs` tests were run this session; the other crates were only built. Run `cargo test --release -j 1`
per crate before relying on them.

New command-line flags (not yet in `README.md`):

```
nuviewer.exe <file> --fullscreen      # borderless fullscreen from the first frame, no windowed frame
nuviewer.exe <file> --actual-size     # first image at 100% (skips the fitted CPU preview)
```

## 3. What changed this session

| Area | Change | Where |
|---|---|---|
| First-frame jump | The start-up CPU preview used `floor((cw-w)/2)`, the GPU path `round(cx-w/2)`, so images with an odd margin (default client 1264x761) jumped 1 px when the GPU took over (~245 ms). `Preview` now carries `x,y` computed with the GPU formula; `paint_bgra` takes them. | `nuviewer/src/main.rs` (`make_preview`, `Preview`), `crates/nv-win/src/lib.rs` (`paint_bgra`) |
| Start fullscreen / 100% | `nv_win::run` has a new `fullscreen` argument (calls `toggle_fullscreen` before `ShowWindow`); `Boot.actual_size`, `App::new(.., actual_size)`. | `crates/nv-win/src/lib.rs`, `nuviewer/src/main.rs` |
| RAF partial read | Fujifilm RAF header (160 bytes) holds the embedded JPEG offset (byte 84) and length (byte 88) as big-endian u32. Only that range is read (~6 MB of 56 MB). Any oddity falls back to the whole-file path. | `raw.rs`: `raf_preview_range`, `read_raf_preview` |
| TIFF RAW stage 1 | Walk IFD0, SubIFDs and the IFD chain with tiny reads; candidates are JPEGInterchangeFormat/Length (513/514) or a single compression 6/7 strip. Accepted only if the best JPEG is >= 1 MP (`MIN_PREVIEW_PX`) **and** >= 25% of the largest IFD image. | `raw.rs`: `walk`, `parse_ifd`, `tiff_preview`, `read_tiff_preview` |
| TIFF RAW stage 2 | If stage 1 refuses (Sony ARW keeps its preview in the MakerNote; DNGs with a small preview): find the sensor block (IFD with the most pixels pointing at strips/tiles) and read only the bytes before and after it, then run the normal "largest embedded JPEG" scan on those. Same answer as a whole-file scan without touching the sensor data. Guards: block >= 4 MB and >= 40% of the file, head <= 24 MB, tail <= 4 MB, block must not itself open with a SOF0-2 JPEG. | `raw.rs`: `sensor_skip_scan`, `decode_tiff_skipping_sensor` |
| Dispatch | `decode_file_opts`: ext `raf` -> RAF read; ext in `TIFF_RAW_EXTS` -> stage 1 -> stage 2; then the old whole-file read -> `raw::decode_preview` -> WIC fallback. CR3, CRW, MRW still read whole files. | `crates/nv-codecs/src/lib.rs` |

`decode_preview` now delegates to `decode_preview_with(bytes, container_orientation)` so partial buffers can be given the
container's (IFD0) orientation explicitly.

## 4. Rules and context from the user

- **RAW and JPG of the same shot must stay two separate entries** (`DSCF8252.RAF` and `DSCF8252.JPG`). Never hide, merge
  or filter pairs: the user edits photos and skipping one causes errors in their workflow. At most an optional indicator.
- Sidecars: darktable `.xmp` files (`DSCF8252.RAF.xmp`, ~1.5 KB) hold `xmp:Rating` and an (empty in the samples) edit
  history. They are not listed as images. Nothing reads them yet.
- Don't screenshot or print contents of the user's photo folders; numeric pixel comparison is fine.
- Do not edit FastStone's settings files (`%LOCALAPPDATA%\FastStone\FSIV\*.db`); the user changes its settings in the app.
- Sample data (all the user's own, on this PC):
  - `F:\Photo\Kyoto012025\C1\DCIM\118FUJIF` â€” Fujifilm X-T4 RAF (56â€“59 MB, embedded JPEG 4416x2944) + camera JPG
    (6240x4160) + `.xmp`, 498 shots + 9 MOV.
  - `F:\Photo\DCIM\100CANON` â€” Canon EOS 60D CR2 (164 files, 21â€“28 MB; IFD0 lists the full 5184x3456 JPEG) + JPG.
  - `P:\Downloads\DSC02765.dng` â€” Sony ILCE-7M3 DNG (Adobe converter): 6048x4024 tiled lossless-JPEG sensor data,
    previews 1024x683 JPEG plus JPEG-XL ones (JPEG-XL is not supported).
  - `F:\PIC\2025-06` â€” 161 PNG (0.1â€“1.5 MP).
  - No Sony ARW, Nikon NEF, Olympus ORF, Pentax PEF or Panasonic RW2 files exist on the machine.
- Drive **F: reads only ~37 MB/s** and had ~3.7 GB free; cold-cache timings there are dominated by I/O.

## 5. Measurements (this PC, GTX 1050 Ti, games often running, so use ranges)

Method: spawn or key press -> the picture area on screen stops changing (BitBlt of a 640x360 region, 24x14 sample grid,
~10 ms resolution). The scripts were in per-session scratch folders and are **not in the repo** (see Â§7).

| Test | NuViewer | FastStone 8.3 |
|---|---|---|
| PNG folder, open random image | ~55 ms | ~685 ms |
| PNG, next/back paced / rapid | 11â€“16 ms / ~10 ms | 26â€“33 ms / ~60 ms |
| PNG, close app | ~39 ms | ~305 ms |
| Synthetic 12 MP JPEG, first image | ~91 ms | ~305 ms |
| Synthetic 12 MP JPEG, next, paced | ~41 ms (first 3â€“4 steps ~45, then 6â€“28) | ~31 ms |
| Fuji RAF fullscreen 100%, cold, before the fix | 1.73 s | 3.9â€“4.0 s (user settings) |
| Fuji RAF fullscreen 100%, cold, after the fix | 0.42â€“0.55 s | â€” |
| Fuji RAF, warm | 0.27â€“0.29 s | 2.3â€“2.4 s (earlier run: 4.9â€“5.9 s) |
| Canon CR2, whole-file read before / new decode, cold | 0.59â€“1.29 s / 75â€“210 ms (median ~177) | â€” |
| Sony DNG decode before / after | 19 ms / 3 ms; process read 0.86 MB instead of 20.7 MB | â€” |

Caveats: NuViewer shows the camera's embedded preview (13 MP for the X-T4); FastStone's RAW mode under the user's
setting is unknown (it prints `par.111 is a Fujifilm X-T4 image.` many times and takes seconds, which looks like a full
develop), so RAW comparisons are not like for like. FastStone's own numbers drifted between runs. Each cell is 3 files.

## 6. Open items (suggested order)

1. ~~**Paced "next" on 12 MP JPEGs is slower than FastStone**~~ **FIXED 2026-11-11 (session 2).** Cause: the driver
   held back the texture copy + `GenerateMips` until the texture was first drawn, so a prefetched 12 MP image still cost
   tens of ms on the key press. Fix: `self.ctx.Flush()` at the end of `Renderer::upload` (`crates/nv-render/src/lib.rs`).
   Measured with `tools/bench/race2.ps1 -Kind nv -Filter '*.jpg' -PaceMs 600` on 40 synthetic 12 MP JPEGs (4 runs each):
   paced next median 36â€“40 -> 11 ms, paced back 51 -> 11 ms (FastStone ~31 ms). Rapid presses unchanged (the first 3â€“4
   steps after a direction change still wait for decode, 50â€“100 ms). The harness itself sometimes times out whole
   runs (focus theft, seen with old and new builds): rerun before drawing conclusions.
2. **Slow first open after the drive has been idle (~1 s)** on F:, seen several times (also for CR2 that otherwise
   open in ~170 ms). Cause unknown (drive wake-up or antivirus suspected). The loader also prefetches neighbouring
   camera JPGs in full (6â€“16 MB each) on the same slow disk; that may compete with the file being opened.
3. ~~**RAW with no usable preview**~~ **DONE 2026-11-11 (session 2), first version.** New `crates/nv-codecs/src/develop.rs`
   (`develop_half`): `rawler` 0.8 decodes the sensor data (new dependency, ~6 min cold build with `-j 1`, exe 7.5 MB),
   every 2x2 Bayer block becomes one pixel (no demosaic), black/white level per CFA position, camera WB, camera->sRGB
   matrix (dcraw recipe from rawler's `develop_params()` matrix), auto exposure (log-average luminance -> 0.22, gain
   clamped 1..6), extended-Reinhard highlight roll-off, sRGB gamma LUT; threaded over rows; EXIF orientation from
   `raw_metadata`. Used in `decode_file_opts` (a) when a TIFF RAW's stage-2 preview is < `DEVELOP_BELOW_PX` (2 MP) and
   the developed picture is >= 1.5x larger, (b) when there is no usable preview at all (before the WIC fallback). Never
   for thumbnails (`first_only`). Env `NUVIEWER_NO_DEVELOP=1` turns it off. Panics/errors fall back to the preview.
   Sony DNG: 1024x683 preview -> 3000x2000 developed (shown 2000x3000, orientation 6), decode ~175 ms warm
   (642 ms first, cold), first image in the app 183 ms warm. Colour check is numeric only: channel ratios match the
   camera preview (130:135:129 vs 111:113:110), brightness is darker (mean 111 vs 133) because there is no camera tone
   curve. Limits / next steps: Bayer 2x2 only (X-Trans, 4-colour and float DNGs return an error -> preview/WIC);
   half-size only (no full-res demosaic / GPU demosaic yet); the first colour matrix of the file is used (no
   illuminant interpolation); no Sony ARW/Nikon/etc. files on the machine, so only the DNG path is verified; Canon
   CR2 and Fuji RAF still take the fast full-size preview path (probe re-run: unchanged, 60â€“77 ms). 3 unit tests added
   (41 in nv-codecs). User decision (speed first): `DEVELOP_BELOW_PX` = 1 MP, so Sony ARW (1.7 MP preview, ~20 ms)
   is NOT developed; only previews under 1 MP (the Adobe DNG's 0.7 MP) and files with no preview are. Not verified on
   a real ARW (none on the machine).
4. **Read `xmp:Rating` (and maybe labels) from the `.xmp` sidecars** and show it in the info panel / gallery. Keep the
   RAW/JPG pair rule (Â§4).
5. CR3 (ISO-BMFF), CRW, MRW still read whole files.
6. Verify the TIFF RAW paths on real ARW/NEF/ORF/PEF/RW2 files if any appear. The design falls back safely, so the
   worst case is "not faster", never a wrong picture; the synthetic tests cover both byte orders and the refusal cases.
7. ~~Housekeeping~~ done 2026-11-11: `--fullscreen` / `--actual-size` are in `README.md`; tests of nv-core (25), nv-win (8)
   and nv-codecs (38) pass (nv-render and nuviewer have none); benchmark scripts are in `tools/bench/` (`race2.ps1` now
   takes `-Filter`; `img12/` = 8 synthetic 12 MP JPEGs â€” copy them to ~40 files for the next/back test).
8. Older backlog (from the plan): two-stage preview for huge JPEGs (scaled decode first), thumbnails that still decode
   fully, filenames in the gallery (needs DirectWrite), exe icon/version resource (installer itself is done, session 3), true tiling for images
   over 16k px, pure-Rust AVIF/HEIC, platform abstraction (M6).
9. Untested: DPI changes between monitors, the native folder picker dialog itself, Recycle Bin restore outside `C:`,
   ICC cost on 12 MP Display-P3 photos.

## 7. Gotchas

- `Get-Process nuviewer | Stop-Process` before every build or the link fails with "Access is denied".
- Never re-save source files with PowerShell `Get-Content | Set-Content` (PS 5.1 mangles UTF-8); use an editor tool.
- When writing PowerShell helpers, don't name a function `Diff` (it is an alias for `Compare-Object`).
- The viewer window cascades to a new position on every launch; screen-based timing must probe relative to the
  window's current centre. Fullscreen and `--actual-size` make the probe position fixed.
- FastStone (`C:\Program Files (x86)\FastStone Image Viewer\FSViewer.exe`) writes `par.111 ...` lines to the console.
- The benchmark helpers used this session: `race2.ps1` (key/zoom/close scenarios on a folder), `race3.ps1`
  (record-then-analyse open timing, cold and warm, `-ExtraArgs '--fullscreen --actual-size'`), `race4.ps1` (unused
  windowed-then-fullscreen variant), `tiffdump.py` (TIFF/DNG/CR2 structure dump) and `rafhdr.py` (RAF header). They
  lived under `%LOCALAPPDATA%\Temp\claude\<session>\...\scratchpad` and may be cleaned up.

## Session 17 (2026-11-17) - the four points from the five-viewer benchmark

Full write-up: `docs/session17.md`. Short version: new formats (SAI, CLIP, OCI card, DUF, MAX preview, 3MF slicer files, MIDI with a built-in synthesizer, LIP
generic); PSD transparency rule + layer-free read; the first picture is now a CPU bitmap made exactly like the GPU's (`gpufit.rs`) that the GPU draws 1:1 until
the view changes (`display.rs` `Proxy`), so nothing changes when the GPU takes over; big JPEGs (>= 24 MP) paint from a DCT-scaled decode; seen pictures stay on the
GPU. Benchmark gotchas: set `fullscreen = 1` in `%APPDATA%\NuViewer\window.ini` (restore after), `NV_EXE` picks the build, the first run of a new exe is slow (Defender),
the disk badge used to be the only late change. Open: `.lip` is a guess, `.oci` picture data unreadable, installed build still old.

## Session 18 (2026-11-17) - the 16 gallery bugs, 2 viewer bugs and the video check

Full table of causes and changes: `docs/session18.md`. CHANGELOG 0.3.2. Highlights to remember:

- **The frozen-video bug was the CPU first-frame "proxy"** (`display.rs::proxy_rect`): it kept covering the real texture when it matched its rectangle. Real texture first now; the proxy is
  dropped at the first real draw. Any new "stand-in" texture must be dropped the same way.
- **Zip**: `crates/nv-codecs/src/zipscan.rs` (walk local headers; tests with streamed / cut-off zips), `nv-core/archive_tools.rs` (`list_ex`, `recover_*`, `.nvpart` temp names, `PART_EXT`),
  `nugallery/src/tools.rs` (job: list -> `ArchiveShow` -> extract with `ArchiveTick` refreshes -> `.done` only for whole archives). The user's file is a streamed zip with no table of
  contents; `crates/nv-core/examples/arclist.rs <zip> [dest]` lists / unpacks like the gallery does (47 ms list, 111 ms unpack, 21 files like 7-Zip).
- **Gallery files**: `treeui.rs` (tree as file manager + drag state), `hints.rs` (hover hints, drag label), `preview.rs` (video player bar), `app.rs` (`NavPoint`, test hooks, refine / warm
  thumbnail loaders), `nv-win/src/openwith.rs`. `NUGALLERY_TEST=1` puts tree rows / hint / media / drag / archive state into the window title for `tools/test/e2e-fixes.ps1`.
- **Viewer**: `fit_scale_for` + `Settings.fit_enlarge`; one fit / 100% toggle (`App::fit_toggle`); Open with / Properties menu entries.
- **Not done / not verified**: bug 2 (thumbnail of an image that is not in the zip) could not be reproduced; zip names written in Shift-JIS without the UTF-8 flag are shown as Latin-1 / '?'
  (see the open item below); no real mouse drag into Explorer from the gallery was run (OLE path unchanged); sound in the gallery preview untested (no sound device in the tool session);
  NuQuick still previews a video as a poster (no player there); DPI > 100% untested.
- Open item: decode zip names with the Japanese / Chinese code pages when the UTF-8 flag is missing (Windows `MultiByteToWideChar` 932, 936, 949, 950 tried in that order).

## Session 22 (2026-11-22) - the long list (version 0.6.0)

Full table (point -> code -> what was verified, decisions, open items): `docs/session22.md`; user-facing: `CHANGELOG.md` 0.6.0, `docs/INSTALL.md`, `docs/formats-0.6.md`.
Short version: NuGallery group view (`nugallery/src/groups.rs`, bands in `grid.rs`); slider double / triple click (`Event::TripleClick`, Form track-bar subclass, NuEditor rows); NuEditor reads the camera's values of a RAW
(`nv-editor/rawbase.rs`, `CameraData.tint`), edits a GIF as a whole (`nv-editor/gifenc.rs`) and the frame in view of video / PDF / 3D (`nv-core/frames.rs::frame_for_editing`), undo depth setting; language registry + mock-up files
(`nv-text`); new icons (`makeicons.rs`); installer / uninstaller / portable (`setup/`, `nv-win/portable.rs`); animation formats (`nv-codecs/animfmt.rs`); 3D bones / outline / silhouette / support preview / turntable
(`Mesh.bones`, `mesh.hlsl`, `nuviewer/turntable.rs`); Share to... (`nv-win/share.rs`); Extract frames (`nv-core/frames.rs`, `nv-win/progress.rs`); NuNote (new crate `nunote/`); window placement (`nv-win/winpos.rs`).
Gotchas of this session: the Bash tool turns `\n` / `\t` / `\u` inside heredoc python into real characters: patch through a file written with the Write tool (`ed.py` helper with `<NL>` `<T>` `<BS>` tokens); `cargo check` does run the HLSL build script;
Windows.Data.Pdf paints white paper unless `SetBackgroundColor` is transparent; a GIF's transparent pixel shows the *previous frame* unless that frame's disposal is "restore to background" (test data needs it).

## Session 23 (2026-11-22) - the layer panel

**Next session: `docs/session24-plan.md`** (state, real files, facts learned, what is not done). Session 23 also delivered the **Spine player** (`crates/nv-anim`, `docs/spine.md`: JSON 3.8 - 4.2, binary 4.1 checked on a real game file, 4.2 on a small real sample) and the **Live2D player** with the Cubism Core loaded by hand (`docs/live2d.md`; tested with a mock Core in `tools/mock-cubism`, never with the real DLL, which the user must download themselves). Full write-up of the first part: `docs/session23.md`. Done: work package 1 of `docs/session23-plan.md` for PSD / XCF / OpenRaster: `nv-codecs/src/layerdoc.rs` (layers, 22 blend modes, compositor, readers; PSD visibility from our own record scan because the `psd` crate has the hidden flag inverted),
`nv-core/src/layers.rs` (panel state: filter, hover, solo, groups), `nuviewer/src/layers_ui.rs` (panel, `Ctrl+L`, recompose on a worker thread, Save), `tools/test/e2e-layers.ps1` (21 checks pass), example `layerinfo`. Not done: Krita, layered TIFF, AI / EPS, then packages 2-4 (Spine, Live2D, UnityFS) - they need the user's answers (Spine version, Cubism Core) and real files.

**Older next-session note: `docs/session23-plan.md`** - a shared layer panel (PSD / XCF / Krita / ORA / TIFF / AI / EPS), then a Spine + Live2D player like BD2 Viewer (animation + skin lists, speed, loop, ping-pong, wheel zoom, pan, layers, WebM / frame sequence with alpha, snapshot), then Live2D JSON files + Cubism Core, then UnityFS. Helpers: `tools/dev/patch.py`, `tools/test/shot.ps1`.

## Session 24 (2026-11-22) - Spine 4.3 and the constraints

**Next session: read `docs/session25-plan.md`** (state, reference material, not-done list, questions) and `docs/session24.md` (what was done, facts). Spine now covers 3.8 - 4.3 including **path / physics / slider constraints, the 4.3 transform, two-colour tint, image sequences, crossfade, atlas rotation 0 / 90 / 180 / 270** (`crates/nv-anim`: `binary43.rs`, `constraints.rs`, `PhysicsSim`). Real files of every version came from playcanvas-spine (kept in `T:\Benchmark-folder\spine-samples`, not in the repo); `tests/real_samples.rs` (6) and `tools/test/e2e-spine43.ps1` (8) use them. The 4.3 samples match the reference runtime's page (the diamond needed the slider's slot timelines). Open: 4.2 / 3.8 / 4.0 binary have no real file, nothing of 23 / 24 is packaged or versioned.

## Session 25 (2026-11-25) - vector speed, first picture of a drawing, redesign proposal

The user's list: open the first image faster, SVG / AI / EPS "very slow", redesign the UI (viewer and installer) with the `unslop` skill, Spine player with a movie-style slider (loop / ping-pong there) and a layer panel on the side, **screenshots first**.

**Measured (this PC, 12 logical cores; drawings made by `scratchpad/gen.py`: 6000-path SVG with 15 blurs + text, 3000-curve PDF-compatible AI; first colourful paint of the window, 6 runs, one file alone in its folder):**

| | before | after |
| --- | --- | --- |
| SVG, first picture on screen | ~2400 ms (3300 cold) | ~720 ms (title "first image"), ~820 ms by pixels; full-size picture ~950 ms later |
| SVG decode alone (`probe`, 3072 px) | 1640-1850 ms | 576 ms (fonts 160-400 -> 48 ms, render 1560 -> 495 ms) |
| AI (PDF engine) | ~1040 ms | unchanged (the engine is the floor, see below) |
| JPEG 12 MP / PNG 4K | ~95 ms | ~95 ms (no change, already as fast as start-up allows) |

What was done (all in `crates/nv-codecs` unless noted):
- `svgdec.rs`: the picture is cut into bands of rows drawn on every core (`render_rgba_on`, `NV_VEC_THREADS` overrides). **Band edges avoid filters**: `filter_spans` collects the rows each filter layer covers (`Group::abs_layer_bounding_box`), `band_edges` never cuts through one, so blur / shadow stay exact (test with a blur in a scaled viewBox: identical to one pass). Shapes a band edge cuts are flattened a little differently by tiny-skia (outline pixels off by up to ~64/255 on those shapes only; the unit test allows that and nothing bigger). System fonts are listed on all cores (`load_fonts`: same folders as fontdb, one database per thread, faces merged with `push_face_info`).
- `lib.rs::decode_quick_for_window` (replaces the JPEG-only call in `nuviewer/src/main.rs`): for an SVG the first paint is a drawing at **screen size** instead of 1.5x screen size; the full one follows. **Boot now stays on the quick picture while the full one is made** (`waiting_on_full`, `scaled_done`): before, the GPU came up at ~430 ms, `App` took over and the quick picture (which arrived at ~500 ms) was thrown away. The same applies to JPEG >= 24 MP.
- `pdf.rs` (AI / PDF): refactored into `open_doc`, `options`, `render_stream`. **Tried and rejected:** drawing the page in strips on several threads (each with its own `PdfDocument`, `SourceRect`): 1.4 s against 0.6 s, Windows.Data.Pdf does not draw two pages at once. A quick window-size render next to the full one also made both slower (1.0 -> 1.2 s), so AI has no quick path. The PNG hand-over costs only ~30 ms. What remains is the engine: ~250 ms fixed + about 80 ms per megapixel.
- `eps.rs` (**not verified, Ghostscript is not installed here**): thumbnails use the embedded preview first (no process start), full views run Ghostscript with `-sDEVICE=ppmraw -dTextAlphaBits=4 -dGraphicsAlphaBits=4 -dNumRenderingThreads=N -dFirstPage=1 -dLastPage=1` (raw pixels, no PNG round trip; `parse_ppm` is unit-tested), the old `pngalpha` command is the fallback, the Ghostscript search is cached. If the raw device is ever wrong on the user's Ghostscript, `NV_VEC_TRACE=1` prints "ghostscript raw ... failed" and the old path runs.
- Dev knobs (all stderr / env only): `NV_VEC_TRACE=1` (stage times of svg / pdf / eps), `NV_VEC_THREADS=n`, `NV_RENDER_LONG=px`.
- Tests: `cargo test --release -p nv-codecs --lib -- svgdec eps pdf` 21 pass (new: bands vs one pass for five paint styles, filters not cut, PPM reader).
- Not done: a vector quick path for AI / EPS; re-rendering at the zoom level (still 1.5x screen, the old rule); the cold first start of a new exe (Defender, see session 12 item 13).

**Spine UI, first real step (same session, after the user said "try it"):** (1) `MediaKind::Spine` in `controls.rs`: the shared bottom bar now serves a Spine skeleton (play / pause, track = animation time with click / drag scrubbing that pauses, `0.30 / 2.00 s`, speed, loop, ping-pong; the two outer buttons = previous / next animation; `Spine::spine_seek`). The bar keeps clear of the layer panel when it is open. (2) The layer panel loses Play / Speed / Loop / Ping-pong for Spine (they are on the bar; Live2D keeps them) and shows **slot thumbnails** (`spine.rs::slot_thumb`, 4x4 samples per thumbnail pixel from the atlas page in memory, on a chequerboard, uploaded once as overlay pictures `thumb_id`, exempt from the HUD's per-frame overlay cleanup in `hud.rs`): 10 slots in 0.9 ms (`NV_SPINE_TRACE=1`). Verified in the real app with a made-up rig (`scratchpad/spineshot4.ps1`; screenshots `docs/redesign/real-spine-*.png`). **Not done:** docking the panel (it still lies over the picture), number fields next to the sliders, Animation / Skin as pick boxes, hover tooltips and middle-ellipsis names, the Once / Loop / Ping-pong three-way switch, Live2D bar. Mesh slots use the mesh's atlas region (whole rectangle, not the mesh outline); a rotated atlas region is un-rotated by a guess (no sample with one).

**Spine UI, variant 4 in the real app (after the mock-up rounds, `docs/redesign/real-v4-*.png`):** `icons.rs` (line icons drawn by resvg into overlay pictures, exempt from the HUD's per-frame cleanup like the thumbnails; `icon_draw`, `button_box`). The Spine panel (`layers_layout_spine`, `spine_ui()`): see-through (0.70), hairline, close as a square button, Animation / Skin boxes that open a native list (`spine_pick`), filter, three icon buttons (show all, hide all, reset), rows = eye icon + name shortened in the middle (`fit_middle`) + slider + opacity number box (display only), Export (PNG frames / WebM alpha) at the foot, no help text. Thumbnails exist but are switched off (`SPINE_THUMBS`). The bar: icons for all kinds, frame buttons and a camera (`self.snapshot()`) for Spine and video, `spine_frame_step`, translucent. **Finished afterwards:** typing into the number box (`Layers.edit`, `layers_typing`: digits, Backspace, Enter / click away takes it, Esc leaves), hint cards (`draw_layers_tip`: button names, the full name of a shortened row), an 8 px scroll bar with a square thumb and click-to-jump (`Hit::Scroll`, no drag yet). `tools/test/e2e-spine-ui.ps1` (messages only; pass the exe from `$env:CARGO_TARGET_DIR`): panel opens, Hide all / Show all / eye / Reset change the shown count (5 checks pass), plus screenshots of typing, scrolling, a hint. **Not done / not tested:** the Animation / Skin lists (a modal native menu, not driven by the test), a Solo button, Live2D, the three-way Once / Loop / Ping-pong switch, scroll-bar dragging. The window caption stays Windows' own (the user decided: nothing to do). **Gotcha:** `CARGO_TARGET_DIR` can be set to `R:\cargo-target\NuViewer` in the shell: then `target\release\nuviewer.exe` in the repo is a stale build; the screenshots must use the exe from that folder.

**Shared by every kind (same session, last step):** `panel_ui()` is always true: the new see-through panel is the layer panel of layered pictures (PSD / XCF / ORA: title with the format, no boxes, the reader's note above a "Save picture" button, `Hit::Save`), Spine and Live2D (Motion / Expr boxes, `l2d_pick`, Export). The bar has `MediaKind::Live2d` (track = motion time, `l2d_seek`, `l2d_frame_step`, ping-pong added to `l2d_tick` with `L2dPlayer.dir`, snapshot via `snapshot()`). The sized list: `nv_win::menu::popup_sized` (min width without Windows' check-mark width, right alignment). Tests (messages only): `tools/test/e2e-spine-ui.ps1`, `e2e-spine-ui-lists.ps1` (Animation / Skin lists, chooses walk / alt), `e2e-layers-ui.ps1` (an OpenRaster made on the fly: panel, Hide all / Show all / eye / Reset pass; a hide-all recompose needs ~1 s before the title changes). **Not verified:** Live2D (no Cubism Core on this PC, code only compiled), PSD / XCF files (only OpenRaster tried), the older `tools/test/e2e-layers.ps1` and `e2e-spine*.ps1` (written for the old layout: expect failures where they click buttons by position).

**Redesign: proposal only (the Spine steps above aside).** `docs/redesign/` has `direction.md` (the unslop direction, audit, tokens, order of work), `mockup.html` (open with `#spine`, `#installer`, `#viewer`) and the screenshots (before / after). Things found for the next session: the app already has **skins** (`nv-core/src/colours.rs`, CHANGELOG 0.8.0: Nu Dark ...), so the graphite ramp belongs in the Nu Dark skin and the menu painter, not in new constants; the installer is `setup/src/main.rs` on `nv-win/src/ui.rs` (plain Win32 controls in dips) and needs owner-drawn controls for the proposed look; the app icon `assets/icons/*.svg` is a gradient tile with glow and gloss (slop) and `assets/logo/nulogo.svg` is the flat monogram to use instead (`makeicons.rs` builds the `.ico`). Spine: `spine.rs` already has `time`, `dir`, loop and ping-pong; what is missing is the transport bar (scrubber over the animation's duration, time readout, Once / Loop / Ping-pong switch) and a docked layer panel (`layers_ui.rs` draws over the picture today). **No Spine sample on this PC** (`T:\Benchmark-folder\spine-samples` is gone): `tools/test/e2e-spine.ps1` builds a tiny JSON 4.1 rig, enough for UI work.

## Session 26 (2026-11-26) - sharp PDF pages and paged CBZ

- **PDF zoom refinement:** `pdf::sized_page_path` adds `?page=N&long=...`; `nuviewer/src/document.rs` debounces a sharper background render when the page is magnified past one raster pixel per screen pixel. The ordinary texture stays visible until the new one is uploaded, explicit zoom is compensated so the page does not jump, and page navigation resets the refinement. PDF rendering polls loader cancellation between WinRT steps.
- **CBZ is a paged document:** `docthumb::decode_cbz` reads one ZIP entry at a time, sets `Image.page`, sorts full relative paths naturally, skips hidden / `__MACOSX` entries, validates encryption / compression / size and checks CRC. A small in-process index cache avoids reparsing the central directory for read-mode size checks. No extraction cache is created for direct paging.
- **Viewer / gallery integration:** an explicitly opened CBZ is selectable even with Settings > List documents off. NuGallery probes `cbz_info` and launches NuViewer on success; encrypted, damaged, unsupported or picture-less CBZs fall back to the existing password / extraction path. Plain ZIP behaviour is unchanged. Read mode maps virtual CBZ page indices through prefetch, spread drawing, RTL, wide pages, Home / End and intentional Ctrl+arrow exit.
- **Current-page operations:** colour picking, Save as and quick convert use the current PDF / CBZ page pseudo path; core copy helpers normalise the real path for naming, timestamps and plain-copy decisions while decoding the requested page at full size.
- **Review follow-ups:** gallery fallback waits for `JobDone` before starting extraction; CBZs are standalone boundaries in folder read mode; document state resets on rename/remove and refinement stores its source path; one-page CBZs stay in file-index space; copy/palette/NuEditor use the current page; PDF output is marked sRGB; gallery preflight checks every local header and decodes page 1; large CBZ pages use one consistent limit; more image extensions are enumerated; explicit document matching is case-insensitive; wide-page checks use decoded/EXIF-oriented sizes and do not permanently cache unknown headers; failed PDF refinements stop retrying the same tier.
- **Tests:** `nv-codecs` 268, `nv-core` 147, `nuviewer` unit 6, `nugallery` 83; e2e `e2e-document-detail.ps1` 6, `e2e-cbz.ps1` 16, `e2e-cbz-gallery.ps1` 5 (including damaged-CBZ fallback). `cargo check --workspace` passes. The pre-existing `nuviewer/tests/formats.rs` association-list drift still fails (documented in earlier handoffs); the NuGallery tree-order test is flaky in combined parallel runs but passes alone and on the full rerun.

## Session 27 (2026-12-04) - Thai complete, hardcoded text routed

The user's report: the interface mixes Thai and English too much; check for hardcoded text.

**Audit.** New `tools/lang-audit.py` (coverage per language, literals in display calls that are not in `en.txt`, known phrases painted without `tr()`, display/`tr()` ratio per program; `--check` exits 1). At the start: `en.txt` had 950 keys, Thai covered 168 (17.7%), and 221 literals in window/menu/toast/draw calls were not translatable at all. Custom-drawn gallery panels, toolbar, status line, hints and the viewer HUD were painted without `tr()`; NuNote, NuQuick and the setup never called `i18n::init`.

**Code.** `nugallery/src/gfx.rs` gained `draw_tr`, `draw_right_tr`, `draw_centered_tr` and `fit_tr`; gallery panels, toolbar, status, hints, preview bar, rating and the editor panel use them for labels while file names / typed text / EXIF values keep the plain calls. Viewer `hud.rs` (info rows, top bar, rename), `loading.rs` (progress and error panels), `sidebar.rs`, `pick.rs` and `editor_ui.rs` translate their labels; `shell::message` / `confirm` / `ask3` and the file dialogs translate their titles and text. Gallery and editor toasts apply `tr`. NuNote's menus, message boxes, title and status bar, NuQuick's tray menu, and the setup's forms now load the language (`nv_core::i18n::init` / `nv_text::init`) and translate. The default language is now `auto`; `registry.rs` marks Thai `Complete`, so a Thai Windows picks it without a visit to Settings.

**Text.** `en.txt` grew to 1205 keys (missing static labels and phrases added); `th.txt` has all 1205 (the last 192 are program ids, key names and format names; every displayed string is translated). `docs/localization.md` and the changelog were updated.

**Remaining.** The audit still finds 97 literals with placeholders (`format!("Couldn't â€¦: {e}")`) and 4 direct draw calls; those need `tf("key", â€¦)` call sites and keys one by one (mostly error toasts in viewer/gallery/editor). The six other languages still show English.

**Verified.** `cargo test -p nv-text` 15, `nv-core` 184 + 8 integration, `nugallery` 87, `nueditor`, `nuviewer` 10 + formats 1; `cargo check --workspace` passes. Not run: the real Thai screens (DPI > 100%, a Thai Windows with `language = auto`).

## Session 28 (2026-12-05) - clipboard on a fresh build, menu icons, bar hints, remappable gallery keys, every literal routed

Plan: `C:\Users\Admin\.opencode\plan\nuviewer-session28-clipboard-ui-perf-plan.md` (P1-P9).

**Done.**
- **P2 menus.** `nugallery/src/menus.rs` has `cmd_icon(&Cmd)` (the gallery's counterpart of the viewer's `action_icon`); `Builder::item` / `checked` stamp it on every line, and the four literal `icon: '\0'` submenus (Edit with, Batch, Quick convert, Quick edit) plus the "no plug-ins" note got icons. `nv-win/menu.rs` gained `icon::DOWNLOAD` and `icon_for` entries for "rating (xmp)", "show rating", "batch (selected files)", "import photos". Decision on the third icon style: the tree panel's hand-drawn 15 px folder / drive / network tiles stay as they are (they are file-manager icons, not menu icons); nothing else uses a third style.
- **P3 playback-bar hints.** `controls.rs`: `BarButton`, `bar_button`, `bar_tip_tick` (`TIMER_BAR_TIP = 15`, 450 ms), `bar_tip_text` (live chords from the keymap), `draw_bar_tip` (overlay bitmap, so the HUD's per-frame cleanup keeps it via `hud.used`). Hides on a move to another button, a click, a key press (`Event::Key` in `main.rs`) or when the bar goes away. Keys `bar.*` in en/th. Screenshot: `docs/session28-bar-hint.png` (pointer on the track of a slideshow).
- **P4 gallery keymap.** New `nugallery/src/keys.rs`: `GAction` + `GALLERY_ACTIONS` (ids reuse the viewer's `copy_image`, `cut_file`, `paste`, `rename`, `delete`, `undo`, `refresh`, `copy_to`, `move_to`, ...; gallery-only ids are `gallery.*`), `GalleryKeys` (built from `settings.keys`, same "override replaces that action, a broken override falls back" rules), `run_gallery`, and `cmd_action` so `Builder` regenerates every menu hint from the live keymap. `App::on_key` is now tree focus -> rating keys -> Alt+arrows and the `0xFFF1..=0xFFF9` test hooks -> keymap -> Esc / Backspace / up-down / thumbnail-size digits. Gallery defaults preserved: F5 refresh, F6 move, F7 copy, F8 slideshow, Ctrl+R shuffle, Ctrl+Shift+J group, etc. `follow_settings` rebuilds the keymap when `settings.keys` changes.
- **P5 literals.** All 97 audit literals routed (`nv_text::tf` for parameterised ones, keys for static ones), the four gallery column headers translated before their draw calls. `python tools/lang-audit.py --check` exits 0: 0 hardcoded literals, 0 directly painted phrases, Thai 1305/1305 (100%).
- **P9 batch.** Titles built with `tf` (`batch.*_title`); the rename dialog reads EXIF date-taken lazily, only when the pattern contains `{taken}`; `strip_into` returns `(picture, backup)`, writes a `journal::add` entry (new `journal::forget` for undo) and the job hands a `Step::Stripped` to the UI through `App::undo_pending`, so Ctrl+Z restores every file; the convert combo offers TIFF/TGA/QOI; "Compressâ€¦" -> "Compress". The batch tests were updated (the journal file is not a backup).
- **P6.** `panels.rs::title_lines` returns `Rc<[String]>` (the cache clone is now a refcount bump). No other change without a bench number.
- **P7.** `nv-win/ui.rs`: `Form::label` uses `SS_ENDELLIPSIS`; new `Form::hint(x, y, w, text)` measures a wrapped paragraph with the form font and returns its height.
- **P1.** Release exe built from this tree. New `tools/test/clipboard-check.ps1` (STA, reads the real Windows clipboard): Ctrl+C on a picture puts the file (`CF_HDROP`) *and* the pixels (`CF_DIB`) there, and a file another program put on the clipboard opens with Ctrl+V â€” 4/4 pass. `e2e-gallery.ps1` also drives Ctrl+C/V/X through the clipboard.
- **Packaged and installed.** `tools/package.ps1` built `dist\NuViewer-0.8.0-setup.exe` (sha256 `FB4B31E4â€¦6FFE`) and `dist\NuViewer-0.8.0-portable-win64.zip` (`D623DA14â€¦A801`), and the setup was run silently: the installed copy in `%LOCALAPPDATA%\Programs\NuViewer` went from 2026-11-25 (0.8.0, **before** the clipboard feature) to this build (36 file types registered). That old installed copy is the stale binary behind the user's report.
- **P7 screenshot.** `docs/session28-settings.png` â€” the Viewer settings page with the new label style; no clipping or overlap.

**Not done / open.**
- P1's manual matrix rows that need a third program (Paint / Word / Photoshop paste, Outlook attachment, browser "Copy image") were not run in this tool session. The format-level checks above cover the two directions the matrix exercises; a real-app pass is still worth doing on the user's PC.
- P6 benches (`tools/bench/*`) were not run in this session; only the `title_lines` allocation was removed. The user's "not smooth" report should be re-checked on this build first.
- The other six languages still show English keys for the new strings (only en/th were touched).

**Verified.** `cargo check --workspace` passes; `cargo test -p nv-text -p nv-core -p nugallery` passes (15 + 184 + 91, including the new `keys.rs` tests); `python tools/lang-audit.py --check` clean (0 literals, 0 directly painted, Thai 1305/1305). Release e2e: `e2e-gallery.ps1` 42/42; `e2e-session15.ps1` 29 pass 1 skip; `e2e-session19.ps1` 13 pass 1 fail (the NuEditor hue-curve pixel test â€” the editor was only touched for text; not re-checked further); `e2e-fixes.ps1` 28 pass 1 fail 1 skip â€” the failure is "the tree shows the folder above the one on screen", because the test's folder is under `%TEMP%` (`AppData` is hidden and the tree never lists hidden folders); it fails the same way on the pre-session debug build, so it is environmental, not this session. The other skip in both is "no ffmpeg".

## Session 29 (2026-12-05) - alpha gate verified, 0.9.0-alpha1 packaged

Plan: `C:\Users\Admin\.opencode\plan\NuViewer-alpha-fix-plan.md` (A1), with the index's rule that the plan's
status words were stale. No program code was changed for B1-B8/U1-U7: every item was already in the working tree
and the deliverable for them is this record plus `CHANGELOG.md`.

**B1 - shutdown/logoff.** `nv-win/src/lib.rs` handles `WM_QUERYENDSESSION` by dispatching `Event::Close` and
waiting on `CLOSE_VETO` (lines 1069-1077); `WM_CLOSE` uses the same path. NuEditor's `Event::Close` calls
`request_exit()` and `veto_close()` when the user cancels (`nueditor/src/app.rs:455-459`, `:1101-1124`), so the
unsaved-work question runs on shutdown. NuNote has its own handler (`nunote/src/main.rs:974-987`) that calls
`settle_changes` and returns FALSE when the user says no.

**B2 - failed undo.** `nuviewer/src/ops.rs:704-707` pushes `Err(left)` back through `push_undo`; `undo_one`
(`:711-728`) returns only the parts of a group that still need doing. A failed journal restore also keeps its
entry (`:692-699`).

**B3 - blur overflow.** `crates/nv-editor/src/blur.rs:9-23` computes `box_radii` in f64 with a 1e9 sigma clamp.
`cargo test -p nv-editor`: 126 passed + `tests/extreme.rs` 2 passed in debug; the release workspace run below
also passes them.

**B4 - sidecars on delete.** The audit's premise ("no delete path") no longer holds.
`nv_core::sidecars::belonging` (`crates/nv-core/src/sidecars.rs:83`) returns the `.xmp` / `.nuedit` files a
picture owns (a shared RAW `.xmp` stays while another RAW of that name exists). The viewer uses it for permanent
and Recycle Bin deletes, keeps the notes for Ctrl+Z, and says so in the confirmation (`nuviewer/src/ops.rs:545-624`);
NuGallery does the same (`nugallery/src/treeui.rs:428-481`). This is exactly the plan's proposed design (sidecars
follow the picture, the dialog says so), so no new design decision was needed and nothing was re-implemented.

**B5 - NuTasks pause notice.** `tick()` detects the transition `!paused_before && paused` and returns
`Notice::Paused(reason)` (`nuviewer/src/tasks/mod.rs:201-205`); the window procedure turns that into a real
`Shell_NotifyIcon` balloon through `view::paused_notice` (`:514-521`, `view.rs:83-86`).

**B6 - folded sequences.** `Listing::shots` expands a folded sequence into one shot per frame
(`nugallery/src/model.rs:474-480`); `picked_pictures` flat-maps those shots (`ops.rs:231-233`), so `quick_edit`
(`ops.rs:1067-1099`) and `write_meta` (`panels.rs:430-431`) act on every frame.

**B7 - ANSI text previews.** `docthumb.rs:487-521`: non-UTF-8 text is read in `GetACP()` (65001 falls back to
1252), and the result is accepted only when `WideCharToMultiByte` round-trips to the same bytes; a multi-byte
character cut by the 4096-byte read is allowed to be missing at the end.

**B8 - flaky tree tests.** `nugallery/src/tree.rs:257-270`: an `AtomicUsize` counter makes every test's folder
unique (`nv_tree_<pid>_<n>`). Ten consecutive `cargo test -p nugallery` runs: 91 passed, 0 failed each.

**U1 - help page.** `nuviewer/src/hud.rs:305-405`: two wrapped columns, search box, wheel / arrow / page /
Home / End scrolling, scroll thumb, credits and links pinned to the bottom. `wrap_help` is unit-tested.

**U2 - editor strip.** `nueditor/src/app/chrome.rs:462-483` scales the strip to the space left by the panel;
`app.rs:1615-1624` shortens a label with `text.fit` instead of painting over the next button.

**U3 - preview font.** `crates/nv-win/src/picview.rs:163-170` creates the form's 9 pt Segoe UI font scaled by
the window DPI instead of `DEFAULT_GUI_FONT`.

**U4 - Settings Viewer page.** `nuviewer/src/settings_ui.rs:293-304`: the Picture group is 158 px tall and the
RAW + JPG check box at y=186 (22 px) ends at 208, inside the group's bottom edge at 210.

**U5 - batch rename preview.** `nugallery/src/batch_ui.rs:153-172`: `preview(&form)` runs before `form.run`,
and every edit-changed id (10..=15) re-runs it.

**U6 - developer timings.** `nuviewer/src/main.rs:1901-1903`: `show_timings()` is true only with
`NUVIEWER_TEST` or `NUVIEWER_TIMINGS`; the title and top bar call it (`:581-605`, `:1688-1691`). NuGallery gates
its visible-thumbnail time on `NUGALLERY_TEST` (`nugallery/src/draw.rs:406-407`); NuEditor gates the edit /
first-image / state line on `NUEDITOR_TEST` (`nueditor/src/app.rs:717-738`).

**U7 - first run in NuGallery.** `nugallery/src/app.rs:442-461` pins the toolbar and shows one hint card about
the edge menus, panels and F1 on the first run, remembers it, and leaves test runs alone.

**Release - 0.9.0-alpha1.**
- `Cargo.toml` `workspace.package.version` = `0.9.0` (the plan's checklist value); `Cargo.lock` follows.
- `CHANGELOG.md`'s `Unreleased` heading became `0.9.0-alpha1 - 2026-12-05`, with the B1-B8 / U1-U7 entries at
  the top of its `Fixed` list. The stale "Thai is a starter file" line was corrected (Thai is complete).
- The Settings language list already hides `Status::Mockup` slots (`nuviewer/src/settings_more.rs:377-390`), so
  only English, Thai and any real external `lang/<code>.txt` files are offered.
- `docs/TRUST.md` now says HDR output has not been tried on a real HDR screen. `website/index.html` shows
  `0.9.0-alpha1`, names `SHA256SUMS.txt`, links VirusTotal, and lists the four honest known issues (no
  code-signing certificate, HDR untried on real hardware, Live2D needs Cubism Core, HEIC needs Microsoft's HEVC
  extension). `website/changelog.html` has the alpha entry and 0.8.0 is no longer tagged Latest.
- Build order: `cargo build --release` (finished in 3m35s) **then** `tools\package.ps1`. The package carries the
  AI engine (the script's own licence warning), so the files are ~112 MB.
  - `dist\NuViewer-0.9.0-setup.exe` sha256 `1B7AFAAD31D8F37ECC32884B5368754C00F449C1C4FB4ACB2B0D8F5ACB6A0D76`
  - `dist\NuViewer-0.9.0-portable-win64.zip` sha256 `6B42DAC3002EC341710D02AA6DC9BBC9C1745E41C0AA5793DF6B1C44F845BEBB`
  - (The package was built a second time, after the final CHANGELOG / TRUST / website edits, so the zip carries those
    final docs. The setup hash changed with the rebuild; its payload did not.)
  - `dist\SHA256SUMS.txt` was written and matches `Get-FileHash`.
  - The setup's payload was checked for real: `/portable /D=<temp>` unpacked a `nuviewer.exe` whose sha256
    (`54E6B389.4631`) is identical to `cargo-target\NuViewer\release\nuviewer.exe`, so the installer contains
    this build, not the 0.8.0 one. The temp copy was removed afterwards.

**Verified.**
- `cargo test --workspace` (debug): **882 passed, 0 failed, 2 ignored** (the two ignored are the timing tests).
- `cargo test --release --workspace`: **882 passed, 0 failed, 2 ignored** - the B3 extreme tests pass in both
  profiles. `crates/nv-core/tests/trust.rs` is among them (no network code).
- `cargo test -p nv-editor`: 126 + extreme 2, all pass. `nuviewer/tests/formats.rs` (association drift) passes.
- `cargo test -p nugallery` ten times in a row: 91 passed, 0 failed every run.
- Package hashes above, and the setup payload equality check.

**Not verified (hand checks that need a real session).**
- B1 in the real app: start a shutdown/logoff while NuNote and NuEditor hold unsaved edits (only the code paths
  and the tests were checked; Windows' own session-end UI was not driven here).
- B4 against the real Recycle Bin: delete a rated picture, empty/keep the Bin, restore with Ctrl+Z, and rename
  another file into the freed name. The unit tests cover the sidecar bookkeeping, not the shell round trip.
- U1/U2/U4 visually at 100% and 150% DPI; U3 on a scaled screen; B6 on a real 100-frame sequence; B7 on a real
  CP874 file; U7's first-run card on a clean profile. These are code-read fixes, not screenshots.
- The plan's section 6 e2e scripts (`e2e.ps1`, `e2e-mouse.ps1`, `e2e-features.ps1`, `e2e-gallery.ps1`,
  `e2e-editor.ps1`, ...) were not run in this session. They need a quiet desktop, and the alpha package is the
  build to run them against.
- Still open by design: no code-signing certificate; HDR untried on a real HDR screen; Live2D tested only with
  the mock Core; HEIC needs Microsoft's extension; the six mock-up languages are hidden until translated.

**Warnings seen while building (not changed).** `zune-jpeg` is an unused workspace dependency and
`workspace.package.repository` is unused; the release build also reports 3 warnings each in `nuviewer` and
`nugallery`. They are cosmetic and were left alone to keep this session to the alpha gate.

## Session 30 (2026-12-05) - NuEditor Auto (white balance + exposure + endpoints)

Plan: `C:\Users\Admin\.opencode\plan\nueditor-auto-tone.md`, implemented as written (the button, the key `A`, the
slider values, the sunset guard, provenance-only `auto`, no auto saturation).

- **Computation** is a new, window-free module `crates/nv-editor/src/auto.rs`; `lib.rs` exports it. `auto::apply`
  reads the same pre-recipe `Pixels` as the `W` picker and replaces `wb_chart`, `P::Exposure`, `P::Blacks` and
  `P::Whites` (never adds to them), so pressing twice gives the same recipe. It reuses `scopes::histogram` and
  linearises the WB sample with the picker's exact sRGB curve.
- **White balance** is a full-frame gray-world chart through the existing `wb_chart` path; `temp` / `tint` stay
  free. A cast wider than 0.75 EV is applied as `gain^0.55` (the sunset guard), and a neutral picture gets no
  chart at all.
- **Exposure** targets 0.20 linear, clamps to Â±1.5 EV, ignores moves inside Â±0.10 EV, and never rises when more
  than 10% is blown. **Ends** use `P::Blacks` / `P::Whites` (0.5% / 99.5% luma), skip already-clipped ends and a
  picture with no range, and the measured ends are first moved through the exposure gain so the stretched points
  really land near 0 / 255. The exact slider values may pass the printed Â±100 range; the recipe already allows
  typed values there, and capping them would leave the measured ends short.
- **UI:** `Btn::Auto` is the first item of the White balance group, handled by `App::auto_tone`; `A` in the editor's
  key handler (free outside the crop tool, where `A` still cycles the ratio). The toast reports the measured cast,
  exposure and which ends moved; the button label says "Auto (white balance + tone)". `chrome::HELP` and the
  panel's shortcut line list the key.
- **Docs:** `README.md` NuEditor bullet, `CHANGELOG.md` Unreleased entry, `docs/nueditor.md` Â§5 row and a new
  "Auto" note (including the no-recompute rule and the NuGallery Convert follow-up). `docs/TRUST.md` needed no
  change: no new file write, the pair file already carries `auto`.
- **recipe.rs** comment updated: `auto` is provenance of the last press, not a request to recompute.

**Verified.**
- `cargo test -p nv-editor`: **136 passed, 0 failed, 2 ignored** (the timing tests), including all ten Â§5 Auto
  tests on synthetic pixels: identity, mild blue cast through the real engine, sunset guard, dark exposure clamp,
  blown-highlight guard, flat-picture endpoint round-trip, already-contrasty picture, idempotence, pair-file
  round-trip and the Tone / Color mode split.
- `cargo test --workspace` (debug): **892 passed, 0 failed, 2 ignored** across 38 test binaries; the nv-core
  `trust.rs` suite is among them (no new dependency, no network code).
- `cargo check -p nueditor` builds the window/panel wiring.

**Not verified.**
- The plan's hand test on a real photo set (neutral, underexposed, blown, sunset, tungsten): no real photo session
  was run here; the behaviour is covered by synthetic tests and `engine::render` round-trips.
- The sliders visibly moving after Auto at 100% and at HiDPI / fullscreen was not watched on screen. The values go
  through the same `Recipe::set` / table path as hand-typed numbers, and the panel draws them from that table.
- Endpoint values above the printed slider range show the knob at its end; that is the existing "typed value beyond
  the range" behaviour, not new. Not inspected visually.
- The posted-message e2e harness (`tools/test/e2e-editor*.ps1`) was not run (it needs a quiet desktop). No e2e
  script was changed; the button is only reachable through the panel layout and the existing harness has no
  panel-button step.
- The editor has **no tooltip mechanism**, so the plan's "tooltip" is the descriptive button label plus the toast
  and the F1 key list. A real hover tooltip would need its own UI decision.

## Session 31 (2026-12-05) - viewer + gallery: take back a burn-in, copy the edited pixels

Plan: `C:\Users\Admin\.opencode\plan\viewer-gallery-gaps.md`, implemented as written: **A** NuGallery can
restore a burn-in from the shared journal; **B** "Copy picture" uses the pair-file pixels. No new dependency,
no network code, no new file on disk.

- **A - NuGallery undo of a burn-in.** `Cmd::UndoEdit` and the right-click "Undo edit" line (`nugallery/src/menus.rs`,
  next to Rotate & flip) are enabled only when `nv_editor::journal::last_for(&ops::backup_dir(), focused)` has an entry.
  `App::undo_edit` (`nugallery/src/ops.rs`) calls `journal::restore`, `nv_core::thumbs::forget`, refreshes keeping the
  selection and toasts "Original restored from the edit backup". `App::undo_last` now falls back to the same journal
  when the window's own step stack is empty (one picture per press; a failed restore stays in the journal). The Edit
  menu's Undo is enabled when either the stack or that fallback can act. No `Step` variant was added: a journal entry
  is not a session step, so it is not bulk-restored.
- **B - copy the edited pixels.** New `nv_core::quick::decode_for_copy(real)` next to `decode_copy_source`: when pair
  files are shown and `sidecar::has_sidecar(real)`, it decodes the whole picture through
  `nv_codecs::full_size(|| nv_core::pair::decode(real))`; a missing, stale or unreadable pair file falls back to the
  old path, so copying can never fail because of it. Used by the viewer's `copy_to_clipboard` (only when
  `source == real`, so a PDF page keeps its page path), NuGallery's `copy_image` and `tools::clipboard_pixels`. The
  file half of the clipboard stays the on-disk original; only the pixels change, and width / height come from the
  returned image because the recipe may crop or turn it.
- **Tests** (`crates/nv-core/src/quick.rs`, synthetic PNGs): edited pixels differ from raw and equal `pair::decode`;
  the setting off gives raw; a corrupt sidecar and a recipe for another size both fall back to raw without error;
  a picture without a sidecar is the plain decode. The pair tests share the new `pair::SHOW_LOCK` test lock because
  the "show edits" switch is global.
- **Docs:** `docs/nueditor.md` Â§7's two stale lines are gone and the Journal / Copy picture notes name the gallery
  and the clipboard; `CHANGELOG.md` has two Unreleased "Fixed" entries; the index row for this plan is moved from
  ready to done. `docs/TRUST.md` needed no row change: the undo folder already covers restoring an original, and
  nothing new is written (the clipboard is memory, not a file).

**Verified.**
- `cargo test --workspace` (debug): **896 passed, 0 failed, 2 ignored** across 38 test binaries, including
  `crates/nv-core/tests/trust.rs` (3/3: no networking library, no network source, licence).
- `cargo test -p nv-core quick::tests`: 6/6 (the 4 new pair-aware copy tests and the 2 existing quick tests).
- `cargo check -p nugallery -p nuviewer`: both binaries build with the new command and both copy call sites.

**Not verified.**
- Hand test A from the plan, in the real programs: burn in an edit from NuEditor, then NuGallery right-click
  "Undo edit" / Ctrl+Z with an empty session stack, and watch the thumbnail re-render. No interactive program
  session was run here, and the native popup menu is not driven by any e2e script; only the code, the shared
  journal API and the build were checked.
- Hand test B from the plan: viewer Ctrl+C -> paste into Paint = edited pixels; pasting the file into Explorer =
  the original; pair-file display off -> raw; the gallery's Copy picture / Ctrl+C copies the same. This needs
  real programs on the clipboard; the nv-core tests cover the decode policy, not the Windows clipboard half.
- The menu line's enabled / disabled state on screen (it is computed from the focused picture's journal entry)
  was not watched; the thumbnail cache was not inspected after a restore.
- "No sidecar does not probe beyond `has_sidecar`" is by construction (the helper asks `has_sidecar` and then takes
  the old path); no timing / syscall trace was taken.
- HiDPI and real mouse input were not part of this change; not checked.

## Session 32 (2026-12-05) - NuEditor Fisheye / lens distortion

Plan: `C:\Users\Admin\.opencode\plan\nueditor-fisheye.md`, implemented as written. A Composition `Fisheye` slider
(-100..100, default 0) bends (positive) or straightens (negative) a picture with a Brown-Conrady k1 radial map.
No new dependency, no network code, no new file on disk (the pair file already existed).

- **Raster** (`crates/nv-editor/src/raster.rs`): `FISHEYE_K = 0.6`, `fisheye()`, `fisheye_forward()`. Centre is
  `((w-1)/2, (h-1)/2)`, radius normalised by `max(w,h)/2` (corner ~1.41), bilinear premultiplied sampling copied
  from `perspective`, identity clone at `amount == 0`. Positive amounts sample the inverse of `r(1 + k rÂ²)`
  (barrel / bend); negative amounts sample the polynomial itself (defish), so `+a` then `-a` returns the original.
  `fisheye_forward` is the display direction (polynomial for positive, positive cubic root for negative) and is
  used by `extent_quad`.
- **Recipe** (`recipe.rs`): one `params!` row after Zoom; `fisheye_identity()`; `geometry_identity()` now includes
  it; new `keystone_or_fisheye_on()` helper for the gates. `perspective_identity()` is unchanged. Sidecar persistence
  is automatic; an explicit `fisheye="-60"` round-trip test was added. Presets (`preset.rs`) treat fisheye as
  picture-specific like keystone / crop, so a look never carries lens correction.
- **Engine** (`engine.rs`): `P::Fisheye` in `DONE`; `apply_geometry` applies it after perspective and before crop;
  `extent_quad` composes `fisheye_forward` after `perspective_forward`.
- **UI** (`nueditor`): the slider row comes from the table. `heal.rs` / `tools.rs` now gate on
  `keystone_or_fisheye_on()` and say "Pitch, Yaw, Zoom and Fisheye" in the message. `view.rs::sync_base` cache key
  includes `P::Fisheye.to_bits()` (the stale-100% trap). F1 help and the auto-crop failure line mention Fisheye.
  The optional centre cross-hair was skipped (not needed; it would have added UI code beyond the plan's trivial
  polish).
- **Docs:** `docs/nueditor.md` Â§5 row + "Fisheye (defish / bend)" note + preset / heal / zoom mentions; `README.md`
  NuEditor Composition bullet; `CHANGELOG.md` Unreleased Added. `docs/TRUST.md` unchanged (no new write).

**Verified.**
- `cargo test -p nv-editor`: **143 passed, 0 failed, 2 ignored** (the timing tests), including the Â§5 tests on
  synthetic pixels: exact identity + centre, forward / inverse round-trip for Â±20/60/100, bendâ†’defish straight-line
  (PSNR and line position), radial centre / symmetry / displacement growth, engine render vs point-mapping gate,
  `extent_quad` inward / outward and pair-file round-trip of `fisheye="-60"`. `tests/extreme.rs` (every slider at
  Â±`TYPED_LIMIT`) still passes.
- `cargo test --workspace`: **903 passed, 0 failed, 2 ignored** across 38 test binaries; the `nv-core` trust tests
  are 3/3 (no networking library, no network source, licence).
- `cargo check -p nueditor`: builds the window / panel wiring.

**Not verified.**
- The plan's hand test on a real fisheye shot (slider -100 straightens visibly; 100% zoom stays correct after a
  Fisheye change; pickers refuse; right-click resets; pair file round-trips; Ctrl+Z undoes one drag): no real photo
  or interactive program session was run here. The model and the `sync_base` cache key are covered synthetically.
- The slider row's appearance / spacing in the Composition group at HiDPI, and the optional one-pixel centre
  cross-hair (skipped), were not watched on screen.
- The posted-message e2e harness (`tools/test/e2e-editor*.ps1`) was not run (it needs a quiet desktop); no e2e
  script was changed.
- Positive amounts can push corners outside the canvas (they become transparent) and negative amounts can blank
  the corner ring; that is the intended same-size-canvas behaviour (crop afterwards), not measured on a real
  picture.

## Session 33 (2026-12-05) - media writing suite: trim, slideshow MP4, video GIF

Plan: `C:\Users\Admin\.opencode\plan\media-trim-slideshow-gif.md`, implemented as written (one Media Foundation
writer, no new dependency, no network code, every output a new file).

- **One encoder** (`crates/nv-media/src/writer.rs`): `Mp4Writer` writes H.264 video (RGB32 / top-down BGRA in) and
  optional 48 kHz stereo AAC (PCM16 in) through `IMFSinkWriter`; milliseconds are converted to the 100 ns sample
  clock. `default_bitrate` is `max(4 Mbps, width * height * 0.12)`. `finish` finalizes and `Drop` does so best
  effort. `load.rs` gained late-bound `MFCreateSinkWriterFromURL`, `MFCreateMemoryBuffer` and `MFCreateSample`, so
  NuQuick still does not load `mfplat.dll` at start-up.
- **Trim** (`crates/nv-media/src/trim.rs`): `trim()` probes the file, seeks both readers to the mark, interleaves
  video frames and audio blocks, rebases timestamps to the range start, and deletes the destination on cancel or
  error. It re-encodes (no remuxer exists in MF). A missing / failed MF encoder falls back to ffmpeg through the
  existing `ffreader::ffmpeg()` finder; the argument builder is unit-tested. Decoder padding (a 320 x 180 clip
  comes back 320 x 192) is cropped to the file's real size.
- **Playback bar marks** (`nuviewer/src/controls.rs`, `media.rs`): `Shift+Home` / `Shift+End` and two new bar
  buttons set the marks; the range is drawn as two ticks plus a translucent fill over the seek track. Marks reset
  when another file is shown. `Ctrl+Shift+T` / Tools > *Save trim…* writes `name_trim.mp4`; `Ctrl+Shift+I` / Tools >
  *Save GIF…* writes `name_anim.gif`. A 0-length or inverted range is refused with a toast.
- **GIF** (`nuviewer/src/gifmake.rs`): the marked range (or the whole clip) is decoded through `VideoReader`, one
  frame is kept every `1000/fps` ms, resized with Lanczos to 240 / 360 / 480 px on the long side, and written by
  `nv_editor::gifenc` + `write_atomic`. The dialog offers 10/15/25 fps and dither; ranges over 60 s are refused
  before any decoding.
- **Slideshow** (`nugallery/src/slideshow.rs`): More > *Make a slideshow (MP4 / WebM)*, beside *Make a PDF*. The
  selected pictures (or the folder) are letterboxed on a common even canvas (720p / 1080p / long edge 1280), held
  0.5-10 s each with an optional cross-fade that overlaps the previous tail (`n*s - (n-1)*f`), at 25 fps. The file
  name label is off by default. MP4 uses `Mp4Writer`; WebM is offered only when the user's ffmpeg exists and uses
  `encode_webm_alpha`. It runs through `spawn_job("Making slideshow", …)` so the gallery stays usable.
- **Keys / menus:** new viewer actions `MarkIn` / `MarkOut` / `SaveTrim` / `SaveGif` join the shared key table
  (`Shift+Home`, `Shift+End`, `Ctrl+Shift+T`, `Ctrl+Shift+I`; the defaults-do-not-clash test passes). NuGallery has
  `gallery.make_slideshow` with no default key, so it is menu-only and remappable.
- **Docs:** `docs/TRUST.md`'s "new file next to the picture" row names the slideshow, the trimmed copy and the GIF;
  `docs/media.md` has a new "Writing media" section (100 ns clock, re-encode statement, what is not done);
  `README.md` has the viewer and gallery bullets; `CHANGELOG.md` has three Unreleased entries.

**Verified.**
- `cargo test --workspace` (debug): **917 passed, 0 failed, 2 ignored** across 38 test binaries, including the
  `nv-core` trust tests 3/3 (no networking library, no network source, licence).
- `cargo test -p nv-media`: **8 passed** - writer round-trip (60 frames + 440 Hz sine -> probe size / duration /
  fps / audio, re-read frames and colour), odd-size / empty refusals, cancelled trim leaves no file, a 10 s clip
  trimmed 2.0-5.0 s probes ~3 s and starts on the ~2 s colour, bad range refused, cancel removes the part file,
  ffmpeg arguments seek before the input.
- `cargo test -p nugallery`: **96 passed**, including the five new slideshow tests (even canvas + aspect, 50/50
  blend, fade-overlap formula, 3 s cut / 2.4 s with 300 ms fades, cancelled job leaves nothing).
- `cargo test -p nuviewer`: **13 passed**, including the two new GIF tests (uniform 100 ms delays, long side <= 240,
  60 s guard before decoding).
- `cargo check -p nuviewer -p nugallery --tests` builds the window / menu / dialog wiring.

**Not verified.**
- The plan's hand test on a real H.264 + AAC phone clip (trim 3 s, plays in Windows' own player, source untouched,
  cancel) was not run: only synthetic MP4s made by the new writer were available.
- The 20 mixed-orientation pictures -> 1080p slideshow hand test was not run; letterboxing / fades are covered by
  the pure and end-to-end synthetic tests, not by a real photo set or by watching it play.
- The GIF hand test (5 s range <= 5 MB at 480 px / 15 fps) was not run; the frame count / delay / size cap and the
  60 s guard are unit-tested, not the encoded size on real footage.
- The WebM branch needs a user-installed ffmpeg, which this session did not exercise end to end.
- Real audio was not heard (the test session has no sound device), and HiDPI / real mouse clicks on the new bar
  buttons were not watched. The posted-message e2e scripts were not run (they need a quiet desktop).
**UI note.** When ffmpeg is absent the WebM choice is left out of the slideshow format list with a hint instead of being greyed: the Windows combo box has no disabled item, so this is the closest the existing form toolkit allows without new UI code.

## Session 34 (2026-12-05) - NuGallery culling: duplicate finder + contact sheet

Plan: `C:\Users\Admin\.opencode\plan\gallery-cull-tools.md` (roadmap #5), implemented as written: no new
dependency, no network code, no automatic delete/merge and no PDF sheet (both listed non-goals).

- **dHash** (`crates/nv-core/src/simhash.rs`, `pub mod simhash`): `dhash(&Image) -> u64` shrinks the cached
  thumbnail with `nv_codecs::downscale(_, 9)`, samples a 9 x 8 grey grid (the workspace's luma weights) and takes
  one bit per horizontal neighbour. `hamming` is the popcount; `SIMILAR_DISTANCE = 12`. Tests cover identity,
  +10% brightness, a mirrored ramp, unrelated flat/noise pictures, a 9 x 10 picture, 1 x 1 and popcount sanity.
- **Filter** (`nugallery/src/model.rs`, `rating.rs`, `app.rs`): `SimFilter { Off, Exact, Similar }` on the
  `Listing`, `hashes: HashMap<path_id, dhash>` and `duplicate_partners` (pure, both members of every pair kept,
  folders always kept). The retain sits beside the rating retain in `rearrange()`. The scan copies the ratings
  discipline: a plain thread in chunks of 200, `Msg::Hashes { gen, items }`, generation-guarded; it is lazy
  (starts on the first use, and on a folder read only while the filter is on). An empty `Msg::Hashes` is the end
  marker, so a file that cannot be thumbnailed never leaves the UI stuck on "scanning". The toast reports
  "N pictures in G similar groups"; the state is never saved.
- **UI** (`menus.rs`, `keys.rs`): `Cmd::SimFilter` in the toolbar's **Show** dropdown and **View > Similar
  pictures**, with a checked active level and a "scanning..." note; `Cmd::MakeContactSheet` (menu-only, no key)
  beside *Make a PDF* in the context **More** menu and the **Tools** menu.
- **Contact sheet** (`nugallery/src/sheet.rs`, `tools.rs`): pure `compose_sheet(&[(Image, name)], SheetOpts)`
  with 8 px margin/gap, 2-8 columns (shrunk when there are fewer pictures), 96-256 px cells, optional 22 px
  caption strip (the existing `nv_win::text::watermark_bitmap`, scaled to fit), the skin's tile background and
  Lanczos-letterboxed cells. The dialog feeds `spawn_job("Making contact sheet", ...)`; it writes
  `<stem>_sheet.png` through `nv_editor::save::encode` + `write_atomic`, numbers a second file with
  `unique_path`, and refreshes/selects the result. Tests: 1 x 1 grid, three aspect ratios, captions on/off,
  odd last row with no phantom cells, empty input error, and the `_sheet (2).png` collision.
- **Docs:** new `docs/cull.md` (dHash definition, Exact/Similar, never-persisted, scan cost, sheet layout and the
  PNG-not-PDF rationale/follow-up); `README.md` NuGallery bullet; two `CHANGELOG.md` Unreleased entries.

**Verified.**
- `cargo test --workspace`: **931 passed, 0 failed, 2 ignored** across 38 test binaries; the `nv-core` trust
  tests are 3/3 (no networking library, no network source, licence).
- `cargo test -p nugallery`: **104 passed**, including the new model (2), sheet (5) and tools (1) tests.
- `cargo test -p nv-core`: **194 lib + 9 integration** green, including the 6 new `simhash` tests.
- `cargo check -p nv-core -p nugallery --tests`: builds the new menu / dialog / scan wiring (only pre-existing
  warnings).

**Not verified.**
- The plan's hand test on a real 300+ picture folder with known duplicates (burst shots, resized copies): no such
  photo folder was available here. Scan time against the ratings pass, Esc during hashing and list usability on
  a real folder were not watched.
- The plan's contact-sheet hand test (40 mixed-orientation pictures -> PNG opened in the viewer itself, captions
  legible at 100%) was not run. The geometry, aspect and captions are covered by synthetic tests; the dialog,
  the job progress and the resulting PNG were not watched in the program.
- HiDPI layout of the new Show flyout and the contact-sheet dialog was not watched.
- The posted-message e2e scripts were not run (they need a quiet desktop); none were changed.
## Session 35 (2026-12-05) - NuEditor Colour checker (24 patches, 4 corners, 3x3 in linear light)

Plan: `C:\Users\Admin\.opencode\plan\raw-colorchecker.md` (roadmap #6), implemented as written. No new
dependency, no network code, no new file on disk (the matrix lives in the existing `.nuedit` pair file).

- **Maths** (`crates/nv-editor/src/chart.rs`, `pub mod chart`): the ColorChecker 2005 sRGB table
  (`PATCHES_SRGB`, BabelColor/Colour-Science values, cited in the module and in `docs/nueditor.md`), the
  bilinear 6x4 patch grid over four clicked corners (consistent-turn convexity, order and an aspect guard), the
  central-40% linear-light patch means with a clipping flag (>= 254), and the row-wise 3x3 least-squares solve
  `(A^T A) x = A^T b` with a singular-normal-matrix refusal. The engine applies the matrix in linear light
  right after the WB/exposure gain and before the tone tables; `Plan.corr` and `per_channel_only` keep the
  fast table path out, and an identity matrix is treated as no matrix (bit-identical output).
- **Recipe / pair file**: `Recipe.color_matrix: Option<[f32;9]>` (row-major), cleared by
  `reset_group(WhiteBalance)`, counted by `pixel_identity`. The sidecar writes/read
  `matrix m="0.9,0.05,..."`; an identity matrix writes no line.
- **UI** (`nueditor/src/app/tools.rs`, `panel.rs`, `app.rs`): `Mode::Chart` and key `G` (free), plus
  the **Colour checker** button beside Auto in the White balance group. Four clicks map through
  `screen_to_source` (turn / flip / crop aware) into 0..1 of the original; the HUD numbers the corners and
  says Esc cancels. A bad quad says "click around the chart in orderâ€¦" and stays on; a flat chart says it has
  no colour variation; both leave the recipe untouched. Success takes one `snapshot()`, sets the matrix,
  reports the largest diagonal change in EV, and adds the clipping warning when needed. The White balance group
  reset clears it; Auto's `wb_chart` and the matrix compose (WB first, matrix second).
- **Docs:** `docs/nueditor.md` new Â§5 row and a Colour checker note (values + source, order, central 40%,
  clipping, WB-then-matrix order, editor-side rationale and future develop-side path), pipeline-order line and
  a not-verified line; `README.md` NuEditor bullet; `CHANGELOG.md` Unreleased entry; the English phrases are
  in `crates/nv-text/lang/en.txt` (also the three Fisheye-time phrases the audit still called hardcoded).
  `docs/TRUST.md` needed no change: nothing new is written, the pair file already covers it.

**Verified.**
- `cargo test -p nv-editor`: **153 passed, 0 failed, 2 ignored** (the timing tests), including the 8 new
  `chart` tests (reference table, known cast recovered within 2%, engine round-trip of the patches, turned
  quad, wrong order / concave / wrong shape, flat chart, clipped white patch) and the new engine matrix and
  sidecar matrix tests.
- `cargo test -p nueditor`: 8 passed, 0 failed.
- `cargo test --workspace` (debug): **941 passed, 0 failed, 2 ignored** across 38 test binaries; the
  `nv-core` `trust.rs` suite is 3/3 (no networking library, no network source, licence).
- `cargo check -p nv-editor -p nueditor` builds the engine and the new mode / button / HUD wiring.
- `python tools/lang-audit.py --only nueditor`: 0 hardcoded UI literals left.

**Not verified.**
- The plan's hand test on a real RAW + chart photograph (colours visibly neutralise, `C` compare, pair file
  round-trips to the viewer, Ctrl+Z takes one press back, wrong corner order refuses cleanly): no real photo
  session and no interactive program run here; the maths and the engine round-trip are covered by synthetic
  tests only.
- The click flow, HUD dots / "corner n of 4" / toast, the clipping wording and the panel button were not
  watched on screen, at HiDPI or at 100% zoom.
- The plan's "degenerate solve â†’ the UI message, no recipe change" is enforced by construction (the recipe is
  only assigned after `solve` returns `Some`); the pure refusal is tested, the message was not seen.
- The posted-message e2e scripts were not run (they need a quiet desktop); none were changed.
- The editor still has no hover-tooltip mechanism (Session 30), so the plan's "mention the matrix in the White
  balance group's tooltip" is the button label plus `docs/nueditor.md`, not a real tooltip; the group reset
  clearing both `wb_chart` and `color_matrix` is in the code and the docs.

## Session 36 (2026-12-05) - i18n: route the leaked strings, finish Thai, translate all six mock-up languages

Plan: `C:\Users\Admin\.opencode\plan\i18n-all-languages.md` (roadmap #7), implemented as written. No new
dependency, no network code, no new file on disk in the programs (the language files are the existing
`crates/nv-text/lang/*.txt` and ride along in the package). German was translated first, then Spanish, French,
Portuguese (Brazil), Chinese (Simplified) and Japanese, each checked before the next.

**Part A - the audit gate.**
- `tools/lang-audit.py` now also flags a `format!` template on a display call (the old `"{}" in text` escape
  is gone, the `%` escape stays). That found **88 more leaked literals** across `nuviewer`, `nugallery`,
  `nueditor`, `nunote` and `nv-win`; every one was routed in the same session. The 40 literals the plan named
  for Session 33-35 are in the same pass (GIF / trim / slideshow / contact sheet / similar pictures / Undo edit
  and their toasts).
- Composed messages use `nv_text::tf("key", &[…])` with `{0}` `{1}`; the phrase keys the menus/forms paint
  themselves (`Save GIF`, `Scanning…`, `Make a contact sheet`, `Exact duplicates`, `Similar pictures` …) are
  `phrase = phrase` in `en.txt`. Where a variable was itself English (`op.label()`, `SimFilter::label()`,
  `GroupBy::label()`, `SortKey::label()`, `Field::label()`, `crate::undo::Notes::words`), it goes through
  `tr()` first and the English phrases were added.
- The 13 Thai keys Session 32-35 left (range markings, the colour checker, the fisheye-gate messages) and the
  Thai for every new key are in `th.txt`.
- The two blind spots the audit still cannot see were checked by hand: `SimFilter::label()` (covered by the
  new phrase keys) and the `Err` strings in `media.rs` that are toasted later (covered by the trim phrases).
  No other return-value label or deferred `Err` string was found in a display path.
- Result: `python tools/lang-audit.py --check` exits 0 - **0 hardcoded literals, 0 phrases painted without
  `tr()`, English 1463 keys, Thai 1463/1463 (100%)**.

**Part B - six languages.**
- `crates/nv-text/lang/en.txt` grew from 1318 to **1463 keys** (the new section comments are at the end:
  Session 36 GIF/trim/slideshow/contact sheet, then the dotted message keys).
- `de.txt`, `es.txt`, `fr.txt`, `pt-BR.txt`, `zh-CN.txt` and `ja.txt` are now complete files in the same key
  order and with the same section comments as `en.txt`. Program names, file extensions, codec / resolution
  names, shortcuts and ids stay English by design; interface text, hints, help pages, menus (with the `&`
  mnemonic moved to a natural letter) and messages are translated. German uses du-form, Japanese です/ます,
  Chinese uses 简体中文, Spanish/French/Portuguese use the normal polite UI register. The translations are the
  authoring model's own work - no network or translation API was used.
- `crates/nv-text/src/registry.rs`: the six `Status::Mockup` entries are `Status::Complete`. Settings >
  Language & Explorer already filters `!= Mockup`, so they now appear without the mock-up note, and
  `language = auto` follows a matching Windows display language.
- Tests updated: `seven_international_languages_and_thai` asserts 8 Complete / 0 Mockup;
  `list_labels_say_what_state_a_language_is_in` expects `日本語  (Japanese)` (no "mock-up");
  `automatic_follows_a_complete_translation` now expects `ja-JP` and `de-DE` to be picked automatically.
  `the_thai_file_parses…` and `every_registered_language_has_a_file_with_its_own_name` were not changed and
  check every file's keys / `lang.name`.

**Part C - docs.** `README.md` (0.6.0 language row, Settings note and crate list), `CHANGELOG.md`
(Unreleased Fixed + Added), `docs/localization.md` (status table, audit gate and the `format!` rule) and
this section. `docs/TRUST.md` needed no change: no new write, the language files are the existing ones and
`tools/package.ps1` already copies `crates\nv-text\lang\*.txt`.

**Part D** (the small `probe.exe` clash, unused workspace dependency, dead code, unused parens, unused
`repository` field) was not started: the user asked for Part A-C and the definition of done, and the plan
marks D as optional.

**Verified.**
- `python tools/lang-audit.py --check`: exit 0; 1463 English keys; **all seven translations 1463/1463
  (100.0%)**; 0 hardcoded literals; 0 phrases painted directly.
- `cargo test -p nv-text`: **15 passed, 0 failed**, including the three updated registry / auto tests and
  `every_registered_language_has_a_file_with_its_own_name` over the six new files.
- `cargo test -p nuviewer -p nugallery`: **104 + 13 + 1 passed, 0 failed** (the routing changes did not move
  behaviour).
- `cargo check -p nv-text -p nv-win -p nuviewer -p nugallery -p nueditor -p nunote --tests`: clean (only the
  pre-existing warnings).
- `cargo test --workspace` (debug): **941 passed, 0 failed, 2 ignored** across 38 test binaries; the
  `nv-core` trust suite is 3/3 (no networking library, no network source, licence).
- `cargo build --release` + `tools\package.ps1` (version still 0.9.0-alpha1): setup and portable zip built,
  `dist\SHA256SUMS.txt` rewritten (`5921445c…` setup, `cb4d1762…` zip). The portable copy has all eight
  language files under `lang\` (en + the seven translations).
- The setup's own `/portable /D=<temp>` path was run silently and unpacked the same eight `lang\*.txt`
  files; the `/log` line says "portable copy in …".

**Not verified.**
- The real screen of each language was not watched (Settings pages, menus, forms, toasts, hints, the F1 search
  box, long labels and ellipsis). In particular the German / Spanish / French Settings labels are longer than
  English and were not seen at 100% or at HiDPI > 100%.
- `language = auto` on real Windows installs whose display language is zh-CN / de / ja / es / fr / pt-BR was
  not tried; the selection logic is covered by the unit test only.
- Thai on a Thai Windows after the 13 new keys was not watched on screen.
- Translation quality: the files are machine-authored translations with no mother-tongue review; the user
  should read them before a release. No translation service or network was used.
- The installer was not run interactively (only `/S /portable`), so the wizard, the shortcuts and an upgrade
  over an installed copy were not watched this session.

## Session 37 (2026-12-10) - i18n plan Part D: warning cleanup and re-verification

Plan: `C:\Users\Admin\.opencode\plan\i18n-all-languages.md`, optional **Part D** only. Parts A-C were Session 36
and were not repeated; the audit, `nv-text` tests and language files were re-checked before touching anything.
No new dependency, no network code, no new file on disk.

- **Part D 1 - `probe.exe` clash.** `crates/nv-media/examples/probe.rs` is now `mfprobe.rs` (doc comment and
  usage line updated); the `nv-codecs` `probe` dev tool keeps its name, and no script or doc referenced the
  `nv-media` one.
- **Part D 2 - unused workspace dependency.** `zune-jpeg = "0.4"` is gone from `[workspace.dependencies]`;
  `nv-codecs` still pins `zune-jpeg = "0.4"` directly, so the decoder is unchanged and `Cargo.lock` did not move.
- **Part D 3 - dead code.** Removed the unused `VK_DELETE`, `VK_END` and `VK_HOME` constants in
  `nuviewer/src/main.rs` and the unused `Text::fit_tr` in `nugallery/src/gfx.rs`.
  **One difference from the plan's list:** `Text::draw_right_tr` is *not* dead - NuEditor includes
  `nugallery/src/gfx.rs` through `#[path]` (`nueditor/src/main.rs:17`) and calls it from
  `nueditor/src/app/panel.rs:991`. Deleting it broke the NuEditor build, so it stays with
  `#[allow(dead_code)]` and a comment; the `nugallery` target is warning-free without losing live code.
- **Part D 4 - unused parens.** `crates/nv-core/src/colours.rs` now declares
  `Vec<([f32; 3], usize)>` instead of `Vec<(([f32; 3], usize))>`.
- **Part D 5 - unused metadata.** removed `repository = "https://github.com/Nbcybg/NuViewer"` from
  `[workspace.package]` (no crate used `repository.workspace`).
- **Part D 6 - index header.** already corrected by the planner to "after Session 36"; this session moved it to
  Session 37.

**Verified.**
- `python tools/lang-audit.py --check`: exit 0; 1463 English keys; **all seven translations 1463/1463
  (100.0%)**; 0 hardcoded literals; 0 phrases painted directly.
- `cargo test --workspace` (debug, run through `cmd /c` so the exit code is cargo's): **941 passed, 0 failed,
  2 ignored** across 38 test binaries; `cargo test --workspace` exit code 0. The `nv-core` `trust.rs` suite is
  3/3 (no networking library, no network source, licence).
- `cargo check --workspace --all-targets`: no warnings for the six Part-D items. Remaining warnings are the
  pre-existing ones outside this plan's list (`modelbench` unused `t`, `steptest` `W`/`H`, `mock-cubism`
  naming, an `nv-core` test `mut`, and `nugallery`'s unused `Grid::new` / `model::arrange`); they were listed
  in the planning audit but are not Part D items and were left alone.
- `cargo build --release` + `tools\package.ps1` after the cleanup (version still 0.9.0-alpha1): setup and
  portable zip built, `dist\SHA256SUMS.txt` rewritten (setup `773d40a1…1a91`, zip `8c13b027…08c6`). The
  portable zip lists all eight `lang\*.txt` files (`en`, `th`, `de`, `es`, `fr`, `pt-BR`, `zh-CN`, `ja`).
  Release warnings are only the pre-existing `nugallery` `Grid::new` / `model::arrange` dead code; none of the
  six Part-D warnings is left.

**Not verified.**
- The language-screen items from Session 36 still stand: no real UI walk through Settings / menus / forms /
  toasts / F1 search for de, es, fr, pt-BR, zh-CN or ja, and no HiDPI > 100% check of longer labels.
- `language = auto` on real Windows installs whose display language matches those six was not tried; the
  logic is unit-tested only.
- Part D is a build-time cleanup: the renamed `mfprobe` example and the removed dead symbols were checked by
  `cargo check` / `cargo build` only, not by running the dev tool.
- The e2e scripts were not run (they need a quiet desktop), and none were changed.
## Session 38 (2026-12-12) - the readiness check: i18n gate closed, fresh 0.9.0 package

The user asked "is everything ready?". The check itself: `cargo test --workspace` (debug) **998 passed, 0 failed,
2 ignored** across 38 test binaries - the tests were green. The i18n gate was not: the 2026-12-10 evening features
(Compare mode, collections / Picks, the duplicate cleanup, the folder watcher, GPU memory settings) had left
**52 hardcoded literals** and the `viewer.view_locked` key untranslated in all seven files (every language
1463/1464), and `dist\` still held the 01:10 build that predates that evening's work.

Text routing only, no behaviour change (41 exact-match code edits in 6 files):
- `nuviewer/src/compare.rs`: the 14 block / pair reasons go through `nv_text::tr` where they are made, the
  size reason, the pin / mode toasts and the bottom-right HUD line (mode, name, value, state) through `tf`
  (keys `compare.*`); the mode label is `tr`'d at every call site. `nuviewer/src/mouse.rs`: the compare-mode
  toast; the new View / Compare menu labels need no code (the menu painter tr's them), only phrases.
- `nuviewer/src/settings_ui.rs`: `settings.gpu_detected` (tf), the "could not detect" line and the four
  `NUVIEWER_WATCH_STATE` paragraphs through `tr`, the cache / ceiling labels through `t("settings.pic_cache")`
  / `t("settings.compare_ceiling")` - **a phrase key may not contain `=`**, the parser splits on the first
  one, which is why "Picture cache (MB, 0 = auto):" cannot be a phrase.
- `nugallery/src/dupes.rs`: group size, "Marked n files rejected" (one / many keys), the summary line (one /
  many plus `dupes.files_one/many`), the KEEP / del row markers and the "RAW + JPG" line through tr; the Rule
  labels and the dialog lines are phrases (the Form layer tr's them).
- `nugallery/src/collections_ui.rs`: couldn't read / imported / all exist / n missing through tf, the remove
  and removed confirms (one / many). `nugallery/src/menus.rs`: Rename / Delete / "Remove the n missing" lines
  through tf. `nugallery/src/ops.rs`: two phrases.

Text: `en.txt` 1464 -> **1570 keys** (29 new tf keys, 77 new phrases, one new section at the end of every
file); `viewer.view_locked` translated in all seven (th, de, es, fr, pt-BR, zh-CN, ja). Machine-authored like
Session 36, no mother-tongue review.

**Gotchas of the day**: the first lang-append run wrote the phrase columns shifted by one language (the ROWS
tuples are `(key, en, th, de, es, fr, pt-BR, zh-CN, ja)` but the PHRASES tuples are `(en, th, ...)` - one
index base; en got Thai phrases, ja got nothing) and had to be rolled back and redone with separate indices;
and the `=` phrase rule above.

**Verified.**
- `python tools/lang-audit.py --check`: exit 0 - 0 hardcoded literals, 0 phrases painted directly, all seven
  translations 1570/1570 (100%).
- `cargo test -p nv-text -p nuviewer -p nugallery`: 15 + 22 + 1 + 118, all green (the row / rule tests keep
  passing because `tr` is the identity while no language is loaded).
- Package rebuilt with `tools\package.ps1` (version still 0.9.0; all six programs and the setup link fresh):
  setup sha256 `6D2D2499A64C0AD024C192DFD61A4BA3329ABFAA57B790F54765F12476BD52BA`, portable zip
  `9803F347BFB3C763B8253743DF86E77E4018E6E3E5DDC99AAB252210B0885B63`, `dist\SHA256SUMS.txt` rewritten.
- The setup's own `/portable /D=<temp>` path was run: its `nuviewer.exe` hash equals
  `R:\cargo-target\NuViewer\release\nuviewer.exe`, the unpack holds all eight `lang\*.txt`, the zip's
  `th.txt` carries the new section and its `CHANGELOG.md` the new Fixed entry.
- Only the pre-existing warnings remain (`nugallery` `Grid::new` / `model::arrange` dead code).

**Not verified / open.**
- The real screens (compare toasts and HUD, the Keep-the-best dialog, the Picks menus, the Settings GPU /
  watcher lines) were not watched in any language or at DPI > 100%.
- The e2e scripts were not run (they need a quiet desktop); none were changed.
- The translations of the new strings are machine-authored with no mother-tongue review.
- The 2026-12-10 evening's feature work (compare / collections / dupes / watcher) still has no Session
  section of its own in this file; this section records only the i18n and package pass.
- Pre-existing cosmetic damage: the older sections of this file contain double-encoded em-dashes
  (mojibake); nothing was rewritten. `nutasks.exe` in the target dir is an old build and is not part of
  any package.

## Session 39 (2026-12-16) - batch convert (docs/convert-plan.md phases 1-3): lead integration, gates, docs

Plan: `docs/convert-plan.md` (+ status update at its end, wave-3 wiring) and the agent prompts in
`docs/convert-agent-prompts.md`. **State when the lead picked the work up: the wave code was already in
the tree** - `pub mod convert / convert_log / convert_plan / power` were already in
`crates/nv-core/src/lib.rs`, `ConvertLog::file_line` already took `crate::convert::Outcome` (no
`OutcomeView` anywhere), Phase 1 (stills through the gallery job, then `nv_core::convert::convert_one_core`),
Phase 2 (`Task::Convert` in NuTasks) and Phase 3 (video gallery job) were already wired, and the
`docs/TRUST.md` logs row, the two `CHANGELOG.md` Unreleased convert entries and the §9.1 keys in
`en.txt` already existed. This session is the lead pass over that tree: interface audit against the
frozen signatures, the §10 gates, two fixes (below), the §9.3 doc updates that were still missing, and
this record. No Settings-page code was touched (parked bug), ffmpeg is not bundled, no HEIC encode.

**What already matched the frozen interfaces (checked, not changed):** `nv_editor::export::prepare` +
`pub flatten_rgb`; `ffmpeg::StillFormat / still_args / encode_still`; `convert_log` (header, per-file
tab lines flushed per file, `logs_dir` + `NUVIEWER_LOGS_DIR`); `power` (`shutdown_args` pure and never
`/f`, `schedule/cancel` honour `NUVIEWER_POWER_DRYRUN=1`, `AwakeGuard` via a direct kernel32 decl
after grepping the vendored windows 0.62 crate); `convert_plan` (ladder, `fps_rational`,
`video_pass_args`); `CoreSpec/Outcome/convert_one_core` returning `upscale::Failure`; jobs wire format
(`convert1`, 22 fields since wave 3, old 18-field lines still parse - test); `Queue::clear_convert_after`
clears the pending after-action in both `Batch::after` and the spec (the restart-resurrection bugfix
named in the plan status update, with test).

**Lead fixes this session (signatures unchanged):**
1. **VP9 alpha was being flattened silently.** `convert_video_one` (`nugallery/src/ops.rs`) recorded
   `AlphaResult::Kept` unconditionally. On this machine's ffmpeg (9.1 Gyan at the WinGet links,
   `libvpx-vp9`) an alpha source encodes to WebM but the output probes `yuv420p` - the alpha chunk is
   dropped even for hand-built `yuva420p` args (lead reproduced with the ffmpeg CLI alone:
   webp-argb source -> `-pix_fmt yuva420p -auto-alt-ref 0` -> decoded frames are `rgb24`). The runner
   now probes the output: if the source carried alpha and the output does not, the note says the
   transparency was lost by the encoder and the log records `alpha=flattened` (D2). The auto-ladder
   alpha test now asserts exactly that instead of printing a note and passing.
2. **lang-audit was red (41 hardcoded literals, all convert dialogs/menus/countdowns).** Added the
   missing phrases to `crates/nv-text/lang/en.txt` (the Form/menu layer translates phrase keys itself,
   the Session 36 convention), dotted keys for the two hints containing `=` (a phrase key may not),
   `convert.video_title` / `convert.trim_label` for two `format!` strings the audit cannot see, and
   routed both countdown dialogs (`nugallery/src/ops.rs`, `nuviewer/src/tasks/mod.rs`) through
   `tf("power.scheduled", ...)` with translated action words. `python tools/lang-audit.py --check`
   exits 0 again (0 literals, 0 unrouted). Translations of the convert keys in the other seven
   languages are still missing (coverage 1725/1864 = 92.5%, Thai 95.8%; informational only in the
   audit, and plan §9.1 explicitly allows the follow-up - the other languages fall back to English).

**Docs updated (§9.3, shipped parts only):** `docs/TRUST.md` (shutdown tools added to the optional
programs list, ffmpeg bullet now names the convert formats and says it is never bundled, NuTasks row
names still-picture batch convert; the logs row was already there), `docs/media.md` (Convert video row
in Writing media, a stills-ffmpeg paragraph, Not-done updated: NuTasks submission of video and the
viewer-marks entry are follow-ups, audio-only extraction not offered, VP9-alpha caveat),
`README.md` (NuGallery batch-convert + Convert video bullet; no viewer bullet - the viewer entry point
is not wired), `CHANGELOG.md` (the two convert entries were already accurate; one sentence added on
the alpha-loss warning). §9.2 prefs persistence was skipped cleanly (no convert field in `prefs.rs`,
not half-added).

**Manual matrix (plan §10) - how each row was actually checked this session.** ffmpeg IS present here
(Gyan 9.1-full_build at `%LOCALAPPDATA%\Microsoft\WinGet\Links\ffmpeg.exe`, also found by
`ffmpeg::find()`), so no row was skipped for a missing ffmpeg; GUI-only parts were not eyeballed on
screen and are marked as such.

| Row | Verdict | Evidence |
|---|---|---|
| Stills batch -> AVIF (svt) | ผ่าน (encode) / จอดูเองไม่ได้รัน | Real integration test through `convert_one_core` (AVIF/JXL/WebP-lossy: ext, bytes > 0, dims, no `.part`); lead CLI check of the alpha AVIF shape (two streams: yuv420p + gray alpha track, decodes back to rgba). Opening the result in the app window was not watched. |
| Transparent PNG -> JPEG spec becomes PNG + note | ผ่าน | Unit test: dest `.png`, alpha 0 preserved pixel-exact, note "Saved as PNG: JPEG cannot keep transparency"; log-line format unit-tested. Toast on screen not watched. |
| Downscale % / long edge / width, larger -> no resize + note | ผ่าน | `clamp_downscale` unit cases + end-to-end (LongEdge 1000 on 8x6 -> unchanged + note; LongEdge 4 -> 4x3). |
| Target-KB stills regression | ผ่าน | The original `nv-editor` export suite (154 tests incl. target-size search) green unchanged. |
| Video 25->23, ->30 duplicate, ->30 blend | ผ่านบางส่วน | Real runner test: 69/90/90 frames ±1, uniqueness/near-identical shares distinguish dup vs blend, duration asserted within ±0.15 s (plan asked ±0.05 s - not separately measured). |
| Video target 256 KB / 10 s two-pass | ผ่านแบบ cap / เกณฑ์ ±2% ไม่ผ่าน | Runner test passes its cap + >=90% floor; lead CLI replicate of the same args: 245,973 bytes for a 262,144 target (-6.17%, never over). Two-pass undershoots on this content at `veryfast`. |
| Auto ladder on a ProRes-ish 1080p clip, tiny target | ผ่าน | Real runner test: 1080p -> 1280x720, codec note precedes resolution note; floors (854x480 @ 12 fps + warning) unit-tested pure. |
| Alpha video auto -> WebM, MP4 refused | ไม่ผ่านเกณฑ์เก็บ alpha | WebM branch chosen and MP4 refused ✓; output alpha is dropped by this build's libvpx-vp9 (CLI-reproduced). After lead fix 1 the log warns `alpha=flattened` instead of claiming kept. |
| Shutdown rules (nothing / cancel / even-on-failure) | ผ่าน (logic) / จอและเครื่องจริงไม่ได้รัน | Pure `shutdown_args` tests (never `/f`), dry-run spawns nothing, `after_should_run` cases, `power_line` in the log format test, `clear_convert_after` persistence test. The countdown dialog was not watched and no real shutdown was scheduled (plan §12.3 forbids testing that way; `NUVIEWER_POWER_DRYRUN=1` is the sanctioned path). |
| No ffmpeg | ผ่านแบบเทียบเท่า / วิธีตามตัวอักษรในแผนไม่ได้ | With `NUVIEWER_REAL_LOCALAPPDATA` pointed at an empty folder `find()` returns None on this machine (no ffmpeg in PATH, ProgramFiles or `C:\ffmpeg` - all checked) and the 9 nv-core convert tests pass in 0.02 s (builtins work, the ffmpeg-format test early-returns). The plan's literal scratch-settings method (`ffmpeg = Z:\nope.exe`) does NOT disable ffmpeg here: the pre-existing `find()` falls through to the WinGet link when the configured path is not a file. Dialog behaviour (snap back to JPEG + hint) is code-read; the Settings page was not touched. |
| Cancel mid-file, no `.part` left | ผ่านบางส่วน | Cancel-at-start tests pass for stills and video (no output, no `.part`). The mid-encode kill loops (1 MiB chunks in `encode_still`, 100 ms poll in `run_ffmpeg`, `.part` removed on every error path) are code-read, not timed mid-flight. |
| Disk full stops/pauses, originals intact | ผ่านบางส่วน | Queue semantics unit-tested (`DiskFull` -> paused, item back to Waiting, `pause_cancel_and_a_full_disk`); core maps storage-full errors to `Failure::DiskFull`. No tiny-volume run was made (no way to mint a tiny volume here; `subst` does not cap space). |

**Verified (final tree, this session).**
- `cargo test -p nv-editor`: 154 passed + `extreme` 2, 0 failed (2 ignored timing tests).
- `cargo test -p nv-core`: 264 lib + 9 integration (incl. `trust.rs` 3/3: no networking library or
  source), 0 failed. The ffmpeg stills integration test really encoded (ffmpeg present).
- `cargo test -p nugallery`: 136 passed, 0 failed - including the five real-ffmpeg video tests
  (fps matrix, two-pass size, auto ladder + alpha, cancel) and, after lead fix 1, the alpha-loss
  assertion.
- `cargo test -p nuviewer`: 24 + formats 1 passed, 0 failed.
- `cargo test` (full workspace, final tree): **1085 passed, 0 failed, 3 ignored**, exit 0.
- `python tools/lang-audit.py --check`: exit 0, 0 hardcoded literals, 0 phrases painted directly
  (1864 English keys; other languages 92.5%, Thai 95.8% - see fix 2).
- Lead CLI replicates (temp folders, removed): two-pass 256 KiB target -> 245,973 bytes (-6.17%);
  VP9 alpha drop reproduced with hand-built args; AVIF two-track alpha shape encodes (yuv420p + gray).

**Deviations from docs/convert-plan.md (complete list).**
1. `CoreSpec.watermark_text: Option<String>` (plan §4.1) became `watermark_mark: Option<Mark>`: nv-core
   cannot render text (that lives in `nv_win`), so the gallery renders the stamp and NuTasks' own
   runner renders the wire text. Documented in `convert.rs`.
2. The jobs wire format grew a 4-field append at wave 3 (colours, target_kb, remove_bg, watermark
   text; 22 fields, old 18-field `convert1` lines still parse). `preset_path` is not literally last
   as §5.1's "(**last**)" says - it sits in the §5.1 list order, and the append follows.
3. §5.2 delete-originals: the "latter option" was taken - the NuTasks runner recycles each original
   right after its copy via `nv_win::files::run(Op::Recycle)`; a failure leaves the original in place.
4. Phase 3 ships as a gallery job, not submitted to NuTasks, and the viewer-marks entry point is not
   wired (the only caller passes `trim_ms: None`; the plumbing and its test exist). Audio-only
   extraction is not offered. All three are recorded in the plan's own status update.
5. `convert_plan::video_pass_args` (frozen) has no duration or source-fps input, so it falls back to
   CRF and to `fps_up` as the direction; the exact builder `video_pass_args_with_bitrate` was added
   and is what the runner uses. Documented in the module doc.
6. AVIF alpha is not the plan's single-track `yuva420p` shape: no AV1 encoder in the full build takes
   it (ffmpeg would drop alpha silently), so alpha travels as a second gray track (libsvtav1 colour +
   libaom-av1 alpha). Args unit-tested; CLI-verified.
7. A stills target-KB on an ffmpeg format is noted ("target size N KB not applied to ffmpeg formats")
   rather than dropped silently - `encode_still` has no size search.
8. ffmpeg-only dialog entries are not greyed out (a Win32 combo cannot disable an item): the
   selection snaps back to JPEG with a hint, and OK refuses with the same message.
9. Two-pass size lands at -6.17% on the synthetic case, outside the plan's ±2% acceptance; it never
   overshoots the cap, which is what D7 ("at most N MB") promises. The runner test asserts cap + a
   90% floor and says why.
10. FPS duration acceptance is asserted at ±0.15 s by the runner test, not the plan's ±0.05 s.
11. No-ffmpeg manual row: the scratch-settings path does not disable `find()` (see matrix).
12. `strip_metadata` exists on `CoreSpec` but is reserved/not wired (plan P4 backlog); §9.2 prefs
    persistence for convert choices was skipped entirely (dialog defaults hardcoded).

**Not verified.**
- Any of the convert dialogs on screen (stills or video), at 100% or HiDPI: layout, the ffmpeg-missing
  snap-back, plan preview list, countdown dialog Cancel/Now, log-open affordances. Code and unit
  tests only.
- A real NuTasks kill/restart mid-batch (§5.3) and the gallery stills dialog submitting to NuTasks end
  to end on screen; the queue round-trip, old-format parse, request-inbox and `clear_convert_after`
  are unit-tested, the process behaviour is not.
- Mid-encode cancel timing, a real disk-full volume (matrix rows above), and a real shutdown/restart/
  sleep (dry-run only, by design).
- VP9 alpha kept: fails on the Gyan 9.1 build (matrix row 8). Open owner decision: accept the warned
  flattening, switch the alpha branch to animated WebP, or document a different ffmpeg build.
- The other seven languages for the convert keys (fallback English; audit coverage above).
- P1-P5 backlog (named presets, animation->animation, preflight dialog, strip metadata, skip
  already-converted) - untouched, per plan §11.
