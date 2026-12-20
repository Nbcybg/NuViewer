# Agent T4 — เติมคำแปลไทยที่ขาด 47 รายการ

Test: `$env:CARGO_PROFILE_DEV_DEBUG='0'; $env:CARGO_INCREMENTAL='0'; cargo test -j 1 -p nv-text` → **15 passed / 0 failed** (รวม `lang_tests::the_thai_file_parses_and_only_uses_known_keys_or_phrases`)
Audit: `py -I tools\lang-audit.py` → `th     2082/2083  100.0%` (ก่อนแก้ 2035/2083 = 97.7%)

## แก้แล้ว

- `crates/nv-text/lang/th.txt:2084`: เพิ่มคอมเมนต์ `# ---- T4: entries that had no Thai yet ----`
- `crates/nv-text/lang/th.txt:2085-2131`: เพิ่ม 47 บรรทัด (key = คำแปลไทย) ที่ท้ายไฟล์ โดย key ทุกตัวคัดจาก en.txt ตรงตัวและยังไม่มีใน th.txt (ตรวจด้วยสคริปต์ที่เทียบ key ก่อนเขียน: 48 ที่ขาด ลบ key-only row 1 รายการ = 47 พอดี) ไม่มี key ซ้ำและไม่มีค่าว่าง

ทำไมแปลแบบนี้: อ่านจุดที่ใช้ในโค้ดก่อนแปลทุกกลุ่ม
- `nuimporter/src/app/types.rs:286-307`, `draw.rs:896-945`: card title / row label ของแผงกล้อง (เช่น `importer.shoot_timer` = ตั้งเวลาถ่าย, `importer.shoot_brackets` = ถ่ายคร่อม, `importer.kelvin` = Kelvin คงชื่อหน่วยไว้)
- `nuimporter/src/app/draw.rs:504-530`, `tips.rs:236-247`: heading/placeholder ของ Metadata, Keywords, Image information และปุ่ม From camera / Install WinUSB
- `nugallery/src/batch_ui.rs:246-448`: label/combo ของ dialog แปลงภาพและแปลงวิดีโอ (Mode, Priority, Quality, Plan, codec, container, bitrate ฯลฯ)
- `nugallery/src/ops.rs:1762`, `nuviewer/src/tasks/mod.rs:485`: ข้อความนับถอยหลังตอนปิด/รีสตาร์ทเครื่อง (เก็บ `shutdown /a` ตามเดิม)
- เก็บชื่อเทคนิคไว้ตามเดิม: `JPEG XL`, `Alpha`, `Kelvin`, `WebP`, `WinUSB`, `Zadig`, `kbit/s`, `fps`, `shutdown /a`

## รายการที่เพิ่ม (English = Thai)

```
importer.card_shootmode = โหมดถ่ายภาพ
importer.card_camcontrol = การควบคุมกล้อง
importer.shoot_timer = ตั้งเวลาถ่าย
importer.shoot_burst = ถ่ายต่อเนื่อง
importer.shoot_brackets = ถ่ายคร่อม
importer.shoot_brstep = ขั้นการคร่อม
importer.kelvin = Kelvin
importer.focus_mode = โหมดโฟกัส
importer.meta_editor = ข้อมูลเมตา
importer.keywords = คีย์เวิร์ด
importer.image_info = ข้อมูลภาพ
importer.from_camera = จากกล้อง
importer.winusb_driver = ติดตั้งไดรเวอร์ WinUSB
importer.winusb_hint = Zadig: เลือกกล้อง, คง WinUSB ไว้, แล้วกด Install
importer.meta_title = ชื่อเรื่อง
importer.meta_desc = คำอธิบาย
importer.meta_creator = ผู้สร้าง
importer.meta_copyright = ลิขสิทธิ์
importer.keywords_ph = คีย์เวิร์ด คั่นด้วยจุลภาค
JPEG XL = JPEG XL
WebP (lossy) = WebP (สูญเสียข้อมูล)
off (original size) = ปิด (ขนาดเดิม)
to a long edge = ตามด้านยาว
Alpha = Alpha
JPEG XL distance = ระยะ JPEG XL
Convert video… = แปลงวิดีโอ…
Select the videos to convert first = เลือกวิดีโอที่จะแปลงก่อน
Mode = โหมด
Priority = ลำดับความสำคัญ
(Auto mode only) = (เฉพาะโหมดอัตโนมัติ)
(empty: no limit) = (ว่าง: ไม่จำกัด)
(empty: source fps; Manual only) = (ว่าง: fps ของต้นฉบับ; เฉพาะโหมดกำหนดเอง)
Duplicate frames = เพิ่มเฟรมซ้ำ
Blend frames = ผสมเฟรม
Motion interpolate (slow) = ประมาณการเคลื่อนไหว (ช้า)
Video codec = ตัวเข้ารหัสวิดีโอ
Container = คอนเทนเนอร์
(empty: keep source) = (ว่าง: คงขนาดต้นฉบับ)
Quality = คุณภาพ
(1-100; Manual without a size target) = (1-100; โหมดกำหนดเองเมื่อไม่มีเป้าหมายขนาด)
Audio codec = ตัวเข้ารหัสเสียง
(no audio) = (ไม่มีเสียง)
Audio bitrate = บิตเรตเสียง
(kbit/s; empty: 128) = (kbit/s; ว่าง: 128)
Audio channels = ช่องเสียง
Plan = แผน
Windows also counts down — cancel there with: shutdown /a = Windows ก็นับถอยหลังด้วย — ยกเลิกได้ด้วย: shutdown /a
```

## ตรวจแล้ว / ไม่ได้ทำ

- นับ key ซ้ำ: 2082 unique keys, ไม่มีซ้ำ, ขาดเพียง `Shift+←  Shift+→` (key-only row ที่ไม่ต้องมีคำแปล ตามคำสั่ง)
- ไม่ได้ build หรือรันโปรแกรมใด ๆ (ตามคำสั่ง) — ตรวจเฉพาะ unit test ของ nv-text และ lang-audit
- สคริปต์ที่ใช้ต่อท้ายไฟล์อยู่ที่ `target\round2\T4tmp\add_th.py` (นอก source tree)
