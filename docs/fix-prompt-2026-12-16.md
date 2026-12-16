# Prompt: แก้ไขงานตามรายงาน QA 2026-12-16

คุณกำลังทำงานใน NuViewer repository (Windows, Rust workspace) มีรายการจาก QA pass
วันที่ 2026-12-16 ที่ต้องแก้ 4 เรื่อง อ่านรายละเอียดทั้งหมดที่ `docs\qa-report-2026-12-16.md` ก่อน

## กติกาการทำงาน

- Build: `cargo build --release` (ถ้ามี `CARGO_TARGET_DIR` exe จะไปอยู่ที่นั่น เทสต์รับ `-Dir` เป็นโฟลเดอร์ที่มี exe ครบ)
- ห้ามส่ง mouse/keyboard จริง: e2e ทุกตัวโพสต์ window message อยู่แล้ว
- ใช้ setting ชั่วคราวผ่าน `NUVIEWER_SETTINGS` / `NUGALLERY_STATE` เท่านั้น ห้ามแตะ setting จริงหรือไฟล์ผู้ใช้
- หนึ่งเรื่อง = หนึ่ง commit, เขียนโค้ดให้เข้ากับสไตล์รอบข้าง
- แก้เสร็จแต่ละข้อให้รัน e2e ที่เกี่ยวกับข้อนั้น และรันชุดท้ายทั้งหมด

## 1. เมนูคลิกขวาของ viewer เกินงบของโปรเจกต์อยู่ 1 บรรทัด

**อาการที่วัดได้:** first level มี **25 บรรทัด + 5 ตัวคั่น = 30 รายการ** ขนาด 453 x 1011 px ที่ scale 1.0
(703 x 1382 ที่ scale 2.0) ซึ่งสูงเกินจอ 1366x768 / 1280x800

**ซอร์ส:** `nuviewer\src\mouse.rs` → `menu_entries()` (first level คือชุดที่ผู้ใช้เห็นตอนคลิกขวา)

**เทสต์ที่ encode งบนี้อยู่:**
- `tools\test\e2e-mouse.ps1` บรรทัด 250: คาด 29 รายการ (24 บรรทัด + 5 ตัวคั่น) → ตอนนี้ **FAIL** ด้วย count 30
- `tools\test\e2e-ux-menu.ps1` บรรทัด 104: "the first level is short (at most 24 lines)" → ตอนนี้ 25 บรรทัด
- `tools\test\e2e-features.ps1` บรรทัด 211: คาด 29 เช่นกัน (สคริปต์นี้ล้าสมัยตาม handoff docs - อย่ารัน)

**ข้อกำหนด:** ทำให้ first level กลับมาไม่เกิน 24 บรรทัด
- ทางที่แนะนำ: ย้ายรายการล่าสุดที่เพิ่มมาเข้า submenu ที่มีอยู่แล้ว (เช่น Tools) หรือจัดกลุ่มเข้า submenu ใหม่
  ห้ามลบฟีเจอร์ทิ้ง
- อัปเดตตัวเลขในเทสต์ก็ต่อเมื่อเมนูจำเป็นต้องยาวจริง ๆ - ในกรณีนั้นต้องแก้ทั้งสามสคริปต์พร้อมกัน
  และอธิบายเหตุผลใน commit message

**Acceptance:**
- `e2e-ux-menu.ps1` ผ่าน check 24 บรรทัด
- `e2e-mouse.ps1` ผ่าน check จำนวนรายการ
- เมนูยังเปิดได้ ทุก entry ยังทำงาน (e2e-mouse)
- ป้ายภาษาอังกฤษไม่ขึ้นบรรทัดใหม่ (ความกว้างเมนูไม่ควรเกิน ~450 px)
- บันทึกขนาดเมนูใหม่ที่ scale 1.0 ลงใน commit message

## 2. e2e-editor: จุดสุ่มพิกเซลเป็นค่าคงที่เก่า

**ไฟล์:** `tools\test\e2e-editor.ps1` บรรทัด ~94-117 ใช้ `Win-Pixel ($c[0] - 450) ($c[1] - 300)`
โดย `$c = Image-Centre`

ภาพทดสอบคือ 1200x800 หลัง fit ใน canvas ของ editor (แคบกว่า 900 px เพราะ panel กินพื้นที่)
จุดนี้ตกอยู่นอกภาพบนขอบดำ ทำให้ 4 check อ่านค่าดำ:
- `the red background is there too`
- `exposure to the top end brightens the picture`
- `Ctrl+Y does the edit again`
- `the pair-file edit is applied on opening`

**ข้อกำหนด:** แก้ที่เทสต์ ไม่ใช่ที่แอป - คำนวณจุดสุ่มจาก rect จริงของภาพบนหน้าจอ
(หรือจากขนาด canvas) เลือกจุดที่อยู่ในภาพแน่นอนและไม่ทับสี่เหลี่ยมเขียวตรงกลาง
คงเจตนาของ assertion เดิมไว้ทุกข้อ

**Acceptance:** `e2e-editor.ps1` ผ่านทั้งหมด และไม่มีโค้ดแอปถูกแก้ในข้อนี้

## 3. หน้าต่าง Settings ใหญ่เกินจอเล็ก

**ซอร์ส:** `nuviewer\src\settings_ui.rs` บรรทัด 327: `Form::new(..., 1070, 704)` (dip)
→ วัดจริง 1355 x 927 px ที่ scale 1.25 พอดีจอ 2560x1440 แต่เกิน 1366x768 / 1280x800

**ข้อกำหนด:**
- clamp ขนาดหน้าต่างตาม work area ของจอ (หัก taskbar) ตอนเปิด
- หน้า content ยังเลื่อนได้ (มี `set_scroll_area` อยู่แล้วบรรทัด 336) แต่ต้องทำให้:
  - sidebar 15 หมวดยังเห็นครบ (ถ้าไม่พอให้เลื่อน sidebar ได้ หรือลดระยะห่าง entry)
  - ปุ่มล่าง (ยกเลิก / บันทึก / รีเซ็ต) ยังกดได้
- ทดสอบที่ work area 1366x768 และ 1280x800 ถ้าจำกัดความละเอียดจริงไม่ได้ให้เพิ่ม test hook
  หรือ clamp ตาม env var ชั่วคราว (ห้าม commit hook ที่เปลี่ยนพฤติกรรมผู้ใช้)
- เก็บ screenshot ทุก 15 หน้า (รายชื่อหน้าอยู่ใน QA report) แล้วเช็คว่าไม่มี control ถูกตัด

**Acceptance:** ที่ 1366x768 และ 1280x800 หน้าต่างพอดีจอ ทั้ง 15 หน้าเข้าถึงได้ ปุ่ม Save/Cancel กดได้ ไม่มีข้อความถูกตัด

## 4. Build ต้องไม่มี warning

`cargo build --release` เตือน dead code ใน `nugallery` (`Grid::new`, `arrange`, `core_spec`,
`failure_text`, `convert_one`) และอีก 2 ตัวใน `nuimporter`

**ข้อกำหนด:** ลบโค้ดที่ตายจริง หรือเอาไปต่อสายที่ที่มันควรถูกใช้ - เช็ค git history / โค้ดรอบข้างเพื่อตัดสิน
ห้ามใช้ `#[allow(dead_code)]` ปิดเสียง เว้นแต่เป็น public API ที่ตั้งใจเก็บไว้ใช้ต่อและระบุเหตุผลใน commit

**Acceptance:** `cargo build --release` ไม่มี warning ทั้ง workspace

## ตรวจครั้งสุดท้าย

รันแล้วรายงานยอดรวมของแต่ละชุด:

```
tools\test\e2e-mouse.ps1
tools\test\e2e-editor.ps1
tools\test\e2e-ux-menu.ps1
tools\test\e2e-ux-extra.ps1
tools\test\e2e-fit.ps1
tools\test\e2e-gallery.ps1
tools\test\e2e-view-lock.ps1
tools\test\e2e-compare.ps1
tools\test\e2e-quickedit.ps1  -Dir <release folder>
tools\test\e2e-hdr.ps1
tools\test\e2e-session21.ps1  -Dir <release folder>
```

(ดูหัวไฟล์ของแต่ละสคริปต์สำหรับพารามิเตอร์ `-Exe` / `-Dir`: e2e-mouse ต้องการ nuviewer.exe,
gallery/quickedit ต้องการ nuviewer.exe + nugallery.exe ในโฟลเดอร์เดียวกัน)

**เสร็จเมื่อ:** ทุกชุดผ่าน (หรือ fail เฉพาะเรื่องที่อธิบายได้ว่าเป็นข้อจำกัดสภาพแวดล้อมตามหัวข้อ
"ยังไม่ได้ทดสอบ" ใน QA report), build ไม่มี warning, และเมนูคลิกขวาไม่เกิน 24 บรรทัด
