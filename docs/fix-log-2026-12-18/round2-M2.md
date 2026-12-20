# M2 - e2e-upscale-model.ps1 still fails sometimes (review of M1)

My id: M2. Only `tools/test/e2e-upscale-model.ps1` was changed (no Rust code, no build).
The real package was used where it is (the engine is in it):

    tools\test\e2e-upscale-model.ps1 -Bin <scratchpad>\dist-ai\NuViewer-0.10.0-alpha1-portable-win64 -Work P:\Project_Code\NuViewer-main\target\round2\M2tmp\workN

(settings / state / tasks / LOCALAPPDATA / results under that Work folder; nothing was written into the package.)

## Final result: 35 passed, 0 failed, THREE times in a row (work1, work2, work3)

Before (the reviewer's run of the M1 version, as given to me - I did not rerun the old version myself): 3 failed, then a crash.
The check count is 35 now instead of 34 because one check was added ("both pictures are selected"); none was removed or renamed.

## The three failing checks

### 1. "for both pictures" - "Upscale" instead of "Upscale 2 pictures"

- Cause: the test selected the second picture with a posted Ctrl+click at (407,180) (`:161` of the M1 file) and never
  looked at the selection. In the reviewer's run that click did not add b.png, so the list NuGallery wrote held one
  path and the window's button said "Upscale" (`nuviewer/src/upscale_window.rs:380`: the text is
  `Upscale {files.len()} pictures`). The check then failed one step later, with no word about the selection.
- Change (`:162-169`): like the fixed `e2e-upscale.ps1`, the test selects all with Ctrl+A through the gallery's own
  test key message `WM_NV_INJECT_KEY` (0x8001, `0x41 | ctrl << 16`), then WAITS up to 5 s until the title says
  "2 selected" (`nugallery/src/app.rs:605-609` makes that title) before the right-click. A new check
  "both pictures are selected" reports it; if it never appears the script stops with a clear message. The
  right-click keeps the selection (`nugallery/src/app.rs:2738-2745`: a right click on a selected tile only moves
  the cursor).

### 2. "it starts with anime 6B at 4x" - empty result text

- Cause: `$ID_RESULT` was read once right after "Ready" (`:175` of the M1 file). The window fills ID_RESULT in its
  100 ms tick (`nuviewer/src/upscale_window.rs:292-314`), and a cross-process text read can come back empty while
  the window's thread is busy (M1 measured this: probe9, 1 of 6 rounds).
- Change (`:180-185`): the whole expectation (ID_ABOUT "Anime and line art*" and ID_RESULT
  "320*1280*960 px*runs at 4*") is polled for up to 5 s; same text, same check name.
- The other single reads were checked for the same race and polled too:
  - ID_GO after Ready (`:182`),
  - Preview enabled after typing an unusable size (`:190`; the window recomputes on its tick),
  - ID_RESULT after typing 2x (`:193`),
  - ID_RESULT after choosing another model ("earlier choices", `:200`),
  - the fresh ID_RESULT after the second preview (`:206` - it must be there and not the "earlier choices"
    one; before, an empty read would have passed that part).
  Every check keeps its name and its exact expectation.

### 3. "both results have twice the size" failed, then the script crashed

- Cause: with only one picture sent (check 1) b_anime6b_x2.png was never made. The size check itself is
  Test-Path-guarded, but the next check called `Quarters-Whole` (`:74-78` of the M1 file), which opened the
  file with `[Drawing.Bitmap]::FromFile` without looking; a missing file threw FileNotFoundException, which
  with `$ErrorActionPreference = 'Stop'` ended the whole run.
- Change (`:74-76`): `Quarters-Whole` returns `$false` for a missing file, so that check FAILs and the script goes
  on (it is also guarded at `:274` by Test-Path first).

## Runs, in order

No realesrgan-ncnn-vulkan.exe was running before each run (count 0); one script at a time; only the run's own
processes were stopped (the script's finally block, by process id).

| Work | Result |
|---|---|
| work1 | **35 passed, 0 failed** |
| work2 | **35 passed, 0 failed** |
| work3 | **35 passed, 0 failed** |

The exact original flakes (a lost Ctrl+click, an empty text read) were not reproduced on purpose: they are races;
the changes remove them by construction (an explicit selection with a visible confirmation, and polling).

## Needs another file

Nothing.
