# Changelog

Notable changes to NuViewer, newest first. Details and measurements for each round of work are in `HANDOFF.md`.

## 0.10.0-alpha2 - 2026-12-21

### Added
- **NuEditor: Position X / Y after Zoom and a Fisheye centre, and heal strokes you can manage.** The picture can be moved after Pitch / Yaw / Zoom (100 = half the canvas), the Fisheye distortion has a centre, and every heal / clone / remove stroke is listed in the Heal group with a feather slider, an on / off box and an x; old pair files keep their old soft edge, and each change is one undo step.
- **NuEditor: each heal stroke has an opacity.** Every clone, heal, remove, patch and red-eye stroke is mixed with the picture under it by its own opacity (0 = nothing, 100% = the repair as it is), set with an Opacity slider beside Feather - for the next strokes or for the stroke picked in the list, whose row shows it ("Heal 3 · 60%") - and kept in the pair file, where old files read 100%; each change is one undo step.
- **A Microsoft Store package (MSIX).** `tools\package-msix.ps1` builds it from the release programs; `docs/store.md` has the steps and the texts to paste. In the Store version Windows manages the file types and *Start NuQuick when I sign in*, and no camera driver is installed (that stays in the version from the website).
- **A privacy policy**, `docs/privacy.md` (English and Thai): what the programs keep on your PC, what can use the Internet only when you start it, and how to delete everything. `docs/TRUST.md` now names every program NuViewer can start, including the two that download something when you ask for it (winget, Zadig).
- **More columns in NuGallery's details view:** Dimensions, Length, FPS, Frames, Codec, Tags and Rating beside Size, Type and Modified. Right-click the header to show or hide them (kept for the next start), click a header to sort by it; a narrow window drops the less important ones. The details are read in the background, the rows on screen first; what is not known stays empty and sorts last, and online-only OneDrive files are not downloaded for it.
- **NuGallery searches subfolders and the whole computer too.** A button at the search box chooses where: this folder (filters while you type, as before), this folder and its subfolders, or every fixed and removable drive. Results appear while the search runs, with the folder of each file; the status line counts folders and hits, `Esc` stops and keeps what was found, a second `Esc` or Back returns to the folder. Folders that cannot be opened are skipped and counted. Nothing is written to disk (no index), network drives are left out, and online-only files are not downloaded.
- **Advanced search in NuGallery** (`Ctrl+Shift+F`, the Edit menu or the button at the search box): name words and words to leave out, types and extensions, size, date, dimensions and shape, rating, label, tags, and length, fps and codec for video and sound. All of them combine, and work in all three places to search; the status line shows what is in force, with a ✕ to clear it.
- **A memory use choice in Settings (Viewer page):** *Low* keeps only the next picture ready (256 MB picture cache), *Balanced* (the new default) 2 ahead and 1 back (at most 768 MB), *Fast* the old 8 neighbours and recent pictures (the card's automatic size), and *Custom* Balanced with your own cache size in MB. The recently seen pictures kept in memory follow the same choice (none / a quarter / half of the cache), read mode keeps fewer spreads too, and a minimised viewer window gives every picture back except the one on screen (a slideshow or a video keeps running).

### Fixed
- **The Settings window drew its pages on top of each other** after a few page changes or after scrolling a page. Every page is drawn on a clean background now; `e2e-settings-size.ps1` compares each page with a clean picture of itself after many page orders (it looked at the wrong pixels before and missed this).
- **A window that should come to the front stayed behind another program:** NuViewer, NuGallery, NuEditor and NuImporter hand the front to each other before the old window closes, also when the new program starts slowly or is already running.
- **A maximized viewer opened from the gallery drew only in the top left corner**, the rest stayed black, until it was resized. The size change that arrives while the viewer starts is no longer lost.
- **The viewer window turned white and stayed white when Windows restarted the graphics driver** (seen on one PC about 2 s after leaving fullscreen with *HDR output = float*). NuViewer makes a new graphics device by itself now and puts everything back: the picture with its zoom and turn, the panels, the film strip, a video at its position, a 3D model. When the driver stops twice within ten minutes while the HDR buffer is in use, HDR output is switched off until the next start (or until you change the setting).
- **NuGallery, NuEditor and NuImporter come back after a graphics driver restart too.** NuGallery keeps its folder, selection, scroll position, search and preview; NuEditor keeps the open picture, every unsaved edit and the undo history, and writes nothing to disk for it; NuImporter keeps its session and goes on with the live picture. Each says once that the driver was restarted.
- A `settings.ini` saved with a byte order mark (Notepad: "UTF-8 with BOM") no longer loses its first line.
- **The scroll bar of the film strip in NuViewer can be used:** drag the thumb, or click above / below it to go a page. It was only a picture before.
- **The menu bar follows the pointer:** with a menu open, moving over another title opens that one, and Left / Right do the same from the keyboard. A click that closes a menu no longer reaches the picture behind it (which could pan, zoom or go fullscreen). NuViewer, NuGallery and NuEditor.
- **"Plugins folder" in NuViewer and NuGallery opens the folder.** The command did nothing before.
- **NuEditor's histogram was empty when a picture was opened** (it appeared only after cycling `Y`): the graph measured before the GPU is ready is kept and uploaded as soon as it is, for Histogram, Parade and Vector alike.
- **A gamma of 0 or less turned the whole picture black.** Every way of setting it (slider, typing, pair file, preset) is held at the lowest usable value (0.2).
- **The key hints under Reset all / Save… in NuEditor were cut in half at 1280x800.** Both lines fit at every scale now.
- **Saving a preset ignored the folder chosen in the dialog.** It saves where the dialog points (adding `.nupreset` when missing), asks before replacing an existing file, and a preset saved outside the presets folder still loads for the session.
- **Exporting a TGA wider or taller than 65535 px wrote a broken file.** It is refused with an error, like JPEG already was.
- **A picture that is not there opened as a black window in NuViewer.** Its folder opens on the first picture with the same error card a broken file gets, naming the file that was not found; Next / Previous carry on and any key dismisses it. An empty folder is a card ("No pictures here", drag pictures or Ctrl+O, G for NuGallery) instead of a black window, and the title is translated.
- **The error card only points at `docs\error-codes.md` when that file is next to the program**, and the portable package ships it (the installer payload does not yet).
- **The F1 help in NuViewer and NuGallery is readable now:** an opaque panel in the skin colour, a `key | what` table grouped by topic, wrapping text, a search box, and credits / licences on a second page (Tab, or C in the gallery) with the links still clickable.
- **Keys pressed while help is open no longer act on the pictures behind it** (Delete, F2, Ctrl+X/V … are swallowed).
- **E in the viewer says "NuEditor (nueditor.exe) was not found next to this program"** instead of opening a useless editor mock-up; the mock-up is gone.
- **NuGallery unpacks every selected archive, not only the first.** They go one at a time (each asks its own password), a cancelled one is counted and the next goes on, and a summary toast says what was unpacked.
- **The NuGallery menu says "Import photos… (NuImporter)"** - the ", mock-up" is gone.
- **NuGallery's light skins:** the toolbar follows the skin's palette and the hint / toast boxes use the panel colour with readable text (Azure had dark buttons and grey on grey; the four checked skins measure 4.5:1 or better).
- **Broken and empty files in NuGallery get a red ⚠ badge**, and the hover hint shows their error code and what it means (e.g. NV-3001) from the one decode attempt, not a new one per frame.
- **A key override that clashed with another command's default is no longer dropped silently:** the user's key wins and the default that lost it is gone.
- **A temporary read error can no longer empty the task queue.** Only "not found" means empty; otherwise NuTasks retries, and if the queue still cannot be read it says so and starts nothing instead of overwriting it. A damaged queue is kept as `queue.bad-<time>`.
- **7-Zip exiting with 2 after writing some files is reported as a partial unpack** with 7-Zip's reason (a wrong password still says password) instead of counting as success.
- **NuNote's menu bar follows the dark or light skin** instead of the system's light bar over the dark editor.
- **The e2e-ux-extra submenu check no longer fails at menu scale 1.5 / 2.0.** It was the test (the real pointer could change the selected row), not the menu; it picks Zoom by its letter now, like section [2].
- **The website shows 0.10.0-alpha1** on the front page and in its changelog.

### Changed
- **NuImporter no longer uses Canon's EDSDK.** Canon bodies go through the bundled libgphoto2 + WinUSB like every other brand, because EDSDK locks the camera to Canon's EOS Utility, so NuImporter could not use the camera while it was installed. A camera whose USB interface another driver holds now says that it needs the WinUSB driver.
- **The file types list is a table:** the name of each format and its extensions stand in two columns, at the same place in every row, in Settings, in Setup and in *NuViewer file types*. Extensions are never cut in the middle (`.mp4 .m4v +26`), and resting the pointer on a row shows all of them.
- **The Settings pages are tidier:** the same gap between all groups, two lines for texts that were cut off, the keys and the external programs in straight columns, what a file name may hold under its box ("You can use: {name} {time}"), and the tops of Thai letters in group titles are no longer cut.
- **Thai Settings:** about 50 texts that had stayed English are translated (file types, canvas, HDR, 3D shading, filters, the list of keys), and the *Remove* button of the external programs reads เอาออก.
- **NuGallery's details view reads name, type, size, date** (the type stood behind the size before). Sizes line up on the right, dimensions on the "×", fps and lengths on the decimal point, and there is always room between two columns.
- **NuGallery's toolbar and Advanced search are lined up:** one gap between all buttons, buttons as wide as their text in every language (the Thai *Pin* did not fit), new icons for the three views, one grid for all fields of the search window, and "1 item" instead of "1 items".
- **The new help, viewer, gallery and task texts are in the language files** (198 phrases with their Thai; the other languages fall back to English as before). One 3D help line that contains `=` is still English until it is reworded.

## 0.10.0-alpha1 - 2026-12-17

### Added
- **NuGallery batch convert grew up (phase 1).** The convert dialog now writes AVIF, JPEG XL and lossy WebP through your own ffmpeg (the entries stay disabled with an explanation when ffmpeg is not installed; the seven built-in formats need nothing), keeps transparency instead of flattening it silently (a format that cannot store alpha falls back to PNG with a note, or flattens on white/black when you ask), downscales by percent / long edge / width / height (never up), and can write a complete log of the run (`%LOCALAPPDATA%\NuViewer\logs`) and shut down, restart or sleep the PC when the batch is done — with a countdown you can cancel, and only running when nothing failed unless you ticked otherwise. One-click presets keep their old behaviour. Batches run in NuTasks in the background (they survive closing the gallery and resume after a restart).
- **NuGallery converts video (phase 3, gallery job).** Tools / Batch / More > *Convert video…* transcodes selected clips through your own ffmpeg: Automatic mode plans each file from its probe (efficient codec first, then resolution, frame rate and audio bitrate down the ladder, with every step explained in the dialog and the log; Compatible ends at H.264 for widest playback, Quality at H.265), Manual mode takes codec/container/size/fps/audio verbatim with live warnings. A file-size target ("at most N MB") is met by two-pass encoding and verified against the result; frame rate can be dropped (25→23) or raised by duplicating, blending or motion-interpolating frames without changing the duration or the sound. The same log, awake guard, after-job power action and recycle-originals rules as stills apply. Extracting an audio-only file is not offered yet; video batches run as gallery jobs while still-picture batches go through NuTasks. If an ffmpeg build drops a clip's transparency anyway (the Gyan 9.1 `libvpx-vp9` does), the log says the alpha was flattened instead of quietly keeping the claim.
- **Batch convert can skip pictures that are already converted.** A new check box in the convert dialog: when the exact output name already exists (same picture, suffix and format, next to the source or in the chosen folder), that picture is left alone instead of being written again as a " (2)" copy. The run log gets a `SKIP` line per picture, the summary counts them as skipped, and a skipped file never has its original recycled even with delete-originals on. The option travels with the job to NuTasks like every other dialog field.
- **NuImporter reads the Windows clipboard history instead of copying to a temp folder.** Copying a picture (or files, in Explorer) anywhere puts it in Windows' own clipboard history — up to 25 items kept by the system in RAM, whether or not NuImporter was open. The Clipboard tab reads that history through the official `Clipboard.GetHistoryItemsAsync` WinRT API on a worker thread (no hook, no polling, no disk writes to capture: the clipboard sequence number is the only thing watched, and a read only happens when it moves, when the tab is entered, or on Paste); each picture's encoded bytes are then held in RAM on the film strip (the tab shows the RAM they use), files by reference to their real path. From the strip the user manages them by hand: copy one back to the clipboard, keep it (green dot — kept items survive both clears), remove it (`Delete` or the picture menu), or bulk-save everything to the destination folder — under the original file names or the name pattern (now with an `{original}` token) and format in force, switchable on the tab — with *Save all + clear* clearing the saved ones from the strip afterwards and *Clear* discarding without saving. Drag-and-drop from Explorer, a browser or anywhere else takes items into the strip the same way, in RAM. If Windows refuses the history read (history off, or access denied), Paste falls back to taking the clipboard's current item alone (`NUIMPORTER_NO_HISTORY=1` forces that path, as the e2e clipboard scenario uses). The Clipboard tab drops the parts that do not apply (the metadata/keywords/image-information sections and the "when a picture arrives" choices; format and quality remain, governing bulk save). Restarting the app forgets the taken items, like Windows' own history; the system history itself is untouched.
- **NuImporter records video from a cable camera, and gained keys, tooltips and error codes.** The Camera card's video button recorded only a webcam (UVC) stream; for a libgphoto2 camera it now records the live view the same way (one long-running `gphoto2 --capture-movie` process, frames decoded and written to MP4 with real timestamps in the output folder, `.mp4` joining the film strip; `V` toggles, and leaving the tab or closing finalises the file). The window has a full shortcut set (`F1` lists it; camera-tab keys: `Space` shutter, `V` video, `L` live, `A` autofocus, `,`/`.` focus steps) — and every key can be remapped in Settings > Mouse & keyboard (the `NuImporter:` rows), with the tooltips following the bindings in force, hover tooltips on every control after a short rest (the gallery's hint pattern), and `NV-xxxx` codes on its failures — import, camera and recording problems are the new `NV-9001`…`NV-9009` family in `docs/error-codes.md`.
- **NuImporter spot autofocus sets the point it was given.** Right-clicking the live picture used to throw the coordinates away and always focus the centre while claiming the body had no AF-point setting. It now maps the click back through the fitted image, the view turns/flips and the digital zoom (marked with brackets on the picture), probes the body once for an AF-point setting (Nikon `changeafarea`, Canon FlexiZone `eoszoomposition`), sets it and then drives AF; a body with neither still focuses the centre, with `NV-9005` saying so.
- **NuImporter composition guides and a save-to choice.** The Overlay card's thirds switch is now a 13-guide cycle over the fitted picture — rule of thirds, golden section, golden triangles, harmonious triangles, spiral section, golden spiral, center, diagonal, bow, S curve, circle, radial — flippable left-right and top-bottom (card buttons or `G` / `Shift+G` / `Ctrl+G`). Shoot Mode gains **Save to** (PC only / Card only / PC + card), wired through EDSDK `SaveTo` (1/2/3) and gphoto2's `--capture-image` / `--keep` / download, with the card asking for `capturetarget=Card` best-effort; card-only captures import nothing and say so.
- **NuImporter got a hand-drawn window.** The old grey Form window is replaced by a dark studio layout like NuEditor's and NuGallery's: a source tab bar under the title bar (Screen / Clipboard / Files / Camera, icon over name; the left panel shows the chosen tab's sources — the Clipboard tab also reports what the clipboard holds now, the Camera tab the watched folder and the cameras Windows finds — with the output and activity sections below on every tab), a live preview in the middle (the picture's source, time, file name and size under it, right-clicking the preview or a thumbnail opens the picture menu there — open in NuViewer, edit in NuEditor, share, extract frames, copy picture / file path, show in Explorer, previous / next picture — with entries that cannot act on that picture dimmed; double-clicking a thumbnail opens its file in NuViewer beside the importer; the preview itself is a small viewer now — pictures decode whole with their EXIF orientation and ICC for the GPU (portraits stand upright, a longer edge over 4096 is scaled down), wheel/drag/double-click zoom and pan, [-]/[%]/[+] with a FIT/% readout in the info bar, and arrow/Home/End stepping through the strip) over a film strip of the session (click to preview, wheel to scroll; it follows the newest picture until an older one is picked, and the left panel logs the arrivals). In the Camera tab the preview is live: the watched folder's newest picture appears at once under a LIVE badge naming its source, clicking a thumbnail pins that still (clicking it again, or the badge, returns to live), and with only a folder to watch the shutter is dimmed with a note that it lives on the camera. Both side panels collapse to a 12 DIP grab edge at their divider arrows for the session, the centre taking the freed width while the film strip and status bar stay (the right panel's shutter floats over the preview instead, in Camera mode). In the Camera tab the right panel becomes scrollable, collapsible camera cards — Exposure Evaluation (the live or still picture's RGB histogram, the −2…+2 zone scale and its clipped percentages), Camera (device name; unreported values such as shutter/ISO/white balance stay dashes, never invented; big shutter circle and the video circle (dimmed only while no UVC stream is up)), Camera Focus (Near–Far scale and dimmed nudges that explain themselves), Camera Settings, Next Capture Naming / Location / Adjustments (the same format, quality and RAW-look state as the other tabs, plus the next file name and the output drive's free space), and Overlay (a thirds grid over the preview). A plugged-in USB (UVC) camera now also gives the Camera tab a true live view (Media Foundation source reader, shrunk frames at about 15 fps through `upload_live`, the shutter grabs the latest frame into the strip, and the video button — dimmed only while no stream is up — records the stream to an MP4 in the output folder, pressed again to stop, after which the clip joins the strip like a picture). The Camera card reads the first WIA camera's reported exposure values where it reports them (dashes elsewhere), the Focus nudges drive a UVC camera's manual focus when it reports one, and Camera Settings carries the live-view switch plus a next-camera button when several UVC cameras are present. That UVC live / shutter / record / focus path is still unverified on real hardware: it was written without a capture device on the development machine, and at the 2026-12-12 checks no capture device was present either (only a virtual-camera software device; the Camera tab's enumeration found no camera), so it remains to be tried on a real USB camera. On the right are the what-happens-next choices. There is one importer window now: launching it again brings the running window to the front, and a second `--shot` launch hands the screenshot to that window. Its window place is kept in its own `window-nuimporter.ini`, separately from the shared window state. Every source, the settings keys and the saving behaviour are unchanged.
- **NuGallery collections (Picks).** Pictures from several folders gathered into a named collection without moving anything: right-click or File > Picks (collections) adds the selection, opens one, renames / deletes it, exports or imports CSV (path, rating, label, date taken) and checks / removes missing entries. A collection is a normal gallery listing, so rating, copy, move, delete with undo, drag and drop and the viewer work on it; a path whose file has gone stays in the file and is flagged *missing* until you clean it. Collections are hand-editable `<name>.lst` files under `%LOCALAPPDATA%\NuViewer\collections`; the parser, CSV import / export and case-insensitive membership (O(1)) are in `nv_core::collections` with unit tests.
- **The six mock-up languages are complete.** German (`de`), Spanish (`es`), French (`fr`), Portuguese (Brazil, `pt-BR`), Chinese (Simplified, `zh-CN`) and Japanese (`ja`) now have the same 1463 keys as English — menus, settings pages, forms, toasts, hints, help pages and the custom-drawn gallery / editor / viewer text — and are marked `Complete` in `crates/nv-text/src/registry.rs`. `language = auto` now follows the Windows display language for all of them, and Settings > Language & Explorer lists them without the "mock-up" note. German was done first, then Spanish, French, Portuguese, Chinese and Japanese, each checked with `python tools/lang-audit.py` and `cargo test -p nv-text` before the next.
- **NuEditor Auto** (`A`, or the button at the top of the White balance group): one press measures the picture and writes white balance, exposure and the black / white points into the existing sliders, so every value stays visible and can still be dragged; Ctrl+Z takes the whole press back. White balance is a full-frame gray-world correction through the same `wb_chart` the `W` picker uses, and a strong warm cast (a sunset) is corrected only partly so the scene keeps its colour. Exposure is limited to ±1.5 EV and never goes up on a picture with more than 10% blown highlights; the ends are stretched with the Black / White point sliders. No auto saturation, and loading a pair file never recomputes (the values are already in the sliders).
- **NuEditor Colour checker** (`G`, or the button under Auto in the White balance group): click the four outer corners of a classic 24-patch ColorChecker (top-left, top-right, bottom-right, bottom-left as the chart lies on screen). The 24 patches are measured as the average of their central 40% in linear light and a 3×3 least-squares correction is solved against the published ColorChecker 2005 sRGB values, applied in linear light right after the white balance and before the tone tables. It is a normal recipe field (`color_matrix`, pair-file line `matrix m="…"`), so preview, burn-in, pair-file display in the viewer/gallery and NuGallery's batch all get it from the one engine; the White balance group reset clears it. Wrong corner order, a concave quad or a flat chart is refused without changing the recipe; a clipped patch still solves and the toast says so. No auto-detection and no develop-side RAW insertion in v1. Reference table and source in `docs/nueditor.md`.
- **NuEditor Fisheye / lens correction.** One Composition slider (−100…100) bends the picture (positive) or straightens a fisheye shot (negative) with a Brown-Conrady k1 radial model around the picture centre (`r_src = r(1 + k r²)`, `k` up to 0.6). It is non-destructive, persisted in the pair file (`composition fisheye="…"`), applied after Pitch / Yaw / Zoom and before the crop, and the empty corners defishing leaves are the crop tool's job. As with the keystone, the heal tools and the white-balance picker are gated while Fisheye is not zero (the click-to-source mapping has no true inverse yet). `P::Fisheye` is also in the 100% pyramid cache key, so a zoomed-in view follows the slider.
- **Trim a video or a sound** (`Shift+Home` / `Shift+End` mark the range on the playback bar, `Ctrl+Shift+T` or Tools > *Save trim…*): the marked range is re-encoded as a new H.264 + AAC MP4 (`name_trim.mp4`) next to the source. The source is not touched, the job shows progress and can be cancelled, and the export needs nothing beyond Windows Media Foundation (ffmpeg is the fallback when this PC has no H.264 encoder).
- **Save a GIF of a video** (`Ctrl+Shift+I` or Tools > *Save GIF…*): the marked range, or the whole clip when nothing is marked, as an endlessly repeating animated GIF (`name_anim.gif`, 10/15/25 fps, 240/360/480 px long side, optional dither, at most 60 s). No ffmpeg is needed; the frames come from the same reader the player uses.
- **Make a slideshow in NuGallery** (More > *Make a slideshow (MP4 / WebM)*, beside *Make a PDF*): selected pictures (or the folder) on a common letterboxed 720p / 1080p / 1280 canvas, 0.5–10 s each, an optional cross-fade that overlaps the previous picture's tail, and an optional file-name label. MP4 is written by Media Foundation; WebM appears when the user's own ffmpeg is installed. The gallery stays usable while it runs.
- **NuGallery finds duplicate and similar pictures.** The toolbar's **Show** dropdown and **View > Similar pictures** keep only pictures with a near-duplicate in the folder: **Exact** (the same 64-bit dHash) or **Similar** (Hamming distance ≤ 12). The hash is computed from the cached thumbnail in the background, the filter fills in as it scans, a toast says how many pictures and groups were found, and — like shuffle — it is never saved. RAW + JPG pairs are not special-cased, and nothing is deleted: the filter shows the duplicates, you decide.
- **NuGallery cleans up the duplicates it found.** In that view, *Keep the best…* previews one group with the keeper highlighted (rule: resolution, rating, file size, date; changeable, or pick a row yourself), shows its thumbnail and what will go, and deletes the rest to the Recycle Bin as **one Ctrl+Z step** (or marks them rejected, `xmp:Rating` -1). Grouped RAW + JPG pairs are one row, so a cleanup never splits a pair. Grouping is `nv_core::simhash::GroupIndex` (union-find over 4 x 16-bit multi-index buckets, exact distance checked after): 100k synthetic hashes in about 1.9 s instead of the old O(n²) comparison.
- **NuGallery makes a contact sheet** (More > *Make a contact sheet (PNG)*, beside *Make a PDF*; also Tools). The selected pictures (or the folder) become one PNG grid with 2–8 columns, 96–256 px cells and optional file-name captions, written as `<name>_sheet.png` next to the pictures. Cells use the cached thumbnails, so a whole folder is fast; the sheet is a proof sheet and a PDF version is the listed follow-up (`docs/cull.md`).

### Fixed
- **NuImporter video recordings came out empty.** The Media Foundation sink writer was never told to begin (`BeginWriting` missing), so every `WriteSample` failed with `MF_E_INVALIDREQUEST` and the MP4 stayed at 0 bytes — for the UVC path too. Fixed in the shared recorder and pinned by a unit test that writes real frames and reads the `ftyp` box back; the gphoto2 movie and spot-AF paths are verified end to end against a fake gphoto2 tool (still not run against a real camera).
- **NuImporter finished and verified (2026-12-12).** Debug and release builds are warning-free; `cargo test -p nv-win` (61 passed) and `cargo test -p nv-core --lib importer` (6 passed) pass; `python tools/lang-audit.py --check` reports 0 hardcoded literals, 0 phrases painted without `tr()`, and 1622/1622 (100%) for all eight languages. Section [6] of `tools/test/e2e-session15.ps1` (clipboard, `--shot full`, a picture inside a .pptx, a watched tether folder) passes against the release build, as do the manual checks beside it: a second `--shot full` hands the screenshot to the running window instead of opening another, the clipboard picture shows in the preview and the film strip, and resizing the window at 125% DPI saves `window-nuimporter.ini` (the shared `window.ini` untouched) and restores that place on the next start. Not verified: any real camera (none was present — see the UVC note above), the scanner, and a DPI change between monitors (one screen here).
- **The 2026-12-10 evening features are translatable.** The 52 strings the audit found after Compare mode, the collections (Picks), the duplicate cleanup and the new Settings lines (compare toasts, block reasons and the HUD line; the Keep-the-best dialog with its rules, markers and summary; the Picks menus and their confirmations; GPU memory, the compare ceiling and the folder-watcher explanations) go through `nv_text::tr` / `tf` with keys and phrases in `en.txt`, and `viewer.view_locked`, which no translation had, is in all seven files. `python tools/lang-audit.py --check` exits 0 again: 0 hardcoded literals, 0 phrases painted without `tr()`, and all eight languages at 1570/1570 (100%).
- **The Session 33–35 strings the audit found are translatable.** Save GIF, Save trim, the slideshow / contact-sheet / similar-pictures menus, Undo edit and the related toasts now go through `nv_text::tr` / `tf` with keys in `en.txt` (the composed ones use `{0}` `{1}`), and `tools/lang-audit.py` now also flags `format!` templates in display calls. The audit reports 0 hardcoded literals, 0 phrases painted without `tr()`, and 1463/1463 (100%) for every language.
- **Thai is complete again.** The 13 keys Session 32–35 added (range markings, the colour checker, the fisheye-gate messages) and the new Session 36 keys are in `th.txt`; the audit row is `th 1463/1463 100.0%`.
- **NuGallery can take back a burn-in.** The right-click menu has **Undo edit** (enabled when the focused picture has an entry in the shared edit journal), and Ctrl+Z falls back to that journal when the gallery's own undo list is empty. The original is put back, the thumbnail is made again without the edits, and the selection stays on the picture. One picture per press, as the journal is per picture.
- **Copy picture copies the edited pixels.** In NuViewer and NuGallery, Ctrl+C / "Copy picture" now applies the picture's NuEditor pair file to the pixels, so pasting into Paint or a chat gives the picture as it is shown, not the version before the edits. The *file* on the clipboard is still the original on disk (nothing is burned in), the display setting still decides, and a missing or broken pair file falls back to the plain picture.
- **The shared edit journal is safe to rewrite.** The burn-in journal (NuEditor / the viewer / NuGallery undo) is now rewritten under a lock and atomically, so a line another program appends at the same moment is never lost, and a crash can't leave it half-written. A journal line also records the burned-in picture's size and modified time: restoring refuses to put the old original over a picture that changed since (the entry stays, ready for another try), while a deleted picture is restored as before. Lines written by older versions still work.

## 0.9.0-alpha1 - 2026-12-05

### Fixed
- **Unsaved work is no longer lost when Windows shuts down or signs out.** The shared window code now handles `WM_QUERYENDSESSION` exactly like the close box (and lets Windows wait for the answer), so NuEditor's save question runs; NuNote asks through its own path with the same result.
- **A failed undo stays on the undo stack.** A step that could not be restored (the Recycle Bin was emptied, a file is locked) is put back, and only the parts of a group that still need doing are kept, so another Ctrl+Z tries the same step again.
- **NuEditor's blur no longer overflows at extreme typed values.** The box radii are computed in 64-bit and clamped, so a noise-reduction value of 1,000,000 is harmless instead of a debug panic; the extreme test passes in debug and release.
- **Deleting a picture takes its `.xmp` rating and `.nuedit` edit files with it.** Both Recycle Bin and permanent delete do this in NuViewer and NuGallery, the confirmation says so, Ctrl+Z brings the sidecars back with the picture, and a shared `IMG.xmp` stays while another RAW of that name is still there. A name can be used again without an orphan sidecar refusing it.
- **NuTasks says why it paused itself.** A full disk or an AI engine that can't work now sends a Windows notification with the reason at the moment the queue pauses, instead of leaving it to the tiny tray hint.
- **Quick edit and the right-panel properties act on every frame of a folded image sequence**, not only the frame shown on the tile. The shot expansion used by delete/copy/upscale is used here too.
- **Old ANSI text files preview correctly** in the viewer and gallery: when the bytes are not UTF-8, the PC's own code page (874 on Thai Windows, 1252 on Western ones) is tried first and accepted only when writing the text back gives the same bytes. A character cut by the 4096-byte read is allowed to be missing at the end.
- **The gallery tree tests no longer fail at random.** Every test gets its own temporary folder (a counter in the name instead of one folder per process), so parallel tests cannot delete each other's files. Ten consecutive `nugallery` runs: 91 passed, 0 failed each time.
- **The F1 help page fits the screen.** Two wrapped columns, a search box (type to filter, Backspace deletes), scrolling with the wheel or the arrow / page / Home / End keys, a position thumb, and the credits and links always at the bottom instead of off-screen.
- **NuEditor's bottom tool strip no longer runs under the right panel.** Its buttons and labels shrink to fit, and a label too long for its button is shortened instead of painted over the next one; the panel's own buttons and hint lines stay clear.
- **The "Upscale by model" preview uses the form's font**, grown by the window's DPI, instead of `DEFAULT_GUI_FONT`, so its text is no longer tiny on a scaled screen.
- **Settings > Viewer: the RAW + JPG check box sits inside the Picture group again** instead of on its lower border.
- **The batch rename window shows its preview as soon as it opens and follows every keystroke** in the pattern and find/replace boxes; "Update preview" stays for a manual refresh.
- **Developer timings are off by default.** The decode / first-image / navigation / edit milliseconds in the window titles and status lines appear only when a test or profiling run asks for them (`NUVIEWER_TEST`, `NUVIEWER_TIMINGS`, `NUGALLERY_TEST`, `NUEDITOR_TEST`), so the file name is no longer squeezed.
- **NuGallery's first run shows where things are.** The toolbar stays pinned open once and a hint card says that the menus and panels live at the screen edges and that F1 lists every key; the choice is remembered.
- **NuGallery follows the keys set in Settings > Mouse & keyboard.** Copy, cut, paste, rename, delete, undo, refresh, the batch commands, the view modes, thumbnails, zoom and the panels all go through the same key table as the viewer now; a remap applies to both programs, and the gallery's menus show the keys that are really bound. The gallery's own keys (F5 refresh, F6 move to, F7 copy to, F8 slideshow, Ctrl+R shuffle) stay as they were.
- **The batch rename window opens at once on a large selection.** The date taken (EXIF) was read from every selected picture before the window appeared, even when the pattern never used `{taken}`; it is now read the first time a preview actually asks for it.
- **"Remove metadata" can be taken back.** The batch job notes each changed picture and its backup in the undo journal; Ctrl+Z (in the gallery, the viewer or NuEditor) puts every one back.
- **Settings no longer overwrites "Ask before a file goes to the Recycle Bin".** That check box and "Fit also enlarges small pictures" had the same control number, so pressing OK saved the second one's tick into both.
- **A right click while thumbnails were loading no longer leaves the rest blank.** Wake-ups from the background workers and repaints that arrived while a menu or a dialog was open were thrown away; they are now asked for again as soon as it closes (all programs that share the window code). Thumbnails still don't appear *while* the menu is open.
- **Long translated text in the Settings forms is no longer clipped mid-letter.** Labels cut with an ellipsis instead of running under the control below, and `Form::hint` computes a box as tall as a wrapped paragraph needs.

### Changed
- **Every visible English literal is translatable now.** The 97 hardcoded strings `tools/lang-audit.py` found (error toasts with a file name or an operating-system message, the slideshow, read-mode and export lines) go through `tf()` with keys in `en.txt`; the four gallery column headers are translated where they are painted. The audit reports 0 hardcoded literals and 0 phrases painted without `tr()`, and Thai still covers 100% of `en.txt` (1305 keys).
- **Batch dialog titles are translated.** "Rename 12 files", "Convert 8 pictures", "Change the time stamp of 5 files" and "Remove metadata from 3 files" are built with `tf()` instead of a whole sentence the translator could never match.
- **The batch convert window offers TIFF, TGA and QOI** as well as JPEG, PNG, lossless WebP and BMP (the engine already wrote them).
- **"Compress…" is "Compress"**, because it opens no dialog: the format and level come from Settings.

### Added
- **Icons on every NuGallery menu line.** The menu bar's File / Edit / View / Tools / Help menus and the right-click menu now get their picture from the command itself (`cmd_icon`), like the viewer's menus; submenu headers and the "no plug-ins" note have one too.
- **Hint cards on the viewer's playback bar.** Resting the pointer on play / pause, the step buttons, speed, loop, ping-pong, snapshot, sound or the track shows its name and the key that does the same, live from the keymap (so a remap shows the new key); moving the pointer or pressing a key hides it.
- **NuGallery's title line in the details panel is shared instead of copied** on every frame (`Rc<[String]>`), one less per-frame allocation.
- **Thai is a complete language now, and the programs pick it automatically on a Thai Windows.** All windows, menus, settings pages, gallery panels, viewer info/HUD, editor panel, NuNote and NuQuick follow the language file; Thai covers every text the user can see (the remaining English keys are program ids and key names). The gallery, editor, viewer HUD, NuNote, NuQuick and the setup now load the language at start-up, and custom-drawn labels go through the same translation layer. `python tools/lang-audit.py` reports what is left.
- **No fixed size ceilings.** Pictures, animations, 3D models, Unity bundles and packages, comic pages, documents, archives opened as folders, files pasted from a phone and NuNote's text files are no longer refused (or silently cut short) for passing a number built into the program. Before memory is asked for, the free memory is checked; before an archive is unpacked, the free disk space. The message says what is needed and what is free (NV-4002 *Out of memory*, new NV-4004 *Not enough disk space*; NV-4001 *Picture too large* is gone). Animations that don't fit are now reported instead of losing their last frames; NuEditor reports a GIF it can't hold instead of editing only its first frame.
- Converting, "Save as", quick edits and turning now read very big pictures whole instead of refusing them.

- **HDR, first stage.** Radiance HDR and OpenEXR keep their light above white: **exposure** keys (Ctrl+Alt+. / , / /, View > Exposure) bring highlights back on any screen, and on a screen Windows drives in HDR the picture window goes to a floating-point (scRGB) output with standard white at Windows' SDR brightness (Settings > Colour > HDR output). On a standard screen nothing else changes. **Not tried on a real HDR screen**; video stays 8-bit. See `docs/hdr.md`.
- **Upscale by model** (right click, Ctrl+Alt+M): a window that runs a part of the picture through an AI model and compares it with a plain resize, then sends one picture or a whole selection to NuTasks. Four models (Real-ESRGAN anime 6B, x4plus, animevideo v3, and Remacri), a size in times, pixels or megapixels, and the filter that brings the model's picture to it. Needs a graphics card with Vulkan. The engine and models are other people's files with licences of their own, and make the download about 70 MB larger; see `docs/upscale.md`.
- **Quick upscale** in the right-click menus of NuViewer, NuGallery and NuEditor: a copy 2 or more times as large with the filter chosen in the new **Settings > Upscale** page; one picture or a whole selection. It runs in the background in **NuTasks** (`nuviewer.exe --tasks`, no extra program file): tray icon, list with progress and time, pause, cancel, retry, a notification when a batch ends, and the unfinished rest is kept after a stop or a crash. Not an AI model.
- **The cache folder can be moved** to another folder or disk (Settings > Archives & PDF > Cache folder).
- **PDF pages get sharper when you zoom.** The first screen-sized render stays visible while a larger page render is made in the background; the page keeps its size and position when the sharper texture arrives. Adjacent pages still prefetch at the normal size.
- **Unity asset bundles open as folders** in NuGallery, like a zip: every texture (as PNG) and TextAsset in the folders the bundle's own asset table names, plus `bundle-contents.txt` listing all objects. Opening any archive or bundle in NuViewer (Explorer, drag and drop, Ctrl+O) now goes to NuGallery; CBZ still reads page by page, and `--new-window` keeps the old behaviour.
- **Clipboard and drag and drop between programs.** NuViewer: `Ctrl+V` opens copied files or a copied picture, `Ctrl+X` cuts the file, `Alt` + drag takes the file to another program. NuGallery: `Ctrl+V` also takes a copied picture (saved as PNG) and "virtual" files (mail attachments, files in Explorer's zip folders); `Ctrl+C` on one picture puts its pixels on the clipboard too. Dragging in now goes through OLE, so virtual files and pictures from other programs can be dropped.
- **CBZ is now a paged comic document.** NuGallery opens a readable CBZ in NuViewer instead of extracting it: natural order by full relative path, page prefetch, Home / End, document boundaries, wide-page spreads and right-to-left read mode. Encrypted, damaged or unsupported CBZs keep the existing password / extraction fallback; plain ZIP files still open as folders.

### Changed
- **SVG opens about 3 times faster.** A complex drawing (6000 gradient shapes, blurs, text) showed its first picture after 2.4 s and now after about 0.7 s: the drawing is cut into bands that are drawn on every core (blur and shadow filters are never cut through), the system fonts are listed on every core (160-400 ms -> 50 ms), and the window shows a screen-sized drawing first while the full-size one (with room to zoom) is made. For a big JPEG (24 MP and up) the quick first picture now stays on screen until the full one is ready instead of being replaced by the loading panel.
- **EPS / old AI through Ghostscript** read raw pixels from it (no PNG round trip), draw on several threads and only the first page; a gallery thumbnail uses the picture stored in the file and no longer starts Ghostscript at all. (Not tested with Ghostscript installed: none on the development PC; the old way is the fallback.)
- PDF and PDF-compatible AI are unchanged in speed: Windows' own PDF engine is the limit (tried drawing in parts on several threads: slower).

### Fixed
- **Delete asked twice** on a PC with Windows' "Display delete confirmation dialog" on: the program asked, then Windows did. Only the program's own setting decides now (Windows still warns when a file would be destroyed instead of going to the Recycle Bin).
- **NuEditor: `Ctrl+V` flipped the picture** (`V` flips and ignored Ctrl). It edits the copied file or picture now; pasted pictures are kept in `Pictures\NuViewer` so saved edits stay.
- **The file-type chooser lacked 24 types the program reads** (HP-GL / CGM, PCD, DCX, SAI, Clip Studio, PostScript `.ps`, MIDI ...).
- **Bundles from Unity 2020.3.34 and later did not open** ("damaged LZ4 block"): header flag `0x200` pads the first data block to 16 bytes and the reader did not skip the padding.
- **Dragging out of NuGallery did nothing when the other program's window lay over the gallery:** the drag was only handed to Windows once the pointer left the gallery's rectangle. In fullscreen the bottom edge now brings up the taskbar during a drag.
- **Pictures past 250 megapixels open instead of being refused** (a 1 x 2 m poster at 300 dpi, 11811 x 23622, said "Picture too large"). JPEG is decoded with its DCT scaled down, PNG is read row by row and shrunk on the way, TIFF / BMP / HEIC go through WIC's scaler: the full-size pixels never exist in memory, the picture is shown reduced and the info panel keeps its real size. Up to 1.5 gigapixels (progressive JPEG: 300 MP); beyond that, or for other formats, the error still says so (NV-4001, with new wording). The gallery's thumbnails for such files work too.
- **Video Windows can't play (a ProRes `.mov`, MKV, ...) now says what to do** instead of sending you to another program: new error NV-2005 "Needs the ffmpeg add-on", and Settings > Archives & tools has **Install ffmpeg…** (runs `winget install Gyan.FFmpeg` in a console you can watch; the maker's page opens when there is no winget) and **Check again**. The same for **7-Zip** (7z, rar, AES zip): **Install 7-Zip…**.
- **Archives that opened "sometimes":** (1) zips written by 7-Zip / WinRAR on a Thai (or other non-Western) PC store names in that PC's code page and were read as Shift-JIS (`ภาพ` came out as katakana, so files could not be found); the PC's own code page is tried first now. (2) Without 7-Zip, Windows' `tar` listing was parsed at fixed places, which broke on padded days and localised month names, so 7z / rar / tar archives listed garbage names; it is parsed by columns now. (3) The "needs 7-Zip" message names the add-on and where to install it.
- **`.f3d` (Fusion 360) and the other closed scene files** (`.max`, `.c4d`, `.spp` ...): the preview picture is looked for inside the file's ZIP entries (it is deflated, so scanning raw bytes missed it), and a file with none now shows a card instead of an error. Zip entries compressed with Zstandard (method 93, what Fusion 360 writes: its `Previews/small.png`) are read now.
- **Language:** the default is English. "Windows' language (automatic)" follows Windows when a *finished* translation exists for it; Thai is complete now and is picked on a Thai Windows, while empty mock-up languages stay English (and out of the list) until they are translated. Choosing a language in Settings still works.

## 0.8.0 - 2026-11-24

### Changed
- **The right-click menu is grouped and short.** The first level was about 50 lines in one list; it is now 22 lines in six groups (open and save; look around; how the picture is shown; the file; change / send; settings) with the long lists folded into submenus: *Go to*, *Zoom*, *Rotate & flip* (the view's turn, and "turn the file itself" for JPEG / PNG), *View* (window, panels, 360, read mode, RAW look, skin), *Sort & group*, *Rating & labels*, *File* (copy to, move to, path, Explorer, share, properties), *Tools* (colour picker, palette, disk speed, frames, convert, plug-ins, file types). Every line has an icon and its shortcut on the right; a line that is switched on shows its icon on the accent colour. NuGallery's menu was regrouped the same way (41 lines -> 26) and NuEditor's menus use the same painter.
- The menus are drawn by NuViewer (owner-drawn, Segoe MDL2 Assets icons) in the colours of the skin in use, in all three programs and their menu bars. No program's window procedure knows about it: the owner window is sub-classed only while a menu is open. Every line keeps its words in the menu (a screen reader reads each line; typing a letter goes to the line that starts with it, as in every Windows menu), and the lines scale with the display (checked at 1.0, 1.5 and 2.0).
- Shortcut text: `Ctrl+Shift+S` on a still picture is Save as (on a video, animation or layered file it still saves the frame).
- The Info panel no longer starts under the controls bar on the left edge (its labels were hidden).

### Added
- **Skins**: Nu Dark (as before), Nu Light, Marigold (yellow, white, red), Rouge (red, white, black), Verdant (green, white, red), Azure (blue, grey, white), Bumblebee (yellow, white, black), Candy Shell (a bag of sweets on chocolate), Aubergine (plum with four bright pens), Greyscale and Jet Black (OLED). Right-click > View > Skin, or `Ctrl+Alt+K` for the next one; kept in `settings.ini` (`skin = verdant`) and used by NuViewer, NuGallery and NuEditor (the viewer's bars, panels and the gallery). A unit test checks that every skin's text, hints, accent and error colours are readable on its own backgrounds. The names are our own words for a mood, not anybody's brand. Not skinned yet: the Settings window and other system dialogs (they are Windows' own controls), NuEditor's tool panels, NuQuick, NuNote, NuImporter.
- **Open...** (`Ctrl+O`), **Save as...** (`Ctrl+Alt+S`; on a still picture also `Ctrl+Shift+S`; PNG, JPEG, lossless WebP, BMP, TIFF, TGA - the same format is a plain copy), **Refresh** (`Ctrl+R` or `Ctrl+F5`: read the folder again, stay on the picture, keep undo and the gallery).

## 0.7.3 - 2026-11-23

### Added
- **A Layers button** in the viewer controls (the bar on the left edge, between NuEditor / Gallery and Settings): it opens and closes the layer panel for PSD / XCF / OpenRaster files and the Spine and Live2D players, so it no longer needs `Ctrl+L`.
- **Spine: the layer under the pointer gets an outline.** Resting the pointer on a slot in the layer panel draws its silhouette on the picture (a bright line over a dark one, so it shows on any colour) besides dimming the rest, even when the slot is switched off.

### Changed
- **The Spine camera stays put** while you change animation or skin (before, every change fitted the view again and lost your zoom and pan). It is set when the file opens; the zoom keys and a double click reset it.

## 0.7.2 - 2026-11-23

### Fixed
- **Spine drew some skeletons wrongly** (checked against spine-core 4.1.55 and spine-player, the runtime the BD2-L2D-Viewer uses, on the Bright Moon dating scene `illust_dating20.skel`, animation `mix7_22_4`): the bone positions of all 2218 bones now agree with the runtime.
  - A one-bone IK with *stretch* / *compress* measured the distance to its target in the world instead of in its parent's space, so a bone under a scaled parent stretched too much (legs and arms too long and thick).
  - Transform constraints in **local** and **relative** mode were not implemented at all (all were done as absolute world): the four modes now follow spine-core.
  - `mixN_x_y` animations are played over the looping `idleN`, the way those games do it (idle on track 0, the mix on track 1).
  - The camera fit follows the BD2 viewer: the setup pose, every attachment counted, background slots (`bg…`, `…_bg…`, `bk…`) left out only when they would dwarf the picture.
- **Spine was jerky and soft**: it is now drawn **on the graphics card** (Direct3D 11, 4x multisampling, mip-mapped atlas pages, the four blend modes and two-colour tint in the shader) into a texture of the window's size: about 2 ms per frame instead of 25 - 35 ms on the CPU for this skeleton, and ~64 frames per second with timers at 1 ms precision. Skeletons that use clipping masks are still drawn by the CPU rasteriser; snapshots, PNG sequences and WebM keep using the CPU path (transparent background).

## 0.7.1 - 2026-11-23

### Fixed
- **Spine was soft and jagged** (a skeleton looked blurry even in a small window): the player drew it once at 1024 pixels without edge smoothing and the graphics card stretched that to the window. It is now drawn **at the size of the window** (one texel per screen pixel, any window size, 4K too) and again at every zoom, so it stays sharp when zoomed; the wheel, drag and the zoom keys (`Ctrl+/-`, `1`-`5`, `` ` ``) are the player's own zoom. While it plays each frame has a budget of about 28 ms (the resolution only drops on a very big window or a slow PC); when it stands still, or a moment after a zoom or drag stops, it is drawn once more with 2x supersampling. This is how the other Spine viewers (SpineViewerWPF, spive2d, BD2-L2D-Viewer) work too: they draw the canvas at the window's pixel size.
- The Spine rasteriser is about twice as fast (the final conversion runs on all cores, only the rectangle that holds the skeleton is drawn, a cheaper texture sampler), and the viewer writes a live frame into the same texture instead of making a new one every frame (`Renderer::upload_live`).
- **Settings: the bottom of a page was cut off** (the Archives & tools page lost the Live2D buttons; a screen too low for the whole window lost the OK / Cancel row). The pages now scroll in a pane with a scroll bar (mouse wheel too), and the window is made lower when the screen is not high enough.

## 0.7.0 - 2026-11-23

Sessions 23 - 25: layers, Spine and Live2D players, Unity bundles, Quick edit in the viewer. What was and was not checked: `docs/session23.md`, `docs/session24.md`, `docs/unityfs.md`.

### Added
- **Unity asset bundles** (`.unity3d .unityfs .bundle .ab .assetbundle`, UnityFS from Unity 5 to 2022): the texture inside is the picture in the viewer and the gallery (more textures = pages), *Extract frames* saves every texture, a bundle with no texture is a card. LZ4 / LZMA bundles, objects read through the type tree; textures raw, BC1 - BC7, ETC / EAC, ASTC, PVRTC, Crunch. Real files checked: 122 bundles of one game (DXT1, BC7, RGBA32). Details and limits: `docs/unityfs.md`. New crates: `lzma-rs`, `texture2ddecoder`.
- **Add-ons are documented**: `docs/addons.md` says which formats need a program or codec NuViewer does not ship (ffmpeg, 7-Zip, the AV1 / HEVC Store extensions, Live2D Cubism Core, Ghostscript, FreeCAD / Blender / assimp, ODA File Converter ...) and where to get it; `docs/formats.csv` has a new column *Add-on needed (and where to get it)*.
- **Quick edit in the viewer**: right-click (and the Edit menu) > *Quick edit* > rotate left / right 90°, flip horizontally / vertically, on the file itself (JPEG and PNG; the original goes to the undo folder, `Ctrl+Z` puts it back; the picture on screen is read again). Keys `Ctrl+Alt+[`, `Ctrl+Alt+]`, `Ctrl+Alt+H`, `Ctrl+Alt+V`. One shared implementation with the gallery (`nv_core::quick_edit`).

- **Layer panel** (`Ctrl+L`, View menu) for **PSD, GIMP XCF and OpenRaster** files: every layer and group with an eye, its name and an **opacity slider**; a **filter** box; the layer under the pointer is **highlighted** on the picture (the rest is dimmed, its box is outlined, even when it is switched off); Ctrl+click / right click shows one layer alone;
  double click on a slider = as saved, triple click = 0; *All on / All off / Reset*; **Save** writes the picture as the panel has it (PNG keeps transparency, JPEG gets the canvas colour behind it). Details and limits: `docs/session23.md`.
- `Ctrl+L` is in the key list. The XCF reader now goes through the same compositor (22 blend modes).

- **Spine player** (`docs/spine.md`): `.skel` / skeleton `.json` of Spine **3.8 - 4.3** open and play (CPU-drawn, so zoom / pan / snapshot / exports work on real transparency); animation, skin and slot lists in the layer panel; speed, loop, ping-pong; snapshot, PNG frame sequence and WebM with alpha. Constraints: IK, transform (old and 4.3's property mappings), **path**, **physics** (springs that keep swinging while it plays; exports step them by 1/fps), **sliders**; **two-colour tint**; **image sequences**; animations **ease** into each other over 0.25 s. Checked on real files of every version (Esoteric's example skeletons: 3.8, 4.0, 4.1, 4.2, 4.3; the four 4.3 `.skel` read to the same poses as their JSON), a 5 MB 4.1 game file and a small 4.2 sample; the 3.8 / 4.0 binary reader has no real file yet. The first fit ignores letterbox frames and parts parked far away.
- **Live2D player** (`docs/live2d.md`): `*.model3.json` / `.moc3` play with motions, expressions and the parts as layers (opacity 0-1), snapshot, PNG frames, WebM alpha. It needs Live2D's Cubism Core DLL, which you download yourself (Settings > Archives & tools says why and where); tested with a mock Core only. A `.skel` this reader cannot read uses the `.json` beside it when there is one.

### Fixed
- **NuGallery quick edit left the old picture on screen**: after turning / flipping files only the toast changed; the thumbnail, the preview, the histogram and the info panel were drawn from the old pixels until the folder was reopened. They are made again now. A failed backup now stops the edit instead of overwriting without one.
- **Spine atlas regions packed at 180 or 270 degrees** were drawn as shards (only 90 was known), and **regions packed at 90 degrees were drawn mirrored**; all four turns are now tested with a four-colour picture, for regions and for meshes.
- Spine 4.1 / 4.2 JSON with `deform` under the animation's `attachments` key played no deform at all; deform of clipping polygons and paths is read too.
- Settings > Archives & tools: the ffmpeg and Live2D status lines (a long path) and the Live2D explanation were cut off at the group's edge; paths are shortened in the middle now.
- PSD layer visibility and group settings (the `psd` crate reads the hidden flag the wrong way round); read by our own scan of the layer records.

## 0.6.0 - 2026-11-22

The big list of 2026-11-22. Details and what was and was not verified: `docs/session22.md`.

### Added
- **NuGallery group view**: View > Sort by > *Group by* (and the toolbar Sort menu, `Ctrl+Shift+J` steps through them): **type**, **app** (Photoshop, Clip Studio Paint, Blender, Spine, a camera maker ...),
  **name** (first letter, Thai names by their first consonant), **date** (today, yesterday, last 7 / 30 days, then month by month) and **size** (tiny ... gigantic), each **ascending or descending**. Every group has a header strip
  with its count (click it to select the group); folders stay a group of their own in front; inside a group the ordinary sort applies; arrow keys cross group borders in the same column. Remembered (`gallery.ini`: `group`, `group_desc`).
- **Sliders**: **double click** puts a slider back to the value it had before the last save (NuEditor: when the picture was opened or the edits were last kept; Settings: when the window opened); **triple click** sets it to zero (its default).
  New `Event::TripleClick` in `nv-win`; the Settings sliders are subclassed track bars.
- **NuEditor and camera RAW**: a RAW file is opened from its sensor data (or the camera's JPEG look: Settings > NuEditor); the Temperature and Tint sliders show the **camera's own values** (`5230 K`, tint `+4`, read from the file, never estimated)
  around the as-shot balance, and typing a kelvin works. A RAW is never burned in. From a grouped RAW + JPG tile NuGallery opens the RAW; with the two as separate tiles each file is edited as itself.
- **NuEditor edits an animated GIF as a whole** (every frame gets the same recipe, written back as an animated GIF with per-frame palettes and transparency) and, for a video, an animation that is not a GIF, a PDF or a 3D model, edits **the frame being looked at**
  (saved as a picture the way the video snapshot settings say). Undo / redo depth is a setting (10-5000, Settings > NuEditor).
- **NuNote** (`nunote.exe`), the built-in notepad: text, Markdown, JSON, HTML, XML, CSS, JavaScript / TypeScript, YAML, TOML, INI, Rust, Python, C-family, shell, SQL, batch and PowerShell with syntax colours; **rendered Markdown** (headings, emphasis, lists, tasks, quotes,
  tables, code, links) beside or instead of the source; keeps the file's encoding (UTF-8 with / without BOM, UTF-16, ANSI) and line ends; find / replace / go to line, word wrap, zoom, drag and drop, remembers its window. `E` in the viewer and `F4` in the gallery open it for text files.
- **Extract frames** in the viewer, gallery, editor and importer (`Ctrl+Shift+F`, right-click, File menu): a video or animation as numbered pictures (every n-th with the setting), a PDF as one picture per page, a 3D model as its turntable from the view on screen. Format, quality and folder are the video snapshot's settings;
  **transparency comes out** (a run is PNG when the chosen format cannot carry it; PDF pages are transparent where nothing is painted). Progress window with Cancel.
- **Share to...** (`Ctrl+Shift+H`, right-click, File menu) in every program: the Windows share sheet with the picture(s); the editor shares the picture as it looks now.
- **3D view**: **bones** (rigged glTF / GLB / VRM; `Shift+W`) with their **names** (`Shift+N`), **outline** (`Shift+O`), **silhouette** (`Shift+V`), **support preview** (`Shift+U`: surfaces a printer would need support under, in red) and a **turntable** (`Shift+A` or `P`) driven from the video bar (play / pause,
  speed button, a seek track that is the angle); speed in Settings > 3D.
- **Formats** (cards or the picture they hold): Spine (`atlas` `skel` `spine`), Toon Boom (`xstage` `sbpz`), Moho / Anime Studio (`moho` `anme`), Adobe Animate (`xfl`), Pencil2D (`pclx`), Synfig (`sif` `sifz` `sfg`), OpenToonz (`tnz`), TVPaint (`tvpp`).
- **Languages**: seven international languages (English, 简体中文, Español, 日本語, Deutsch, Français, Português (Brasil)) plus Thai are prepared (`nv-text` registry with plural rules, number formats and fonts; mock-up files `lang/<code>.txt`; the Settings language list). **Not translated yet**: they show English.
- **Icons** redrawn (dark glass tile, gradient "nu" mark, a badge for what the program does; one for NuNote).
- **Setup, uninstall and portable**: the setup carries all six programs, the language files, the licence and the readme; Start menu entries for every program and *Uninstall*; the uninstaller also removes the Explorer menu entries and asks what else should go (cache / saved originals of burned-in pictures / settings;
  silent: `/purge`, `/keepcache`); Add/Remove entry with website, help link and install date; **portable**: the zip (`NuViewer-0.6.0-portable-win64.zip`) and `setup.exe /portable` keep everything in `Data\` beside the programs (`portable.txt`). `docs/INSTALL.md`.
- Window placement: one rule for every window (`nv-win::winpos`): back where it was, maximised if it was, never half off a screen, never on a screen that is gone, centred in the work area otherwise; written when a move or resize ends (not only on exit); dialogs are centred on the work area of their owner's screen at that screen's scale.

### Not done / not verified
- Not code-signed. Spine / Toon Boom / Moho / Animate / Pencil2D / Synfig / OpenToonz readers were written to the documented file shapes and tested on files made here, **not on real project files** (none on this PC); the 3D bones, outline, silhouette and support preview compile and use the new shader but were **not looked at on a real rigged model**.
- Language files other than English and Thai are empty mock-ups. The share sheet, the progress window, NuNote's find dialog and the Settings slider clicks were not clicked through by hand.

## 0.5.0 - 2026-11-18

What the simulated-user panel (`docs/founder-panel-2026-11-18.md`) asked for: trust first, culling with ratings, RAW + JPG as a choice, plug-ins, and one address for the website and for help.

### Added
- **RAW + JPG as one picture or two** (`Shift+Q` in the viewer, `Ctrl+Shift+G` in NuGallery, the View / right-click menus and Settings > Viewer). The factory rule stays *two separate pictures*.
  Grouped, the JPG / HEIF stands for the pair and delete, move, copy, rename and drag act on both files; Ctrl+Z restores both; a RAW without a JPG is always listed. Opening a RAW whose JPG
  stands for it shows the JPG. `settings.ini`: `pair_group = true`.
- **Star ratings and colour labels in XMP sidecars** (`Shift+0…5`, `Shift+6…9`, `` Shift+` ``, `Ctrl+Shift+X` to reject): viewer, NuGallery (several selected pictures at once), right-click **Rating** menu.
  Same fields as Bridge / Lightroom / Camera Raw / darktable / XnView (`xmp:Rating` -1…5, `xmp:Label`); an existing sidecar keeps everything else byte for byte, the picture is never touched,
  the sidecar is replaced atomically. Ratings inside a picture's own XMP are read. NuGallery: stars and label on the thumbnails, **Show rating** filter (n stars and up, not rated, rejected,
  hide rejected, a colour), the rating on the status line; the viewer: in the top bar. New error code NV-7008 (rating not saved).
- **Plug-in system, interface 1** (`docs/plugins.md`): a folder in `%APPDATA%\NuViewer\plugins` with a `plugin.ini` adds a **picture format** (an external program that writes a PNG; the formats appear
  in lists, thumbnails and the viewer) and/or **commands** in the right-click **Plug-ins** menu. Plug-ins are separate programs restricted to their own folder, started without a shell, stopped
  at their time limit, and can never take over a format NuViewer reads itself. `plugins = off` loads none. Two examples in `docs/plugin-examples/`.
- **Trust:** `LICENSE` (MIT) and a licence field in every crate; `docs/TRUST.md` (what is written where, how to verify, what is not done); tests that fail if a networking library or any
  network call enters the code (`crates/nv-core/tests/trust.rs`); `docs/third-party/dependencies.csv` (239 crates, regenerate with `tools/deps-licences.py`) and `docs/third-party/LGPL-rawler.md`;
  `tools\package.ps1` writes `SHA256SUMS.txt` and signs everything when a certificate is given in `NUVIEWER_SIGN_PFX` (not signed yet: no certificate).
- The README opens with the website, the support / feedback address, the trust summary and the comic mode and print commands that were hard to find.

### Changed
- **Website and help:** `https://nuviewer.noobcyborg.com`; **Support** and **User feedback** both go to the NuViewer Discord channel (credits in every help page, Settings > General). The Buy Me a Coffee
  link was removed: it had been a placeholder that nobody had confirmed.
- Settings > Viewer has "RAW + JPG of one shot as one picture". Undo of a pair is one step ("Undo delete (RAW + JPG)").

### Not done / not verified
- Not code-signed (no certificate). The programs were compiled and unit / integration tested here; the new menus, keys and thumbnails were **not** clicked through by hand in a running window in this round.
- The gallery inside the viewer (`G`) does not draw stars on its tiles (NuGallery does); the rating keys work there and the top bar shows the result.

## 0.4.1 - 2026-11-18

Colour tools, a borderless window, text editing in every text box, and a speed check against 0.3.2. Details: `docs/session19.md` (second part).

### Added
- **Colour picker (K)** in the viewer, the gallery (on the preview picture) and NuEditor (on the picture as edited): the value under the pointer follows it, a click
  copies it to the clipboard (Settings > General: `#RRGGBB`, `rgb()`, `hsl()`, `hsv()`, `R, G, B` or `oklch()`; Shift+click copies the other common format). Esc or K stops.
- **Palette (Ctrl+K)**: the dominant colours of the picture (2 to 16, k-means in OKLab), with the share of each; a click on a swatch copies its value.
  Nothing is read, kept or drawn until one of the two is switched on, so looking at pictures costs nothing; measured below.
- **Hue curves and the colour warper** in NuEditor (panel section "Hue curves": tabs Hue / Sat / Lum / Warp), worked in OKLCH: three curves over the hue circle with free points
  (hue shift up to 90 degrees, chroma, lightness), and a 12 x 5 warper wheel: drag a dot to the colour it should become. Out-of-gamut results lose chroma instead of being
  clipped, so the hue does not turn. Saved in the pair file (`huecurve` and `warp` lines) and shown in the gallery's and the viewer's thumbnails like the other edits.
- **Borderless window** (Shift+F11 and View > Borderless window) in the viewer, the gallery and NuEditor: no title bar or frame at the same place; its edges resize it, Alt + drag moves it.
- Every text box can be edited like one: the viewer's rename box (select all, copy, cut, paste, Shift+arrows, click / drag / double click, right-click menu), the Settings and dialog
  edit boxes (Ctrl+A), the gallery's rename / new folder / property fields (right-click menu), NuEditor's typed numbers (Ctrl+A / C / X / V, Delete, right-click menu).

### Changed
- NuGallery's toolbar no longer has the close button (the menu bar's x does that).
- The file-type chooser has a group "Archives and disc images".

### Speed (measured here, 0.3.2 against this build, medians of 9 to 17 runs)
- Viewer: first picture 85 / 86 ms, next picture 12.4 / 12.7 ms; window 42 / 52 ms (min 35 / 37, the median is noise). NuGallery: start 36 / 35 ms, 8 x 12 MP thumbnails cold 138 / 137 ms,
  warm 42 / 45 ms. NuEditor: first picture 58 / 57 ms. The programs are 4% bigger (fonts, archives, new formats).
- NuEditor's engine on a 1.9 MP window proxy: no edit 2.7 ms, three tables 3.2 ms, saturation + vibrance 13.6 ms, hue wheel 24 ms, hue curves 35 to 56 ms, warper 22 ms (before the
  work below: 54 and 45 ms). Hue curves and the warper are a 41^3 lattice of the exact OKLCH maths read by trilinear interpolation (about 20 ns a pixel instead of 100); the cells that
  touch a colour that had to be gamut-mapped are worked out in full.

## 0.4.0 - 2026-11-17

New file types: fonts, many archives and disc images, painting / design / 3D files. Table of every type: `docs/formats.csv` (343 rows). Details: `docs/session19.md`.

### Added
- **Fonts** (`ttf` `otf` `ttc` `otc` `woff` `woff2` `eot`): a specimen sheet drawn with the font itself (shaped, so Thai marks, Arabic and ligatures are right): your sentence at
  80 / 56 / 36 / 24 / 16 / 12 px, capitals, small letters, figures, a line for every script the font covers (Thai, Cyrillic, Greek, Hebrew, Arabic, Devanagari, kana, Hangul, CJK),
  and what the font says about itself (name, version, designer, licence, variable axes, glyph count). Thumbnails: the big letters, the sentence and the name. WOFF2 (Brotli, with the
  rebuilt `glyf` / `loca` / `hmtx`), WOFF and EOT are turned back into plain fonts first. `pfb` / `pfa` (Type 1) and `fon` (bitmap) get a card.
- **The sentence is a setting:** Settings > General > "Font files": up to 100 characters, default "The quick brown fox jumps over the lazy dog". A font that has none of the sentence
  (a Thai font and an English sentence) is shown in a sentence of a script it has. Thumbnails are made again when the sentence changes.
- **Archives and disc images** read from their own table of contents, without unpacking (and opened as folders in NuGallery through 7-Zip / Windows' tar): `cab` `dmg` `iso` `wim` `esd` `swm`
  `cpio` `arj` `lzh` `lha` `z` `taz` `lz` `lzma` `lz4` `tbz` `tbz2` `tb2` `txz` `tlz` `tzst` `rpm` `deb` `ar`; the existing `tar` `tgz` `gz` `xz` `zst` `7z` `rar` got the same (tar inside gzip / zstd is listed).
  The viewer shows a page with up to 70 entries and sizes, the gallery a card with the first ones. Zip-based packages (`jar` `war` `apk` `aab` `xpi` `vsix` `nupkg` `whl` `ipa` `crx`
  `appx` `msix` `kmz` `pk3` `pk4` `zipx`) show their first picture.
- **Game packs** (`pak`): Quake / Sin / Daikatana packs (the largest picture inside, else the list), Chromium / Electron resource packs (the largest PNG), Unreal Engine pak (facts).
- **Paint and design files:** Krita `kra` and OpenRaster `ora` (merged picture), GIMP `xcf` (layers composited), Paint Shop Pro `psp` / `pspimage` (stored JPEG composite),
  CorelDRAW `cdr` / `cdt` (stored thumbnail), Chasys Draw IES `cd5` (card), XPS / OpenXPS / DWFx (thumbnail, else the first page drawn by Windows), DWF (picture or card),
  Universal 3D `u3d` (card: meshes and nodes), Lattice `xvl` (card).
- **VRML** (`wrl` `vrml` `wrz`): VRML 97 and 1.0 as a 3D model you can turn (faces, boxes, spheres, cones, cylinders, elevation grids, colours).
- The file-type chooser (`--associate`) has entries for all of these (off by default).

### Not done / not verified
- `xcf`, `psp`, `cdr`, `arj`, `lzh`, `rar` listing and the Unreal pak footer were written from the format descriptions and checked against files made for the tests only (none of those programs here).
- `u3d` and `xvl` geometry is not drawn; `cd5` has no published format; `dwf` drawing streams are not drawn; MicroType-compressed `eot` is refused with a message.

## 0.3.2 - 2026-11-17

The user's list of 16 NuGallery bugs, 2 viewer bugs and "check every video". Details, causes and what was measured: `docs/session18.md`.

### Fixed
- **A video (or animated GIF / WebP) that was the first picture stayed on its first frame** while the time ran: the CPU-made first frame kept standing in for the
  real picture whenever it covered the same pixels. The real picture is drawn now and the stand-in dropped (also fixes the old picture staying after NuEditor changed the
  file). 10 of 10 test clips (mp4 / mov / mkv / hevc / webm / avi / wmv / flv, with and without sound) play; 0 of 10 did before.
- **Zip files** that open in 7-Zip but not here (a streamed or cut-off download: no table of contents, sizes after the data) open now, with what can be read of them;
  they open as a folder at once and fill while they are unpacked, instead of after everything was unpacked. Archives with no pictures (documents, sounds, text) open too.
  Damaged zips get their thumbnail the same way.
- **Two pictures selected after coming back from the viewer:** the picture the viewer ended on is the one selection now.
- **Back / Forward** go back to where the folder was left: the scroll position, the focused picture and the selection (they used to jump to the first picture).
- **Folder tree:** the right click menu works, files can be dragged onto a folder (and dropped from Explorer onto it) instead of "those files are already in that folder",
  Cut / Copy / Paste / Delete / Rename / New folder / Properties work on its folders (also with the keyboard once it is clicked), clicking a folder no longer scrolls the tree
  under the pointer, deep folders have a sideways scroll bar (Shift + wheel).
- **Address bar:** select with the mouse (drag, double click for a word), right click for Cut / Copy / Paste / Select all.
- Long names: a hint shows the whole name (with type, size and date), the Details panel writes the whole name over several lines.
- The viewer's **Fit** really fits: a picture smaller than the window is enlarged (Settings > Viewer: "Fit also enlarges small pictures", at most 8x).

### Added
- **Open with** (the programs Windows offers, plus "Choose another app") and **Properties** in the right click menus of the gallery and the viewer; **Settings**, **View**,
  **Sort by** and **Show only** in the gallery's right click menu.
- **Hover hints** on every toolbar button, folder, file and the address bar.
- **Video and sound preview in the gallery** with a play / pause button, a seek bar, the time and a volume / mute control (the wheel is the volume).
- **Archives are marked** with a yellow tag (ZIP, RAR, 7Z ...) on their tile.
- Fit and 100% are one toggle (the sidebar button, the menus, F and A).
- Thumbnails: big JPEGs show their EXIF picture at once (128 KB read instead of the whole file) and are replaced by the real thumbnail; when nothing else waits, the
  rest of the folder is made into the thumbnail cache so that scrolling finds it ready.

## 0.3.1 - 2026-11-17

### Added
- **More clipart / legacy formats:** Kodak Photo CD `.pcd` (base 768 x 512), multi-page PCX `.dcx`, Windows Clipboard files `.clp`, Cineon `.cin` and SMPTE `.dpx` film frames,
  Paint.NET `.pdn` (stored preview), Quake 2 `.wal` textures, `.wad` texture archives (Half-Life / Quake / Doom: a contact sheet), Corel PHOTO-PAINT `.cpt` (card),
  PostScript `.ps` (like EPS), vector drawings: HP-GL plots `.hpgl .hgl .hpg .plt`, binary CGM `.cgm`, and flat 2D `.dxf` drawings (lines, polylines, circles, arcs, blocks).
  Already supported and checked against the request: BMP, WMF, EMF, DIB, TIF, SRW, SRF, RAW, RW2, RWL, PBM, PGM, SND, AU, DWG (through a converter).
- **`docs/formats.csv`:** every file type NuViewer opens (272), with its full format name, type, how it is shown, whether NuEditor can edit it, and what reads it.
  Made from `crates/nv-codecs/src/formats.rs`; a test fails when a decoder gets an extension that has no row.
- `.lip` is documented as an old Clip Studio file (the picture inside is shown when one can be found; no sample file to verify against).

## 0.3.0 - 2026-11-17

Details, measurements and what was not verified: `docs/session17.md`.

### Fixed
- **PSD:** a fourth channel is transparency only when the layer count is negative (Photoshop's rule). A 4th channel that is a saved selection made the
  background transparent (the castle behind the figure in a 293 MB file). The merged picture is read without the layers (4-5x faster) and the `psd` crate is only a fallback.
- **First open:** the first picture is made on the CPU exactly the way the GPU makes it and is kept until the view changes, so the GPU taking over (for a
  30-megapixel JPEG that took ~1.7 s) changes nothing on screen: damaged 30 MP JPEG 2081 -> ~220 ms, 6-18 MP JPEG ~320 -> ~200 ms, PSD / TGA / PNG ~100-180 ms.
  JPEGs of 24 MP or more are painted from a DCT-scaled decode. A card line that was empty crashed the card renderer.
- **Rapid next / back:** pictures already seen stay on the GPU, the prefetch window is wider: rapid back x5 149 -> 41 ms.

### Added
- **Logo and icons** for every program (`assets/`, embedded by `tools/winicon.rs`; window, taskbar, tray, shortcuts, file types).
- **Formats:** PaintTool SAI (canvas from the raster layers), Clip Studio Paint `.clip` (canvas preview), openCanvas `.oci` (card), Daz `.duf` (thumbnail or card),
  3ds Max `.max` (stored preview), slicer `.3mf` (meshes in other model files), MIDI `.mid .midi .rmi .kar` (piano roll, plays through a built-in synthesizer), `.lip` (picture inside, else a card).

### Also in 0.3.0 (work of 2026-11-16, `docs/session16.md`)

Details, what was tested and what was not: `docs/session16.md`.

### Fixed
- **A JPEG that other programs open could be refused** ("jpeg: Exhausted data in the image", NV-3000): the decoder ran in its *strict* mode by default. It is lenient now
  (progressive files cut off in their last scans, extra bytes between headers ...), then a repaired copy is tried (metadata blocks with a wrong length cut out, the missing
  end marker added), then Windows' own JPEG codec.
- **Paged documents (PDF ...) no longer lose you to the next file:** the wheel, the arrows and Space stop at the first / last page (a toast says so); only Ctrl+Left / Ctrl+Right leave the document.

### Added
- **Formats:** web pages (`.html .htm .xhtml .mhtml .mht`: drawn by Microsoft Edge / Chrome in the background without network access, kept as a picture in
  `%LOCALAPPDATA%\NuViewer\pages`; a text card when no browser is found), Flash movies `.swf` (the largest bitmap inside, or a card with version / stage size / frame rate / frames)
  and Flash projects `.fla` (a library picture, or a card with the stage and library facts). `.flv`, `.f4v` and `.glb` were already supported; a GLB with Draco or meshopt
  compression now says so instead of showing nothing. All three new formats are in Settings > file types.
- **Ping-pong play** (button on the playback bar for animations and sequences, `Shift+K`, Settings > Screen & play): forward, then backward; with loop off it makes one trip.
- **RAW look toggle** (`Shift+R`, View menus, right-click, NuQuick's tray menu, NuImporter's check box): the camera's own look (its embedded JPEG, exactly as the camera
  processed it) or the sensor data without camera processing. One shared setting (`raw_mode`). NuImporter converts RAW files by the same choice.
- **NuEditor and RAW:** the picture follows the same toggle; the panel shows what the camera recorded (as-shot white balance with its colour temperature, ISO, exposure
  compensation), read from the file. Edits are kept in the pair file (the RAW is never rewritten) and keep applying when you flip the look; saving a JPEG / PNG burns them in.

## 0.2.0 - 2026-11-16

Everything in this version is described, with what was and was not verified, in `docs/formats-0.2.md`, `docs/importer.md` and
`docs/localization.md`.

### Added
- **Video:** one frame forward / back (`.` and `,` and two new buttons on the playback bar; exact, also stepping back; GIF / APNG / WebP step too).
  **Save this frame** (Ctrl+Shift+S, right-click): Settings > Video snapshot picks format (PNG 8 / 16 bit, JPEG, WebP, TIFF, BMP), folder and name, and how colours
  are treated: SDR as shown / Rec.709 (BT.1886) / QuickTime Rec.709-A / 2.2; **HDR10 and HLG** (10 / 12 bit) tone-mapped to sRGB (Reinhard or Hable) or **kept as a
  16-bit PNG tagged BT.2020 + PQ**. The frame is decoded by ffmpeg at 16 bits with the clip's own matrix and range.
- **Formats:** video mp4 m4v mov mkv avi wmv webm mpg mpeg ts mts m2ts 3gp flv f4v ogv vob asf dv rm rmvb ... (anything Windows can't play is converted by ffmpeg, HDR
  tone-mapped, colours tagged BT.709); sound mp3 ogg opus flac alac aac m4a wma aiff aifc au pcm ape dsf dff wv tta mka ...; 3D **3DS 3MF AMF DAE LWO DXF LAS USDA/USDZ Maya ASCII
  Unity packages**, STEP / IGES / Alembic / binary USD / DWG through FreeCAD, Blender, assimp or the ODA converter when installed, and the picture stored inside closed scene
  files (max, c4d, lxo, ztl, spp, ms, hrc, uasset, ...); **JSON, XML, YAML, TOML, INI, TSV ...** as a coloured page (JSON is re-indented and validated).
- **Quick convert, one click, no questions:** "Convert to PNG / JPEG" next to the file (PNG lossless; JPEG quality 100, 4:4:4, EXIF kept) in the right-click menus of NuViewer,
  NuGallery (many files) and NuEditor (with the edits), keys Ctrl+Alt+P / Ctrl+Alt+J, and **in Explorer's own right-click menu** (Settings > Language & Explorer).
- **NuImporter is real:** scanner (Windows' scan window), screenshot (region or whole screen; NuQuick's Ctrl+Print Screen / Ctrl+Alt+Print Screen start it from anywhere), clipboard,
  camera (take a picture over a cable, or watch the folder a wired / Wi-Fi camera writes into), the pictures inside a PowerPoint / Word / zip / epub / ISO, a folder. After import:
  save at once, open in NuEditor first (save or drop when it is closed), or put on the clipboard; PNG, JPEG, WebP, BMP, TIFF, QOI, TGA or "as it was".
- **NuEditor:** zooms out below the fit (down to 5%); click the value of any slider (and of the export numbers) and **type a number**, beyond the slider's range
  (up to +-1 000 000; every slider survives that: tested); save formats BMP, TIFF, TGA, QOI added; Ctrl+C copies the edited picture.
- **Back (<) and close (x)** at the ends of the menu bar of NuViewer, NuGallery and NuEditor (`<` goes to the previous program / the gallery, `x` closes everything).
- **Settings** is a sidebar with four categories and two-tone icons (Keyline Icons, MIT, `docs/third-party`) instead of one crowded row of tabs; new pages: Video snapshot, Import,
  Language & Explorer.
- **Credits** (F1): centred, made by Noobcyborg studio, website and support links you can click.
- **Languages:** the text of the programs is in `crates/nv-text/lang/en.txt` (keys + 700 phrases found in the code); a translation is a file `lang/<code>.txt`
  (`th.txt` Thai starter included); Settings > Language & Explorer. See `docs/localization.md`.

### Changed
- Version 0.2.0. The NuImporter mock-up (nothing was copied) is gone: its card / folder window became the real importer.
- Data files (JSON ...) are always listed in folders.
- The file-type chooser (`--associate`, installer) lists the new video, sound and 3D formats (all off by default; JSON and other data files are never registered).
- Tests: `assoc` group ranges and the editor's clamping tests follow the new behaviour (typed values beyond a slider are kept, also in pair files).

## 0.1.0 and what was added before 0.2.0 (sessions 10-14)

### Added
- **Viewer:** Western / Japanese reading is one switch (Ctrl+B, View menu, right-click menu); in Japanese the Left arrow turns forward. Double click opens
  the gallery. **Dim** (Shift+D, how much in Settings). **Canvas:** plain colour (presets, grey slider, hex), the picture itself blurred, or a picture file.
  **360 view** (Shift+P): drag looks around, wheel zooms; a 2:1 picture offers it.
- **One playback bar** for video, sound, animation, image sequence and slideshow: play, step, seek track with a picture of the spot under the pointer,
  speed 1x / 2x / 4x / 0.5x, loop, volume. **Video and sound play** (Media Foundation + waveOut, loaded only when a media file is opened); a WAV is shown
  as its waveform; R3D / MXF / BRAW are recognised (proxy file when there is one); video Windows can't decode (10-bit camera files) gets a picture and a
  cached playable copy from ffmpeg if it is installed. See `docs/media.md`.
- **Formats:** VRM avatars (as glTF), Blender `.blend` (its stored preview picture), video, sound.
- **NuQuick:** resize the preview from its edges and corners; videos and sounds preview too.
- **NuGallery:** make a **PDF** from the selected pictures / folders; **compress** (zip, 7z with 7-Zip, tar.gz) and **unpack**; an **archive opens as a folder**
  (zip / cbz natively, 7z / rar / tar with 7-Zip or Windows' tar), password asked for when needed. Settings: "Screen && play" and "Archives && PDF" tabs.
- **NuQuick:** the preview can be dragged and remembers where it was left; folders and other files get an info card (icon / thumbnail, kind, size,
  dates, where) instead of nothing.
- **NuGallery:** "Group image sequences" is in the right-click menu too; the menu bar now pushes the toolbar and the side panels down while it shows
  (it used to cover their buttons). **NuViewer:** the file-name bar answers a strip of 1% of the window height along the top; the menu bar only the very edge.
- **NuQuick** (`nuquick.exe`): Space-bar preview for Explorer and the desktop. Background agent (~2 MB, 0 CPU idle; hooks exist only while
  Explorer is in front), picture pre-decoded when selected, ~9 ms from Space to pixels, never takes the focus (arrows keep moving the
  selection), Space / Esc closes, Enter opens NuViewer, tray menu (Pause / Start with Windows / Settings / Quit). **Settings > Space preview** switches it on / off and sets Start with Windows. See `docs/nuquick.md`.
- **Menu bars** in NuViewer, NuGallery and NuEditor: the pointer on the top edge, or Alt / F10, shows File / Edit / View / ... ; Alt+F, Alt+E,
  Alt+V ... open a menu (Left / Right / Enter / Esc work inside the bar). Same entries as the right-click menus.
- **Ctrl + / Ctrl - / Ctrl+0** zoom the picture in the viewer and the editor and change the number of columns in the gallery.
- **NuEditor you can find your way around:** right-click menu, F11 / Alt+Enter window mode, a tool strip (Crop, White picker, Retouch,
  Fit, 100%, zoom, Split, Graph, Panel), a navigator to pan a zoomed picture, **histogram / RGB parade / vector scope (skin line) on by
  default** at the top of the panel, "Crop..." and "Crop to the picture" in Composition, and a view of the whole picture with its outline
  and your crop frame while you turn it or change Pitch / Yaw. F1 help page.
- **NuViewer:** right-click > Edit in NuEditor, Edit with... (your programs, any program, set up the list); delete asks first
  (Settings > Viewer to turn off) and the Edit menu names what Ctrl+Z would undo.
- **NuGallery:** Ctrl+Z undoes delete / move / rename / copy; delete asks first; the wheel scrolls (not next file); the folder tree has a
  scroll bar and shows drive names ("Photos (D:)"); panels leave the moment the pointer does; **preview controls** (wheel zoom, drag pan,
  double click, sharper decode, GIF / WebP / APNG and image-sequence playback with a bar, drag-to-turn 3D); **image sequences can be grouped**
  (Ctrl+G, View menu) into one tile with a badge.
- **Credits** at the bottom of every help page.
- **Faster first start of NuGallery / NuEditor after an update:** Windows Defender scans a never-seen exe for 0.4-0.75 s; each program now reads its
  siblings once in the background, the gallery builds its folder tree and drive labels off the UI thread, and the graph NuEditor shows is remembered
  (`editor_graph`). New setting `confirm_delete`.
- **NuImporter (mock-up)** from the gallery's Tools menu: pick a card / folder, see what would be imported where, nothing is copied yet.

- "Copy image" (gallery) and "Copy picture" (viewer) were the same thing under two names: both say **Copy picture** now.
- **Window state follows between the viewer and the gallery** (`window.ini` next to `settings.ini`): a window in one means a window in the other, in the same place; fullscreen likewise. Keys pressed while the viewer is still starting (Alt+Enter, Enter, arrows) are kept and replayed instead of lost. Letting go of Alt no longer enters menu mode and swallows the next key. Switching between a window and fullscreen no longer shows the old frame stretched for a moment (`DXGI_SCALING_NONE`, and a frame of the new size is drawn at once).
- **NuGallery follow-ups:** folder tiles show the first picture inside as a cover; a scroll bar; type a letter to jump to the
  first name starting with it (the old letter shortcuts moved to Ctrl+R shuffle, Ctrl+J sort, Ctrl+1/2/3 view, F8 slideshow);
  drag files out to Explorer / other programs and drop files in (WM_DROPFILES; the viewer opens a dropped picture); panels
  slide out the moment the pointer touches the edge; closing the gallery closes its viewer, and closing a viewer whose gallery is
  gone ends the program instead of starting the gallery again. Windows now open centred on the screen and Alt+Enter returns to
  that window (it used to come back at Windows' cascading position).
- **NuGallery, the gallery as a program of its own** (`nugallery.exe`, next to `nuviewer.exe`). Starting `nuviewer.exe` with no
  picture opens it; Space / double click / middle click opens a picture in NuViewer, Esc there comes back to the gallery on the
  last picture seen, `G` in the viewer goes the other way. Folders and files as thumbnails (with names), a details list or a
  list; the folder tree, folder data and size on the left edge, preview / name / size / histogram / editable properties
  (title, author, tags, comment, copyright, star rating) / EXIF on the right edge, the toolbar (next / previous, back /
  forward / up, address bar, sort, show only, view, search, tools, exit) on the top edge, the Windows taskbar on the bottom
  edge. Right-click menu: open, slideshow, quick edit, edit with…, show file location, refresh, shuffle, select, copy image /
  file / path, cut, paste, copy to…, move to…, print, new folder, rename, delete, compress (several files), quick convert.
  **Batch** for several files: rename by pattern, convert (format, quality, size, folder), change time stamps (set, shift or
  from the EXIF date), remove metadata (lossless for JPEG / PNG / WebP). Wheel = previous / next file, Ctrl+wheel = thumbnail
  size, `1`-`5` size levels, `` ` `` resets, Space = view, Enter = next file. `tools\bench\gallery-thumbs.ps1` times how fast
  the thumbnails of a folder appear (cold and warm cache).
- **CMYK done properly.** Decoders (JPEG incl. YCCK, PSD / PSB, TIFF, JPEG 2000) hand over the raw inks; one colour engine
  converts them through the embedded profile, or through the profile chosen in Settings > CMYK & RAW (Coated FOGRA39, built
  in, by default; SWOP; any `.icc`) and the viewer says when it assumed one. Adobe's inverted CMYK / YCCK is handled; PSD /
  TIFF profiles are read (RGB TIFFs now use theirs too). Verified against ColorSync's FOGRA39 values and LittleCMS
  (`docs/colour-cmyk.md`). **Rendering intent** (relative colorimetric default, perceptual, saturation, absolute) and
  **black point compensation** are settings. PDF pages still go through Windows' own CMYK conversion.
- **RAW is developed from the sensor data** (full size by default, half size or the embedded preview as options): black /
  white level, as-shot white balance and the camera's colour matrix only; the automatic exposure and highlight roll-off are
  gone. Own multi-threaded demosaic (Bayer and X-Trans), ~270-350 ms for 18-26 MP (`docs/raw-development.md`).
- **Thumbnails of documents:** zip / cbz / epub (first page / cover), docx / xlsx / pptx / odt / ods / odp (their saved
  thumbnail, else the biggest picture), Affinity (the embedded preview), txt / md / log / csv (a card of the first lines), and
  a card with the extension, name and size for anything without a picture. One ZIP reader, reading only the table of contents
  and the one entry needed. Setting "List documents" (off by default).
- **Decode statistics:** `nv_codecs::stats` (per format and per stage: count, average, min, max, MP/s), written to
  `%LOCALAPPDATA%\NuViewer\decode-stats.txt`, the stage times of the picture on screen in the info panel (`I`), and the
  `bench_decode` / `bench_colour` / `rawinfo` / `rawcheck` / `doccards` dev tools.
- **Order of pictures.** One list per folder, shared by next / previous, the gallery, the film strip and the slideshow.
  Sort by name (natural, the default), date modified, size or type, ascending or descending (`J`, `Shift+J`, right-click >
  Sort by, Settings). **Shuffle** (`R`) puts the whole folder in a random order that stays until `R` is pressed again.
  The sort is remembered; shuffle is not.
- **Film strip** on the right edge (`L` keeps it open): thumbnails of the folder, click to jump, wheel to scroll, header to
  sort and shuffle. Uses the gallery's thumbnail workers and cache.
- **Read mode** (`B`) for books and comics: two pages side by side with no gap, zoomable as one picture. Pairs start at a
  configurable page (default 2, cover alone; `Shift+B` sets it to the page on screen), wide double-page scans stand alone,
  `Ctrl+B` switches to right-to-left.
- **Error codes** `NV-xxxx` (29 of them, listed in `docs/error-codes.md`): an on-screen panel for a picture that cannot be
  opened, codes on failed file operations, GPU errors, settings errors and the crash dialog.
- **Formats:** Photoshop PSB, JPEG XL (including animations), JPEG 2000 (`.jp2 .j2k .j2c .jpf .jpx .jpc`), FLIF, PCX,
  DICOM (`.dcm`), Apple ICNS, cursors (`.cur`), bare DIB bitmaps, Radiance `.rgbe`, `.hif` (through Windows), Sigma X3F,
  and Flash `.swf` (shows the largest bitmap inside the movie). `.ecw` files are listed and explain how to convert them.
  Viewer-controls bar gained film strip and read mode buttons; the file-type chooser lists the new formats.

### Fixed
- **Alt+Enter:** DXGI was also handling the key and fought the program's own fullscreen toggle (the window jumped, or came back as a captioned window the size of the screen); it is told to leave the key alone. Leaving fullscreen also lost the window's visible style bit on the first trip. Covered by `tools	est\e2e-gallery.ps1` with real `WM_SYSKEYDOWN` messages, four trips.
- **Alt+Tab looked like a hang.** Settings and every other dialog were separate top-level windows, so switching back landed
  on the main window while it waited for the dialog. Dialogs are now owned by the viewer window (one Alt+Tab entry, the
  waiting dialog comes forward, the viewer is disabled meanwhile) and a message box raised from Settings belongs to Settings.
- "File types…" in the context menu opens in the same process instead of starting a second one.

### Changed
- RAW thumbnails (gallery, film strip) still come from the embedded preview (setting `raw_thumbs` develops them too): development
  reads the whole file, which is slow on slow disks.
- PNG decoding skips the CRC / Adler checks and builds RGBA in one pass (~7% faster on 60 real PNGs); JPEG thumbnails of big
  pictures are decoded with the DCT scaled down (15-25% faster).
- `decode_file_first_frame` is the whole first frame (clipboard); the gallery uses `decode_for_thumbnail`.
- `R` now shuffles the folder's order (it used to shuffle only the slideshow).
- Settings > File types: the Select all / Select none / Apply buttons moved onto the OK / Cancel row to make room for the
  longer format list.
- A file with a known extension but unrecognisable contents is reported as "not a valid picture" instead of "unsupported
  format".

### Not verified on real files
FLIF, DICOM, PSB and X3F decoding (no sample files or encoders on the development PC; synthetic unit tests only).

## Earlier

Earlier work (colour management, CMYK / greyscale JPEG fixes, zoom keys, left-edge controls, rotation with save, 3D styling,
installer, file-type chooser, image sequences, PDF / SVG / EPS / 3D formats, loading panel, RAW previews and development,
single instance, crash safety) is described session by session in `HANDOFF.md`.
