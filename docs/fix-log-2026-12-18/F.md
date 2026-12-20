# Agent F - แยกไฟล์ NuImporter

## งาน (QA 2026-12-18, หัวข้อ "โค้ดบวมและการดูแลต่อ")

**สถานะ: แก้แล้ว** - `nuimporter\src\app.rs` (เดิม 10,760 บรรทัด / 256 `fn` ในไฟล์เดียว)
ถูกแยกเป็นโมดูลย่อย 18 ไฟล์ใต้ `nuimporter\src\app\` โดยพฤติกรรมเหมือนเดิมทุกอย่าง

- ไม่เปลี่ยน logic, ไม่เปลี่ยนชื่อสาธารณะ (`app::App`, `app::Msg`, `app::SHOT_FORWARD_PREFIX`
  ยังอยู่ที่ `app.rs` เหมือนเดิม), ไม่เปลี่ยนข้อความที่ผู้ใช้เห็น, ไม่แตะไฟล์ภาษา
- วิธี: ตัดช่วงบรรทัดจากไฟล์เดิมแบบตรงตัว (byte-for-byte) ด้วยสคริปต์ในโฟลเดอร์ temp
  แล้วเติมเฉพาะสิ่งที่จำเป็นต่อการย้ายโมดูล: doc comment ของโมดูล, `use ...;`, `impl App { ... }`
  ครอบช่วงที่เป็นเมธอด, `pub(super)` ให้ item ที่ถูกเรียกข้ามโมดูล, และ `}` ปิด `impl App`
  ที่เหลือใน root - ตรวจว่าทุกบรรทัดของไฟล์เดิมถูกใช้ครั้งเดียว (ownership check ในสคริปต์ผ่าน)

## ไฟล์ใหม่และจำนวนบรรทัด

| ไฟล์ | บรรทัด | หน้าที่ |
|---|---:|---|
| `nuimporter\src\app.rs` (root) | 667 | doc, `mod`, ค่าคงที่, `Msg`, `App`, `new`, settings/status, `wrap_all` / `wrap_label` |
| `nuimporter\src\app\types.rs` | 674 | type ร่วม: `Hit`, `Field`, `SrcTab`, `Layout`, `SessionItem`, `Guide`, guide segments, scope mode |
| `nuimporter\src\app\draw.rs` | 1339 | วาดหนึ่งเฟรมทั้งหมด (`draw`) + `draw_disclosure` / `mix_hex` / `src_row` |
| `nuimporter\src\app\transfer.rs` | 1005 | แผนโอน SD/External: destination, `TransferPlan`, start/pause/cancel, checklist helpers |
| `nuimporter\src\app\input.rs` | 991 | event เข้า: `handle`, `press`, `run_importer`, `select_tab`, `close_now` |
| `nuimporter\src\app\layout.rs` | 846 | `layout` (ทุก rect ของเฟรม) + `hit_at` |
| `nuimporter\src\app\camera.rs` | 588 | สถานะ/คอนโทรลแท็บ Camera: connection, live view, focus, shutter, recording |
| `nuimporter\src\app\uvc.rs` | 641 | UVC (Media Foundation) live view + MP4 recording + unit tests เดิม |
| `nuimporter\src\app\camera_tools.rs` | 537 | การดึงภาพจากกล้อง/scanner (EDSDK / gphoto2 / WIA), tether watch, maths ของ live view |
| `nuimporter\src\app\transfer_job.rs` | 526 | worker คัดลอก: checklist บนดิสก์ + ROBOCOPY + `read_checklist` |
| `nuimporter\src\app\fields.rs` | 437 | text field: focus, caret, แก้ข้อความ, cut/copy/paste |
| `nuimporter\src\app\camera_worker.rs` | 401 | gphoto2 worker thread |
| `nuimporter\src\app\transfer_draw.rs` | 393 | วาด centre ของแท็บ SD/External (destination cards + checklist) |
| `nuimporter\src\app\messages.rs` | 366 | `poll`: ข้อความจาก worker ทั้งหมด |
| `nuimporter\src\app\session.rs` | 363 | session, thumbnail ของ film strip, คำสั่งบนภาพที่เลือก, metadata/info |
| `nuimporter\src\app\tips.rs` | 343 | tooltip ตอน hover + หน้า help (F1) |
| `nuimporter\src\app\clipboard.rs` | 337 | แท็บ Clipboard: สถานะ clipboard + รายการ history ใน RAM (bulk save/keep/remove) |
| `nuimporter\src\app\view.rs` | 256 | preview: selection, fit/zoom/pan, scope bitmap |
| `nuimporter\src\app\sources.rs` | 226 | file/folder/container import, `deliver`, screenshot, back button, เปิดใน NuViewer/NuEditor |

ทุกไฟล์ไม่เกิน ~1,500 บรรทัด (มากสุด 1,339 ที่ `draw.rs` ซึ่งแยก `draw` ออกเป็นสองฟังก์ชันไม่ได้
โดยไม่เปลี่ยนโครงสร้าง logic เดียวที่ยาว 1,295 บรรทัด)

## ผลตรวจว่าเหมือนเดิม (ก่อน / หลัง)

| การตรวจ | ก่อน | หลัง |
|---|---|---|
| จำนวน `fn` ทั้งหมด (`app.rs` + `app\*.rs`) | 256 | 256 |
| `cargo build -j 2 -p nuimporter` | ผ่าน | ผ่าน, 0 warning |
| `cargo test -j 2 -p nuimporter` | 14 passed | 14 passed |
| importer e2e (ดึง [6] จาก `tools\test\e2e-session15.ps1`: clipboard+bulk save, `--shot full`, pptx, watched folder) | 7 passed | 7 passed |
| screenshot 5 แท็บด้วย PrintMessage + PrintWindow (Screen / Clipboard / Files / SD-External / Camera) | - | ตรงกับ baseline ทุกแท็บ |

Screenshot (PrintWindow, ไม่มีการส่งเมาส์/คีย์บอร์ดจริง - คลิกแท็บด้วย PostMessage เท่านั้น):
`%TEMP%\nv-agent-F\shots\before1-*.png` เทียบ `after2-*.png` - Screen / Clipboard / Files / Camera
เหมือนกันทุกพิกเซล ส่วน SD-External ต่าง 34 px ที่ (96,322)-(101,329) ซึ่งเป็นหลักหน่วยของเลข
free space ของไดรฟ์ที่เปลี่ยนตามเวลา: รันซ้ำ exe เดียวกันได้ภาพเดิมทุกพิกเซล (before1 = before2,
after2 = after3) และตำแหน่งที่ต่างคือช่องตัวเลขนั้น ไม่ใช่ layout หรือ widget
(หมายเหตุ: รอบแรกที่ถ่าย Clipboard/Files/Camera ต่างกันเพราะ clipboard ของเครื่องมีภาพสีเขียวจาก
เทสต์ของ agent อื่นอยู่ระหว่างนั้น - ถ่ายใหม่โดยวาง clipboard เป็น text คงที่แล้วจึงเหมือนกัน;
คืน clipboard เดิมให้แล้ว)

## สิ่งที่อยากให้ Z ทำต่อ

- ไม่มีไฟล์นอกเขตที่ต้องแตะ
- ไม่มีข้อความใหม่ที่ผู้ใช้เห็น จึงไม่มี `docs\lang-staging\F.txt`
- ถ้าต้องการ อาจอัปเดต `docs\importer.md` ให้พูดถึงตำแหน่งโมดูลใหม่ (ตอนนี้ยังไม่แก้ - เป็นเอกสาร ไม่ใช่ requirement ของงานนี้)
