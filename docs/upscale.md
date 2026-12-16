# Upscaling

Two ways to make pictures larger, from the right-click menus of NuViewer, NuGallery (also many pictures at once) and
NuEditor. Both write a new file next to the original and never over a file; both run in the background in NuTasks.

| | Quick upscale (Ctrl+Alt+U) | Upscale by model (Ctrl+Alt+M) |
|---|---|---|
| What does it | a resize filter | an AI network, then a resize filter to the asked size |
| Choices | Settings > Upscale: times (2 or more), filter | its window: model, size (times, long side, width, height, MP), filter; before/after preview of a part |
| Needs | nothing | the `upscale` folder and a graphics card with Vulkan |
| File name | `name_x2` | `name_anime6b_x2`, `name_remacri_3840px` ... |

## NuTasks

`nuviewer.exe --tasks` (the viewer started a second time: a program file of its own would have added about 16 MB). It owns
the queue (`%LOCALAPPDATA%\NuViewer\tasks\queue.txt`, `nv_core::jobs`); the other programs drop request files into its
`inbox`. Tray icon, a window (progress, pause, cancel, retry), a notification when a batch ends, unfinished work kept
after a stop or crash. A full disk or an engine that can't work pauses the queue instead of failing every picture. The AI
engine is in a Windows job object, so it ends when NuTasks does.

## The AI engine and its models (`third_party\upscale\`, not in the sources)

`realesrgan-ncnn-vulkan.exe` + `vcomp140.dll` + `models\`. The programs look for `upscale\` next to themselves
(`NUVIEWER_UPSCALE_DIR` for tests). To run from a build, copy the folder next to the built programs.

Where the files came from (2026-11-28):

* Engine and three models: `realesrgan-ncnn-vulkan-20220424-windows.zip` from
  <https://github.com/xinntao/Real-ESRGAN/releases/tag/v0.2.5.0>, 45,474,481 bytes, SHA-256
  `abc02804e17982a3be33675e4d471e91ea374e65b70167abc09e31acb412802d`. Not taken: `vcomp140d.dll`, the sample files.
* Remacri: `remacri-4x.bin` (SHA-256 `a43be595c0d743314c30b50fe7ef188be0c61cc55c46ce81adb79ba4b3c3fb7a`) and
  `remacri-4x.param` (`859ecba5b3592ecf3e76c93bed65e9f627b5236dd696aae5a84ecf8c93ab65ce`) from
  <https://github.com/upscayl/upscayl/tree/main/resources/models>.

About 86 MB. The setup and the portable zip were each 109 MB with it (about 36 to 37 MB without, 2026-11-27 builds).

### What the engine does that the code guards against (`crates/nv-core/src/ai_upscale.rs`)

* Exit code 0 when the input can't be read: success means the result file is there and has the right size.
* `-s 2` with a model made for 4x: the right size, only the top left quarter, no message. A model is only run at a scale it
  was made for; the filter does the rest. So 2x with those models takes as long as 4x.
* A missing model file crashes it: the files are looked for first.
* Out of graphics memory: tried again with smaller tiles (64, 32). **Not exercised: no test has run out of memory.**
* A black result from a picture that is not black is refused.

### Measured on one PC (Quadro P2000, 5 GB), 1920 x 1080 made 4x, with loading and saving

| Model | Time | Graphics memory |
|---|---|---|
| animevideo v3 | 5.2 s (2x: 3.0 s) | about 0.1 GB |
| anime 6B | 15.7 s | about 1.1 GB |
| x4plus | 47.5 s | about 1.3 GB |
| Remacri | 48.1 s | about 1.3 GB |

### Quality

Looked at on a few pictures only (a photo-like 3D render, drawn line art, and the two samples of the engine's download),
so the short descriptions in the window are a first guide, not a ranking. All four garbled small text. Remacri invented
shapes on a heavily compressed picture; x4plus and anime 6B darkened the foliage test picture; anime 6B and
animevideo v3 made rock in a photograph look drawn.

## Before a release (not done)

Making the package puts these files into it. Before it is given to anyone:

1. **Licences.** Remacri is CC BY-NC-SA 4.0: not for commercial use, and NuViewer's MIT licence does not extend to it.
   The engine's download holds no licence file and no separate statement for the model files was found. The licence
   texts for the engine, ncnn and realsr-ncnn-vulkan are only pointed to in `docs/third-party/upscale-NOTICE.txt`.
   The licences of the models Remacri was mixed from are not stated on its page.
2. **Signing.** `realesrgan-ncnn-vulkan.exe` is not signed (Defender found nothing on 2026-11-28).
3. **TRUST.md** says NuViewer has no network code. That is tested for NuViewer's own sources, not for the engine.

`third_party/upscale/` is in `.gitignore` for these reasons.

## Not done

* Downloading further models with one click (decided: like the ffmpeg install, by starting a Windows tool).
* AnimeJaNai (its files are ONNX, which this engine can't run as they are).
* Models of the user's own dropped into the folder (their scale would have to be known).
* 16-bit and HDR pictures are made as 8-bit; an animation gives its first frame.

## Tests

`cargo test -p nv-core` (the real engine's test is skipped when `third_party/upscale` is not there),
`tools/test/e2e-upscale.ps1` (quick upscale and NuTasks) and `tools/test/e2e-upscale-model.ps1` (the window and the
models; needs the engine next to the programs and a Vulkan card). Pass `-Bin <folder>` to test a given build.
Not covered by them: the Windows notification, clicks on the tray icon, the question about unfinished work at start,
a really full disk, a card running out of memory.
