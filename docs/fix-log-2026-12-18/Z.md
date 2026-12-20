# Agent Z - integrator (รวมงาน A-F, ตรวจทั้งระบบ, เอกสาร)

รอบ: QA 2026-12-18 · ซอร์ส 0.10.0-alpha1 · ไม่มี git ในโฟลเดอร์นี้ (ตรวจเขตด้วย timestamp + รายการไฟล์ที่แต่ละ agent ประกาศ)
Build ทั้งหมดใช้ `$env:CARGO_PROFILE_DEV_DEBUG='0'`, dev profile, `target\` เดิม, ไม่มี `--release`, ไม่มี `cargo clean`

## 1. ตรวจเขตความเป็นเจ้าของไฟล์

ไม่มี git จึงใช้ `Get-ChildItem` หาไฟล์ที่ถูกแก้หลัง 02:40 (ก่อน agent เริ่ม) แล้วเทียบกับตารางใน `docs\fix-prompts-2026-12-18.md`:

| Agent | ไฟล์ที่ถูกแก้ (ตาม timestamp) | เขตที่อนุญาต | ผล |
|---|---|---|---|
| A | `nueditor/src/app.rs`, `app/view.rs`, `app/panel.rs`, `crates/nv-editor/src/{convert,recipe,engine,preset}.rs`, `tools/test/e2e-editor.ps1`, `docs/lang-staging/A.txt` | `nueditor/src/**`, `crates/nv-editor/src/**`, `e2e-editor*.ps1` | อยู่ในเขต (staging เป็นช่องทางส่งงานที่กติการ่วมกำหนด) |
| B | `nuviewer/src/{main,hud,loading,editor_ui,actions,sidebar,strip,layers_ui,live2d,spine,gallery,ops}.rs`, `tools/test/e2e-missing-file.ps1`, `e2e-help.ps1`, `docs/lang-staging/B.txt` | `nuviewer/src/**` ยกเว้น `tasks/**`; e2e-fit/mouse/ux-menu | อยู่ในเขต (e2e ใหม่เป็น acceptance ที่ prompt ระบุ) |
| C | `nugallery/src/{app,cpu,draw,gfx,hints,keys,menus,ops,panels,tools}.rs`, `tools/test/e2e-gallery-archives.ps1`, `e2e-gallery-{help,skins,thumbs}.ps1`, `docs/lang-staging/C.txt` | `nugallery/src/**`, `e2e-gallery*.ps1` | อยู่ในเขต |
| D | `crates/nv-core/src/{jobs,archive_tools,ffmpeg}.rs`, `crates/nv-codecs/examples/modelbench.rs`, `nuviewer/src/tasks/mod.rs`, บรรทัดรอใน `tools/test/e2e-gallery.ps1`, `docs/lang-staging/D.txt` | nv-core, `nuviewer/src/tasks/**`, nv-codecs examples, บรรทัด wait | อยู่ในเขต |
| E | `tools/package.ps1`, `nunote/src/main.rs`, `website/{index,changelog}.html`, `tools/test/e2e-ux-extra.ps1`, `MAP.md` | ตรงตามตาราง (`menu.rs` ไม่ถูกแตะ) | อยู่ในเขต |
| F | `nuimporter/src/app.rs` + `nuimporter/src/app/*.rs` (18 ไฟล์) | `nuimporter/src/**` | อยู่ในเขต |

- **ไม่พบไฟล์นอกเขต**. `crates\nv-text\lang\*.txt` และ `CHANGELOG.md` ยังเป็น timestamp ของ baseline 12/17 (ไม่มีใครแตะ), `crates\nv-core\src\about.rs`, `crates\nv-render/**`, `crates\nv-codecs\src/**`, `crates\nv-win/**` ไม่ถูกแก้
- ข้อจำกัด: ไม่มี git จึงตรวจ diff ของเนื้อหา (เช่น "D แก้เฉพาะบรรทัดรอ") ไม่ได้ ตรวจได้แค่ชุดไฟล์จาก timestamp + รายการที่ agent ประกาศ

## 2. รวมข้อความแปล

- รวม `docs\lang-staging\{A,B,C,D}.txt` เข้า `crates\nv-text\lang\en.txt` (บรรทัด 1922-2126) และ `th.txt` (1860-2064)
  - 198 คู่ต่อไฟล์: A 2, B 157, C 35, D 4 - ไม่มีคีย์ซ้ำกับของเดิม ไม่มีคู่ไหนถูกเพิ่มซ้ำ
  - ภาษา de/es/fr/ja/pt-BR/zh-CN ไม่ถูกแตะ (fallback เป็นอังกฤษ): de/es/fr/ja ฯลฯ 1757/2064 (85.2%), th 2017/2064 (97.7%)
- **ข้าม 1 คู่**: `B.txt` บรรทัด 182 `turn the model 90° about that axis (Shift = back)` - phrase key ห้ามมี `=` (parser แยกที่ตัวแรก) จึงต้องเป็น dotted key + `t()` ที่ฝั่ง B ซึ่งอยู่นอกเขตผม → ส่งกลับในหัวข้อ 5
- เพิ่มเอง 1 คีย์: `Search:` = `ค้นหา:` (`en.txt:2126`, `th.txt:2064`) เพราะ `nuviewer/src/hud.rs:518` ใช้ `tr("Search:")` แต่ไม่มีในไฟล์ภาษา (B บันทึกไว้ใน log)
- `py tools\lang-audit.py --check` → **exit 0**: English keys 2064, hardcoded literals 0, phrases painted directly 0 (python มีในชื่อ `py`, ไม่มี `python`)

## 3. build ทั้งแอป

`$env:CARGO_PROFILE_DEV_DEBUG='0'; cargo build -j 3 -p nuviewer -p nugallery -p nueditor -p nunote -p nuimporter` → Finished, **0 warning** (log: `%TEMP%\nv-agent-z\build-all.log`, build รอบสุดท้ายหลังแก้ภาษา `build-all2.log`)

## 4. unit test

`cargo test -j 2 -p nv-core -p nv-editor -p nv-codecs -p nugallery -p nuviewer -p nuimporter`
→ **919 passed / 0 failed / 2 ignored** (nv-editor 2 ignored เดิม) + `nv-text` 15 + `nunote` 26 (รันเพิ่มเพื่อตรวจ merge ภาษาและงาน E) = **960 passed / 0 failed / 2 ignored**

| package | ผ่าน |
|---|---|
| nv-core (lib + 5 test targets) | 277 |
| nv-editor (lib + extreme) | 162 (2 ignored) |
| nv-codecs (lib + 2 targets) | 298 |
| nugallery | 140 |
| nuviewer (lib + formats) | 28 |
| nuimporter | 14 |
| nv-text | 15 |
| nunote | 26 |

## 5. e2e (จาก bin ของตัวเอง `%TEMP%\nv-agent-z\bin`, settings/LOCALAPPDATA เป็น temp)

| ชุด | ผ่าน | ตก | ข้าม | เทียบ QA |
|---|---|---|---|---|
| e2e-fit | 7 | 0 | 0 | 7/0/0 |
| e2e-ux-menu | 27 | 0 | 0 | 27/0/0 |
| e2e-mouse | 50 | 0 | 2 | 50/0/2 (ข้ามเดิม: real pointer, gallery-link) |
| e2e-gallery | 48 | 0 | 0 | 46/1 → แก้แล้ว |
| e2e-editor | 52 | 0 | 0 | 42/0 (+10 ใหม่) |
| e2e-settings-size | 138 | 0 | 0 | 138/0/0 |
| e2e-ux-extra -Only 1,2,3,4,5 | 19 | 0 | 0 | 21/2 (ส่วน 6 ใช้เมาส์จริง - ข้ามตามกติกา) |
| e2e-view-lock | 9 | 0 | 0 | 9/0/0 |
| e2e-compare | 11 | 0 | 0 | 11/0/0 |
| e2e-missing-file (ใหม่ B) | 12 | 0 | 0 | - |
| e2e-help (ใหม่ B) | 18 | 0 | 0 | - |
| e2e-gallery-help (ใหม่ C) | 12 | 0 | 0 | - |
| e2e-gallery-skins (ใหม่ C) | 16 | 0 | 0 | - |
| e2e-gallery-thumbs (ใหม่ C) | 5 | 0 | 0 | - |
| e2e-gallery-archives (C เพิ่ม [6][7]) | 19 | 0 | 0 | - |
| **รวม** | **443** | **0** | **2** | 351/3/2 |

หมายเหตุ: e2e-missing-file ต้องใช้โฟลเดอร์ที่มีแค่ `nuviewer.exe` (ไม่มี `nueditor.exe` ข้าง ๆ) ตามที่ส่วน [2] ออกแบบไว้ - ถ้าใส่ nueditor.exe ด้วย E จะเปิด editor จริงแล้วปิด viewer (พฤติกรรมที่ถูกต้อง) และเทสต์จะตก. รอบสุดท้ายรัน e2e-help ซ้ำบน exe ที่ build หลังแก้ภาษา → 18/18

## 6. ปัญหาที่ส่งกลับ / สิ่งที่ค้าง

1. **B - `nuviewer/src/hud.rs:77`**: `"turn the model 90° about that axis (Shift = back)"` มี `=` จึงเป็น phrase key ไม่ได้ (และทั้ง 3 บรรทัด X/Y/Z แบบเดียวกันใน `crates/nv-core/src/keys.rs:413-415` ก็มี `(Shift = other way)`). ตอนนี้แถวนี้แสดงอังกฤษในภาษาไทย. เสนอ: เปลี่ยนข้อความเป็น `Shift: back` หรือใช้ dotted key เช่น `viewer.model_axis` + `nv_text::t()` (ต้องแก้โค้ดฝั่ง B)
2. **#6 ตัวติดตั้งยังไม่มี `docs\error-codes.md`**: E แก้ portable package (`tools/package.ps1`) แล้ว แต่ payload ของ installer อยู่ใน `setup\build.rs` ซึ่งอยู่นอกเขตทุกคนในรอบนี้ (E เขียนไว้ใน log). ถ้าต้องการให้แอปที่ติดตั้งด้วย setup ชี้ไฟล์ได้ ต้องแก้ `setup\build.rs` (+ ตรวจ `setup/src/install.rs` ว่าสร้างโฟลเดอร์ `docs`) - ต้องให้ผู้ใช้ตัดสิน
3. **ไม่มี git**: เสนอ commit แยกตาม agent ไม่ได้ในตอนนี้ (ตารางข้างล่างเป็นข้อเสนอถ้าจะ `git init` ทีหลัง)

## 7. ไฟล์ที่แก้ทั้งหมด (เฉพาะของ Z)

- `crates\nv-text\lang\en.txt` (198 คู่ที่รวม + `Search:` บรรทัด 1922-2126)
- `crates\nv-text\lang\th.txt` (บรรทัด 1860-2064)
- `docs\qa-report-2026-12-18.md` (ต่อท้ายหัวข้อ "ตรวจซ้ำหลังแก้")
- `CHANGELOG.md` (ส่วน Unreleased)
- `docs\fix-log-2026-12-18\Z.md` (ไฟล์นี้)

ไม่ได้แก้โค้ดแอป, ไม่ได้ commit, ไม่ได้สร้าง branch

## 8. ข้อเสนอ commit (ถ้าจะมี git)

- `A: NuEditor fixes (histogram, TGA size, hint layout, gamma clamp, preset path)`
- `B: NuViewer fixes (missing file card, error-code hint, help page, editor handoff)`
- `C: NuGallery fixes (archive queue, help page, menu label, skin colours, broken thumbs, key overrides)`
- `D: core fixes (queue read safety, partial 7-Zip results, flaky tests and warnings)`
- `E: packaging, NuNote menu theme, submenu-scale test, website version, MAP.md`
- `F: split nuimporter/src/app.rs into modules`
- `Z: merge translations, QA re-check report, changelog`
