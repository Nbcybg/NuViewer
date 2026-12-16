# Video, sound, 360 and the other playback pieces (session 14)

## Pieces

| Piece | Where | Notes |
|---|---|---|
| Video + sound playback | `crates/nv-media` | Media Foundation source readers (video as BGRA, sound as 48 kHz stereo PCM) + waveOut. `Player` = one video thread + one sound thread, `Scrubber` = a second reader for the seek-bar pictures. |
| Late binding | `nv-media/src/load.rs` | `mfplat.dll`, `mfreadwrite.dll`, `winmm.dll` are loaded with `LoadLibrary` the first time a media file is opened. A program that links the crate pays nothing at start-up (NuQuick stays at its ~2 MB). |
| Poster pictures | `nv-core/src/posters.rs`, `nv-codecs/src/media.rs`, `wave.rs` | A WAV is drawn natively (`wave.rs`, streamed, big files sampled); other sound = decoded peaks; video = a frame near 10% in. Registered with `nv_core::posters::register()` by the viewer, NuGallery and NuQuick. |
| Professional clips | `nv-codecs/src/media.rs` | R3D / MXF / BRAW are recognised by header; a proxy (same name `.mp4`/`.mov`, a `Proxy` folder, `_proxy`) is played instead; without one the message says what to do. ffmpeg (`nv-core/src/ffmpeg.rs`) makes pictures of what Windows can't decode and a 720p playable copy in `%LOCALAPPDATA%\NuViewer\proxy` (cap 2 GB). |
| The bar | `nuviewer/src/controls.rs`, `media.rs` | One bar for video, sound, animation, image sequence, slideshow: play, step, seek track with a picture of the spot under the pointer, speed 1x/2x/4x/0.5x, loop, volume (video/sound). |
| 360 view | `nv-render/shaders/pano.hlsl`, `nuviewer/src/display.rs` | Equirectangular only. The mip is chosen from the field of view (derivatives jump at the atan2 seam). `Shift+P`; a picture 2:1 and >= 2000 px announces itself. |
| Dim, canvas | `nuviewer/src/display.rs`, `nv_core::prefs` | Dim = a black veil under the UI. Canvas blur = the same texture drawn from a small mip over the window (no extra pass, no blur shader). |

## Clock and sync

`Shared::now_ms()` is the wall clock times the speed; the sound thread measures where the sound card really is (every 250 ms) and
moves the clock when it is off by more than 90 ms. Video frames wait for the clock, frames more than 120 ms late are dropped (never
longer than 250 ms without showing one). A seek bumps a generation counter; both threads restart from the new position and the video
decodes forward from the key frame without showing the frames before the target.
Speed changes restart the sound segment (pitch follows the speed: it is resampled, not time-stretched).
A video with no usable sound device keeps playing silently.

## Writing media

All three commands are user-initiated, write a **new** file next to the source through `fileops::unique_path`, and never
change the source picture.

| Command | Where | What it writes |
|---|---|---|
| **Save trim…** | viewer, playback bar marks / `Ctrl+Shift+T` / Tools | the marked range as an H.264 + AAC MP4 (`name_trim.mp4`) |
| **Save GIF…** | viewer, `Ctrl+Shift+I` / Tools | the marked range, or the whole clip when nothing is marked, as an animated GIF (`name_anim.gif`, at most 60 s, 240/360/480 px on the long side) |
| **Make a slideshow** | NuGallery, More / Tools, next to *Make a PDF* | the selected pictures (or the folder) as MP4, or WebM when the user's own ffmpeg is installed (`name_slideshow.mp4`) |
| **Convert video…** | NuGallery, File/Batch, More and Tools menus | each selected clip transcoded through the user's own ffmpeg: Automatic mode plans from the probe (codec → resolution → fps → audio ladder, floors 480p/12 fps, every step explained), Manual mode takes codec/container/size/fps/audio verbatim with warnings; an "at most N MB" target is two-pass. Runs as a gallery job (still-picture batches go through NuTasks); needs the user's ffmpeg, never bundled |

The encoder is one module, `crates/nv-media/src/writer.rs`. `Mp4Writer::open` adds an H.264 video stream (RGB32 input,
top-down BGRA) and, when asked, a 48 kHz stereo AAC stream (PCM16 input). `push_video` / `push_audio` take milliseconds and
convert them to the 100 ns units Media Foundation samples use; `finish` calls `Finalize` and `Drop` finalizes best effort.
It is late-bound through `load::mf()` like the readers, so a program that links `nv-media` still does not load `mfplat.dll`
at start-up. The default bitrate is `max(4 Mbps, width * height * 0.12)`.

**Trim re-encodes, it is not a stream copy.** Media Foundation has no remuxer, so the range is decoded and encoded again
(`nv-media/src/trim.rs`); the output is not bit-identical to the source and chapter / subtitle / multi-track data is lost.
If the machine has no H.264 encoder (rare), ffmpeg is asked instead when it is installed (`-ss` before the input, `-t` for the
range); without ffmpeg the error says so. Cancelling or failing removes the half-made file.

The slideshow uses one common even-size canvas (`1280 x 720`, `1920 x 1080`, or long edge 1280), letterboxes every picture
with Lanczos resampling (aspect kept, plain black bars), and samples 25 frames a second. A cross-fade overlaps the
**previous** picture's tail, so `n` pictures of `s` seconds with a fade of `f` last `n*s - (n-1)*f`; the last picture always
holds its full time. The optional file-name label is off by default. There is no music in the slideshow in v1 (the AAC path
exists for trim, so it is a follow-up rather than a new encoder).

Batch convert (stills) also writes AVIF, JPEG XL and lossy WebP through the user's own ffmpeg (`nv-core/src/ffmpeg.rs::encode_still`, libsvtav1 with libaom-av1 fallback; transparency is kept, or the file becomes PNG with a note when the format cannot carry alpha and *Keep alpha* was chosen). The seven built-in formats stay in-process and need no ffmpeg. One log per run goes to `%LOCALAPPDATA%\NuViewer\logs` when *Write a log* is ticked.

The GIF path decodes through `VideoReader` (the same software reader the player uses for stills and seek previews), keeps one
frame every `1000/fps` ms, resizes to the chosen long side, and writes through the existing NuEditor GIF encoder
(`gifenc::encode` + `write_atomic`); it needs no ffmpeg. The output is a silent, endlessly repeating GIF.

## Not done / not verified

- Audible output was not heard: `waveOutGetNumDevs()` is 0 in the tool session that runs the tests here, so the sound path
  was only exercised up to "no device". Everything else (decode, clock, seek, scrub, frames on screen) ran on a real H.264/AAC file.
- Windows has no decoder for the user's Fuji X-T4 MOV files (10-bit 4:2:2): they play through the ffmpeg proxy.
- Real R3D / MXF / BRAW files: none on this PC, only the header detection is unit-tested.
- Time-stretched (pitch-preserving) sound at 2x/4x; frame-exact stepping in video.
- Subtitles, multiple audio tracks, HDR tone mapping.
- The writing commands were checked with synthetic MP4s made by `Mp4Writer` itself (`cargo test -p nv-media`, `-p nugallery`,
  `-p nuviewer`); no real phone clip, 20-picture mixed-orientation set or real-hardware HiDPI run was done in this session.
- Stream copy / smart trim, music in the slideshow, HDR → HDR passthrough, and WebM without the user's ffmpeg are not built.
- Sending video batches to NuTasks and opening *Convert video…* from the viewer's playback-bar marks are follow-ups: video runs as a gallery job today, and the trim plumbing (`VideoConvertSpec::trim_ms`) has no viewer caller yet. Extracting an audio-only file from a clip is not offered.
- Alpha WebM on the 9.1 Gyan ffmpeg build: its `libvpx-vp9` drops the alpha chunk even when handed `yuva420p` (verified with the ffmpeg CLI, 2026-12-16), so an alpha source converts to WebM without transparency on that build. The runner probes the output and says so in the log (`alpha=flattened` plus a warning) instead of silently reporting `kept`. Keeping alpha in an animated WebP is the open alternative.
