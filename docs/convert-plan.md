# Convert plan — batch converter with ffmpeg formats, target size, fps, log, shutdown

Status: plan only. No code in this document is implemented yet. An agent picking this up
must follow the phases in order and must not skip the gates.

Language note: prose in Thai for the owner; every code identifier, file path and command
is exact and must be followed literally.

---

## 0. Locked decisions (do not re-decide)

| # | Decision | Source |
|---|---|---|
| D1 | Batch convert (many files, background job, cancel, never overwrite) | owner spec item 1 |
| D2 | Preserve alpha: formats that can keep alpha keep it; formats that cannot must not flatten silently (auto-PNG + note, existing Extrude-frames rule) | owner spec item 2 |
| D3 | Optional "after job" power action: nothing (default) / shutdown / restart / sleep, with countdown + cancel | owner spec item 3 |
| D4 | Downscale choice reusing `SizeMode` (Original/Percent/LongEdge/Width/Height), downscale only (no upscale in Convert) | owner spec item 4 |
| D5 | Complete log file per run (header, per-file lines, summary, power events), flushed per file | owner spec item 5 |
| D6 | FPS control for video: target fps (default = source), drop when lower, duplicate/blend/motion-interpolate when higher, duration unchanged | owner, tested 2026 session |
| D7 | Target file size ("ไม่เกิน N MB") via two-pass bitrate; warn + suggest lower resolution/fps when bits-per-pixel is too low | owner, tested |
| D8 | Mode toggle **Auto** (ladder, below) / **Manual** (user picks codec/resolution/fps/audio) | owner |
| D9 | Auto ladder order: source check (alpha!) → efficient codec → resolution ladder → fps ladder → audio bitrate → compatibility codec switch only as final step. Floors: never below 480p / 12 fps silently; warn instead | owner, corrected order |
| P1–P5 | PROPOSED, not locked: (1) named presets, (2) animation→animation, (3) preflight checks, (4) strip-metadata checkbox, (5) skip already-converted. Implement only after owner confirms; listed in §11 backlog | assistant proposal |

Explicit non-goals / parked items:

- **Do not fix the Settings-page ffmpeg bug in this work.** Owner parked it. Do not touch the
  ffmpeg section of `nuviewer/src/settings_more.rs` except reading it.
- **Do not bundle ffmpeg** into installer/zip (owner knows the trade-off; feature must work
  as "optional add-on", detection via existing `nv_core::ffmpeg::find()`).
- **No HEIC encode** (tested: `.heic` extension is refused by the muxer; `-f mov` workaround
  produces an unverified file — do not promise it).
- **No timeline editor, no network code** (trust tests in `crates/nv-core/tests/trust.rs`
  fail if networking crates appear — see §12).
- **Audio *trimming* redesign is parked** (separate topic). Existing trim (`nv-media/src/trim.rs`)
  stays as-is; Phase 3 audio *extraction/conversion* is in scope, range-trimming audio is not.

## 1. Ground truth established by experiments (ffmpeg 9.1-full_build, Gyan, dev machine)

- AVIF stills work: `-c:v libsvtav1 -still-picture 1` and `-c:v libaom-av1 -still-picture 1`,
  odd size 65×49 preserved.
- JPEG XL works: `-c:v libjxl -distance 2.0 -effort 1` (animated: `libjxl_anim`).
- WebP lossy works: `-c:v libwebp -lossless 0 -quality 80`.
- `apng` encoder exists in this build; NVENC/QSV/AMF encoder *names* exist in `-encoders`
  (runtime usability depends on GPU/driver — always runtime-test, never trust the list).
- Filters present in full build: `fps`, `framerate`, `minterpolate`, `palettegen`, `zscale`,
  `tonemap`, `subtitles`, `drawtext`, `loudnorm`, `xfade`, `nlmeans`. Presence in other
  builds is **not** guaranteed — always gate with `has_filter` / `has_encoder`.
- FPS conversion, duration preserved (3.000 s in all): 25→23 via `fps=23` kept 69/75 frames;
  25→30 via `fps=30` duplicated (90 frames, 75 unique); via `framerate=fps=30` blended
  (90 frames, 90 unique, only 16 pixel-identical to source).
- Target size: two-pass libx264 hit 256 KB target at 256.1 KB (+0.1%); one-pass ABR overshot
  to 266.8 KB (+4.2%). Two-pass is the default for size targets.
- Speed reference (640×360, 2 s clip): libx264 veryfast 0.1 s vs libsvtav1 preset 6 0.5 s.
  Never claim AV1 is fast; never auto-select libaom-av1 for video (stills only, small files).
- Machine note: ffmpeg was **absent** before owner installed it via winget
  (`%LOCALAPPDATA%\Microsoft\WinGet\Links\ffmpeg.exe`). Every feature must degrade to a
  clear message when `find()` returns `None`.

## 2. Architecture invariants (breaking any of these is a bug)

- INV-1 Never overwrite an existing file. Use `nv_core::fileops::unique_path` (` (2)` suffix)
  and `nv_editor::save::write_atomic`. ffmpeg outputs go to a `.part` sibling first, renamed
  on success, deleted on failure/cancel (pattern: `ffmpeg::make_proxy`).
- INV-2 Original is never modified by Convert (except the existing explicit
  "recycle originals" checkbox, which runs only after that file's copy succeeded).
- INV-3 Convert works on pixels: decode whole-size (`nv_codecs::full_size` via
  `nv_core::quick::decode_copy_source`), `finish_for_cpu()` (embedded ICC → sRGB, EXIF upright).
  If `img.reduced_from.is_some()` → fail that file with the existing wording; never convert
  from a reduced decode.
- INV-4 A 3D model (`img.mesh.is_some()`) is an error per file, batch continues.
- INV-5 One file failing never stops the batch (except disk-full, which stops and pauses —
  reuse the `Failure::DiskFull` semantics in `nv_core::jobs::Queue::finish`).
- INV-6 Every ffmpeg invocation: check `find()` first, spawn with
  `std::os::windows::process::CommandExt::creation_flags(0x0800_0000)`, stdin/stdout/stderr
  per existing helpers (`quiet()` in `crates/nv-core/src/ffmpeg.rs`), poll cancel flag and
  `kill()` the child (pattern in `make_proxy` and `extract_frames`). No shell, no string
  command lines — always `Command::arg` arrays (trust + injection safety).
- INV-7 No new crate dependencies without also updating `docs/third-party/dependencies.csv`
  and passing `crates/nv-core/tests/trust.rs`. **Networking crates are forbidden.**
- INV-8 Every user-visible string goes through `nv_text::t()/tf()` with keys added to
  `crates/nv-text/lang/en.txt`. Missing keys in other 7 lang files fall back to English
  (acceptable); missing in en.txt shows the raw key (not acceptable).
- INV-9 Pure logic (arg builders, bitrate math, ladder, log formatting, shutdown args) must
  be separable functions with unit tests that run **without** ffmpeg installed. Integration
  tests that need real ffmpeg must early-return when `ffmpeg::find().is_none()`
  (pattern: `crates/nv-core/src/snapshot.rs` tests).
- INV-10 Settings persistence follows the `prefs.rs` triple-edit rule in §9.3 — the writer
  is one giant format line; adding a placeholder without its value shifts every field.

## 3. Codebase map (exact anchors)

| Area | File | Anchor |
|---|---|---|
| Builtin encoders (7 formats) | `crates/nv-editor/src/convert.rs` | `enum Out`, `encode()` |
| Export pipeline | `crates/nv-editor/src/export.rs` | `Export`, `run()`, `SizeMode` |
| Resize algorithms | `crates/nv-editor/src/resample.rs` | `Algo`, `Algo::ALL` |
| Alpha detect / force-PNG rule | `crates/nv-core/src/frames.rs` | `has_alpha()`, `format_keeps_alpha()`, `Sink` |
| Quick convert / Save As | `crates/nv-core/src/quick.rs` | `convert_file()`, `save_as()`, `SAVE_AS_FORMATS` |
| ffmpeg find/probe/pipe | `crates/nv-core/src/ffmpeg.rs` | `find()`, `probe()`, `parse_probe()`, `has_filter()`, `has_encoder()`, `encode_webm_alpha()`, `frame_codec_args()` |
| Gallery batch dialog | `nugallery/src/batch_ui.rs` | `batch_convert()` (form IDs 10–26 in use) |
| Gallery convert runner | `nugallery/src/ops.rs` | `ConvertSpec`, `convert_one()`, `convert_selected()`, `spawn_job()` |
| NuTasks queue | `crates/nv-core/src/jobs.rs` | `Task`, `Queue::add/start_next/finish`, `serialize()/parse()`, `request_line()` |
| NuTasks runner | `nuviewer/src/tasks/mod.rs` | `run_task()` match on `Task`, agent loop `run_agent()` |
| Progress modal | `crates/nv-win/src/progress.rs` | `run(title, first_line, job)` |
| Settings fields | `crates/nv-core/src/prefs.rs` | field `ffmpeg` (struct ~L97, parse ~L227, write ~L295/307) |
| Text keys | `crates/nv-text/lang/en.txt` | existing `batch.*`, `snapshot.ffmpeg_*` |
| Editor export defaults (reuse) | `nueditor/src/app/panel.rs` | `SizeKind::ALL`, percent range (5..400) |
| Disk space check | `nv_codecs::resources::free_disk` | used by NuImporter; reuse for preflight |

## 4. Phase 1 — still-image batch upgrade (gallery, in-process job)

### 4.1 New core spec type (nv-core)

Create `crates/nv-core/src/convert.rs`:

```rust
pub enum ConvertFormat {
    Builtin(nv_editor::convert::Out),   // Jpeg/Png/Webp(lossless)/Bmp/Tiff/Tga/Qoi
    Avif { quality: u8 },               // ffmpeg libsvtav1 still-picture (fallback libaom-av1)
    Jxl { distance: f32 },              // ffmpeg libjxl; 0.0 = lossless
    WebpLossy { quality: u8 },          // ffmpeg libwebp lossless=0
}
pub enum AlphaPolicy { KeepOrPng, Flatten([u8;3]) }  // default KeepOrPng
pub struct CoreSpec {
    pub format: ConvertFormat,
    pub size: nv_editor::export::SizeMode,   // downscale only, enforced by caller clamp
    pub algo: nv_editor::resample::Algo,
    pub colours: Option<u32>,
    pub target_kb: Option<u32>,
    pub remove_bg: Option<f32>,
    pub watermark_text: Option<String>,
    pub apply_edits: bool,
    pub preset: Option<PathBuf>,
    pub dest: Option<PathBuf>,          // None = next to source
    pub suffix: String,
    pub delete_originals: bool,
    pub alpha: AlphaPolicy,
    pub write_log: bool,
    pub after: AfterAction,             // §8, Phase 1 executed by gallery job end
    pub strip_metadata: bool,           // P4 backlog — field may exist Phase 1, wire in §11
}
pub struct Outcome {
    pub dest: PathBuf,
    pub alpha_result: AlphaResult,      // Kept | ForcedPng | FlattenedWhite …
    pub src_w: u32, pub src_h: u32, pub dst_w: u32, pub dst_h: u32,
    pub src_bytes: u64, pub dst_bytes: u64,
    pub note: String,                   // e.g. "saved as PNG: JPEG cannot keep transparency"
    pub encoder: String,                // "builtin png" / "libsvtav1" …
}
pub fn convert_one_core(src: &Path, spec: &CoreSpec, cancel: &AtomicBool)
    -> Result<Outcome, ConvertFailure>
```

`ConvertFailure` must map onto the existing job failure taxonomy without breaking
`Queue::finish(Result<PathBuf, upscale::Failure>)` signatures in Phase 1:
`Cancelled | DiskFull(String) | Picture(String)` — reuse `nv_core::upscale::Failure`
variants directly in Phase 1 (do **not** refactor that signature in this phase).

### 4.2 Extract pipeline preparation (nv-editor)

In `crates/nv-editor/src/export.rs`, split `run()` into:

- `pub fn prepare(mut rendered: Pixels, o: &Export) -> (Pixels, Vec<String>)` —
  background removal → resize → watermark → colour reduction (exact existing order/notes).
- `pub fn run(...)` keeps its signature and behaviour, implemented via `prepare()` + existing encode path.

Gate: all existing `export` unit tests pass **unchanged** before proceeding.

### 4.3 ffmpeg still encoder (nv-core)

In `crates/nv-core/src/ffmpeg.rs` add (following `encode_webm_alpha` pipe pattern):

```rust
pub fn encode_still(dest_part: &Path, w: u32, h: u32, rgba: &[u8],
                    format: &StillFormat, has_alpha: bool,
                    cancel: &AtomicBool) -> Result<(), String>
pub enum StillFormat { Avif{quality:u8}, Jxl{distance:f32}, WebpLossy{quality:u8} }
pub fn still_args(format: &StillFormat, has_alpha: bool) -> Result<Vec<String>, String>
```

`still_args` is pure + unit-tested. Required arg shapes (verify against installed ffmpeg
`-h encoder=<name>` during implementation; adjust names, keep the builder/test structure):

- AVIF: `-c:v libsvtav1 -preset 6 -crf <map q100→20 … q1→55> -still-picture 1`,
  fallback encoder `libaom-av1 -cpu-used 4 -crf … -still-picture 1` when svt missing.
  Pixel format: alpha → insert `-vf format=yuva420p`, else `format=yuv420p`.
- JXL: `-c:v libjxl -distance <d> -effort 3`; alpha passes through (`rgba` input, no format filter).
- WebP lossy: `-c:v libwebp -lossless 0 -quality <q> -compression_level 4`;
  alpha → `-pix_fmt bgra`, else `bgr24` (mirror `frame_codec_args`).

Input side for all: `-f rawvideo -pix_fmt rgba -s WxH -i -` on stdin, write `rgba` once,
close stdin, wait, check exit + output exists non-empty, delete `.part` on any failure.
Gate each encoder with `has_encoder()`; error string must name the missing encoder and the
fix ("use a full ffmpeg build"), mirroring the libvpx-vp9 message in `encode_webm_alpha`.

### 4.4 Alpha rule application (in `convert_one_core`, before encode)

1. Decode + `finish_for_cpu()` (INV-3). Scan `has_alpha(&img.rgba)` (frames.rs).
2. Effective format = spec.format; if `has_alpha && !keeps_alpha(effective)`:
   - `AlphaPolicy::KeepOrPng` → effective = Builtin(Png), note = "Saved as PNG: JPEG cannot keep transparency" (wording pattern from `frames::Sink::finish`).
   - `AlphaPolicy::Flatten(bg)` → keep format, encode with bg (builtin path already takes bg; ffmpeg path: flatten pixels first via `nv_editor::raster` flatten helper used by `convert::flatten_rgb` — expose/reuse, do not duplicate logic silently; if flatten helper is private, make a `pub` wrapper in nv-editor).
3. `keeps_alpha` matrix (must match `Out::has_alpha` + new formats):
   Png ✓, WebP both ✓, Tga ✓, Qoi ✓, Avif ✓, Jxl ✓, Jpeg ✗, Bmp ✗, Tiff ✗.
4. Record `AlphaResult` in `Outcome` for the log (§7).

Unit tests: synthetic RGBA with a transparent pixel + JPEG spec → dest is `.png` and
decodes with alpha 0 preserved; opaque image + JPEG → `.jpg`. Clone the GIF-alpha test
pattern in `frames.rs` tests.

### 4.5 Downscale enforcement

- Dialog offers `SizeKind` combo (reuse ids/labels from editor panel) + value edit.
- Clamp at spec build time in `batch_convert()`: Percent → `clamp(1.0, 100.0)`;
  LongEdge/Width/Height → min(value, current) is **not** knowable per-file at dialog time,
  so clamp inside `convert_one_core`: if target ≥ source dimension → size = Original and
  `note` += "not resized (target not smaller)". Never upscale in Convert.
- Pixel formats for video codecs needing even dimensions are Phase 3; stills keep odd sizes.

### 4.6 Dialog changes (`nugallery/src/batch_ui.rs`, `batch_convert()`)

Existing IDs 10–26 are taken. New controls (next free IDs, verify no clash in file):
27 SizeKind combo, 28 size-value edit, 29 AlphaPolicy combo (Keep alpha (PNG fallback) /
Flatten on white / Flatten on black), 30 format combo gains AVIF/JPEG XL/WebP (lossy) —
**disable** ffmpeg-only entries when `ffmpeg::find().is_none()` with hint text, instead of
letting every file fail. Quality edit applies per-format (JPEG q / AVIF q / WebP q);
JXL uses distance field shown only for JXL (label switch at runtime is acceptable;
simpler: reuse quality edit mapped distance = `2.0 * (100-q)/100 + 0.2`… no — add explicit
distance edit ID 31, shown always, used only for JXL; document mapping in code comment).
32 "Write log" checkbox (default checked). 33 After-action combo + even-on-failure checkbox
(§8). Replace the old "Longest side" edit (ID 12) — remove it and its `max_edge` wiring;
`ConvertSpec::simple` callers (quick presets in `menus.rs`/`ops.rs`) must keep compiling:
keep `simple()` signature, map `max_edge` → `SizeMode::LongEdge`.

`ConvertSpec` (gallery) becomes a thin wrapper: add fields `size_mode`, `alpha`, `after`,
`write_log`; `convert_one()` in ops.rs delegates to `convert_one_core()` and maps
`Outcome` → `PathBuf`. Quick-convert presets (`Preset::target/max_edge`) unchanged behaviour.

### 4.7 Phase 1 acceptance

- [ ] `cargo test -p nv-editor -p nv-core -p nugallery` green, incl. new tests:
  prepare() refactor, still_args builders, alpha forced-PNG, downscale clamp note.
- [ ] Manual: batch of mixed PNG(transparent)/JPEG/RAW → JPEG target produces PNG for the
  transparent one, log says so; AVIF/JXL/WebP-lossy outputs open in NuViewer itself.
- [ ] No-ffmpeg machine/settings path (point `ffmpeg =` at a nonexistent file in a scratch
  settings.ini): ffmpeg formats disabled in dialog; builtin formats still work.

## 5. Phase 2 — move runner to NuTasks (persist, pause, own shutdown+log)

### 5.1 `Task::Convert` in `crates/nv-core/src/jobs.rs` — four edit sites (compiler catches misses, still checklist them)

1. `enum Task` + `describe()` + `request_line()`: new line prefix `convert1`.
2. `Queue::serialize()`: batch line
   `batch\t<id>\tconvert1\t<fields…>\treported` — fields tab-separated in this exact order:
   format_id, quality, distance_milli, sizekind_id, size_value_milli, algo_id,
   alpha_id, alpha_bg_hex(rrggbb), dest_kind(0=beside,1=folder), dest_path(clean),
   suffix(clean), delete_originals(0/1), apply_edits(0/1), preset_path(clean, **last**),
   after_id, after_delay_s, after_even_on_failure(0/1), write_log(0/1).
   All path/text fields pass through existing `clean()` (tabs/newlines → space;
   same limitation as existing formats — document it, do not invent escaping).
3. `Queue::parse()`: matching `["batch", id, "convert1", …]` arm; on any parse failure set
   `known=false` (items under it are dropped — existing safety pattern tuition).
4. Request inbox: `post()`/`take_requests()` already generic over `Task` via `request_line`
   first line — verify with a test that a posted convert request round-trips.

Old `queue.txt` files (upscale batches) must still parse: add a parse test with a canned
old-format string.

### 5.2 Execution

- `nuviewer/src/tasks/mod.rs::run_task()`: add `Task::Convert(spec)` arm calling
  `nv_core::convert::convert_one_core(...)` with the existing cancel/permille wiring;
  map `ConvertFailure` → `upscale::Failure` variants (INV §4.1) for `Queue::finish`.
- Gallery `convert_selected()` (Phase 2): submit via `jobs::submit(&Task::Convert(..), &paths)`
  and toast via new `sent_message`-style text; delete-originals-after-success moves into the
  runner (performed by `convert_one_core` caller in tasks, using the same success list logic
  as today's `convert_selected` — keep the recycle call on the UI side of NuTasks? **Decision:**
  runner records successes; the existing NuTasks completion balloon lists counts. Recycle is
  performed inside `run_task` batch completion hook only for files whose item state is Done.
  Simpler and acceptable for Phase 2: perform recycle in `convert_one_core` immediately after
  each successful file when `delete_originals` is set, via `std::fs` move to recycle bin is
  **not** available in nv-core — therefore: Phase 2 keeps delete-originals **disabled** for
  NuTasks-submitted batches (dialog unchecks/disables it with hint "needs the gallery job"),
  OR implement via `nv_win::files::run(Op::Recycle)` which NuTasks (a nuviewer process) can
  call. Choose the latter only if `nv_win::files` is usable headless from tasks; otherwise
  disable. Record the choice in code comment. Do not silently drop originals.)

### 5.3 Phase 2 acceptance

- [ ] Queue round-trip test: build `Task::Convert` with paths containing spaces → serialize →
  parse → equal spec.
- [ ] Kill/restart NuTasks mid-batch (manual): queue.txt shows remaining items; resume works.
- [ ] Gallery job path from Phase 1 removed only after NuTasks path passes the §4.7 manual matrix.

## 6. Phase 3 — video/audio convert (ffmpeg file→file)

New pure module `crates/nv-core/src/convert_plan.rs` (no process spawning inside; fully unit-tested):

```rust
pub struct VideoTarget {
    pub container: String, pub video_codec: String,   // resolved encoder name
    pub width: u32, pub height: u32,                   // 0 = keep source
    pub fps: Option<f64>, pub fps_up: UpMethod,        // Duplicate | Blend | Motion
    pub target_bytes: Option<u64>,                     // from "≤ N MB" field
    pub audio_codec: String, pub audio_bps: u64, pub audio_channels: u32,
    pub quality: u8,                                   // CRF-ish 1..100 UI value
}
pub fn target_video_bitrate(duration_s: f64, target_bytes: u64, audio_bps: u64) -> u64
    // ((target*8/duration)*0.98) - audio, saturating, min 50_000 with warn flag in notes
pub fn auto_plan(probe: &ffmpeg::Probe, target_bytes: u64, priority: Priority) -> (VideoTarget, Vec<String>)
pub enum Priority { Compatible, Quality }
```

Auto ladder (`auto_plan`, pure arithmetic on `probe` fields — `Probe` is defined in
`ffmpeg.rs` ~L161: width/height/fps/duration_s/has_video/has_audio/colour):

1. Alpha check first: if source pixel format has alpha (`ffmpeg::pix_fmt_has_alpha`) →
   container/codec must be WebM/VP9yuva or animated WebP; MP4/HEVC branch forbidden; note it.
2. Codec tier: `Compatible` → `libx264` (MP4); `Quality` → `libx265` (MP4) preferred,
   `libsvtav1` only when user picked AV1 manually (encode time). ProRes/DNxHD sources always leave this tier.
3. Resolution ladder [keep, 3840, 2560, 1920, 1280, 960, 854, 640] × width-equivalents:
   pick first where `bpp = video_bps / (w*h*fps) ≥ threshold` (x264 ≥ 0.08, x265 ≥ 0.05 —
   constants in one place with comment "tuned heuristics, not guarantees"); floor 640×360-ish
   (never below 480p short side silently — if even floor fails threshold, return floor + warning note).
4. FPS ladder [keep, 30, 24, 15] applied only if still below threshold after step 3; floor 12.
5. Audio: channels ≥2 && speech-unknown → 96k stereo; if still below threshold → 64k mono. (Probe has no speech detection; keep simple, note it.)
6. Compatibility final step (`Priority::Compatible` only): if chosen codec ≠ libx264, switch
   to libx264 and **re-run steps 3–5 thresholds with x264 constants** (quality will drop; note says why).
7. Every applied step appends a human note string → shown in dialog summary + written to log.
   Notes are English `String`s in nv-core (existing code style: log/notes in English, UI translates keys where shown).

Encoding (`ffmpeg.rs` additions, builders pure + tested like `ffmpeg_trim_args`):

- `fps_filter(target: f64) -> String` → `fps=<rational>` (23.976 must be `24000/1001`, format helper `fps_rational(f64)`).
- Up-convert methods: Duplicate → `fps=`; Blend → `framerate=fps=`; Motion → `minterpolate=fps=:mi_mode=mci:mc_mode=aobmc:me_mode=bidir` — Motion only offered when `has_filter("minterpolate")`, with UI warning (slow).
- `two_pass_args(...)` / `one_pass_args(...)`: `-ss` unused here (whole file); video `-b:v <bps> -pass 1|2 -passlogfile <prefix>`, preset `veryfast` (x264) / `slow` is forbidden as default (time), `-pix_fmt yuv420p` (10-bit sources: keep bit depth only when not size-targeted; when targeted, 8-bit to save bits — note in code).
- Pass files in `std::env::temp_dir()/NuViewer/convpass/<pid>-<stamp>/`, deleted after pass 2 or on cancel. Pass 1 output `-f null NUL` (Windows), audio dropped (`-an`).
- After encode: probe result with existing `probe()`; compare bytes vs target; if overshoot >2%
  and mode was one-pass → outcome note warns (no auto-retry in Phase 3; two-pass overshoot >2% is a bug to log, not hide).
- Manual mode: dialog values used verbatim; preflight warns if `bpp` below threshold or codec/container mismatch (e.g. libvpx-vp9 + .mp4) — mismatch list hardcoded minimal: vp9→webm, av1→mp4/mkv/webm, x264/x265→mp4/mkv.

Dialog: new `batch_convert_video()` in gallery (separate from stills dialog; do not overload
the stills form). Entry points: gallery right-click/Tools "Convert video…" for media
selections; NuViewer viewer: same dialog prefilled with current file + optional viewer marks
as trim range (reuse `marks` if present: pass `-ss`/`-t` — output-seek before `-i` for
accuracy with re-encode, per existing trim fallback args).

FPS exactness tests (integration, skip without ffmpeg): generate 3 s 25 fps testsrc2 clip
crf0; convert to 23 (expect 69 frames ±1, duration ±0.04 s), to 30-duplicate (90 frames,
unique < total), to 30-blend (90 frames, unique == total). Use `ffprobe -count_frames`.
These mirror the manual experiment; frame counts allow ±1 for audio-priming edge frames.

### Phase 3 acceptance

- [ ] 6K-ProRes-style synthetic case (make a 6K? too heavy — use 1080p ProRes-like via
  `-c:v prores_ks` small clip): auto plan with 1 MB target picks lower rungs and notes prove it.
- [ ] Target-size: 10 s clip → 256 KB target lands within ±2% (two-pass), one-pass within ±6% (document actual).
- [ ] FPS matrix above passes; duration unchanged ±0.05 s in all modes; audio stream present when source had audio.
- [ ] Alpha-source clip (generate via lavfi color+alpha → vp9 yuva): auto plan refuses MP4 branch, picks WebM, output keeps alpha (probe pix_fmt contains yuva).

## 7. Log module (all phases)

New `crates/nv-core/src/convert_log.rs`:

```rust
pub struct ConvertLog { /* BufWriter<File> */ }
impl ConvertLog {
    pub fn create(spec_summary: &str, ffmpeg_desc: Option<&str>) -> Result<ConvertLog, String>
    pub fn file_line(&mut self, index: usize, total: usize, src: &Path, o: &Outcome, elapsed: Duration)
    pub fn file_error(&mut self, index: usize, total: usize, src: &Path, err: &str)
    pub fn power_line(&mut self, text: &str)
    pub fn finish(&mut self, ok: usize, failed: usize, skipped: usize, total: Duration)
    pub fn path(&self) -> &Path
}
pub fn logs_dir() -> PathBuf  // %LOCALAPPDATA%\NuViewer\logs, override env NUVIEWER_LOGS_DIR (test pattern of jobs::dir)
```

Rules: UTF-8 plain text; `\n` line endings; flush after every `file_line`/`file_error`;
filename `convert-YYYYMMDD-HHMMSS.log` (+`-2` suffix via unique_path if collision);
header lines prefixed `# ` with: start time (local, format `%Y-%m-%d %H:%M:%S` via existing
time helpers if any — grep `strftime`-equivalents in nv-core `batch.rs` date formatting and reuse,
do not add a datetime crate), app version (`env!("CARGO_PKG_VERSION")` is workspace version),
ffmpeg path+first version line (parse from `ffmpeg -version` first line, cache),
full spec summary string built by the caller (dialog snapshot: format, quality/distance,
size mode+value, algo, alpha policy, dest, suffix, after-action).
Per-file line format (single line, tab-separated after the timestamp for spreadsheet pasting):

```
2026-..  #3/12  SRC -> DST  fmt=avif enc=libsvtav1  4032x3024>1920x1440  12.4MB>0.8MB  alpha=kept  1.2s  OK
2026-..  #4/12  SRC  FAIL  <reason>
```

Tests: temp dir via `NUVIEWER_LOGS_DIR`; write header+2 files+finish; read back; assert
header, both statuses, summary counts; assert flush (readable before drop).

## 8. Power module (after-job action)

New `crates/nv-core/src/power.rs`, process-spawning only (no new FFI in Phase 1):

```rust
pub enum AfterAction { Nothing, Shutdown, Restart, Sleep }
pub fn shutdown_args(action: AfterAction, delay_s: u32) -> Option<Vec<String>>
    // Shutdown: ["shutdown","/s","/t","<delay>"]   (never "/f")
    // Restart:  ["shutdown","/r","/t","<delay>"]
    // Sleep:    ["rundll32.exe","powrprof.dll,SetSuspendState","0,1,0"]  (delay ignored)
pub fn schedule(action: AfterAction, delay_s: u32) -> Result<(), String>  // spawn, CREATE_NO_WINDOW
pub fn cancel() -> Result<(), String>             // ["shutdown","/a"]
pub struct AwakeGuard { /* Drop restores */ }
impl AwakeGuard { pub fn new() -> AwakeGuard }    // SetThreadExecutionState(ES_CONTINUOUS|ES_SYSTEM_REQUIRED)
```

- `shutdown_args` pure + unit-tested (assert no "/f" ever appears).
- `AwakeGuard`: first grep the vendored `windows` 0.62 crate in the cargo registry for
  `SetThreadExecutionState` availability; if absent, skip the guard (log a code comment why)
  rather than adding a dependency. Guard lives for the whole batch (created by runner,
  dropped at end — also on panic paths via Drop).
- Trigger rule (single place, both phases): after the **batch is terminal**
  (no Waiting/Running items), if `after != Nothing && (failed==0 || even_on_failure)`:
  call `schedule(after, countdown_s)` (default 60, dialog range 10–600), write log power line,
  then show countdown dialog with **Cancel** (→ `cancel()` + log line) and **Now**
  (→ `cancel()` then `schedule(after, 0)`).
- Phase 1 trigger site: end of gallery `convert_selected` closure (before JobResult message).
  Phase 2 trigger site: NuTasks agent when queue becomes empty after having contained a
  convert batch with an after-action (store the pending action on the `Batch` struct field
  `after: Option<(AfterAction,u32,bool)>`, serialized in the convert batch line — same fields
  already in §5.1 list; upscale batches always `Nothing`).
- Countdown dialog is a small `nv_win::ui::Form` in the owning program (gallery Phase 1,
  NuTasks window Phase 2) — reuse existing modal-over-owner pattern; no `MessageBox`.
- abort on user pressing dialog cancel must also work if user already closed the dialog
  (Windows' own countdown remains; document in dialog hint: "Windows will also count down — cancel there with `shutdown /a`").

## 9. Cross-cutting edits (every phase)

### 9.1 Text keys

Add to `crates/nv-text/lang/en.txt` (naming: existing `batch.*`, `toast.*`, `snapshot.*`):
`convert.title`, `convert.format`, `convert.size_mode`, `convert.alpha_keep`,
`convert.alpha_flatten_white`, `convert.alpha_flatten_black`, `convert.after`,
`convert.after_even_fail`, `convert.write_log`,
`convert.log_open`, `convert.open_folder`, `convert.fps`, `convert.fps_up_method`,
`convert.target_mb`, `convert.mode_auto`, `convert.mode_manual`, `convert.priority_compat`,
`convert.priority_quality`, `convert.ffmpeg_missing_encoders` (with `{0}` encoder name),
`power.countdown_title`, `power.cancel`, `power.now`. Translations for the other 7 files are
a follow-up commit (fallback is safe per `nv-text` design) — but en.txt is mandatory.

### 9.2 Settings persistence (only if dialog should remember last choices)

Triple-edit in `crates/nv-core/src/prefs.rs`, copying the `ffmpeg` field pattern exactly:
(1) struct field with doc comment, (2) `"key" => self.field = …` parse arm ~L227,
(3) append `key = {}\n` to the giant write format string ~L295 **and** append the value in
the same position in the arg list ~L307. Missing either half silently shifts/corrupts all
following fields — add a round-trip unit test in prefs tests style: set field, serialize,
parse, assert equal + assert a neighbouring field (`ffmpeg`) unchanged.
Phase 1 may skip persistence (dialog defaults hardcoded like today); if skipped, delete
this subsection's work from the phase, do not half-add fields.

### 9.3 Docs/help (in the same change as the feature, not after)

- `docs/TRUST.md`: add row to the "new file next to the picture" table is already generic;
  add logs folder to the writes list (`%LOCALAPPDATA%\NuViewer\logs`) and the shutdown
  capability sentence under optional programs. **Do not** claim ffmpeg is bundled.
- `docs/media.md`: add rows to "Writing media" table (convert video/audio, extract audio),
  and update "Not done" list (stream-copy/smart trim status after Phase 3).
- `README.md`: gallery menu bullet (convert line ~159) + viewer media bullet (~124) updated
  only for shipped phases.
- `CHANGELOG.md`: Unreleased entries per existing style.
- `HANDOFF.md`: new session section at ship time (owner convention), listing verified vs not verified.

### 9.4 Error codes

Dialog/spawn failures that escape per-file handling use existing style: plain error strings
in `Outcome`/toast via `nv_codecs::errors::plain` at the UI boundary. New NV-xxxx codes only
if a user-facing dialog needs one — then `docs/error-codes.md` gets a row (check next free
number; today import failures are NV-9001).

## 10. Verification gates (run all, paste results in the session handoff)

```powershell
cargo test -p nv-editor
cargo test -p nv-core
cargo test -p nugallery
cargo test -p nuviewer
cargo test            # full workspace before calling any phase done
```

Plus per-phase manual matrix (owner machine has ffmpeg 9.1 full at WinGet links):

| Case | Expected |
|---|---|
| Stills batch → AVIF (svt present) | files open in NuViewer; log alpha/format lines correct |
| Stills batch → JPEG with transparent PNG in selection | transparent one becomes PNG, note in log + toast summary |
| Downscale % / long-edge / width | dims match SizeMode math; larger-than-source value → no resize + note |
| Target KB stills (existing) | unchanged behaviour (regression) |
| Video 25→23 fps, →30 dup, →30 blend | frame counts + duration as §6 tests |
| Video target 256 KB / 10 s | two-pass within ±2%; log records bitrates |
| Auto ladder: prores-ish 1080p clip, tiny target | notes show codec→res→fps→audio steps in order; floors respected |
| Alpha video (vp9 yuva source) auto | WebM branch chosen; MP4 refused with note |
| Shutdown: Nothing / Shutdown+cancel / Shutdown+even-on-failure with a forced failure | only scheduled when rule met; cancel calls shutdown /a; log lines present |
| No ffmpeg (`ffmpeg = Z:\nope.exe` scratch settings) | ffmpeg formats disabled; builtins + log + shutdown still work; settings page ffmpeg section NOT touched (parked bug) |
| Cancel mid-file | no `.part` leftovers anywhere; completed files intact |
| Disk full mock (dest on tiny subst dir) | batch stops, queue pauses (Phase 2) / clear message (Phase 1), originals intact |

## 11. Backlog P1–P5 (only after owner confirms)

- P1 Named convert presets: save/load `CoreSpec` subset to `%APPDATA%\NuViewer\convert-presets`
  via existing preset-file pattern (`nv_editor::preset`); dialog combobox.
- P2 Animation→animation: detect animated source (reuse frames `source_of`), if target is
  WebP/AVIF/APNG/GIF-animated encode via ffmpeg file mode (`-i src -c:v libwebp … out.webp`
  animated by default) instead of first-frame pipe; alpha detection per §4.4 over all frames.
- P3 Preflight: `has_encoder` per chosen format, `free_disk(dest) > estimate` (estimate =
  sum source bytes for stills; for video target_bytes when set), name-collision preview count.
  Block start with a list dialog when encoder missing; warn-only for disk.
- P4 Strip metadata: after encode for Builtin(Jpeg/Png/Webp) run existing
  `nv_codecs::metastrip` on the produced bytes; for ffmpeg path add `-map_metadata -1`.
  JPEG EXIF keep in `export::run` must be disabled when strip is on (order in code, not both).
- P5 Skip already converted: if dest exists **and** a previous convert log references same
  source+spec hash — simpler Phase-1 version: skip when dest with exact expected name exists
  and checkbox on; log `SKIP`. (True resume-by-log is Phase 2+ if wanted.)

## 12. Hypothetical agent failure modes (read before coding)

1. Putting AVIF/JXL into `nv_editor::convert::Out` — wrong layer: `Out::encode` is a pure
   bytes function; ffmpeg formats need a child process. They live in `nv-core` (§4.1).
2. Flattening alpha silently for JPEG/BMP/TIFF — forbidden by D2; the forced-PNG note is mandatory.
3. Testing shutdown by actually shutting down the dev machine — forbidden; test the arg builder + dry-run env `NUVIEWER_POWER_DRYRUN=1` makes `schedule()` log-only.
4.shelling out with a formatted string command line — forbidden (INV-6); args arrays only.
5. Auto-ladder by trial-encoding — forbidden (§6 rationale: 6K sources); ladder is arithmetic on probe data.
6. `cargo update` / new deps to get a datetime or shutdown crate — forbidden without §9/INV-7 paperwork; std + existing deps suffice.
7. Editing `prefs.rs` write format without the matching value (or vice versa) — §9.2 test exists to catch it; run it.
8. "Fixing" the parked Settings ffmpeg bug while in the area — out of scope (§0); if you notice it, write it in the handoff, nothing else.
9. Claiming HEIC output works — forbidden (§0/§1 experiment).
10. Sending the whole batch through ffmpeg for builtin formats — builtin path stays in-process (faster, no ffmpeg needed); ffmpeg only for formats it must encode.

## 13. Ship checklist per phase

- [ ] Code + unit tests green (§10 commands output recorded)
- [ ] Manual matrix rows for that phase executed, results written in session handoff
- [ ] Text keys in en.txt; no raw keys visible in UI (grep the diff for `t("` keys missing in en.txt)
- [ ] TRUST/media/README/CHANGELOG updated per §9.3 for shipped parts only
- [ ] No `.part`, passlog, or temp files left in repo or output folders after cancel/failure tests
- [ ] Queue/setting backwards-compat tests pass (old queue.txt fixture; prefs round-trip)

## Status update (wave-3 wiring, lead review)

- Phase 1 (stills) shipped through the gallery job; wave-2 merge moved the core to
  `nv_core::convert::convert_one_core` and deleted the gallery duplicate.
- Phase 2 (NuTasks) is now wired (owner chose option 1): the gallery stills dialog submits
  `Task::Convert`; the wire format grew a 4-field append (colours/target/remove-bg/watermark,
  old 18-field lines still parse); the runner owns the per-batch log (§7) and writes the
  power line into it at the decision point; `Queue::clear_convert_after` clears the action
  in both `Batch::after` and the spec so a restart cannot resurrect it (review bug, fixed).
- Phase 3 (video) runs as a gallery job (dialog reachable from File/Batch, More and Tools
  menus); submitting video batches to NuTasks and the viewer-marks entry point remain
  follow-up. Audio-only extraction is not offered.
- Parked, unchanged: the Settings-page ffmpeg bug (not touched), ffmpeg bundling, HEIC encode.
- P5 (skip already converted) shipped 2026-12-16: a check box in the stills dialog; the wire
  format grew field 23 (old 18/22-field lines still parse); `convert_one_core` checks the
  exact destination name after the alpha rule and returns `Outcome::skipped` without
  encoding; the log gets a `SKIP` line and the summary counts it; a skipped file's original
  is never recycled. `e2e-gallery.ps1` drives it end to end (48 checks pass).
- The convert keys are translated in all seven languages now (the `power.*` countdown keys
  and Shutdown / Restart / Sleep too); the audit coverage is no longer a convert gap.
