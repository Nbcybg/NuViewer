# To do: the roadmap in detail

Written 2026-12-21 from the owner's descriptions and agreed with the owner. The quarters are the plan in the README's roadmap and can change.
Nothing here is in 0.10.0-alpha2 unless it says "partly there".

| When | Features |
|---|---|
| 2027 Q1 | Screen adjust, Easy reframe, LUT viewer, Power collections, EXIF editor, Red recovery |
| 2027 Q2 | Stitch video, Re-timecode, Panorama maker, Auto colour correction, AI masks and depth |
| 2027 Q3 | NuImporter for Android and iPad, Frame to frame, then **Beta** (no new big features after it) |
| 2027 Q4 | Relight, Precise colour, Beta fixes |
| 2028 Q1 | **Stable** |
| After Stable | Mac port |

Already done from the earlier "Coming soon" list: Slideshow maker (MP4 / WebM in NuGallery), Fisheye correction (NuEditor, with a centre
since alpha2) and Trim (video and sound).

---

## 2027 Q1

### Screen adjust (NuViewer)
For a screen that is too dark, too bright or off in colour: brightness, contrast, saturation and hue sliders that change **only what
NuViewer shows**. The file is not touched and the ICC / colour management stays as it is; it is an overlay on the screen output.
- On / off with one key and a quick panel; a clear mark on screen while it is on, so nobody mistakes it for a bad picture.
- Kept between sessions; Reset puts everything back to neutral.
- Exports, screenshots and other programs are not affected.

### Easy reframe (NuViewer / NuGallery)
Reframe for social media and content work without opening NuEditor: like a crop, with the ratio or size chosen for you.
- Presets 9:16, 1:1, 4:5, 16:9, 3:2, or your own W x H in pixels.
- A frame of that shape on the picture; drag to place it, wheel to size it; it never leaves the picture.
- Saves a new file (the original is untouched) with the size asked for; for a batch, the same frame centred on each picture.
- Videos too, through your own ffmpeg (crop and scale), with the sound kept.
- Later, with the AI masks (Q2): the frame follows the subject by itself.

### LUT viewer (NuViewer)
You cannot see what a LUT (`.cube`, 3D / 1D look-up table) does until you apply it somewhere. NuViewer shows a LUT on your own pictures
the moment you open the LUT file.
- Up to **5 pools** of up to **10 pictures** each. Right-click a picture (or a selection) in the viewer or the gallery > *Add to LUT pool*
  > pool 1-5; the menu says which slot it takes ("pool 2, picture 4 of 10"); a full pool offers to replace the oldest.
- **Videos can go into a pool**; the LUT is shown on the playing video.
- A pool keeps only paths. A missing file is **skipped** (and marked missing in the pool), never an error card. **Clear** a pool or remove
  one picture at any time.
- With no usable picture in any pool, **5 built-in default pictures** (skin, sky, foliage, a grey ramp, night; licence cleared) are used.
- Opening a `.cube` shows the **last pool picture the user chose** with the LUT applied, or pool 1, picture 1. Next / previous walk the
  pool; a small bar switches the pool and shows the LUT's title and size; a strength slider 0-100 %.
- **Compare** (the existing compare view): without / with the LUT, or two LUTs side by side.
- Builds on `crates/nv-editor/src/lut.rs` (Adobe / Resolve `.cube`); the video path applies it on the GPU. `.3dl`, `.csp` and Hald CLUT later.

### Power collections (NuGallery)
A parking place for files while sorting complicated jobs (gathering files from several deep folders before moving or copying them).
- A **Collections** entry in the left panel, **under This PC**, listing the user's collections like folders.
- Create a collection and **drag pictures and videos into it**. Nothing is copied: it keeps **links only**, so it costs no disk space.
- **Move in and out like a folder:** drag from a collection to a real folder to copy or move the originals there.
- **Delete asks:** remove the link only, or delete the original too (to the Recycle Bin, undoable).
- Opening a picture from a collection in NuViewer browses **only that collection**.
- A link whose file is gone shows as missing, with Find again / Remove.
- Grows out of today's **Collections (Picks)** (path lists in `%LOCALAPPDATA%\NuViewer\collections`) instead of starting again; CSV
  import / export keeps working.

### EXIF editor (NuGallery properties) - partly there
Today the properties panel edits title, author, keywords, comment, copyright and rating. Add:
- Date taken (one picture or a batch, also "shift all by +1 h" for a camera clock in the wrong time zone), camera, lens, focal length,
  aperture, shutter, ISO, GPS position (set, or remove for privacy).
- Writes into the file only after asking, with a backup of the original metadata kept for undo; XMP sidecar for RAW files.

### Red recovery (NuEditor)
Bring back pictures where the red is pushed too far (stage lights, red flowers, sunsets clipped in the red channel): detects clipped red
areas and rebuilds their detail from the green and blue channels, with one strength slider and a mask view of what it touches.

---

## 2027 Q2

### Stitch video (NuGallery)
Join several videos into one.
- Order by drag; trim each clip's start / end on the way (reuses Trim).
- Same codec, size and frame rate: joined **without re-encoding** (fast, no quality loss).
- Different: a common format is chosen as Convert video does (Automatic / Compatible / Quality), shown and explained before it starts.
- Optional cross-fade between clips; sound kept; through your own ffmpeg; a run log like Convert video.

### Re-timecode (NuViewer / NuGallery)
Timecode often breaks when syncing, converting to MP4 or converting sound. Set a new start timecode.
- Type the new start (e.g. `01:22:23:10` to `01:00:00:00`), or **sync to the slate**: go to the frame where the slate is, type the
  timecode written on it, and the file's start timecode is worked out from that frame.
- MOV / MP4 / MXF: the timecode track is rewritten without re-encoding (through ffmpeg). WAV (BWF): the time reference is written into
  the file directly, no ffmpeg needed. Frame rate and drop-frame shown and respected.
- Writes a new file by default; "change the original" only when asked.

### Panorama maker (NuGallery)
Stitch a panorama from the selected pictures: finds the overlaps, blends the seams, evens out exposure; flat or cylindrical result;
crop to the filled area or keep the edges.

### Auto colour correction (NuEditor) - partly there
Today the Colour checker needs the four corners clicked. Add: **find the 24-patch chart in the picture by itself**, then correct the
colours (on the RAW when it is a RAW); save the correction as a preset to use on the rest of the shoot.

### AI masks and depth (NuEditor)
Three tools on the same AI engine as the upscaler (graphics card, models shipped with the setup under their own licences):
- **Background remove** for any picture, not only plain backgrounds (today's tool).
- **SAM mask:** click an object (or draw a box) and get its mask; add / subtract with more clicks; use it to limit any edit.
- **Depth map** from one picture, shown as a picture and usable as a mask (blur the background, fog, relight).
- Models chosen for licences that allow free distribution (e.g. SAM 2, Depth Anything V2 small); the download grows by about 250-400 MB.

---

## 2027 Q3

### NuImporter for Android and iPad
Bring pictures in from a phone or tablet the way NuImporter does on Windows (sources, naming, output folder), sending them to the PC.

### Frame to frame - partly there
Today the playback bar shows the frame under the pointer. Add the same on the video itself in the gallery: rest the pointer on a video's
thumbnail and move across it to scrub through its frames.

### Beta
From here no new big features: fixes, speed and translations (the six languages at 77 % finished).

---

## 2027 Q4

### Relight (NuEditor)
Light a picture again: SAM mask + normal map + depth map (from the Q2 AI tools) make a 2.5D model of the scene; place one or more lights
(direction, colour, softness, strength) and see the result live. Works best on portraits and products; edges of hair can need a hand mask.

### Precise colour
Calibrate the screen with a Spyder or X-Rite / Calibrite colorimeter: measure patches, make an ICC profile for the screen, check it.

---

## After Stable

### Mac port
All programs on macOS. Today they are written for Windows (Win32 windows, Direct3D 11 drawing), so this means new window and drawing
layers; the decoders and the editing engine carry over.
