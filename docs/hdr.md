# HDR in NuViewer

## What works (first stage: still pictures with light)

* **Radiance HDR (`.hdr`, `.rgbe`) and OpenEXR (`.exr`)** keep their light above white (16-bit floating point) next to the
  tone-mapped 8-bit picture that thumbnails, editing and the clipboard use.
* **On a standard screen** the viewer tone maps the light on the graphics card; at the file's own exposure it matches the
  8-bit picture. **Exposure** (Ctrl+Alt+. brighter, Ctrl+Alt+, darker, Ctrl+Alt+/ as the file is; View > Exposure) works
  in half stops; darkening brings highlights back into range. Another picture starts at its own exposure.
* **On a screen Windows drives in HDR**, NuViewer's picture window switches to a floating-point scRGB buffer: light above
  white goes out as it is, and everything standard is drawn at the brightness Windows gives standard white ("SDR content
  brightness"). **Not tried on a real HDR screen** (see below).
* The info panel (I) says how bright the file goes, how it is shown and the exposure.
* Settings > Colour > **HDR output**: Automatic (default), Off, or a test that uses the floating-point buffer on any
  screen. On a standard screen with "Automatic" the output is the same 8-bit one as before.

NuGallery and NuEditor keep the 8-bit output. The window looks again at its screen when it is resized, moved or the
displays change, and every few seconds while it is being drawn.

## How it is checked

* `cargo test -p nv-render` (needs a graphics card): frames are read back before they are shown. Standard pictures are
  unchanged; light tone mapped equals the decoder's 8-bit picture; exposure; the floating-point buffer; and with an
  **assumed** HDR screen (`NV_HDR_ASSUME=200`, nits of standard white) the scRGB numbers are standard white x 2.5 and the
  light passed on above it, also for the 360 view and the blurred background.
* `tools/test/e2e-hdr.ps1` (19 checks, all passed 2026-11-28): the viewer on a standard screen. A Radiance file with four
  known levels reads back from the window within 1 of the computed greys, before and after the exposure keys, also with
  the floating-point buffer; another picture starts at its own exposure; with an assumed HDR screen only that the window
  keeps working.

**Not tested: a real HDR screen.** On the PC this was written on (2026-11-28) `dxdiag` reported no HDR on either screen.
Detection (`IDXGIOutput6` colour space), the SDR white level (`DisplayConfig`) and how it looks are therefore unproven.

## Limits

* The numbers of a file are taken as linear light with sRGB (BT.709) primaries. An EXR in another space (ACES) is shown as
  if it were: its chromaticities are not read.
* With an output colour profile other than sRGB (Settings > Colour), HDR pictures are shown in their 8-bit form: the
  profile is applied to that one only.
* A picture too large for one texture is shown reduced, from the 8-bit form.
* HDR pictures take more memory: 8 bytes a pixel more, on the PC and on the card.
* Pictures from NuEditor's pair file are the edited 8-bit ones.

## Not done yet

* **Video.** Windows' player is asked for 8-bit frames, and a file it can't play (many MXF) is turned by ffmpeg into an
  8-bit 720p copy, HDR tone-mapped. 10 and 12-bit video, HDR video and good playback of camera MXF need their own work.
* HDR in AVIF, HEIC, JPEG XL and gain-map JPEG; 32-bit floating-point TIFF as light.
* 16-bit precision for standard pictures (also in the upscalers and NuEditor).
* HDR in NuGallery.
