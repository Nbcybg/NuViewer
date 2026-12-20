# NuViewer guide

The full manual of the NuViewer programs; the short front page is [README.md](../README.md).

A very fast, very light image viewer for Windows - with a gallery, an editor, an importer, a notepad and an Explorer preview beside it. Written in Rust on Win32 + Direct3D 11. Free, MIT licence, open source.

Website <https://nuviewer.noobcyborg.com> · Support and user feedback <https://discord.com/channels/1572474506872750212/1572474507363491842>

**Can you trust it?** It has no network code at all (checked by its own tests), never rewrites a picture behind your back, and every
file it writes is listed in [`docs/TRUST.md`](TRUST.md), together with how to check the download (SHA-256) and what is *not* done yet
(it is not code-signed). **What it does that others do not:** opens TGA / DDS / EXR / HDR / PSD with alpha / GLB / OBJ / FBX / cbz and
[hundreds more](formats.csv) in one small program (the few that need an add-on, and where to get it: [`docs/addons.md`](addons.md)); next / previous in a frame; **cull** photos with star ratings and colour labels
that Bridge, Lightroom, darktable and XnView read (`Shift+1…5`, `Shift+6…9`, saved in `.xmp` sidecars); RAW + JPG as two pictures or as one
(`Shift+Q`); **comic / book reading** (`B` two pages, `Ctrl+B` right to left, `Shift+B` where the pairs start); **printing** (NuGallery:
right-click > Print, `Ctrl+P`); extra formats and commands through [plug-ins](plugins.md).

- Opens in about 60 ms for typical photos (about 125 ms for a 12 MP phone photo) and flips between images in a frame
  (neighbours are decoded ahead of time). EXIF rotation is done by the GPU, so rotated photos cost nothing extra.
- Shrinking to fit the screen stays sharp (mipmaps + bicubic resampling in linear light), unlike viewers that
  just bilinear-scale.
- A real gallery with cached thumbnails, EXIF panel, slideshow, and basic file management.
- Small (each program is one exe, no runtime). Comes with a per-user installer (no administrator rights).

## Formats

- **Photos:** JPEG / JPE, PNG/APNG (also optimised PNGs from OptiPNG and friends: they are ordinary PNGs), GIF (animated), WebP (incl. animated), PSD and **PSB** (Photoshop large documents; the merged picture, 8/16 bit, RGB / CMYK / greyscale / indexed / Lab), **JPEG XL** (`.jxl`, animated too), **JPEG 2000** (`.jp2` `.j2k` `.j2c` `.jpf` `.jpx` `.jpc`), FLIF, PCX, DICOM (`.dcm`: uncompressed / RLE / JPEG / JPEG 2000 data, window centre and width applied), camera RAW (**developed from the sensor data**: black / white level, as-shot white balance and the camera's colour matrix, nothing added; the embedded preview is an option and the fallback), and, through Windows' own codecs: AVIF, HEIC (needs the Microsoft *HEVC Video
  Extensions*; `.hif` too), TIFF, BMP, JPEG XR. **Icons and bitmaps:** ICO, CUR (cursors), ICNS (Apple icons), DIB (Windows bitmaps without a file header). Camera RAW covers CR2 CR3 CRW NEF NRW PEF RAF RWL MRW ORF SRW X3F ARW SR2 SRF RW2 DNG and more. **Limits:** `.ecw` (ERDAS' compression is proprietary: NuViewer lists the files and says to convert them, e.g. `gdal_translate in.ecw out.jp2`; it does open them if you have an ECW codec for Windows installed), playing Flash `.swf` (it is a program: NuViewer shows the largest bitmap stored inside the movie, and says so when there is none). FLIF / JPEG XL / DICOM / PSB files that use rarely seen features are refused with an error code. Colour managed: a picture's embedded ICC profile (e.g. Display P3) is converted to the output profile you choose in
  Settings > Colour (sRGB, this PC's display profile from Windows, or any `.icc` / `.icm` file), and you decide what a
  JPEG / PNG / WebP *without* a profile is (sRGB, Display P3, Adobe RGB or a file). Switchable. **CMYK** pictures (JPEG / YCCK,
  PSD / PSB, TIFF, JPEG 2000) are converted through their own profile, or, when they have none, through the one you choose
  (Coated FOGRA39, SWOP or a file) and the viewer tells you it assumed it; rendering intent and black point compensation are
  settings too (`docs/colour-cmyk.md`). PDF pages are drawn by Windows and do not go through these profiles.
- **Game / render formats:** TGA (also `.icb`, `.vda`, `.vst`; RLE, colour-mapped, 16/24/32 bit), DDS (uncompressed and
  block-compressed BC1-BC7), PNM (PPM, PGM, PBM, PAM), Radiance HDR / RGBE (`.hdr` `.rgbe`) and OpenEXR (tone mapped to a normal picture), QOI.
- **Documents:** PDF, one page at a time (rendered by Windows' own PDF engine, so text and vector graphics stay sharp);
  Adobe Illustrator `.ai` saved with PDF compatibility (the default).
- **Vector art:** SVG / SVGZ (resvg, with system fonts), Windows metafiles EMF / WMF, EPS and old PostScript-style `.ai`
  (with Ghostscript if it is installed, otherwise the preview stored inside the file).
- **3D models:** STL (binary and ASCII), OBJ, PLY, glTF / GLB, binary FBX. They are drawn live on the GPU: drag to
  turn, wheel to zoom, `F` resets the camera, `U` swaps which axis is "up". Gallery thumbnails are rendered too.
  **Textures** (Settings > Viewer > 3D models, on by default): OBJ + MTL (`map_Kd`, `Kd`, one part per material), glTF / GLB
  (base colour texture, embedded or external, vertex colours), PLY (vertex colours, texture coordinates, `comment
  TextureFile`), binary FBX (diffuse texture, embedded or external). Texture files are looked for next to the model
  and in `textures/`; a missing picture just leaves the plain surface. Not supported: animation, point clouds,
  ASCII FBX, normal / roughness maps.

**Loading big pictures.** While the picture you asked for is still loading, the old one is dimmed and a panel shows what is
happening: reading from disk (bytes, MB/s), decoding, or copying to the graphics card, and the drive's overall read /
write speed and busy percentage, so you can tell when the disk is the bottleneck. The same disk readout can stay on
screen (`D`, or Settings > Viewer > Loading). The window title carries the same numbers, and the top bar shows how long
the file took to read. Huge pictures go to the GPU in small bands between window messages, so the window never freezes.

EXIF orientation is applied. Images beyond what the GPU can show (more than 16384 px a side or ~120 megapixels) are
scaled down to fit and say so. JPEG, PNG, TIFF and BMP pictures past 250 megapixels are read already reduced, so a
280-megapixel poster opens without needing memory for every pixel; saving or converting a copy reads them whole.

**No size limits of its own.** A file is refused only when this PC can't hold it: *not enough memory* (NV-4002) or
*not enough disk space* (NV-4004), with how much is needed and how much is free. The memory check is an estimate made
before the memory is asked for. What can still bound a picture is the file format or the hardware (a JPEG is at most
65535 pixels a side; the graphics card shows at most 16384 px a side).

**Cache folder.** Thumbnails, unpacked archives, video proxies and converted 3D models are kept in
`%LOCALAPPDATA%\NuViewer`. Settings > Archives & PDF > Cache folder moves them to another folder or disk (NuViewer
makes a `NuViewer-cache` folder inside the one you choose). The old cache is not moved and can be deleted; uninstalling
does not remove a cache folder you chose.

**PDF pages.** `←/→`, Space, Backspace, PgUp/PgDn and the mouse wheel turn pages; past the last (or before the first)
page they carry on into the neighbouring file. `Home` / `End` jump to the first / last page, `Ctrl+←/→` skip the
pages and go to the previous / next file. The gallery shows page 1. Pages start at about 1.5 x the screen's long side;
when you zoom past one rendered pixel per screen pixel, NuViewer renders that page again at a sharper size in the
background, keeping the current page and its position visible until the new one is ready.

## Order, film strip and read mode

**What next / previous walk.** One list per folder, **by name** ("natural": `img2` before `img10`, ignoring case) unless you change it.
`J` steps through name → date modified → size → type, `Shift+J` reverses, `R` shuffles. The gallery, the film strip, the
slideshow and the arrow keys all use that same list, so what the film strip shows is exactly what the arrow keys will visit.
The sort is remembered (Settings > Mouse & keyboard, or `sort =` / `sort_desc =` in `settings.ini`); shuffle never is. RAW and JPG of one
shot are separate entries unless you ask for them as one (`Shift+Q`, see below).

**RAW + JPG.** The factory rule is that the RAW and the JPG of one shot are two pictures, each with its own number in the list: nothing is hidden,
so nothing is skipped when you cull or hand files to an editor. For a folder full of pairs there is a switch, `Shift+Q` in the viewer and
`Ctrl+Shift+G` in NuGallery (also View menu, right-click menu and Settings > Viewer): **one picture for each pair**, the JPG (or HEIF) standing for both.
Then delete, move, copy, rename and drag act on **both files**, undo brings both back, and a rating goes to both sidecars. A RAW without a JPG, or a JPG without a
RAW, is always listed on its own, and "RAW only" in NuGallery still shows the RAW files. Nothing is merged on disk.

## Ratings, colour labels and culling (XMP)

`Shift+1` … `Shift+5` give 1 to 5 stars (`Shift+0` none; the same key again clears it), `Ctrl+Shift+X` rejects, and `Shift+6` `Shift+7` `Shift+8` `Shift+9` `` Shift+` ``
are the labels red, yellow, green, blue, purple (`` Ctrl+Shift+` `` removes it). They work in the viewer, in NuGallery (several selected pictures take the
same value) and in the right-click menu (**Rating**). The value is written at once into the picture's **XMP sidecar** with the fields every
photo program reads (`xmp:Rating`, -1 = rejected, and `xmp:Label`):
an existing `IMG_0001.CR2.xmp` (darktable) or `IMG_0001.xmp` (Bridge, Lightroom, XnView) is updated in place and **everything else in it is kept byte for byte**;
without one, a RAW gets `IMG_0001.xmp` and every other file `IMG_0001.jpg.xmp`. The picture itself is never touched. A rating inside the
picture's own XMP (a JPEG exported from Lightroom) is read too. NuGallery draws the stars and the label on the thumbnails and **View > Show rating** (or the
toolbar's Show button) keeps only what you want: three stars and up, not rated, rejected, hide rejected, one colour. The viewer shows the rating in the top bar.

## Plug-ins

A folder in `%APPDATA%\NuViewer\plugins` can add **a picture format** (a program that turns a file into a PNG) or **a command** in the right-click
menu (**Plug-ins**). Plug-ins are separate programs, can only use files inside their own folder, are stopped when they take too long, and `plugins = off`
loads none: [`docs/plugins.md`](plugins.md), with two examples in `docs/plugin-examples/`.

**Film strip** (pointer on the right edge, or `L`, or the viewer-controls button): thumbnails come from the gallery's cache, only the
rows on screen are made. The current picture is outlined; click a thumbnail to jump, wheel over the strip scrolls it.

**Read mode** (`B`) shows two pages side by side as one picture, so zoom, hold-to-zoom and panning work on the pair.
How pages pair up: from the *start page* on they go two at a time (2+3, 4+5 ...), pages before it (the cover) stand alone, and a
wide scan (more than 1.2 × as wide as tall, i.e. a double-page spread already) stands alone and the pairing carries on after it.
*Setting the start page:* the default is page 2 (cover alone), changed in Settings; if a book comes out wrong, go to the page that
should be the **first of a pair** and press `Shift+B`: pairs now start there (remembered for that folder during the run).
`Ctrl+B` swaps the sides for right-to-left books. Next / previous move a whole spread; the slideshow too.

## Menu bar, zoom keys, credits (every program)

Put the pointer on the **top edge** of the window, or tap **Alt** (or **F10**): a menu bar (File, Edit, View, ... Help) appears; **Alt+F**,
**Alt+E**, **Alt+V** ... open a menu, Left / Right / Enter / Esc work inside the bar. **Ctrl +** and **Ctrl -** zoom (in the gallery:
fewer / more columns), **Ctrl+0** resets. Deleting asks first (Settings > Viewer to turn that off) and **Ctrl+Z** brings back a deleted,
moved, renamed or copied file in the viewer and in the gallery. **F1** is the help page of each program; the credits (author and the
open-source libraries NuViewer stands on) are at the bottom of it.

## Video, sound, 360, dim and the canvas

- **Video and sound** play in the viewer (Space / P, Shift+Left / Right seek 5 s). The bar at the bottom edge is the same for video, sound, GIF / APNG / WebP,
  image sequences and slideshows: play, step, a seek track that shows a picture of the spot under the pointer, speed (1x 2x 4x 0.5x), loop (Shift+L),
  sound (Shift+M) and volume. On a video or a sound, **mark in / out** (`Shift+Home` / `Shift+End`, or the two buttons beside the track) and **Save trim…**
  (`Ctrl+Shift+T`, Tools) writes the range as a new MP4 next to the file; **Save GIF…** (`Ctrl+Shift+I`) writes it as an animated GIF. Both re-encode,
  never touch the source, and can be cancelled. A WAV is shown as its waveform. Video Windows has no decoder for (10-bit 4:2:2 camera files, MXF) is played through a copy that
  ffmpeg makes in the background, if ffmpeg is installed (Settings > Archives & PDF). R3D / MXF / BRAW play through a proxy file with the same name when one exists.
- **360 view:** Shift+P on a picture twice as wide as it is high (drag looks around, wheel zooms).
- **Dim:** Shift+D darkens the screen (how much: Settings > Screen & play). **Canvas:** a colour, the picture itself blurred, or a picture file of your own.
- **Reading style:** Ctrl+B switches Western (left to right) and Japanese (right to left) reading in read mode.

## NuQuick (Space-bar preview in Explorer)

`nuquick.exe` sits in the background (tray icon, ~2 MB, no CPU) and shows the picture selected in Explorer or on the desktop when you press
**Space**, like Quick Look on a Mac. It never takes the focus: the arrow keys keep moving Explorer's selection and the preview follows;
**Space** or **Esc** closes it, **Enter** opens the picture in NuViewer. Space is only taken while Explorer is in front and the file list has the
focus (typing a file name still works), and the keyboard hook exists only during that time. Switch it on and off in **Settings > Space preview** (also Start with Windows); the tray icon's menu has Pause, Start with Windows, Settings and Quit.
Details, measurements and what is not verified yet: `docs/nuquick.md`.

## NuGallery (the gallery)

`nugallery.exe` is the folder browser. Start `nuviewer.exe` without a picture (or `nugallery.exe [folder or file]`) and it
opens; it remembers the last folder, view and pinned panels. It starts fullscreen like the viewer (`--windowed` opts out).

- **Edges** (the pointer rests there for a moment): **left** the folder tree plus folder data and folder size, **right** the
  details of the focused file (preview, name, size, histogram, editable properties, EXIF), **top** the toolbar (previous /
  next file, back, forward, up, address bar, sort, show only…, thumbnails / details / list, search, tools, exit), **bottom**
  the Windows taskbar. Each panel has a *Pin* button (or `Ctrl+B` / `Ctrl+I` / `Ctrl+T`) to keep it open and docked.
- **Mouse:** wheel = previous / next file (Shift+wheel scrolls), Ctrl+wheel = thumbnail size (columns), click selects (Ctrl
  adds, Shift ranges, dragging on empty space draws a selection box), double click or middle click views the file (a folder is
  entered), right click = menu. Alt+F4 exits.
- **Keys:** Space = view in NuViewer, Enter = next file, `1`-`5` = thumbnail size, `` ` `` = reset the size, **a letter jumps to the first name that starts with it**,
  Ctrl+1 / 2 / 3 = thumbnails / details / list, Ctrl+J sort, Ctrl+R shuffle, F8 slideshow, F2 rename, Del Recycle Bin, Shift+Del delete for good,
  Ctrl+N new folder, Ctrl+C / X / V, Ctrl+Shift+C copy path, F6 / F7 move / copy to, F5 refresh (the folder also refreshes
  itself when files change outside; Settings > Viewer turns that off), Ctrl+F search, Ctrl+L address
  bar, Backspace or Alt+Up = up, Alt+Left / Right = back / forward, F1 = the whole list.
- **Menu:** open, slideshow, quick edit (rotate, flip), edit with…, show file location, refresh, shuffle, select (item, all,
  none), copy image / file / path, cut, paste, copy to, move to, print, new folder, rename, delete, **compress** (when several
  files are selected), quick convert (JPEG, PNG, WebP, BMP, resized JPEG). With several files selected a **Batch** submenu (also
  under Tools) opens: rename (pattern with `{name}`, `{n:3}`, `{date}`, `{taken}`…, find / replace, case), convert, change
  time stamp, remove metadata. Properties are written through Windows' property system, so JPEG and TIFF keep them in the
  file itself.
- **Batch convert:** the convert dialog writes JPEG, PNG, lossless WebP, BMP, TIFF, TGA and QOI in-process, plus AVIF,
  JPEG XL and lossy WebP through your own ffmpeg (those three stay unpickable, with a hint, when ffmpeg is not installed;
  ffmpeg is never bundled). Resize is downscale-only (percent / long edge / width / height, never up); transparency is
  kept instead of flattened silently (a format that cannot store alpha falls back to PNG with a note, unless you ask to
  flatten on white or black). *Write a log* saves one text log per run in `%LOCALAPPDATA%\NuViewer\logs`, and an
  after-job action can shut down, restart or sleep the PC when the batch ends (countdown you can cancel; skipped when
  something failed unless you tick otherwise). Picture batches run in NuTasks in the background, so they survive
  closing the gallery and resume after a restart. **Convert video…** (Batch / More / Tools) transcodes selected clips
  through your own ffmpeg: Automatic plans each file from its probe (efficient codec, then resolution, frame rate and
  audio bitrate down the ladder, every step explained; *Most compatible* ends at H.264, *Best quality* at H.265),
  Manual takes codec/container/size/fps/audio verbatim with warnings; a file-size target ("at most N MB") is met by
  two-pass encoding, and the frame rate can be dropped or raised (duplicate / blend / motion interpolation) at the
  same duration. Extracting an audio-only file is not offered yet.
- **Culling:** *Show > Similar pictures* (also in the toolbar's Show dropdown) keeps only pictures with a near-duplicate in
  the folder — **Exact** (same perceptual hash) or **Similar** (a small Hamming distance) — so bursts and resized copies are
  easy to see; it is a per-run view state and is never saved. With it on, **Keep the best…** previews a group and deletes
  the rest as one undoable batch (or marks them rejected): `docs/cull.md`. **More > Make a contact sheet (PNG)** lays the selected pictures
  (or the folder) out as a grid with file-name captions, beside *Make a PDF*; the cells use the thumbnail cache, so it is a
  fast proof sheet and a PDF version is the listed follow-up (`docs/cull.md`).
- **Collections (Picks):** gather pictures from several folders into a named collection without moving them
  (right-click or File > Picks (collections)). A collection opens as a normal gallery listing, so rating, copy, move,
  delete with undo, drag and drop and opening in the viewer work on its entries. A line whose file has gone stays in it and
  is flagged *missing* until you check and remove it; collections can also be exported / imported as CSV (path, rating,
  label, date taken), renamed and deleted. They are plain text `<name>.lst` files in
  `%LOCALAPPDATA%\NuViewer\collections`, one path per line, so they can be edited by hand.
- **Folders show a cover**: the first picture inside is on the folder's tile. The items have a **scroll bar** (drag it, or click
  the track). **Drag and drop:** files can be dragged out of the gallery to Explorer or any program that takes files, and files
  dropped on the gallery (from Explorer, or another program) are copied or moved into the folder under the pointer or the
  current folder (moved within a drive, copied between drives; Ctrl forces a copy, Shift a move). Dropping a picture on the
  viewer opens it. Virtual files (mail attachments, pictures dragged out of a browser) and bare pictures can be dropped too.
  `Ctrl+V` also pastes a copied picture (saved as PNG); `Ctrl+C` on one picture copies its file and its pixels.
- **Closing:** closing the gallery closes the viewer it opened; closing a viewer that was opened from the gallery returns to the
  gallery; with no gallery running, closing the viewer ends the program.
- The viewer follows the gallery's order (sort is shared; shuffle is passed along), and closing it returns to the gallery with
  the last picture seen selected.

### Archives and PDF

Space or a double click on a **CBZ** opens it in NuViewer as a paged comic: pages follow the archive's full relative names in natural order, the arrow keys and wheel turn pages, and **Read mode** (`B`, `Ctrl+B`, `Shift+B`) pairs them. Only the page being read is decoded; the whole archive is not unpacked. An encrypted, damaged or unsupported CBZ falls back to the gallery's password/extraction path.

Unity asset bundles open as folders too (textures as PNG, TextAssets, and a list of everything inside; see `docs/unityfs.md`). Opening an archive or a bundle in NuViewer goes to the gallery. Other archives (zip, 7z, rar, tar and AES zips through 7-Zip, else Windows' tar) open as folders; a password is asked for when needed and the pictures are unpacked into a cache (`%LOCALAPPDATA%/NuViewer/arc`, 1 GB, cleaned by itself). Right-click > Compress (format and level in Settings), Unpack here (Ctrl+Shift+E), **Make a PDF** (Ctrl+Shift+P): the selected pictures, the selected folders, or this folder; JPEGs go in untouched. **Make a slideshow (MP4 / WebM)** is its sibling: a common canvas, a chosen time per picture and cross-fade, made in the background (WebM needs your own ffmpeg).

## NuEditor (the editor)

`nueditor.exe` is the third program: **E** in the viewer or **F4** in the gallery opens it on the picture, **Esc** puts you back where you
were. It works on a window-sized copy of the picture, so every slider is instant whatever the picture's size, and renders on its own
thread so the window never waits. Details, speed numbers and status: `docs/nueditor.md`.

* **Auto** (`A`, or the button at the top of the White balance group): measures the picture and sets white balance, exposure
  and the black / white points in the sliders, so every value stays visible and editable; a strong warm cast (a sunset) is
  only partly corrected, and Ctrl+Z takes the whole press back.
* **Colour checker** (`G`, or the button under Auto): click the four outer corners of a classic 24-patch chart
  (top-left, top-right, bottom-right, bottom-left); the 24 patches are measured and a 3×3 correction is solved in linear
  light and kept in the recipe, so preview, saving and NuGallery's batch all use it. Reset the White balance group to clear it.
* **Panel** (right, Tab hides it): White balance (temperature, tint, four-axis shift, `W` picker), Light, Colour, Detail (sharpen,
  clarity, vignette, bloom), Composition (rotate, Pitch / Yaw / Zoom / Fisheye, `,` `.` turn 45, `H` `V` flip, `R` crop and
  straighten with Ctrl+drag), Heal, Film (LUT, noise reduction, grain, film blur), Curves, Hue wheel, Presets, Export copy. Drag or wheel a slider,
  right-click puts it back, double click = the value before the last save, triple click = zero, right-click a header resets the group, `0` resets all, `C` shows the original, `S` splits
  original | edited.
* **Heal tools**: `K` clone and `J` heal (Ctrl+click the place to copy from, then paint), `M` remove, `P` patch (outline the flaw,
  drag it onto a good place), `E` red-eye, `[` `]` brush size.
* **Look at it**: wheel / `1` `2` `4` / `F` zoom and pan (also on turned or cropped pictures), `Y` histogram -> RGB parade -> vector
  scope with the skin line, `X` false colour.
* **Keeping the edits**: Esc asks (pair file / new file / burn in / discard); Settings > NuEditor chooses the default and the format,
  JPEG quality, name suffix and EXIF of copies. The pair file `IMG.jpg.nuedit` is plain text next to the picture; the viewer and the
  gallery show the picture with it applied, and copying a picture puts those edited pixels on the clipboard (viewer `Ctrl+C`;
  NuGallery `Ctrl+C` on one picture, or **Copy picture**) while the file on disk stays the original. `Ctrl+S` saves the default way,
  `Ctrl+Shift+S` saves a copy with the *Export copy* options
  (resize with a chosen algorithm, format, colours, file size, watermark, plain-background removal). `Ctrl+Z` / `Ctrl+Y` undo and
  redo (200 steps); `Ctrl+Alt+Z` brings back the original of a burned-in picture (the viewer's and the gallery's `Ctrl+Z` do too,
  and NuGallery has **Undo edit** in its right-click menu).
* **Presets**: *Save this look as a preset* in the Presets section; a click applies one. NuGallery's *Convert* can apply a preset or the
  edits in the pair files to many pictures at once.

## NuImporter (the import tool)

`nuimporter.exe` brings pictures in, from five source tabs on a hand-drawn window: **Screen** (a region or the whole screen), **Clipboard** (Windows' clipboard history, read in RAM through the official API), **Files** (files and folders), **Drive** (drives and cards) and **Camera** (a USB webcam, a WIA device, or a cable camera through the bundled libgphoto2). A live preview with a film strip sits in the middle, the output (folder, name pattern, format, quality) and the activity list on the right; the side panels collapse, and the camera tab records video and has its own live view, histogram and focus controls. `F1` lists every key and each one can be remapped in Settings > Mouse & keyboard. Details: `docs/importer.md`.

## NuNote (the notepad)

`nunote.exe` edits text files with syntax colours (text, Markdown, JSON, HTML / XML / CSS / JS / TS, YAML, TOML, INI, Rust, Python, C family, shell, SQL, batch, PowerShell), shows rendered Markdown beside the source (`Ctrl+1` source, `Ctrl+2` rendered, `Ctrl+3` split) and keeps the file's encoding and line ends. Find / replace, go to line, word wrap and zoom; `E` in the viewer or `F4` in the gallery opens a text file in it.

## Keys and mouse (the viewer)

Press **F1** (or **H**) in the app for this list; these are the defaults and **Settings** changes them.

| Key / mouse | Action |
|---|---|
| ← → · Space · Backspace · PgUp PgDn · Home End | previous / next / first / last (pages first in a document) |
| `Ctrl+←` `Ctrl+→` · `Ctrl+Home` `Ctrl+End` | previous / next / first / last *file* |
| `Shift+1`…`Shift+5` · `Shift+0` · `Ctrl+Shift+X` | stars 1 to 5 · no stars · reject (saved in the picture's `.xmp` sidecar) |
| `Shift+6` `7` `8` `9` · `` Shift+` `` · `` Ctrl+Shift+` `` | colour label red / yellow / green / blue · purple · none |
| `Shift+Q` | RAW + JPG as one picture / two pictures (gallery: `Ctrl+Shift+G`) |
| Mouse wheel | previous / next picture, page or frame (in the gallery: scroll; in 3D: zoom) |
| Hold left button · drag while held | zoom to 100% (200% if the picture is smaller than half the screen) and pan; release returns to the fitted view |
| `Ctrl` + drag | zoom into the dragged area (Esc cancels) |
| Click on a zoomed picture | back to the fitted view (dragging pans instead) |
| `Ctrl` + wheel | zoom around the pointer |
| `F` · `A` | fit ⇄ 100%: one toggle between the two *base views* (fit also enlarges a picture smaller than the window; Settings > Viewer switches that off) |
| `1` `2` `3` `4` `5` · `` ` `` | 1x … 5x of the base view (fit or 100%, whichever is on) · reset zoom |
| `Ctrl+Shift+L` | **view lock**: keep the zoom, pan and base view when you go to the next / previous picture (the info bar says "view locked") |
| `]` `[` · `Shift+]` `Shift+[` | rotate +45° / −45° · +90° / −90° |
| `Ctrl+S` | save the rotation (JPEG / PNG are rewritten in place, other formats get a PNG copy; the original is backed up and `Ctrl+Z` restores it) |
| Pointer on the left edge · `V` | viewer controls: a vertical bar (next, previous, fit, 100%, fullscreen, NuEditor, ±45°, slideshow, image sequences, gallery, settings, help, close). It closes when the pointer leaves it; `V` keeps it open |
| `E` | NuEditor (the picture editor, see below; Esc there brings you back to this picture) |
| 3D: drag · `Shift`+drag · wheel | turn the model · slide it (pan) · zoom; `F` resets all three |
| 3D: `T` `N` `W` `Shift+S` | texture · normal map · wireframe · shadow on/off |
| 3D: `Shift+T` `O` `X` `Y` `Z` | next shading · perspective / orthographic · turn the model 90° about X / Y / Z (Shift = back) |
| Right click | context menu (every action with its shortcut, *Open with* your programs, Settings) |
| Pointer on the top edge | info bar: name, size and megapixels, file size, position, speed, zoom |
| Pointer on the bottom screen edge | shows the Windows taskbar while in fullscreen |
| `G` · Tab · Enter | gallery (arrows select, wheel scrolls, Ctrl+wheel changes size) |
| `F11` · `Alt+Enter` | windowed ↔ fullscreen (pictures open fullscreen; the pointer hides when idle) |
| `I` | file info and EXIF |
| `S` · `+` `-` | slideshow · faster / slower |
| `J` · `Shift+J` · `R` | sort by name → date → size → type · ascending / descending · **shuffle** (random order; `R` again restores the sort). Next / previous, the gallery, the film strip and the slideshow all follow this order |
| Pointer on the right edge · `L` | **film strip**: a vertical column of thumbnails of the folder. Click one to jump to it, wheel over it scrolls it, its header sorts (Name / Date / Size / Type, ▲▼) and shuffles. It closes when the pointer leaves; `L` keeps it open |
| `B` · `Shift+B` · `Ctrl+B` | **read mode** (books, comics): two pages side by side with no gap · pairs start at the page on screen · left-to-right / right-to-left (manga) |
| `Q` | fold numbered pictures into image sequences / show every picture (gallery) |
| `P` · `C` | play / pause a sequence or animation · keep the playback bar on screen |
| `F2` | rename (the name part is pre-selected) |
| `Del` · `Shift+Del` | Recycle Bin · delete permanently |
| `F5` · `F6` / `M` | copy to… · move to… |
| `Ctrl+Z` | undo rename / move / copy / delete |
| `Ctrl+C` · `Ctrl+Shift+C` · `Ctrl+E` | copy image + file · copy path · show in Explorer |
| `Ctrl+X` · `Ctrl+V` | cut the file · open copied files or a copied picture |
| `Alt` + drag | drag the file out to Explorer or another program (in a borderless window Alt + drag moves the window) |
| `Ctrl+,` · `F9` | Settings |
| Middle mouse button | close the viewer (not in the gallery) |
| `Esc` | close panel / stop slideshow / back from the gallery / quit |

## Settings

`Ctrl+,` (or right click > Settings, or `nuviewer.exe --settings`) opens the Settings window; OK applies and saves at once.

- **Colour:** colour management on/off, the output profile (sRGB / the Windows display profile / a profile file) and the
  assumed profile of pictures that carry none. Saved rotations and the clipboard always stay sRGB.
- **CMYK & RAW:** what a CMYK picture without a profile is taken to be (Coated FOGRA39 / SWOP / a file), the rendering intent
  (relative colorimetric by default, perceptual, saturation, absolute) and black point compensation; and how camera RAW
  is shown: developed full size (default), developed half size, or the camera's embedded preview, and whether gallery
  thumbnails of RAW files are developed too (slow: whole files are read). See `docs/raw-development.md`.
- **Viewer:** background colour, open fullscreen or windowed, what holding the left button does
  (automatic 100% / 200% for small pictures, always 100 / 200 / 400%, off) and what counts as "small", image sequences
  (fold, minimum length, playback speed), keep the playback bar visible, always show the disk read / write speed, and
  load the textures of 3D models, the left-edge viewer controls on/off, and what happens to a rotated picture when you
  move on (ask every time, or save automatically), and **List documents**: zip / cbz, docx / xlsx / pptx / odt, txt and
  Affinity files appear in folders and the gallery with a preview picture (the first page, the Office thumbnail, the
  first lines of the text) or a card with name and size.
- **Memory use** (on the Viewer page): how many neighbouring pictures stay decoded around the one on screen, and how
  big the picture cache may get. *Low* keeps only the next picture ready (least memory; going back waits a moment),
  *Balanced* (the default) 2 pictures ahead and 1 back, *Fast* up to 8 neighbours and recent pictures (most memory,
  fastest browsing), *Custom* is Balanced with your own cache size in MB. The compare ceiling stays as it is, and a
  minimised viewer window gives every picture back except the one on screen (a slideshow or a video keeps running).
- **File types:** the format check-box list (same as `--associate`), applied with one button.
- **External programs:** a list of programs the current picture can be sent to (*Open with* in the right-click menu).
  The command line uses `{file}` for the path, e.g. `"C:\Program Files\Adobe\Adobe Photoshop\Photoshop.exe" "{file}"`.
- **3D:** shading (combined, diffuse, cartoon, normals, unlit), texture / normal map / wireframe / floor shadow, the light
  (from the viewer, or fixed in the scene; angle and height), perspective or orthographic, which axis is up and a
  90° turn per axis for models that arrive face-down. The T / N / W / Shift+S / O / X / Y / Z keys change the same values.
- **Mouse and keyboard:** wheel action (pages / zoom / nothing), the top info bar,
  the taskbar reveal, and every keyboard shortcut (several keys per action, conflicts are refused, Reset restores
  the default). Also here: the sort order (name / date / size / type, descending), the film strip on the right
  edge, and read mode (the page its first pair starts at, right-to-left).

All dialogs (Settings, the file-type chooser, questions) belong to the viewer window: Alt+Tab shows one NuViewer entry and
switching back lands on the dialog that is waiting, not on a window that looks frozen. Errors carry a code
(`NV-xxxx`, see `docs/error-codes.md`).

Everything is stored in `%APPDATA%\NuViewer\settings.ini`, a plain `key = value` file you can also edit by hand
(unknown or invalid lines are ignored). The environment variable `NUVIEWER_SETTINGS` points to another file.

### Image sequences and playback

A run of files named `name_0001.png, name_0002.png, …` (same name, same extension, numbers one apart, at least the
configured length) can be folded into one gallery tile with a frame count (`Q`, or Settings). Opening it shows the
first frame; **P** plays it at the configured frame rate, `+`/`-` change the rate. RAW and JPG of the same shot are never
folded together (a run only holds files with the same extension), and folding is **off by default** because camera
files (`DSC_0001.jpg, DSC_0002.jpg …`) look exactly like a sequence.

The **playback bar** at the bottom of the viewer (near the bottom edge, or always) controls whatever plays over time:
a slideshow, an animated GIF/APNG/WebP (play/pause, frame stepping, seek, speed) or a sequence (play/pause, frame stepping,
seek, frames per second). Video and sound use the same bar (play/pause, seek, time, speed, volume).

- **0.4.1:** colour picker (K) and palette (Ctrl+K) in the viewer, gallery and editor; hue curves and a colour warper in NuEditor; borderless window (Shift+F11); every text box editable (select all, copy, paste, menu); see `CHANGELOG.md`.
- **0.4.0:** fonts (specimen sheet with your own sentence, Settings > General), many more archives / disc images (CAB, ISO, DMG, WIM, cpio, RPM, DEB, tar in gzip ...), game packs, Krita / OpenRaster / GIMP XCF / Paint Shop Pro / CorelDRAW / XPS / DWF / U3D / VRML files, see `CHANGELOG.md` and `docs/session19.md`.
- **0.3.2:** the 16 NuGallery bugs and 2 viewer bugs of 2026-11-17 (a video as the first picture no longer freezes on its first frame; damaged / streamed zips open; folder tree with right click, drag and drop and sideways scroll; Back / Forward keep the view; hints; Open with; video preview with controls; fit enlarges small pictures), see `CHANGELOG.md` and `docs/session18.md`.
- **0.3.1:** more clipart and legacy formats (PCD, DCX, CLP, CIN, DPX, PDN, WAL, WAD, CPT, PS, HP-GL, CGM, flat DXF); the full list of what opens, what NuEditor can edit and each format's name is in `docs/formats.csv`.

## New in 0.10.0-alpha1

Details: `CHANGELOG.md`.

- **NuImporter got a hand-drawn window** like NuEditor's and NuGallery's: a source tab bar (Screen / Clipboard / Files / Drive / Camera), collapsible side panels, a preview that zooms and pans, a film strip of the session, a live camera preview, a full shortcut set (`F1` lists it; every key can be remapped) with hover tooltips, and `NV-9001`…`NV-9009` error codes for import and camera failures.
- **The Clipboard tab reads Windows' clipboard history** through the official WinRT API (no hook, no polling, no disk writes): the strip lets you copy an item back, keep it, remove it or bulk-save everything to the output folder.
- **NuGallery's batch convert grew up:** AVIF / JPEG XL / lossy WebP through your own ffmpeg, transparency kept instead of silently flattened, downscale by percent / long edge / width / height, a complete per-run log, an after-job power action, and a skip option for pictures already converted. **Convert video…** transcodes clips through ffmpeg with an automatic or manual plan, a file-size target and frame-rate changes. Batches run in NuTasks and resume after a restart.
- **NuGallery finds duplicate and similar pictures** (exact or near, by perceptual hash) and cleans them up as one undoable step; **collections (Picks)** gather pictures from several folders; **Make a contact sheet** and **Make a slideshow** joined *Make a PDF*.
- **NuEditor: Auto** measures a picture and writes white balance, exposure and the black / white points into the sliders; **Colour checker** solves a 24-patch chart; **Fisheye / lens correction** straightens a fisheye shot or bends a picture.
- **Trim a video or sound** into a new MP4 and **save a GIF** of a video from the viewer.
- **Undo is safer:** the shared edit journal is rewritten under a lock and atomically, and a restore refuses to put an old original over a picture that changed since. **Copy picture** copies the edited pixels; NuGallery can take back a burn-in.
- **The six other languages** (German, Spanish, French, Portuguese (Brazil), Chinese (Simplified), Japanese) have a file each and cover about 77 % of the texts; English and Thai are complete (`docs/localization.md`).

## New in 0.7.0

Details: `CHANGELOG.md`, `docs/unityfs.md`, `docs/spine.md`, `docs/live2d.md`, `docs/addons.md`.

- **Unity asset bundles** (`.unity3d .unityfs .bundle .ab .assetbundle`): the texture inside is the picture (more textures are pages), *Extract frames* saves them all. Opening one now shows it as a folder in NuGallery.
- **Quick edit in the viewer** (right-click > Quick edit: rotate 90°, flip), the same as the gallery's, with Ctrl+Z to bring the original back; the gallery's quick edit now refreshes the thumbnail and preview.
- **Layer panel** (`Ctrl+L`) for PSD, XCF and OpenRaster; **Spine** (3.8 - 4.3) and **Live2D** players.
- **Add-ons**: `docs/addons.md` and a new column in `docs/formats.csv` say which formats need ffmpeg, 7-Zip, a Store codec, the Live2D Cubism Core and so on, and where to get it.

## New in 0.6.0

Details, what was checked and what was not: `docs/session22.md`, `CHANGELOG.md`; installing and the portable copy: `docs/INSTALL.md`.

- **NuGallery group view** (View > Sort by > Group by, `Ctrl+Shift+J`): by type, app, name, date or size, ascending or descending, with a header strip per group.
- **NuNote**, the notepad (`nunote.exe`; `E` in the viewer / `F4` in the gallery on a text file): syntax colours for text, Markdown, JSON, HTML, XML, CSS, JS / TS, YAML, TOML, INI, Rust, Python, C-family, shell, SQL, batch, PowerShell; rendered Markdown beside the source (`Ctrl+1` source, `Ctrl+2` rendered, `Ctrl+3` split);
  keeps the file's encoding and line ends; find / replace (`Ctrl+F` / `Ctrl+H`), go to line (`Ctrl+G`), word wrap (`Ctrl+W`), zoom (`Ctrl+wheel`).
- **Extract frames** (`Ctrl+Shift+F`, every program): video / animation as numbered pictures, PDF as pictures of all pages, 3D as a turntable from the current view; transparency is kept (PNG when the chosen format cannot).
  **Share to...** (`Ctrl+Shift+H`): the Windows share sheet.
- **Sliders:** double click = the value before the last save, triple click = zero (NuEditor, Settings). RAW files in NuEditor show the camera's own white balance in kelvin; a GIF is edited as a whole; a video / PDF / 3D model hands the frame you are looking at to the editor.
- **3D view:** bones (`Shift+W`) and their names (`Shift+N`), outline (`Shift+O`), silhouette (`Shift+V`), support preview (`Shift+U`), turntable (`Shift+A` / `P`, speed on the playback bar).
- **Formats:** Spine, Toon Boom, Moho / Anime Studio, Adobe Animate (`xfl`), Pencil2D, Synfig, OpenToonz, TVPaint. **Languages:** eight language files; English and Thai are complete, the other six cover about 77 % (a missing text shows in English), and `auto` follows the Windows display language.
- **Setup, uninstall, portable:** a complete installer with an uninstaller that asks what to keep, and a portable zip that keeps its data beside the programs.

## New in 0.3.0

Details: `docs/session16.md`, `docs/session17.md`, `CHANGELOG.md`.

- **A logo and icons:** every program has its own icon now (the same glyph, one colour each: NuViewer blue, NuGallery teal, NuEditor orange, NuQuick violet, NuImporter green), in
  the exe, the window, the taskbar, shortcuts and the tray. Sources in `assets/` (`tools/winicon.rs` embeds them without rc.exe).
- **Faster first picture:** the first picture is painted on the CPU exactly as the GPU would draw it and stays until you zoom or move on, so nothing flickers when the GPU takes over.
  A damaged 30 MP JPEG opens in ~0.2 s (was 2 s); PSD, PNG, TGA, JPEG open in 0.1-0.2 s. Rapid next / back is 2-3x faster (pictures you have seen stay ready).
- **Formats:** PaintTool SAI, Clip Studio `.clip`, openCanvas `.oci` (size card), Daz `.duf`, 3ds Max `.max` (stored preview), slicer `.3mf`, MIDI (piano roll, plays through a built-in
  synthesizer), HTML pages, Flash `.swf` / `.fla`, damaged JPEGs. PSD / PSB transparency follows Photoshop's rule (fixes lost backgrounds).
- **Also:** ping-pong play, the RAW look toggle (Shift+R), paged documents stop at their last page.

## New in 0.2.0

The details, limits and what was not verified are in `docs/formats-0.2.md`, `docs/importer.md` and `docs/localization.md`.

- **Video:** `.` / `,` (and two bar buttons) step one frame forward / back, exactly. **Ctrl+Shift+S** saves the frame as a picture (Settings > Video snapshot: PNG 8 / 16 bit,
  JPEG, WebP, TIFF, BMP; folder; name). Colours are handled: Rec.709 / Rec.709-A / sRGB-as-shown for SDR; **HDR10 / HLG, 10 or 12 bit,** tone-mapped to sRGB or kept as a
  16-bit PNG tagged BT.2020 + PQ. Needs ffmpeg for the exact frame (otherwise the frame on screen is saved, and it says so).
- **Formats:** video mp4 webm mov mkv avi mpeg mpg flv AVCHD (mts, m2ts) vob ... and sound mp3 ogg opus flac alac aac m4a wma aiff au pcm ape dsd (dsf, dff) ...
  (Windows plays what it can; ffmpeg makes a playable, colour-correct copy of the rest). 3D: **3DS 3MF AMF DAE LWO DXF LAS USDA / USDZ Maya ASCII Unity packages** natively;
  STEP / IGES / Alembic / binary USD / DWG through FreeCAD, Blender, assimp or the ODA converter when installed; 3ds Max, Cinema 4D, Modo, ZBrush, Substance Painter, Marmoset,
  Softimage, Unreal files are closed formats: their stored preview picture is shown, or a message says what to export. **JSON, XML, YAML, TOML, INI, TSV ...** open as a coloured page.
- **Convert with one click:** "Convert to PNG / JPEG" in the right-click menu of NuViewer, NuGallery, NuEditor and **Explorer** (add it in Settings > Language & Explorer);
  next to the file, same name, nothing lost. Keys Ctrl+Alt+P / Ctrl+Alt+J in the viewer.
- **Quick upscale:** a copy N times as large (2 or more; Settings > Upscale also picks the filter: Lanczos, bicubic, Mitchell, Catmull-Rom,
  bilinear, nearest) from the right-click menu of NuViewer (Ctrl+Alt+U), NuGallery (also many pictures at once) and NuEditor, saved next to the
  original as `name_x2`. It runs in the background (**NuTasks**: an icon near the clock; a window with progress, pause, cancel and retry; a
  Windows notification when done; unfinished work is kept if it is stopped). A classic resize filter, not an AI model.
- **HDR pictures** (Radiance HDR, OpenEXR): exposure keys that bring highlights back, and HDR output on an HDR screen (first stage, not yet
  tried on real HDR hardware; video is still 8-bit: [docs/hdr.md](hdr.md)).
- **Upscale by model:** an AI upscale (Real-ESRGAN anime 6B, x4plus, animevideo v3, Remacri) with a before/after preview of a part of the
  picture, a size in times / pixels / megapixels, and batches through NuTasks (right click, or Ctrl+Alt+M). Needs a graphics card with Vulkan;
  the engine and models are not part of these sources and not under the MIT licence ([docs/upscale.md](upscale.md)).
- **NuImporter:** scanner, screenshot (Ctrl+Print Screen / Ctrl+Alt+Print Screen from anywhere, through NuQuick), clipboard, a camera on a cable or writing into a watched folder
  (tether), pictures inside PowerPoint / Word / zip / ISO files, a folder; then save at once, edit first, or put on the clipboard.
  Its **SD / External** tab is a card-to-disk transfer planner for a shoot day: pick the card, add several paste-to disks (each with its own picture/video/sound/extension filter),
  build a checklist, and copy with ROBOCOPY — with pause/resume from the saved checklist, a log, and exportable history.
- **NuEditor:** zoom out below the fit; click a value and type a number (beyond the slider's range); BMP / TIFF / TGA / QOI save formats; Ctrl+C.
- **`<` and `x`** at the ends of every menu bar: back to the previous program (the gallery) and close.
- **Settings** has a sidebar of categories with icons; the **credits** (F1) are centred with clickable website and support links; the **text is in files** (`crates/nv-text/lang`)
  so a language is one file (eight files: en, th, zh-CN, es, ja, de, fr and pt-BR; English and Thai are complete, the others cover about 77 %).

## Using it

```
nuviewer.exe <image-or-folder> [--gallery] [--new-window] [--windowed] [--actual-size]
nuviewer.exe --settings       # the Settings window
nuviewer.exe --associate      # tick which formats Windows should open with NuViewer (check-box list)
nuviewer.exe --register       # register all formats at once (current user only)
nuviewer.exe --unregister     # remove the registration again
```

Pictures open borderless fullscreen from the very first frame (no windowed frame first); `--windowed` opens a normal
window instead (`--fullscreen` is still accepted and means the default). `--actual-size` shows the first image at 100%
instead of fitted, handy for timing and pixel peeping.

Flags can go anywhere on the command line. **One window:** if NuViewer is already running, a second launch hands
its file/folder to the existing window (which comes to the front) and exits within a few milliseconds; a launch
with no arguments just brings the window forward. `--new-window` opts out. If the running window can't take the
request (it is stuck in a dialog, say) the new launch opens its own window after about three seconds.

Windows doesn't let a program make itself the default viewer. `--associate` (and the installer) therefore register
the formats you tick and then open Settings > Apps > Default apps > NuViewer, where each type has a "Set default"
button; the message afterwards says how many types already open with NuViewer and how many still wait for you there.
The same list is in the Start menu as *NuViewer file types*.

Thumbnails are cached in `%LOCALAPPDATA%\NuViewer\thumbs` (trimmed to 512 MB, least recently used first).
If something goes wrong the details are written to `%LOCALAPPDATA%\NuViewer\crash.log`.

## Building

Needs a recent stable Rust (MSVC toolchain) on Windows.

```
cargo build --release
cargo test
```

The programs are `target\release\nuviewer.exe`, `nugallery.exe`, `nueditor.exe`, `nuimporter.exe`, `nuquick.exe` and `nunote.exe` (keep them in one folder; the setup is `nuviewer-setup.exe`). If the drive holding the project is short on space, point cargo elsewhere
with `CARGO_TARGET_DIR`.

`tools\package.ps1` builds a release and produces

- `dist\NuViewer-<version>-setup.exe`: installer and uninstaller in one file (see below),
- `dist\NuViewer-<version>-portable-win64.zip`: portable copy (the programs, the README and this guide, and `.cmd` helpers for the file types).

### Installer

Double-click `NuViewer-<version>-setup.exe`: choose the folder (default `%LOCALAPPDATA%\Programs\NuViewer`), tick the
image formats and the Start menu / desktop shortcuts, press Install. Everything is per user (HKCU), no UAC prompt.
Removal is Settings > Apps > Installed apps > NuViewer (or `uninstall.exe` in the install folder). Silent use:

```
setup.exe /S [/D=<folder>] [/formats=all|none|default|jpg,png,cr2] [/nostartmenu] [/desktop] [/launch] [/log=<file>]
uninstall.exe /uninstall /S
```

Tests: `cargo test` per crate, plus `tools\test\e2e.ps1`, which drives the real installer, the format chooser and the
middle-click close against a scratch registry key and temp folders (your own file associations are never touched).
`tools\test\e2e-mouse.ps1` checks default fullscreen, wheel navigation, hold-to-zoom, area zoom and the context menu by
sending messages to the viewer window and reading its pixels back, so it never moves your real mouse (add
`-RealInput` to also test the taskbar reveal at the bottom edge; it skips itself if another program holds the focus).

## Layout

```
crates/nv-core     folder listing, decode pool + prefetch, thumbnails, gallery layout, file operations
crates/nv-text     the text of the programs (en.txt, th.txt, zh-CN.txt ...) and `t()` / `tr()`: one file per language
crates/nv-editor   NuEditor's engine, the formats it saves, quick convert's encoders
crates/nv-media    video and sound playback (Media Foundation + waveOut), frame stepping
crates/nv-codecs   all decoders, EXIF/ICC handling, resizing, metadata
crates/nv-render   Direct3D 11 renderer (textures, mips, bicubic shader, overlays)
crates/nv-win      Win32: window, input, text rasterising, shell integration, registry, form toolkit + file-type chooser, crash handling
nuviewer           the viewer (start-up, one picture at a time, HUD, film strip, editing)
nugallery          the gallery program (grid / details / list, panels, menus, file operations, batch)
nueditor           the editor (recipe engine, panel, retouching, import mode)
nuimporter         scanner, screenshot, clipboard, camera, pictures inside files
nunote             the notepad (syntax colours, rendered Markdown beside the source)
nuquick            Space-bar preview for Explorer (resident agent + borderless preview window) and the screenshot hot keys
setup              installer / uninstaller (carries a compressed nuviewer.exe)
```

Dev tools: `cargo run --release -p nv-codecs --example probe -- <files>` decodes files and prints timings and
pixel statistics (it never prints file names); `gen_test_anim` and `gen_big` write synthetic test images.
