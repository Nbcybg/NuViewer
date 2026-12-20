# Prompt สำหรับ agent: แก้งานตาม QA 2026-12-18 (รันพร้อมกันได้)

ที่มา: [`docs/qa-report-2026-12-18.md`](qa-report-2026-12-18.md) (เลขข้อ #1–#20 ด้านล่างอ้างตามรายงานนั้น)

## วิธีใช้

1. **ก่อนปล่อย agent (ผู้ใช้ทำ หรือสั่ง lead ทำ):** โฟลเดอร์นี้ยังไม่ใช่ git repo ควรทำ baseline ก่อน
   เพื่อให้ตรวจและย้อนงานของแต่ละ agent ได้: `git init` → `git add -A` → `git commit -m "baseline before QA fixes 2026-12-18"`
   (`.gitignore` มี `target/` อยู่แล้วหรือไม่ ให้เช็คก่อน add)
2. ปล่อย **A, B, C, D, E** พร้อมกันได้ (ไฟล์ไม่ทับกัน ดูตารางความเป็นเจ้าของ)
3. **F** (แยกไฟล์ NuImporter) รันพร้อมกันได้เช่นกัน แต่กิน RAM ตอน build มาก ถ้าเครื่องไม่ไหวให้รันหลังสุด
4. **Z (integrator)** รันหลังทุกตัวเสร็จ: รวมข้อความแปล, build ทั้ง workspace, รัน e2e ทั้งชุด, อัปเดตรายงาน

ให้ copy "กติการ่วม" + prompt ของ agent นั้น ไปวางเป็นข้อความเดียว

## ตารางความเป็นเจ้าของไฟล์ (ห้ามแก้ไฟล์ของคนอื่น)

| Agent | งาน | แก้ได้เฉพาะ |
|---|---|---|
| A | NuEditor | `nueditor/src/**`, `crates/nv-editor/src/**`, `tools/test/e2e-editor*.ps1` |
| B | NuViewer | `nuviewer/src/**` **ยกเว้น** `nuviewer/src/tasks/**`; `tools/test/e2e-fit.ps1`, `e2e-mouse.ps1`, `e2e-ux-menu.ps1` (เพิ่ม check ได้) |
| C | NuGallery | `nugallery/src/**`, `tools/test/e2e-gallery*.ps1` (ยกเว้นบรรทัดรอเวลา batch convert ที่เป็นของ D) |
| D | Core / NuTasks / เทสต์เปราะ | `crates/nv-core/src/**`, `nuviewer/src/tasks/**`, `crates/nv-codecs/examples/**`, บรรทัด wait ของ batch convert ใน `tools/test/e2e-gallery.ps1` |
| E | แพ็กเกจ / NuNote / เว็บ / เมนู scale | `tools/package.ps1`, `nunote/src/**`, `website/**`, `crates/nv-win/src/menu.rs`, `tools/test/e2e-ux-extra.ps1`, `MAP.md` (ใหม่) |
| F | แยกไฟล์ NuImporter | `nuimporter/src/**` |
| Z | รวมงาน | `crates/nv-text/lang/*.txt`, `docs/qa-report-2026-12-18.md`, `CHANGELOG.md`, `docs/lang-staging/**` |

ไฟล์ที่**ไม่มีใคร**แก้ในรอบนี้: `crates/nv-core/src/about.rs`, `crates/nv-render/**`, `crates/nv-codecs/src/**`, `crates/nv-win/src/*` อื่นนอกจาก `menu.rs`, `Cargo.toml` ทุกตัว
ถ้าจำเป็นต้องแตะไฟล์นอกเขต **หยุด แล้วเขียนเหตุผลลง log ของตัวเอง** ให้ Z ตัดสิน ห้ามแก้เอง

---

## กติการ่วม (ใส่ไว้หัว prompt ทุกตัว)

```
คุณทำงานใน P:\Project_Code\NuViewer-main (Rust workspace, Windows, Win32 + Direct3D 11)
มี agent อื่นทำงานในโฟลเดอร์เดียวกันพร้อมกัน อ่าน docs\fix-prompts-2026-12-18.md ส่วน "ตารางความเป็นเจ้าของไฟล์"
และแก้เฉพาะไฟล์ในเขตของคุณเท่านั้น อ่าน docs\qa-report-2026-12-18.md ข้อที่เกี่ยวกับงานคุณก่อนเริ่ม

Build
- เครื่องนี้ RAM น้อยและดิสก์ P: เหลือไม่ถึง 5 GB: build เฉพาะ package ของคุณ
  $env:CARGO_PROFILE_DEV_DEBUG='0'; cargo build -j 2 -p <package>
  ห้าม build --release, ห้ามตั้ง CARGO_TARGET_DIR ใหม่, ห้าม cargo clean
- target\ ใช้ร่วมกัน: ถ้า cargo รอ lock ให้รอ ถ้า link ล้มด้วย "Access is denied" แปลว่ามีคนรัน exe อยู่ รอแล้วลองใหม่
- ห้าม Stop-Process / kill โปรเซสที่คุณไม่ได้เปิดเอง (ปิดได้เฉพาะ PID ที่ตัวเองเปิด)

ทดสอบ
- ก่อนรัน e2e ให้ copy exe ที่ต้องใช้จาก target\debug ไปโฟลเดอร์ของตัวเอง
  $env:TEMP\nv-agent-<ตัวอักษรของคุณ>\bin แล้วชี้ -Exe / -Dir ไปที่นั่น (กัน exe ถูกล็อกตอนคนอื่น build)
- ทุกเทสต์ต้องใช้ setting ชั่วคราว (NUVIEWER_SETTINGS, NUGALLERY_STATE, LOCALAPPDATA ชี้ไป temp) ห้ามแตะ setting จริงหรือไฟล์ผู้ใช้
- ห้ามส่งเมาส์/คีย์บอร์ดจริง ใช้ PostMessage / PrintWindow แบบสคริปต์ใน tools\test เท่านั้น
  (e2e-ux-extra ให้รันด้วย -Only 1,2,3,4,5 เพื่อข้ามส่วนที่ 6 ซึ่งใช้เมาส์จริง; ห้ามใช้ -RealInput)
- unit test: cargo test -j 2 -p <package>

โค้ด
- เขียนให้เข้ากับสไตล์รอบข้าง (comment ภาษาอังกฤษแบบที่มีอยู่) ห้าม #[allow(dead_code)] ปิดเสียง
- ข้อความใหม่ที่ผู้ใช้เห็นต้องผ่าน nv_text::t / tr / tf เหมือนรอบข้าง แต่ **ห้ามแก้ crates\nv-text\lang\*.txt**
  ให้เขียนข้อความใหม่ลง docs\lang-staging\<ตัวอักษรของคุณ>.txt บรรทัดละคู่:
    EN: <ข้อความอังกฤษ/คีย์ตรงตามที่ใช้ในโค้ด>
    TH: <คำแปลไทย>
  agent Z จะรวมเข้าไฟล์ภาษาเอง
- ทุกข้อที่แก้ต้องมี test ใหม่ (unit หรือ e2e) หรือ repro ที่รันซ้ำได้ ห้ามปิดข้อด้วย "น่าจะแก้แล้ว"
- build ของ package คุณต้องไม่มี warning

รายงาน (บังคับ)
เขียน docs\fix-log-2026-12-18\<ตัวอักษรของคุณ>.md:
- ต่อข้อ: สถานะ (แก้แล้ว / แก้บางส่วน / ไม่แก้ + เหตุผล), file:line ที่แก้, test ที่เพิ่ม, ผลรัน (ตัวเลขผ่าน/ตก), screenshot ถ้าเป็น UI
- รายชื่อไฟล์ทั้งหมดที่แก้
- สิ่งที่อยากให้ Z ทำต่อ หรือไฟล์นอกเขตที่จำเป็นต้องแตะ
ห้าม commit / ห้ามสร้าง branch (Z หรือผู้ใช้จะ commit ทีหลัง)
```

---

## Agent A: NuEditor

```
งานของคุณ: แก้ NuEditor ตามรายงาน QA ข้อ #1, #5, #9, #18, #19 (package: nueditor, nv-editor)

#1 [สำคัญ] histogram ว่างตอนเปิดไฟล์
- อาการ: เปิดภาพใดก็ได้ กล่องกราฟแท็บ Histogram ว่าง (นับพิกเซลสว่าง = 0 แม้รอ 5 วิ) แต่ caption "clipped ..." มีค่า
  กด Y ไป Parade/Vector แล้ววนกลับมา Histogram จึงขึ้น
- สาเหตุที่ยืนยันแล้ว: เฟรมแรกเรนเดอร์ก่อน GPU พร้อม (nueditor\src\app.rs ~622-627) → finish_render → update_scope
  (nueditor\src\app\view.rs ~360-395) ได้ clipped แต่ renderer ยัง None จึงไม่ upload ID_SCOPE
  ต่อมา upload_all (nueditor\src\app.rs ~671-685) upload แค่ ID_ORIG / ID_EDIT ไม่สร้างกราฟใหม่
- แก้: ให้กราฟถูกสร้าง/upload ทันทีที่ renderer พร้อม (เช่น ใน upload_all เรียก update_scope จาก shown ก่อน take()
  หรือเก็บ scope bitmap ที่คำนวณไว้แล้ว upload ตอน GPU มา) ทุกโหมด scope ต้องขึ้นตั้งแต่เฟรมแรกที่ GPU วาด
- Acceptance: e2e ใหม่ (เพิ่มใน tools\test\e2e-editor.ps1 หรือไฟล์ e2e-editor-*.ps1 ใหม่): เปิดภาพไล่สีดำ→ขาว 1600x1000,
  รอ ≤3 วิ, กล่องกราฟใน panel มีพิกเซลสว่าง (R+G+B>150) มากกว่า 500 จุด โดยไม่กดคีย์ใด ๆ

#5 TGA เกิน 65535 px ได้ไฟล์เสีย
- crates\nv-editor\src\convert.rs ~148-153 cast p.w/p.h เป็น u16 โดยไม่ตรวจ (JPEG มีตรวจที่ ~73)
- แก้: ตรวจก่อนเขียน คืน Err ข้อความแนวเดียวกับ JPEG; unit test ที่ภาพกว้าง 65536 (ใช้ภาพสูง 1 px ประหยัดหน่วยความจำ) ต้องได้ Err

#9 บรรทัดคำแนะนำคีย์ใต้ปุ่ม Reset all / Save… ถูกตัดครึ่งที่หน้าต่าง 1280x800
- หาโค้ดวาดบรรทัด "Tab panel · C original · S split · Y scope · X false colour" ใน nueditor
- แก้: จัด layout ให้อยู่ใน client ทั้งบรรทัด (ย้ายขึ้น / ตัดด้วย … / ขึ้นบรรทัดใหม่) ที่ 1280x800 และ scale 1.0, 1.5
- Acceptance: screenshot ที่ 1280x800 เห็นทั้งบรรทัด แนบ path ใน log

#18 Gamma พิมพ์ 0 หรือติดลบได้ → ภาพดำ
- crates\nv-editor\src\recipe.rs set_index (~321) ยอม ±TYPED_LIMIT; engine.rs ~252-253 ทำ powf(1/gamma)
- แก้: clamp gamma ขั้นต่ำ (เช่น 0.01) ที่จุดเดียวที่เหมาะ + unit test ว่า gamma 0 / -1 ไม่ได้ภาพดำและไม่มี NaN/inf

#19 Save preset: เลือกโฟลเดอร์ใน dialog ได้ แต่บันทึกลงโฟลเดอร์ presets เสมอ (nueditor\src\app\panel.rs ~694-711)
- แก้: ใช้ preset::save_at(&path) ตามที่ผู้ใช้เลือก (preset ที่อยู่นอกโฟลเดอร์ presets ต้องยังโหลดได้ หรือถ้าตัดสินใจให้อยู่ใน presets เท่านั้น
  ให้ dialog เปิดที่ presets และไม่ให้เปลี่ยนโฟลเดอร์ + บอกผู้ใช้) เลือกทางที่ไม่ทำให้ preset เดิมหาย บันทึกเหตุผลใน log
- ถ้ามีไฟล์ชื่อซ้ำต้องถามก่อนเขียนทับ

เสร็จเมื่อ: cargo test -j 2 -p nv-editor ผ่าน, e2e-editor.ps1 ผ่านทั้งหมด (42 เดิม + ที่เพิ่ม), build nueditor ไม่มี warning, มี log
```

---

## Agent B: NuViewer

```
งานของคุณ: แก้ NuViewer ตามรายงาน QA ข้อ #2, #6 (ส่วนข้อความในแอป), #7 (ฝั่ง viewer), #8 (ฝั่ง viewer) (package: nuviewer)
ห้ามแตะ nuviewer\src\tasks\** (เป็นของ agent D)

#2 [สำคัญ] เปิดไฟล์ที่ไม่มีอยู่ → หน้าจอดำเปล่า
- ทำซ้ำ: nuviewer.exe "<โฟลเดอร์ที่มีภาพ 8 ไฟล์>\nope.jpg" --windowed → หน้าต่างดำ title "NuViewer — no images"
  (literal ภาษาอังกฤษใน nuviewer\src\main.rs ~630, ~803 และ gallery.rs ~80, ops.rs ~249)
- ต้องได้:
  a) ถ้าไฟล์ไม่มีแต่โฟลเดอร์มีอยู่: แสดงการ์ด error แบบเดียวกับไฟล์เสีย (ดู loading.rs ~240-260) ว่า "ไม่พบไฟล์ <ชื่อ>"
     แล้วให้ ←/→ ไปภาพอื่นในโฟลเดอร์ได้ (หรือเปิดภาพแรกของโฟลเดอร์พร้อม toast บอก เลือกแบบที่ไม่ทำให้ผู้ใช้งง บันทึกเหตุผล)
  b) ถ้าไม่มีภาพเลย: empty state กลางจอ: "ลากภาพมาวาง หรือกด Ctrl+O", ปุ่ม/คีย์เปิด NuGallery และไม่ใช่จอดำเปล่า
  c) title "no images" ผ่าน nv_text
  ระวังพฤติกรรมเดิมที่ e2e ล็อกไว้: "nuviewer.exe with no picture opens NuGallery" และ "a missing last folder falls back to Pictures"
  (tools\test\e2e-gallery.ps1 ช่วงท้าย) ต้องยังผ่าน
- Acceptance: e2e ใหม่ (เช่น tools\test\e2e-missing-file.ps1) ครอบ a) และ b) ด้วย PrintWindow + title, และ e2e-gallery.ps1 ส่วนท้ายยังผ่าน

#6 การ์ด error บอกให้ดู docs/error-codes.md (nuviewer\src\loading.rs ~254) แต่ผู้ใช้ไม่มีไฟล์นั้น
- agent E จะใส่ error-codes.md ลงแพ็กเกจ คุณแก้ข้อความให้ชี้สิ่งที่ผู้ใช้เปิดได้จริง
  (เช่น "รายละเอียดรหัส: docs\error-codes.md ในโฟลเดอร์โปรแกรม" หรือให้คีย์/คลิกเปิดไฟล์นั้นจากโฟลเดอร์ exe ถ้ามี)
  ถ้าเพิ่มการเปิดไฟล์ ให้ fallback เป็นข้อความเฉย ๆ เมื่อไม่พบไฟล์

#7 หน้า Help (F1) ของ viewer อ่านยาก (nuviewer\src\hud.rs)
- ปัจจุบัน: พื้นโปร่งแสงจนภาพข้างหลังทับตัวหนังสือ, คีย์เป็นย่อหน้ายาวสองคอลัมน์, ครึ่งล่างเป็นเครดิต/ลิงก์ Discord ยาว
- ต้องได้: พื้นทึบ (หรือ dim หนักพอให้ contrast ≥ 4.5:1), คีย์จัดเป็นแถว "คีย์ | ทำอะไร" แบ่งหมวด, ช่องค้นหาเดิมยังใช้ได้,
  เครดิตย่อเหลือบรรทัดเดียวหรือย้ายไปท้ายสุด/หน้า About (ห้ามลบเครดิตหรือลิงก์ทิ้ง: ใบอนุญาต open-source ต้องยังเห็นได้)
  ห้ามแก้ crates\nv-core\src\about.rs (ใช้ข้อมูลเดิม เปลี่ยนแค่การจัดวาง)
- ระหว่างเปิด help ต้องกลืนทุกคีย์ยกเว้นของ help เอง (Esc/F1 ปิด, ลูกศร/Page/Home/End เลื่อน, Backspace, ตัวอักษรค้นหา)
  ตอนนี้ help_key (~166-191) ปล่อย Delete (0x2E) ← → ฯลฯ ไปถึงภาพข้างหลัง
- Acceptance: e2e: เปิด help แล้ว PostMessage Delete → ไฟล์ยังอยู่และไม่มีกล่องยืนยันขึ้น; screenshot ที่ 1280x800 ภาษาอังกฤษและไทย

#8 ฝั่ง viewer: ถ้าไม่มี nueditor.exe ข้าง ๆ, editor_ui.rs (~86-90) เปิด editor mock-up ที่ใช้ไม่ได้
- แก้: แสดง toast/การ์ดว่า "ไม่พบ NuEditor (nueditor.exe) ข้างโปรแกรมนี้" แทนการเปิด mock-up
  ถ้า mock-up ไม่มีทางเข้าอื่นแล้ว ให้ลบ editor_ui ส่วน mock-up ออก (ตรวจทุกที่ที่อ้าง self.editor ก่อน) หรือบันทึกเหตุผลที่เก็บไว้

เสร็จเมื่อ: cargo test -j 2 -p nuviewer ผ่าน, e2e-fit / e2e-mouse / e2e-ux-menu / e2e-view-lock / e2e-compare ผ่าน (เทียบรอบ QA: 7/50/27/9/11),
e2e ใหม่ของคุณผ่าน, build nuviewer ไม่มี warning, มี log + screenshot
```

---

## Agent C: NuGallery

```
งานของคุณ: แก้ NuGallery ตามรายงาน QA ข้อ #3, #7 (ฝั่ง gallery), #8 (ฝั่ง gallery), #10, #11, #16 (package: nugallery)

#3 [สำคัญ] เลือกหลาย archive แล้วสั่งแตก แตกแค่ไฟล์แรก
- nugallery\src\tools.rs ~272-281: doc comment บอก every selected archive แต่ใช้ archives.first()
- แก้: แตกทุกไฟล์ทีละไฟล์ (คิว) รวมกรณีถามรหัสผ่านทีละไฟล์ / ยกเลิกไฟล์หนึ่งแล้วไปต่อ และสรุปผลรวมใน toast
- Acceptance: e2e (tools\test\e2e-gallery-archives.ps1 หรือไฟล์ใหม่): zip 3 ไฟล์ เลือกทั้งหมด สั่ง extract → ได้ 3 โฟลเดอร์ครบ

#7 หน้า Help (F1) ของ gallery (nugallery\src\draw.rs ~540-600 และส่วนที่เกี่ยวใน app.rs)
- ปัญหาเดียวกับ viewer: พื้นโปร่งจนไทล์ทะลุ, คีย์เป็นย่อหน้ายาว, เครดิตกินครึ่งจอ
- ต้องได้: พื้นทึบ, ตาราง "คีย์ | ทำอะไร" แบ่งหมวด (เมาส์ / เลือก / ไฟล์ / มุมมอง / culling / อื่น ๆ), เครดิตย่อหรือย้ายไปท้าย
  ห้ามแก้ crates\nv-core\src\about.rs; เครดิตและลิงก์ต้องยังเข้าถึงได้
  agent B ทำของ viewer พร้อมกัน ให้หน้าตาไปทางเดียวกัน (พื้นทึบ + ตาราง) แต่ไม่ต้องแชร์โค้ด
- ระหว่างเปิด help ต้องไม่มีคีย์ไหนไปสั่งงานไฟล์ (Delete, F2, Ctrl+X/V ฯลฯ)
- Acceptance: e2e: เปิด help → PostMessage Delete และ F2 → ไม่มีอะไรเกิดกับไฟล์; screenshot 1280x800 อังกฤษ/ไทย

#8 เมนูยังเขียน "Import photos… (NuImporter, mock-up)" (nugallery\src\menus.rs ~784, ~853)
- แก้ป้ายเป็น "Import photos… (NuImporter)" ทั้งสองจุด (Z จะอัปเดตไฟล์ภาษา: ใส่คู่ EN/TH ใหม่ใน staging)

#10 สกิน Azure (สว่าง): ปุ่ม toolbar ยังเป็นสีเข้ม, toast แนะนำครั้งแรกเป็นตัวเทาบนพื้นเทาทับไทล์
- หลักฐาน: e2e-ux-menu ส่วน [5] (screenshot 05-gallery-azure.png)
- แก้: ปุ่ม toolbar ใช้สีจาก palette ของสกิน, toast มี contrast ≥ 4.5:1 ทุกสกิน และไม่ทับไทล์แถวแรกจนอ่านไม่ออก
- Acceptance: screenshot toolbar + toast ของ nu-dark, nu-light, azure, marigold; วัด contrast ตัวอักษร/พื้นใน log

#11 ไฟล์เสีย/ไฟล์ว่างแสดงเป็นการ์ด "JPG"/"PNG" เหมือนไฟล์ปกติ
- แก้: เมื่อทำ thumbnail ไม่ได้เพราะ decode error ให้มีเครื่องหมายเตือน (เช่น ⚠ มุมไทล์) และ tooltip/รายละเอียดบอกรหัส error
  ห้าม decode ซ้ำทุกครั้งที่วาด (จำผลไว้กับ cache เดิม)
- Acceptance: e2e: โฟลเดอร์มี broken.jpg (9 ไบต์) + zero.png (0 ไบต์) + ภาพดี → ไทล์ไฟล์เสียมีเครื่องหมายต่างจากไทล์ภาพดี

#16 Key override ที่ชนกับ default ของคำสั่งอื่นถูกทิ้งเงียบ ๆ (nugallery\src\keys.rs ~144-160)
- แก้: override ของผู้ใช้ชนะ default (default ที่ถูกแย่งคีย์ต้องหลุดออก) หรือรายงาน conflict ให้ผู้ใช้เห็น
- Acceptance: unit test ใน keys.rs

เสร็จเมื่อ: cargo test -j 2 -p nugallery ผ่าน (เดิม 136), e2e-gallery.ps1 ผ่าน (ข้อ batch convert ที่ตกเพราะรอเวลาเป็นของ D ไม่ต้องแก้),
e2e ใหม่ผ่าน, build ไม่มี warning, มี log + screenshot
```

---

## Agent D: Core / NuTasks / เทสต์เปราะ

```
งานของคุณ: แก้ nv-core, NuTasks และชุดทดสอบที่เปราะ ตามรายงาน QA ข้อ #4, #14, #15, #17 (package: nv-core, nuviewer เฉพาะ src\tasks\**)
NuTasks คือ nuviewer.exe --tasks (nuviewer\src\tasks\mod.rs ~922)

#4 [สำคัญ] คิวงานอาจหายถ้าอ่านไฟล์คิวไม่ได้ชั่วคราว
- crates\nv-core\src\jobs.rs ~812-813: load() ทุก error → Queue ว่าง; nuviewer\src\tasks\mod.rs ~840 load แล้ว store ทับ
- แก้: NotFound = ว่างจริง; error อื่น (sharing violation ฯลฯ) retry แบบมีขีดจำกัด (แนวเดียวกับ store ที่ retry rename อยู่แล้ว)
  ถ้ายังอ่านไม่ได้: ห้าม store ทับไฟล์เดิม แจ้งผู้ใช้ และไม่เริ่มงาน (หรือทำงานจาก inbox โดยไม่เขียนทับ queue เก่า เลือกทางที่ข้อมูลไม่หาย)
  ไฟล์ที่ parse ไม่ได้ ให้ย้ายเป็น queue.bad-<เวลา> ก่อนเริ่มคิวใหม่ ไม่ใช่ลบ
- Acceptance: unit test: เปิดไฟล์คิวค้างแบบ share-deny แล้ว load → ไม่ได้คิวว่างเงียบ ๆ และไฟล์เดิมไม่ถูกเขียนทับ; คิวเสียถูกเก็บสำรอง

#17 7-Zip exit 2 + มีไฟล์บางส่วน ถือว่าสำเร็จ (crates\nv-core\src\archive_tools.rs ~326-327)
- ตั้งใจให้ archive เสียยังแตกได้บางส่วน แต่รหัสผ่านผิด/แตกไม่ครบต้องไม่เงียบ
- แก้: คืนผลแบบ "แตกได้บางส่วน" พร้อมเหตุผลจาก stderr ของ 7-Zip ให้ผู้เรียกแสดง (อย่าเปลี่ยน signature ที่ nugallery ใช้จนพัง:
  ถ้าต้องเปลี่ยน ให้เพิ่ม variant/field แบบ backward compatible และเขียนใน log ให้ agent C/Z รู้)
- Acceptance: unit test ด้วย 7-Zip ปลอม (สคริปต์ที่ exit 2 และ exit 1) ถ้ามี infrastructure fake tool อยู่แล้วให้ใช้ของเดิม

#14 unit test encode_still_real_ffmpeg ตกกับ ffmpeg 9.0.2 (crates\nv-core\src\ffmpeg.rs ~685-735)
- ตรวจแล้ว: ไฟล์ AVIF มี alpha track ครบ (stream 1 gray = 255/128/0) แต่การ decode ด้วย ffmpeg -i ... -pix_fmt rgba
  ในเวอร์ชันนี้ไม่รวม alpha track → เทสต์อ่านได้ 255 ทั้งหมด
- แก้ที่เทสต์ ไม่ใช่ที่ encoder: สำหรับ AVIF ให้อ่าน alpha จาก stream ที่เป็น gray แยก (หรือ -filter_complex alphamerge) แล้วตรวจค่าเดิม
  คงเจตนาเดิม: ถ้า alpha หายจริงต้องยังตก
- Acceptance: cargo test -j 2 -p nv-core ผ่านทั้งหมด (เดิม 264 + 1 ที่ตก)

#15 ความเรียบร้อยของเทสต์และ warning
- warning unused mut ใน test ของ nv-core (ดูจาก cargo test -p nv-core), unused variable `t` ใน crates\nv-codecs\examples\modelbench.rs
- tools\test\e2e-gallery.ps1 ~137-140: หลัง Press OK ของ batch convert รอ Start-Sleep 1800 ตายตัว → debug build ไม่ทัน
  เปลี่ยนเป็น Wait-Until (มีใน lib.ps1) รอไฟล์ *_web.jpg ≥ 2 ไม่เกิน ~15 วิ (แก้เฉพาะบรรทัดนี้และจุดรอแบบเดียวกันใน section skip ถ้ามี)
- Acceptance: cargo test -p nv-core / -p nv-codecs --examples ไม่มี warning; e2e-gallery.ps1 บน debug build ข้อ "batch convert wrote the JPEGs" ผ่าน

เสร็จเมื่อ: cargo test -j 2 -p nv-core ผ่านหมด, cargo test -j 2 -p nuviewer ผ่าน, build ไม่มี warning, มี log
```

---

## Agent E: แพ็กเกจ / NuNote / เว็บ / เมนู scale / MAP.md

```
งานของคุณ: ข้อ #6 (แพ็กเกจ), #12, #13, #20 และเอกสาร MAP.md
แก้ได้เฉพาะ tools\package.ps1, nunote\src\**, website\**, crates\nv-win\src\menu.rs, tools\test\e2e-ux-extra.ps1, MAP.md (ใหม่)

#6 ใส่ docs\error-codes.md ลงชุดติดตั้ง/portable
- tools\package.ps1 ~94-105 คัดลอก TRUST / plugins / addons / formats.csv แต่ไม่มี error-codes.md
- แก้: คัดลอกไปที่ docs\error-codes.md ในแพ็กเกจ (agent B แก้ข้อความในแอปให้ชี้ที่นี่) และตรวจว่า setup/installer ใช้ stage เดียวกัน
  (อ่าน setup\ เพื่อยืนยันเท่านั้น ห้ามแก้ setup\ ถ้าจำเป็นให้เขียนใน log)
- Acceptance: รัน package.ps1 แบบที่ไม่ต้อง build release ได้หรือไม่ ถ้าไม่ได้ ให้ยืนยันด้วยการอ่านสคริปต์ + dry-run ส่วนคัดลอก (บันทึกวิธีใน log)
  ห้าม build --release (ดิสก์ไม่พอ)

#12 NuNote ใช้แถบเมนูสีอ่อนของระบบบนตัวแก้ไขสีเข้ม (screenshot n01-open.png)
- ดูว่าโปรแกรมอื่นวาดเมนูบาร์ตามสกินอย่างไร (nv-win menubar / menu.rs) แล้วทำให้ NuNote เข้าชุด หรือถ้าทำไม่ได้โดยไม่แตะ nv-win ไฟล์อื่น
  ให้ใช้ dark mode ของ Windows สำหรับ menu bar (เช่น SetPreferredAppMode / DwmSetWindowAttribute ตามที่โปรเจกต์ใช้อยู่แล้วที่อื่น)
- Acceptance: screenshot NuNote สกินมืดและสว่าง

#13 e2e-ux-extra ส่วน [3]: submenu ไม่เปิดที่ NV_MENU_SCALE=1.5 และ 2.0 (ทำซ้ำได้บน debug build จอ 2560x1440; รายงาน 16 ธ.ค. ผ่าน)
- สมมติฐาน (ยังไม่ยืนยัน): เมนูสูง 1156 / 1390 px ถูกเลื่อนขึ้นให้พอจอ จนตำแหน่งเมาส์จริงทับเมนู → hover เปลี่ยนแถวที่เลือก
  ลูกศรลง 8 ครั้งจึงไม่ตกที่ Zoom
- งาน: พิสูจน์สาเหตุ (เช่น อ่านแถวที่ถูกเลือกก่อนกด Right / ย้ายจุดคลิกขวาให้เมนูไม่ทับเมาส์ / ตรวจ GetCursorPos)
  ถ้าเป็นที่เทสต์: แก้เทสต์ให้เลือก Zoom ด้วยตัวอักษร (Menu-Char 'z' แบบส่วน [2]) แทนนับลูกศร
  ถ้าเป็นบั๊กจริงใน crates\nv-win\src\menu.rs: แก้และอธิบาย
- รันด้วย -Only 3 เท่านั้น (ห้ามรันส่วน 6 ซึ่งใช้เมาส์จริง)

#20 เว็บไซต์ยังแสดง 0.9.0-alpha1 (website\index.html ~564) ขณะที่ Cargo.toml / CHANGELOG = 0.10.0-alpha1
- แก้ให้ตรง และถ้ามีสคริปต์ build เว็บ (website\build-formats.ps1) ให้ดูว่าดึงเวอร์ชันจากแหล่งเดียวได้หรือไม่ (เสนอใน log ไม่ต้องทำถ้าใหญ่)

MAP.md (ใหม่ที่ราก repo)
- หนึ่งหน้า: แต่ละโปรแกรม/crate ทำอะไร, เรื่องหลัก (settings, jobs/NuTasks, convert, decoders, render, i18n, help/about, เมนู, e2e)
  อยู่ไฟล์ไหน, เอกสารไหนอ่านก่อน (ไม่ใช่สรุป HANDOFF ทั้งเล่ม) ตรวจ path ทุกตัวว่ามีจริง

เสร็จเมื่อ: build nunote ไม่มี warning, e2e-ux-extra -Only 1,2,3,4,5 ผ่าน, มี log + screenshot
```

---

## Agent F: แยกไฟล์ NuImporter (refactor ล้วน)

```
งานของคุณ: แยก nuimporter\src\app.rs (10,760 บรรทัด, ~256 ฟังก์ชัน) เป็นโมดูลย่อย พฤติกรรมต้องเหมือนเดิมทุกอย่าง
แก้ได้เฉพาะ nuimporter\src\**

แนวทาง
- อ่าน docs\importer.md ก่อน แล้วแบ่งตามหน้าที่ เช่น app\screen.rs, app\clipboard.rs, app\files.rs, app\transfer.rs (SD / External),
  app\camera.rs (tether, live view, gphoto2/EDSDK UI), app\draw.rs, app\input.rs, app\help.rs ตามที่โค้ดจริงแบ่งได้
  ใช้รูปแบบเดียวกับ nueditor\src\app\ (impl App กระจายหลายไฟล์ด้วย pub(super))
- ย้ายโค้ดเท่านั้น: ห้ามเปลี่ยน logic, ห้ามเปลี่ยนชื่อสาธารณะ, ห้ามเปลี่ยนข้อความที่ผู้ใช้เห็น, ห้ามแก้ไฟล์ภาษา
- เป้า: ไม่มีไฟล์ใดเกิน ~1,500 บรรทัด (ถ้าส่วนไหนแยกไม่ได้โดยไม่เปลี่ยน logic ให้บันทึกเหตุผล)
- ทำทีละโมดูล build ทุกครั้ง: $env:CARGO_PROFILE_DEV_DEBUG='0'; cargo build -j 2 -p nuimporter

ตรวจว่าเหมือนเดิม
- cargo test -j 2 -p nuimporter ผ่านเท่าเดิม (บันทึกตัวเลขก่อนเริ่ม)
- จำนวน `fn` รวมก่อน/หลังเท่ากัน (ยกเว้น helper ที่จำเป็นต้องเพิ่ม ให้ระบุ)
- เปิด nuimporter.exe จาก bin ของตัวเอง (copy ตามกติการ่วม) ด้วย LOCALAPPDATA ชั่วคราว แล้ว screenshot ทุกแท็บ
  (Screen / Clipboard / Files / SD-External / Camera: สลับแท็บด้วย PostMessage Ctrl+1..5) เทียบกับ screenshot ก่อนเริ่มต้องเหมือนเดิม
- ถ้ามี e2e ของ importer ใน tools\test ให้รันก่อน/หลังด้วย

เสร็จเมื่อ: build ไม่มี warning, test เท่าเดิม, screenshot ก่อน/หลังเหมือนกัน, log มีตารางไฟล์ใหม่ + จำนวนบรรทัด
```

---

## Agent Z: Integrator (รันหลังทุกตัวเสร็จ)

```
งานของคุณ: รวมงานของ agent A–F ตรวจทั้งระบบ และอัปเดตเอกสาร ห้ามแก้โค้ดแอปเองนอกจากรวมข้อความแปล
ถ้าเจอปัญหาในโค้ดของ agent ใด ให้เขียนรายการลง docs\fix-log-2026-12-18\Z.md เพื่อส่งกลับ agent นั้น

1. อ่าน docs\fix-log-2026-12-18\*.md ทุกไฟล์ ตรวจว่าไม่มีใครแก้ไฟล์นอกเขต (เทียบตารางในเอกสารนี้ ถ้ามี git ให้ใช้ git status / git diff --stat)
2. รวม docs\lang-staging\*.txt เข้า crates\nv-text\lang\en.txt และ th.txt (รูปแบบเดียวกับบรรทัดรอบข้าง, phrase key ห้ามมี '=' ใช้ dotted key ตาม convention ใน HANDOFF Session 39)
   ภาษาอื่นปล่อย fallback เป็นอังกฤษได้ แล้วรัน: python tools\lang-audit.py --check (ถ้าไม่มี python ให้บอกในรายงาน)
3. build ทั้งแอป: $env:CARGO_PROFILE_DEV_DEBUG='0'; cargo build -j 3 -p nuviewer -p nugallery -p nueditor -p nunote -p nuimporter → ต้องไม่มี warning
4. unit test: cargo test -j 2 -p nv-core -p nv-editor -p nv-codecs -p nugallery -p nuviewer -p nuimporter
5. e2e จาก bin ของตัวเอง: e2e-fit, e2e-ux-menu, e2e-mouse, e2e-gallery, e2e-editor, e2e-settings-size, e2e-ux-extra -Only 1,2,3,4,5,
   e2e-view-lock, e2e-compare และ e2e ใหม่ทุกตัวที่ agent เพิ่ม เทียบกับรอบ QA (351 ผ่าน / 3 ตก / 2 ข้าม)
6. ต่อท้าย docs\qa-report-2026-12-18.md หัวข้อ "ตรวจซ้ำหลังแก้": ตาราง ก่อน/หลัง ต่อข้อ #1–#20 (แก้แล้ว / ค้าง + เหตุผล), ผลเทสต์รวม
7. เพิ่มรายการใน CHANGELOG.md ส่วน Unreleased (สิ่งที่ผู้ใช้เห็น)
8. ถ้ามี git: เสนอรายการ commit แยกตาม agent (ห้าม commit เองถ้าผู้ใช้ไม่ได้สั่ง)

เสร็จเมื่อ: build ไม่มี warning, เทสต์ทั้งหมดผ่านหรือ fail ที่อธิบายได้ว่าเป็นข้อจำกัดสภาพแวดล้อม, รายงานอัปเดตแล้ว
```
