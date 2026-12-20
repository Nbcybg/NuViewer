<p align="center">
  <img src="assets/icons/nuviewer-256.png" width="128" alt="NuViewer logo">
</p>

<h1 align="center">NuViewer</h1>

<p align="center">A simple, fast, light image viewer for Windows.</p>

NuViewer is a free, open-source image viewer for Windows, made by Noobcyborg studio. It is for people who look at pictures all day: photographers, artists, comic readers, and anyone who wants a photo to open at once. It also opens the formats that are hard to open anywhere else. It exists because those files usually need several programs, and showing a picture should not need the Internet, an account or a licence.

NuViewer knows more than 360 file extensions: photos, game and render formats, documents, vectors, 3D models, video and sound, comics, archives and text. About 200 are drawn or played, for about 80 more it shows the preview stored in the file, and the rest get an information card. Some need a free add-on ([docs/addons.md](docs/addons.md)). Around the viewer are NuGallery (the gallery), NuEditor (the editor), NuImporter (brings pictures in), NuQuick (Space-bar preview in Explorer) and NuNote (a notepad). What stands out: a film strip, read mode for books and comics, star ratings and colour labels written into XMP sidecars that other photo programs read, batch convert, AI upscale, and no network code of its own.

<p align="center">
  <a href="CHANGELOG.md"><img src="https://img.shields.io/badge/version-0.10.0--alpha2-blue" alt="version 0.10.0-alpha2"></a>
  <a href="CHANGELOG.md"><img src="https://img.shields.io/badge/status-alpha-orange" alt="status: alpha"></a>
  <a href="docs/INSTALL.md"><img src="https://img.shields.io/badge/platform-Windows_10_%7C_11-0078D6" alt="platform: Windows 10 | 11"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-green" alt="license: MIT"></a>
  <a href="https://github.com/Nbcybg/NuViewer/stargazers"><img src="https://img.shields.io/github/stars/Nbcybg/NuViewer" alt="GitHub stars"></a>
  <a href="docs/localization.md"><img src="https://img.shields.io/badge/i18n-8_languages,_83%25-purple" alt="i18n: 8 languages, 83%"></a>
  <a href="https://discord.com/channels/1572474506872750212/1572474507363491842"><img src="https://img.shields.io/badge/Discord-join_the_chat-5865F2" alt="Discord: join the chat"></a>
</p>
<p align="center">English 100%, ไทย 100%, Deutsch, Español, Français, Português (Brasil), 简体中文, 日本語 77% each.</p>

<p align="center">
  <a href="https://nuviewer.noobcyborg.com">Website</a> ·
  <a href="docs/plugins.md">Plug-ins</a> ·
  <a href="docs/addons.md">Tools and add-ons</a> ·
  <a href="docs/guide.md">Docs</a> ·
  <a href="https://discord.com/channels/1572474506872750212/1572474507363491842">Support</a>
</p>

## What's new in 0.10.0-alpha2

- **Search outside the folder in NuGallery:** a button at the search box searches this folder, its subfolders, or every drive, without writing an index.
- **Advanced search in NuGallery** (`Ctrl+Shift+F`): name words, types, size, date, dimensions, rating, label, tags, length, fps and codec, all combined.
- **More details columns** in NuGallery: Dimensions, Length, FPS, Frames, Codec, Tags and Rating, shown or hidden from the header.
- **Choose how much memory the viewer uses** (Settings > Viewer > Memory use): Low, Balanced (default), Fast, or your own size. A minimised viewer gives its memory back.
- **NuEditor:** Position X / Y after Pitch and Yaw, a centre for Fisheye, and a heal list where each stroke can be switched off, deleted, feathered and faded.
- **NuImporter shoots Canon cameras through libgphoto2** with the WinUSB driver, like other brands; Canon's EDSDK is gone (it locks the camera to EOS Utility).
- **Fixes:** after a graphics driver restart the picture comes back by itself (viewer, gallery, editor, importer), the Settings window no longer draws pages on top of each other, the film strip's scroll bar works, and the menu bar follows the pointer.
- **A Microsoft Store version** is being prepared.

0.10.0-alpha1 brought batch convert to AVIF / JPEG XL / WebP and video, duplicates, collections, contact sheets and slideshows in NuGallery, Auto / Colour checker / Fisheye in NuEditor, and NuImporter's new window.

The full list is in [CHANGELOG.md](CHANGELOG.md).

## Features

### Viewing

- One window in borderless fullscreen from the first frame (`--windowed` for a normal window); a second launch hands its file to the running window.
- Next / previous follow one sorted list per folder (name, date, size, type, shuffle), shared by the viewer, the gallery, the film strip and the slideshow.
- Fit or 100 %, 1x-5x, `Ctrl`+wheel around the pointer, `Ctrl`+drag into an area, and a view lock that keeps zoom and pan when you move on.
- EXIF rotation on the GPU; ICC colour management; CMYK pictures through their own profile.
- Film strip, read mode for books and comics (two pages, right to left, choosing where pairs start), 360 view, dim, canvas.
- RAW + JPG as two pictures, or as one (`Shift+Q`).
- Animations, image sequences, video and sound, all with the same playback bar.
- No size limit of its own: it checks free memory and disk space and says how much is needed. Very large JPEG / PNG / TIFF / BMP files are read already reduced.
- Opens in about 60 ms for typical photos (about 125 ms for a 12 MP phone photo), and flips between images in a frame.

### Formats

| Kind | Examples |
|---|---|
| Photos | JPEG, PNG / APNG, GIF, WebP, PSD / PSB, JPEG XL, JPEG 2000, DICOM, camera RAW (CR2, CR3, NEF, RAF, ORF, DNG ...) |
| Game and render | TGA, DDS (BC1-BC7), PNM, Radiance HDR, OpenEXR, QOI |
| Documents | PDF, Illustrator `.ai` (PDF compatible) |
| Vector | SVG / SVGZ, EMF / WMF, EPS (fully drawn with Ghostscript) |
| 3D models | STL, OBJ, PLY, glTF / GLB, FBX, VRML |
| Video and sound | MP4, WebM, MOV, MKV, AVI, MP3, OGG, FLAC, WAV ... (Windows plays what it can; ffmpeg for the rest) |
| Comics and archives | CBZ as a paged comic, zip, 7z, rar, tar, ISO, Unity asset bundles |
| Text and code | JSON, XML, YAML, TOML, INI, TSV ... as a coloured page |

The full list, extension by extension, is [docs/formats.csv](docs/formats.csv); what needs an extra program is [docs/addons.md](docs/addons.md).

### Gallery and search (NuGallery)

- Grid, details and list views, with a folder tree, a preview, EXIF and editable properties in panels that pin and dock at the screen edges.
- Cached thumbnails; a folder shows the first picture inside as its cover.
- Search in this folder, its subfolders or every drive, plus advanced search by name, type, size, date, dimensions, rating, label, tags, length, fps and codec.
- Batch rename, convert, change time stamp and remove metadata; rename and remove metadata can be undone, change time stamp cannot, and convert writes new files.
- **Slideshow maker:** selected pictures (or the folder) become an MP4 or WebM video at 720p / 1080p, 0.5-10 s each, with an optional cross-fade and file-name label (WebM needs your own ffmpeg).
- Slideshow on screen, Make a PDF, contact sheet, print.
- Collections (Picks), group view, drag out to other programs, drag files in.

### Culling and organising

- Stars (`Shift+1`...`Shift+5`), reject (`Ctrl+Shift+X`) and colour labels (`Shift+6`...`Shift+9`) are written to XMP sidecars that Bridge, Lightroom, darktable and XnView read. The picture itself is never touched.
- Show only three stars and up, not rated, rejected or one colour; hide rejected.
- Similar pictures (Exact or a small distance) and Keep the best..., which removes the rest as one undoable step or marks them rejected.
- RAW + JPG pairs can act as one file for delete, move, copy and rename.

### Editing (NuEditor)

- Non-destructive recipe kept in a plain-text `.nuedit` pair file next to the picture; the viewer and the gallery show it applied.
- White balance, light, colour, detail, composition (rotate, keystone, fisheye), heal / clone / patch / red eye, film, curves, hue wheel, presets.
- **LUTs:** apply a `.cube` look-up table (3D or 1D, Adobe / Resolve format) in the Film group, with a strength slider.
- Auto, Colour checker, histogram / parade / vector scope, false colour, original / edited split.
- Keep the edits as a pair file, a new file or burned in, or discard them; Export copy with resize, format, watermark and more; 200 undo steps.

### Convert and upscale

- Convert to JPEG, PNG, lossless WebP, BMP, TIFF, TGA or QOI; AVIF, JPEG XL and lossy WebP through your own ffmpeg.
- Quick upscale (a resize filter, not AI) in the background through NuTasks; AI upscale (Real-ESRGAN models) needs a graphics card with Vulkan, and the engine and models come with the setup and portable downloads under their own licences, not MIT (see [docs/upscale.md](docs/upscale.md)).
- **Video converter** (NuGallery, *Convert video...*): transcode clips through your own ffmpeg. Automatic plans each file (Compatible ends at H.264, Quality at H.265) and explains every step; Manual takes codec, container, size, fps and audio as you set them; an "at most N MB" target is met by two-pass encoding and checked.
- Extract frames (video, PDF pages, a 3D turntable), trim a video or sound to MP4, save a GIF of a video.

### Import (NuImporter)

- Five source tabs: Screen, Clipboard (Windows' clipboard history), Files, Drive, and Camera.
- Output folder, name pattern, format and quality; a film strip of the session; a live camera view with focus and video recording.
- Cameras: a webcam, a WIA device, or a camera on a USB cable through the bundled libgphoto2 (many cameras need the WinUSB driver first; NuImporter has a button for it).

### NuQuick (Space preview)

- Press Space on a file in Explorer or on the desktop to preview it, like Quick Look on a Mac; Enter opens it in NuViewer, Space or Esc closes it.
- A tray agent of about 2 MB that does nothing while idle; Space is only taken while Explorer is in front and the file list has the focus.
- It also holds the screenshot hot keys (`Ctrl+Print Screen`, `Ctrl+Alt+Print Screen`).

### NuNote

- A text and Markdown notepad with syntax colours, rendered Markdown beside the source (`Ctrl+1` / `Ctrl+2` / `Ctrl+3`), find and replace, and the file's encoding and line ends kept.

### Plug-ins

- A folder in `%APPDATA%\NuViewer\plugins` adds a picture format (a program that turns a file into a PNG) or a command in the right-click menu.
- Plug-ins are separate programs: they can only start programs inside their own folder, a slow decoder is stopped, and `plugins = off` loads none.
- Interface 1 offers formats and menu commands only; see [docs/plugins.md](docs/plugins.md).

### Privacy and safety

- The programs' own code has no network code: no telemetry, no update check, no crash upload. The project's own tests check this; the details are in [docs/TRUST.md](docs/TRUST.md).
- Two programs it can start download something, and only after you click: winget (install ffmpeg / 7-Zip) and Zadig (the WinUSB driver).
- What it writes is a short and complete list in [docs/TRUST.md](docs/TRUST.md): settings, caches, XMP sidecars, `.nuedit` pair files, logs, and a crash log that is never sent.
- Pictures are not changed behind your back. Rating and editing write sidecars, and rotate or burn-in keep the original first (`Ctrl+Z` brings it back).

<details>
<summary>Ten keys to start with</summary>

| Key | What it does |
|---|---|
| `←` `→` / wheel | previous / next picture, page or frame |
| `F` | fit or 100 % |
| `G` | NuGallery |
| `E` | NuEditor |
| `B` | read mode (two pages) |
| `Shift+1`...`Shift+5` | stars 1 to 5 |
| `L` | film strip |
| `I` | file info and EXIF |
| `S` | slideshow |
| `Ctrl+,` | Settings |

</details>

Every key and every setting is in [docs/guide.md](docs/guide.md), and in the F1 help of each program.

## System requirements

- Windows 10 (version 1809 or later) or Windows 11, 64-bit.
- A graphics card with Direct3D 11: the renderer asks Windows for a hardware Direct3D 11 device and there is no software fallback.
- Vulkan only for AI upscale (Upscale by model).
- Optional: ffmpeg (video and sound Windows cannot play, AVIF / JPEG XL / lossy WebP, WebM), 7-Zip (7z, rar, AES zip), Ghostscript (EPS / PostScript), a Store codec for HEIC / AVIF.
- No administrator rights: the installer works per user.
- The download is not code-signed yet, so SmartScreen may warn about an unknown publisher; check the SHA-256 sums instead. See [docs/TRUST.md](docs/TRUST.md) and [docs/INSTALL.md](docs/INSTALL.md).

## Development

Needs a recent stable Rust with the MSVC toolchain, on Windows.

```
cargo build --release
cargo test
```

`tools\package.ps1` builds the release and writes `dist\NuViewer-<version>-setup.exe`, `dist\NuViewer-<version>-portable-win64.zip` and `SHA256SUMS.txt`.

| Folder | What it holds |
|---|---|
| `crates/nv-core` | folder listing, decode pool and prefetch, thumbnails, gallery layout, file operations |
| `crates/nv-text` | the text of the programs, one file per language, and `t()` / `tr()` |
| `crates/nv-editor` | NuEditor's engine, the formats it saves, quick convert's encoders |
| `crates/nv-media` | video and sound playback (Media Foundation + waveOut), frame stepping |
| `crates/nv-codecs` | all decoders, EXIF / ICC handling, resizing, metadata |
| `crates/nv-render` | the Direct3D 11 renderer (textures, mips, bicubic shader, overlays) |
| `crates/nv-win` | Win32: window, input, text rasterising, shell integration, registry, form toolkit, crash handling |
| `nuviewer` | the viewer (start-up, one picture at a time, HUD, film strip, editing) |
| `nugallery` | the gallery program (grid / details / list, panels, menus, file operations, batch) |
| `nueditor` | the editor (recipe engine, panel, retouching, import mode) |
| `nuimporter` | scanner, screenshot, clipboard, camera, pictures inside files |
| `nunote` | the notepad (syntax colours, rendered Markdown beside the source) |
| `nuquick` | Space-bar preview for Explorer and the screenshot hot keys |
| `setup` | installer and uninstaller (carries a compressed `nuviewer.exe`) |

Read on: [MAP.md](MAP.md) for where everything lives, [docs/plugins.md](docs/plugins.md) for the plug-in interface, [docs/localization.md](docs/localization.md) for text and languages.

Contributions are welcome as issues and pull requests on [GitHub](https://github.com/Nbcybg/NuViewer). A translation is one file in `crates/nv-text/lang`, copied from `en.txt`.

## Roadmap

```mermaid
timeline
    title NuViewer roadmap
    2027 Q1 : Screen adjust : Easy reframe : LUT viewer : Power collections : EXIF editor : Red recovery
    2027 Q2 : Stitch video : Re-timecode : Panorama maker : Auto colour correction : AI masks and depth
    2027 Q3 : NuImporter for Android and iPad : Frame to frame : Beta
    2027 Q4 : Relight : Precise colour
    2028 Q1 : Stable release
    After stable : Mac port
```

| When | Feature | What it does |
|---|---|---|
| 2027 Q1 | **Screen adjust** | Brightness, contrast, saturation and hue for a dark, bright or off-colour screen. Changes only what NuViewer shows: no file and no ICC profile is touched. |
| | **Easy reframe** | Reframe for social media without NuEditor: pick 9:16, 1:1, 4:5, 16:9 or your own W x H, place the frame, save a new file. Videos too. |
| | **LUT viewer** | Open a `.cube` LUT and see it at once on your own pictures and videos: 5 pools of up to 10 pictures each, missing files skipped, 5 built-in pictures when a pool is empty, compare with and without. |
| | **Power collections** | Collections in NuGallery's left panel that hold links, not copies: drag files in and out like a folder, choose to delete the link or the original, view one collection in NuViewer. |
| | **EXIF editor** | Edit date taken (also shift a whole shoot), camera, lens, exposure and GPS, with undo. |
| | **Red recovery** | Bring back detail in reds that are pushed too far (stage lights, flowers, sunsets). |
| 2027 Q2 | **Stitch video** | Join several videos into one; without re-encoding when they match, otherwise to a common format that is explained first. |
| | **Re-timecode** | Set a new start timecode (e.g. `01:22:23:10` to `01:00:00:00`) or sync it to the slate, for MOV / MP4 / MXF and BWF WAV, without re-encoding. |
| | **Panorama maker** | Stitch a panorama from the selected pictures. |
| | **Auto colour correction** | Find the colour checker in the picture by itself and correct the colours (the RAW too). |
| | **AI masks and depth** | Background removal for any picture, a click-to-select object mask (SAM) and a depth map from one picture, on the graphics card. |
| 2027 Q3 | **NuImporter for Android and iPad** | Bring pictures in from a phone or tablet. |
| | **Frame to frame** | Scrub a video by moving the pointer across its thumbnail. |
| | **Beta** | No new big features from here: fixes, speed, translations. |
| 2027 Q4 | **Relight** | Light a picture again from a mask, a normal map and a depth map: place lights and see the result live. |
| | **Precise colour** | Calibrate the screen with a Spyder or X-Rite / Calibrite colorimeter. |
| 2028 Q1 | **Stable release** | |
| After stable | **Mac port** | NuViewer on macOS. |

Done from the earlier list: the slideshow maker, fisheye correction and trimming video and sound. More detail on every item is in [docs/todo.md](docs/todo.md). These plans can change.

## Support the project

- **Star it** on GitHub: it helps other people find NuViewer.
- **Support it**: tell friends, report bugs, or translate it (one file in `crates/nv-text/lang`).
- **Donate**: [![Buy Me a Coffee](https://img.shields.io/badge/Buy_Me_a_Coffee-support-yellow)](https://buymeacoffee.com/noobcyborg)

NuViewer is free. A donation unlocks nothing, and every feature stays free for everybody.

MIT licence, made by Noobcyborg studio.
