# Convert — agent prompt pack (copy-paste, parallel-safe)

คู่กับ `docs/convert-plan.md` (อ่าน plan ก่อนเสมอ — prompt ทุกตัวอ้าง section ใน plan)

## วิธีใช้ไฟล์นี้

1. **Wave 1 (รันขนานได้เลย 5 agent):** A, B, C, D, E — แต่ละตัวแก้ไฟล์ไม่ซ้ำกัน
2. รอ Wave 1 เสร็จ → **Lead** รวมงาน (แก้ `lib.rs` เพิ่ม module ใหม่ + เช็ก interface ตรงกัน)
3. **Wave 2:** F (runner) → G (Gallery dialog) — ทำตามลำดับนี้ ห้ามสลับ
4. **Wave 3 (หลัง Phase 1 merged เท่านั้น):** H (NuTasks), I (video dialog)
5. **Lead** รัน gates ท้ายสุดตาม `convert-plan.md` §10 ทุกครั้งที่รวม wave

## ตารางเจ้าของไฟล์ (ห้าม agent แก้ไฟล์นอกขอบเขตตัวเอง — lead เป็นคนรวม)

| Agent | แก้ได้เฉพาะ | ห้ามแตะ |
|---|---|---|
| A | `crates/nv-editor/src/export.rs`, `crates/nv-editor/src/convert.rs` (visibility ของ `flatten_rgb` เท่านั้น) | ทุกไฟล์อื่น |
| B | **สร้างใหม่** `crates/nv-core/src/convert_log.rs`, `crates/nv-core/src/power.rs` | `lib.rs` (lead เพิ่ม `pub mod` ให้), ทุกไฟล์อื่น |
| C | `crates/nv-core/src/ffmpeg.rs` (เพิ่มฟังก์ชันท้ายไฟล์เท่านั้น ห้ามแก้ฟังก์ชันเดิม) | ทุกไฟล์อื่น |
| D | **สร้างใหม่** `crates/nv-core/src/convert_plan.rs` | ทุกไฟล์อื่น รวม `lib.rs` |
| E | `crates/nv-text/lang/en.txt` (append keys อย่างเดียว) | ทุกไฟล์อื่น |
| F | **สร้างใหม่** `crates/nv-core/src/convert.rs` | `lib.rs`, ไฟล์ของ A/B/C/D |
| G | `nugallery/src/batch_ui.rs`, `nugallery/src/ops.rs` | ทุกไฟล์อื่น |
| H | `crates/nv-core/src/jobs.rs`, `nuviewer/src/tasks/mod.rs` | ทุกไฟล์อื่น |
| I | `nugallery/src/batch_ui.rs` (ฟังก์ชันใหม่), `nugallery/src/ops.rs` (เฉพาะส่วน submit) | ทุกไฟล์อื่น |
| Lead | `crates/nv-core/src/lib.rs`, `docs/TRUST.md`, `docs/media.md`, `README.md`, `CHANGELOG.md`, ไฟล์ใดก็ได้เพื่อแก้ conflict ตอนรวม | — |

## Frozen interfaces (ทุก agent ต้องโค้ดตามลายเซ็นนี้เป๊ะ — lead จะไม่แก้ให้)

```rust
// nv-editor (Agent A)
pub fn prepare(rendered: Pixels, o: &Export) -> (Pixels, Vec<String>)   // export.rs
pub fn flatten_rgb(p: &Pixels, bg: [u8; 3]) -> Vec<u8>                  // convert.rs: เปลี่ยน fn -> pub fn เท่านั้น

// nv-core ffmpeg (Agent C)
pub enum StillFormat { Avif { quality: u8 }, Jxl { distance: f32 }, WebpLossy { quality: u8 } }
pub fn still_args(format: &StillFormat, has_alpha: bool) -> Result<Vec<String>, String>
pub fn encode_still(dest_part: &Path, w: u32, h: u32, rgba: &[u8], format: &StillFormat,
                    has_alpha: bool, cancel: &AtomicBool) -> Result<(), String>

// nv-core convert_log (Agent B)
pub struct ConvertLog { /* private fields */ }
impl ConvertLog {
    pub fn create(spec_summary: &str, ffmpeg_desc: Option<&str>) -> Result<ConvertLog, String>
    pub fn file_line(&mut self, index: usize, total: usize, src: &Path, outcome: &crate::convert::Outcome, elapsed: Duration)
    pub fn file_error(&mut self, index: usize, total: usize, src: &Path, err: &str)
    pub fn power_line(&mut self, text: &str)
    pub fn finish(&mut self, ok: usize, failed: usize, skipped: usize, total: Duration)
    pub fn path(&self) -> &Path
}
pub fn logs_dir() -> PathBuf   // env NUVIEWER_LOGS_DIR override เหมือน jobs::dir()

// nv-core power (Agent B)
pub enum AfterAction { Nothing, Shutdown, Restart, Sleep }
pub fn shutdown_args(action: AfterAction, delay_s: u32) -> Option<Vec<String>>  // ไม่มี "/f" เด็ดขาด
pub fn schedule(action: AfterAction, delay_s: u32) -> Result<(), String>        // เคารพ env NUVIEWER_POWER_DRYRUN=1 (ไม่ spawn)
pub fn cancel() -> Result<(), String>
pub struct AwakeGuard { /* Drop คืนค่า */ }
impl AwakeGuard { pub fn new() -> Self }

// nv-core convert_plan (Agent D)
pub enum Priority { Compatible, Quality }
pub enum UpMethod { Duplicate, Blend, Motion }
pub enum Pass { One, First, Second }
pub struct VideoTarget {
    pub container: String, pub video_encoder: String,
    pub width: u32, pub height: u32,                 // 0 = keep source
    pub fps: Option<f64>, pub fps_up: UpMethod,
    pub target_bytes: Option<u64>,
    pub audio_codec: String, pub audio_bps: u64, pub audio_channels: u32,
    pub quality: u8,
}
pub fn target_video_bitrate(duration_s: f64, target_bytes: u64, audio_bps: u64) -> u64
pub fn auto_plan(probe: &crate::ffmpeg::Probe, target_bytes: u64, priority: Priority) -> (VideoTarget, Vec<String>)
pub fn fps_rational(fps: f64) -> String              // 23.976 -> "24000/1001", 30.0 -> "30"
pub fn fps_filter(spec: &VideoTarget, src_fps: f64) -> Option<String>
pub fn video_pass_args(spec: &VideoTarget, src: &Path, dest: &Path, pass: Pass, passlog_prefix: &Path) -> Vec<String>

// nv-core convert (Agent F) — ดูรายละเอียดใน prompt F
pub enum ConvertFormat { Builtin(Out), Avif{quality:u8}, Jxl{distance:f32}, WebpLossy{quality:u8} }
pub enum AlphaPolicy { KeepOrPng, Flatten([u8;3]) }
pub enum AlphaResult { Kept, ForcedPng, Flattened }
pub struct CoreSpec { /* ตาม convert-plan.md §4.1 ทุกฟิลด์ */ }
pub struct Outcome { pub dest: PathBuf, pub alpha_result: AlphaResult,
    pub src_w: u32, pub src_h: u32, pub dst_w: u32, pub dst_h: u32,
    pub src_bytes: u64, pub dst_bytes: u64, pub note: String, pub encoder: String }
pub fn convert_one_core(src: &Path, spec: &CoreSpec, cancel: &AtomicBool)
    -> Result<Outcome, nv_core::upscale::Failure>
```

หมายเหตุเรื่อง `convert_log` อ้าง `crate::convert::Outcome`: ถ้า F ยังไม่มาส่งงาน ให้ B ใช้
struct ชั่วคราวในไฟล์ตัวเองชื่อ `OutcomeView` ที่มีฟิลด์เหมือนกัน แล้ว lead ปรับตอนรวม —
**ห้าม** B แก้ไฟล์ของ F

---

## กฎกลาง (อยู่ใน prompt ทุกตัวแล้ว ไม่ต้องท่อง)

- อ่าน `docs/convert-plan.md` section ที่ prompt ระบุ + โค้ดปัจจุบันของไฟล์ตัวเองก่อนแก้
- ห้ามเพิ่ม dependency · ห้ามมี network code · ห้ามแตะ bug หน้า Settings (parked) · ห้ามสัญญา HEIC
- งานต้องมี unit test ที่รันผ่านโดยไม่มี ffmpeg (ยกเว้น integration test ที่ skip เมื่อไม่มี)
- เสร็จแล้วรายงานกลับ lead ตามฟอร์แมตท้าย prompt ของตัวเองทุกครั้ง

---

## Prompt A — nv-editor: แยก prepare() ออกจาก export pipeline

```
คุณคือ Agent A ของงาน Convert (NuViewer, Rust workspace ที่ R:\Coding\NuViewer-main)
อ่าน docs/convert-plan.md §2 (INV), §3 (map), §4.2 ก่อนเริ่ม

ขอบเขตไฟล์ (แก้ได้แค่ 2 ไฟล์นี้):
- crates/nv-editor/src/export.rs
- crates/nv-editor/src/convert.rs (เปลี่ยน `fn flatten_rgb` เป็น `pub fn flatten_rgb` เท่านั้น ห้ามแก้ logic)

งาน:
1. ใน export.rs แยกขั้นตอน bgremove -> resize -> watermark -> colour reduction ออกจาก run()
   เป็น pub fn prepare(rendered: Pixels, o: &Export) -> (Pixels, Vec<String>)
   (String คือ notes เดิม) โดย run() เรียก prepare() แล้ว encode ต่อเหมือนเดิมทุกประการ
2. พฤติกรรมเดิมต้องไม่เปลี่ยนเลย: รัน cargo test -p nv-editor ต้องเขียวเท่าเดิมทุกเทสต์
   ห้ามแก้เทสต์เดิมเพื่อทำให้ผ่าน ถ้าเทสต์พัง = งานคุณผิด

ห้าม: แตะไฟล์อื่น, เพิ่ม dependency, แก้ signature ของ run()

รายงานกลับ lead: ไฟล์ที่แก้ + ผล cargo test -p nv-editor (จำนวน passed/failed) + deviation (ถ้ามี)
```

## Prompt B — nv-core: convert_log.rs + power.rs (ไฟล์ใหม่ล้วน)

```
คุณคือ Agent B ของงาน Convert อ่าน docs/convert-plan.md §7 (log) และ §8 (power) ให้ครบก่อนเริ่ม

ขอบเขต: สร้าง 2 ไฟล์ใหม่เท่านั้น ห้ามแก้ lib.rs และห้ามแก้ไฟล์อื่น
- crates/nv-core/src/convert_log.rs
- crates/nv-core/src/power.rs

งาน:
1. เขียนตามลายเซ็นใน docs/convert-agent-prompts.md ส่วน Frozen interfaces เป๊ะ ๆ
2. convert_log: ไฟล์ convert-YYYYMMDD-HHMMSS.log ใน logs_dir() (env NUVIEWER_LOGS_DIR override
   ตาม pattern ของ jobs::dir()), BufWriter + flush ทุก file_line/file_error,
   header ขึ้นต้น "# " มีเวลาเริ่ม/เวอร์ชัน (env!("CARGO_PKG_VERSION"))/spec_summary/ffmpeg_desc,
   บรรทัดต่อไฟล์ตามรูปแบบใน plan §7, finish() เขียนสรุป ok/failed/skipped + เวลารวม
   ห้ามเพิ่ม crate วันที่เวลา — ดูวิธี format วันที่ที่ nv-core/src/batch.rs ใช้อยู่แล้วแล้ว reuse
3. power: shutdown_args เป็น pure function (เทสต์ต้องยืนยันว่าไม่มี "/f" ในทุก action),
   schedule() spawn shutdown.exe ด้วย arg array + CREATE_NO_WINDOW แบบเดียวกับ ffmpeg::quiet()
   ถ้า env NUVIEWER_POWER_DRYRUN=1 ห้าม spawn ให้ return Ok เฉย ๆ,
   cancel() เรียก shutdown /a, AwakeGuard ใช้ SetThreadExecutionState —
   แต่ก่อนใช้ ให้ grep ใน cargo registry ของ windows 0.62 ว่า API นี้มีจริง ถ้าไม่มีให้ข้าม guard
   โดยใส่คอมเมนต์เหตุผล ห้ามเพิ่ม dependency
4. เทสต์: temp dir ผ่าน NUVIEWER_LOGS_DIR (ระวัง global env ในเทสต์ขนาน — ใช้ mutex lock
   แบบ pattern ในเทสต์เดิม หรือ unique dir ต่อเทสต์), อ่านไฟล์กลับตรวจ header/status/summary,
   shutdown_args ครบ 4 action

ห้าม: spawn shutdown จริงในเทสต์, แก้ไฟล์อื่น, เพิ่ม dependency

รายงานกลับ lead: ไฟล์ที่สร้าง + ผล cargo test -p nv-core (เฉพาะเทสต์ใหม่ + ของเดิมต้องไม่พัง) + deviation
```

## Prompt C — nv-core/ffmpeg: still encoder (AVIF/JXL/WebP-lossy) ผ่าน pipe

```
คุณคือ Agent C ของงาน Convert อ่าน docs/convert-plan.md §1 (ผลทดลองจริง), §2 INV-6, §4.3

ขอบเขต: crates/nv-core/src/ffmpeg.rs เท่านั้น เพิ่มฟังก์ชันต่อท้ายไฟล์ ห้ามแก้ฟังก์ชันเดิมบรรทัดเดียว

งาน: ตามลายเซ็น Frozen interfaces (StillFormat, still_args, encode_still)
1. still_args เป็น pure function + unit test ครบ 3 ฟอร์แมต × มี/ไม่มี alpha
   AVIF: ลอง libsvtav1 ก่อน ไม่มีค่อย libaom-av1 — การเลือก encoder ให้ทำใน encode_still
   โดยเช็ก has_encoder() ที่มีอยู่แล้ว error ต้องบอกชื่อ encoder ที่ขาด + แนะนำ full build
   (ลอกข้อความแบบ libvpx-vp9 ใน encode_webm_alpha)
2. encode_still: spawn ffmpeg แบบเดียวกับ encode_webm_alpha (rawvideo rgba stdin,
   CREATE_NO_WINDOW), เขียน rgba ก้อนเดียว ปิด stdin รอจบ เช็ก exit + ไฟล์ปลายทางไม่ว่าง
   dest_part ต้องเป็น path .part ที่ผู้เรียกส่งมา — สำเร็จค่อย rename เป็นชื่อจริง (ผู้เรียกทำ rename)
   ทุก error path ลบไฟล์ .part, cancel ระหว่างเขียนให้ kill child
3. ตรวจ option จริงด้วยเครื่องนี้: ffmpeg -h encoder=libsvtav1 / libjxl / libwebp
   (อยู่ที่ %LOCALAPPDATA%\Microsoft\WinGet\Links\ffmpeg.exe) แล้วปรับชื่อ option ให้ตรง

ห้าม: แก้ฟังก์ชันเดิม, shell command แบบ string, เพิ่ม dependency

รายงานกลับ lead: args ที่สรุปได้ต่อฟอร์แมต + ผล cargo test -p nv-core + ผลทดลอง encode จริง 1 ไฟล์ต่อฟอร์แมต (ขนาดไฟล์ที่ได้)
```

## Prompt D — nv-core: convert_plan.rs (pure logic วิดีโอ ล้วน ไม่ spawn อะไร)

```
คุณคือ Agent D ของงาน Convert อ่าน docs/convert-plan.md §1, §6 ให้ครบ

ขอบเขต: สร้าง crates/nv-core/src/convert_plan.rs ไฟล์เดียว ห้ามแก้ไฟล์อื่น (รวม lib.rs)

งาน: ตามลายเซ็น Frozen interfaces ใน docs/convert-agent-prompts.md
1. target_video_bitrate: สูตร ((target*8/duration)*0.98) - audio รูปแบบ saturating, มีพื้น 50_000
   เทสต์: duration=600,target=25MB,audio=64k ต้องได้ค่าตรงสูตรที่คำนวณมือในคอมเมนต์เทสต์
2. auto_plan: ทำตามบันไดใน plan §6 ทีละขั้น ค่าคงที่ threshold (bpp x264 0.08 / x265 0.05)
   ไว้ที่เดียวพร้อมคอมเมนต์, พื้นไม่ต่ำกว่า 480p/12fps เงียบ ๆ (คืน warning note แทน),
   alpha source ห้ามแตก MP4/HEVC (คืน WebM/VP9 + note), ทุกขั้นที่เลือกต้องมี note string อธิบาย
   Probe อ่าน field จาก crate::ffmpeg::Probe (อ่าน struct ใน ffmpeg.rs ก่อนเขียน)
3. fps_rational: 23.976->24000/1001, 25.0->25, 29.97->30000/1001 (เทียบ tolerance)
   fps_filter: ต่ำกว่าเดิม = fps=<target>; สูงกว่าเดิมตาม UpMethod (Duplicate=fps=, Blend=framerate=fps=, Motion=minterpolate=...)
   เท่ากัน/ไม่มี target -> None
4. video_pass_args: คืน Vec<String> ล้วน ๆ (ไม่ spawn) ครอบ one/two-pass, passlog prefix,
   -an เฉพาะ pass1, null device "NUL" สำหรับ pass1, audio เฉพาะ passสุดท้าย

ห้าม: spawn process, อ่านไฟล์จริง, แก้ไฟล์อื่น

รายงานกลับ lead: ค่าคงที่+เหตุผลที่เลือก, ผล cargo test -p nv-core, ตัวอย่าง auto_plan กับ Probe สมมติ 2 เคส (ProRes 6K เป้า 25MB / 1080p เป้า 200MB) พร้อม notes ที่ได้
```

## Prompt E — ข้อความ UI (en.txt เท่านั้น)

```
คุณคือ Agent E ของงาน Convert อ่าน docs/convert-plan.md §9.1 (รายชื่อ keys)

ขอบเขต: crates/nv-text/lang/en.txt ไฟล์เดียว ต่อท้ายด้วย keys ชุด convert.* และ power.*
ตามรายชื่อเป๊ะใน plan §9.1 (ห้ามเปลี่ยนชื่อ key, ห้ามแก้ key เดิม)

งาน:
1. เขียนข้อความอังกฤษให้ตรงหน้าที่ใช้จริง (อ่านโค้ดเดิมแถว batch_*/snapshot.* เป็นตัวอย่างน้ำเสียง)
   key ที่รับ argument ใช้ {0} {1} ตาม convention ของ tf()
2. ตรวจว่าไม่มี key ซ้ำกับของเดิม (grep ก่อนเพิ่ม)
3. รัน cargo test -p nv-text (ถ้ามีเทสต์ parity ให้เขียว) และ cargo test -p nv-core ว่าไม่พังจากการอ่านไฟล์

ห้าม: แก้ไฟล์ภาษาอื่น, แก้โค้ด

รายงานกลับ lead: รายชื่อ keys ที่เพิ่ม + ผลเทสต์
```

---

## Prompt F — Wave 2: nv-core convert runner (เริ่มหลัง A+B+C merged)

```
คุณคือ Agent F ของงาน Convert อ่าน docs/convert-plan.md §4.1, §4.4, §4.5 และ Frozen interfaces ทั้งไฟล์นี้

ขอบเขต: สร้าง crates/nv-core/src/convert.rs ไฟล์เดียว ห้ามแก้ไฟล์อื่น (lead เพิ่ม pub mod ให้)

งาน: เขียน convert_one_core ตามสเปกใน plan §4.1 ทุกฟิลด์/ทุก INV ใน §2
ลำดับในฟังก์ชัน: เช็ก cancel -> decode_copy_source + แยก mesh/reduced (INV-3/4) ->
finish_for_cpu -> alpha scan + effective format (§4.4) -> apply_edits/preset (ลอก logic
จาก nugallery ops.rs convert_one เดิมเป๊ะ อ่านไฟล์นั้นก่อน) -> prepare() ของ Agent A ->
encode: Builtin ใช้ nv_editor::export path เดิม / AVIF,JXL,WebP-lossy ใช้ Agent C encode_still
เขียนลง .part ข้างไฟล์ปลายทาง -> rename (write_atomic ฝั่งไฟล์สำเร็จเท่านั้น) ->
เก็บเวลาไฟล์ต้นฉบับ (read_file_times/set_file_times แบบเดิม) -> คืน Outcome
downscale clamp ตาม §4.5 (ค่ามากกว่าต้นฉบับ = ไม่ย่อ + note)
ทุกไฟล์ .part ต้องถูกลบเมื่อ error/cancel

เทสต์ (ไม่ใช้ ffmpeg จริงก็ต้องผ่าน): transparent PNG -> JPEG spec ได้ PNG alpha ครบ,
opaque -> JPEG ได้ jpg, downscale มากกว่าเดิมได้ note, ไฟล์ 3D (.stl ไฟล์เล็กในเทสต์เดิมหาเอา)
err เป็น Picture, cancel ตั้งแต่ต้นไม่เหลือไฟล์

ห้าม: แก้ไฟล์ของ agent อื่น, spawn เองนอก encode_still ของ Agent C, เพิ่ม dependency

รายงานกลับ lead: ผล cargo test -p nv-core + จุดที่ interface ไม่ตรงกับ Frozen (ถ้ามี) ให้ lead ตัดสิน ห้ามแก้เองเงียบ ๆ
```

## Prompt G — Wave 2: Gallery dialog + adapter

```
คุณคือ Agent G ของงาน Convert อ่าน docs/convert-plan.md §4.6 และอ่าน batch_ui.rs/ops.rs ตัวปัจจุบันทั้งไฟล์ก่อนแก้

ขอบเขต: nugallery/src/batch_ui.rs และ nugallery/src/ops.rs เท่านั้น

งาน:
1. batch_ui.rs batch_convert(): แทนช่อง Longest side (ID 12) ด้วย SizeKind combo + ค่า
   (IDs ใหม่เริ่ม 27 ไล่ไป เช็กในไฟล์ว่าไม่ซ้ำ), เพิ่ม AlphaPolicy combo, format combo เพิ่ม
   AVIF / JPEG XL / WebP (lossy) โดย disable เมื่อ ffmpeg::find() เป็น None พร้อมข้อความ hint,
   เพิ่มช่อง distance สำหรับ JXL และช่อง-quality ใช้ร่วม, checkbox write_log (ติ๊กเริ่มต้น),
   After combo + even_on_failure ตาม plan §8 ก็ต่อเมื่อ Agent B (power) merged แล้ว
   ถ้ายังไม่ merged ให้ทำเฉพาะส่วน dialog/log ก่อนและทำเครื่องหมาย TODO(power) ไว้
2. ops.rs: ConvertSpec เพิ่มฟิลด์ตาม §4.6 โดย convert_one() delegate ไป convert_one_core (Agent F)
   quick presets เดิม (Preset) ต้องทำงานเหมือนเดิมทุกตัว, convert_selected เพิ่มขั้นเปิด log
   (Agent B) ที่หัว/ท้าย job และเรียก power.schedule ตามกฎใน plan §8 เฉพาะ Phase 1
3. ทุกข้อความใหม่ใช้ nv_text::t/tf กับ keys ที่ Agent E เพิ่ม ห้าม hardcode ไทย/อังกฤษใน UI ยกเว้น
   ข้อความเดิมที่มีอยู่แล้ว

เทสต์: cargo test -p nugallery ต้องเขียว (เทสต์เดิมของ convert_one ต้องยังผ่านหรือถูกแทนด้วยเทสต์ใหม่ที่ครอบเท่าเดิม + อธิบายในรายงาน)

ห้าม: แก้ไฟล์นอกขอบเขต, ลบ quick preset, ทำให้ dialog เดิมพัง

รายงานกลับ lead: รายการ control ใหม่+ID ที่ใช้, ผลเทสต์ nugallery, สกรีนช็อต dialog ถ้าทำได้
```

## Prompt H — Wave 3 (Phase 2): NuTasks Task::Convert

```
คุณคือ Agent H ของงาน Convert อ่าน docs/convert-plan.md §5 ทั้งหัวข้อก่อนเริ่ม ห้ามเริ่มก่อน Phase 1 merged

ขอบเขต: crates/nv-core/src/jobs.rs และ nuviewer/src/tasks/mod.rs เท่านั้น

งานตาม §5.1-5.2 ทุกจุด: จุดแก้ 4 จุดใน jobs.rs (enum/describe/request_line/serialize/parse),
ฟิลด์ตามลำดับเป๊ะใน plan, run_task เพิ่มแขน Convert, delete_originals ตามทางการตัดสินใจใน plan §5.2
(อ่านก่อนเลือกทาง ห้ามตัดทิ้งเงียบ ๆ), power trigger เมื่อคิวว่างตาม §8 โดยใช้ค่า after ที่ serialize มา
เทสต์บังคับ: queue round-trip ที่มี path เว้นวรรค, queue.txt เก่า (เฉพาะ upscale) ยัง parse ได้,
request inbox ไฟล์ convert1 ถูก take เข้าคิว

รายงานกลับ lead: ผล cargo test -p nv-core -p nuviewer + เคส manual kill/restart NuTasks ตาม §5.3
```

## Prompt I — Wave 3 (Phase 3): วิดีโอ dialog

```
คุณคือ Agent I ของงาน Convert อ่าน docs/convert-plan.md §6 ทั้งหัวข้อ + ไฟล์ convert_video เดิมยังไม่มี ต้องสร้างใหม่

ขอบเขต: nugallery/src/batch_ui.rs (เพิ่มฟังก์ชัน batch_convert_video เท่านั้น) และ nugallery/src/ops.rs (เพิ่ม submit เท่านั้น)

งาน:
1. Dialog วิดีโอแยกต่างหาก: โหมด Auto/Manual, Priority (Compatible/Quality), เป้าขนาดไฟล์ MB (ว่าง=ไม่จำกัด),
   FPS target + วิธีเพิ่มเฟรม (โชว์เมื่อเป้า > ต้นทาง), เสียง (codec/bitrate/channels)
   ค่า Auto แสดงจาก nv_core::convert_plan::auto_plan + notes ให้ผู้ใช้เห็นก่อนเริ่ม
2. Manual: ช่อง codec/res/fps/audio อิสระ + preflight เตือน bpp ต่ำและ codec/container ไม่เข้ากันตาม §6
3. Submit ผ่าน runner ชุดเดียวกันของ Phase 2 (log/power/downscale ใช้ของเดิม ห้ามเขียนระบบขนานใหม่)
4. ช่วง trim จาก viewer marks: รับค่า start/end มาใส่ -ss/-t แบบ output-seek ใน video_pass_args (อ่าน trim.rs fallback เดิมเป็นแบบ)

เทสต์: cargo test -p nugallery + manual matrix ใน plan §10 แถววิดีโอทุกแถว

รายงานกลับ lead: ผลเทสต์ + ตาราง manual matrix ที่ผ่าน/ไม่ผ่านทีละแถว
```

## Prompt Lead — รวมงานและปิดเฟส

```
คุณคือ Lead ของงาน Convert อ่าน docs/convert-plan.md ทั้งไฟล์ก่อนเริ่ม

งานของคุณ:
1. เพิ่ม pub mod ใน crates/nv-core/src/lib.rs สำหรับ module ใหม่ทุกตัวจาก agent (convert, convert_log, power, convert_plan ตามที่ส่งมา)
2. รวม Wave ทีละชุดตามลำดับในไฟล์นี้: แก้ interface ไม่ตรงตาม Frozen interfaces ให้ตรง (ห้ามเปลี่ยนลายเซ็นเองโดยไม่แจ้งเจ้าของไฟล์)
   ปรับ OutcomeView ของ Agent B (ถ้ามี) ให้เป็น crate::convert::Outcome
3. รัน gates ตาม plan §10: cargo test ราย crate + ทั้ง workspace, manual matrix ตามเฟสที่รวม
   รายงานผลแบบตาราง ผ่าน/ไม่ผ่าน/ข้าม (ข้ามได้เฉพาะที่ต้องการ ffmpeg แล้วเครื่องไม่มี)
4. อัปเดตเอกสารตาม plan §9.3 เฉพาะส่วนที่ ship แล้ว: docs/TRUST.md, docs/media.md, README.md, CHANGELOG.md
5. เขียน session handoff ใน HANDOFF.md ตาม convention เดิม (verified / not verified แยกชัด)
6. ห้ามแก้ bug หน้า Settings (parked), ห้าม bundle ffmpeg, ห้ามแตะ HEIC

รายงานกลับเจ้าของงาน (ภาษาไทย): สรุปเฟสที่ปิดแล้ว / gates ผ่านกี่ข้อ / manual matrix / deviation จาก plan ทุกจุด / งานค้างที่ต้องตัดสินใจ
```
