# Agent A — NuEditor (QA #1, #5, #9, #18, #19)

Build: `$env:CARGO_PROFILE_DEV_DEBUG='0'; cargo build -j 2 -p nueditor` → Finished, ไม่มี warning
`cargo test -j 2 -p nv-editor` → **160 passed / 0 failed / 2 ignored** · `cargo test -j 2 -p nueditor` → **10 passed / 0 failed**
`tools\test\e2e-editor.ps1` → **52 passed / 0 failed** (42 เดิม + 10 ใหม่)

## #1 [สำคัญ] histogram ว่างตอนเปิดไฟล์ — แก้แล้ว

- สาเหตุตาม QA: เฟรมแรกเรนเดอร์ตอน `renderer` ยัง None → `update_scope` คำนวณ graph ได้แต่ upload ไม่ได้ แล้ว `upload_all` ไม่สร้าง graph ใหม่
- แก้: `update_scope` เก็บ bitmap ที่คำนวณไว้ใน `pending_scope` เมื่อยังไม่มี GPU (`nueditor/src/app/view.rs:360-398`) และ `upload_all` upload ให้ทันทีที่ renderer พร้อม (`nueditor/src/app.rs:693-713`, field ที่ `app.rs:173` / init `:292`) ทุกโหมด scope ใช้ทางเดียวกัน (Histogram / Parade / Vector)
- test: e2e ใหม่ใน `tools/test/e2e-editor.ps1:284-320` เปิดภาพไล่สีดำ→ขาว 1600x1000 ใน layout จริง (`NUEDITOR_TEST=dock`) แยกโปรเซสใหม่ทีละโหมด (histogram / parade / vector ผ่าน `editor_graph` ใน settings ชั่วคราว) รอ ≤3 วิ นับพิกเซลสว่าง (R+G+B>150) ในกล่อง graph โดยไม่กดคีย์
- ผลก่อนแก้ (build ที่ปิด upload ชั่วคราว): **FAIL 0 bright pixels after 3080 ms** (ตรงกับ QA ที่นับได้ 0) · หลังแก้: **PASS ทั้ง 3 โหมด**
- screenshot: `docs/fix-log-2026-12-18/A-e1-e9-1280x800.png`

## #5 TGA เกิน 65535 px ได้ไฟล์เสีย — แก้แล้ว

- `crates/nv-editor/src/convert.rs:149-153`: ตรวจ `p.w > 65_535 || p.h > 65_535` ก่อนเขียน header คืน `Err("<w>x<h> is too large for a TGA (65535 pixels a side)")` แบบเดียวกับ JPEG
- test: `convert.rs:257` `a_picture_too_large_for_the_16_bit_header_is_refused` — ภาพกว้าง 65536 สูง 1 px ต้องได้ Err, 65535 px ต้องผ่านและ header เก็บ 65535
- ผล: ผ่านใน `cargo test -p nv-editor`

## #9 บรรทัดคำแนะนำคีย์ถูกตัดครึ่งที่ 1280x800 — แก้แล้ว

- `nueditor/src/app.rs:42-49` ย้ายข้อความ hint เป็น `SHORTCUT_HINTS` + `HINT_GAP` / `HINT_STEP`, `app.rs:228-233` `buttons_top()` คำนวณที่อยู่ปุ่ม Reset all / Save… ให้เหลือที่ให้สองบรรทัดล่างพอดี, ใช้ที่ layout `app.rs:1222` และวาดที่ `app.rs:1636-1641` (ข้อความยังผ่าน `Text::fit` ตัดด้วย … ตามความกว้าง panel เดิม)
- test: unit `app::tests::the_key_hints_fit_under_the_panel_buttons_at_every_scale` (scale 1.0 / 1.25 / 1.5 / 2.0 ต้องอยู่เหนือขอบล่าง) + e2e `e2e-editor.ps1:312` ตรวจว่ามี 2 แถบข้อความและแถวล่างสุดไม่แตะขอบ client
- ผลก่อนแก้ (layout เดิม `by = h - 48d`): **FAIL text ends at 760 of 761** · หลังแก้: **PASS**
- screenshot: `docs/fix-log-2026-12-18/A-e1-e9-1280x800.png`

## #18 Gamma 0 / ติดลบ → ภาพดำ — แก้แล้ว

- `crates/nv-editor/src/recipe.rs:56` เพิ่ม `GAMMA_MIN = 0.2`, clamp ที่จุดเดียวคือ `Recipe::set_index` (`recipe.rs:328`) ซึ่งเป็นทางเข้าของ slider / typed value / pair file / preset ทุกทาง
- เหตุผลที่เลือก 0.2 ไม่ใช่ 0.01: tone curve ทำ `v.powf(1/gamma)`; ที่ 0.01 ค่ากลางจะกลายเป็น 0 จริง (0.5^100 ≈ 8e-31) ภาพยังดำเหมือนเดิม ส่วน 0.2 เท่ากับ min ของ slider เดิมและภาพยังมองเห็น (0.5^5 ≈ 8/255) และไม่มีใครเสียค่าที่ตั้งด้วย knob ได้
- test: `recipe.rs:514` `gamma_zero_or_negative_is_held_at_a_usable_minimum` และ `engine.rs:720` `gamma_zero_or_negative_leaves_a_usable_picture` (table finite 0..1, ผลเท่ากับ gamma = GAMMA_MIN, ไม่มีพิกเซลดำ)
- ผล: ผ่านใน `cargo test -p nv-editor`

## #19 Save preset เขียนลง presets เสมอ — แก้แล้ว

- เลือกทาง "บันทึกตามโฟลเดอร์ที่ผู้ใช้เลือก" (`nueditor/src/app/panel.rs:703-731`): ใช้ `preset::save_at()` กับ path จาก dialog
- `crates/nv-editor/src/preset.rs:78-106`: `chosen_path()` บังคับนามสกุล `.nupreset`, `save_at()` ใช้ path นั้น, `save_chosen()` ถามก่อนแทนที่ไฟล์เดิม (`Ok(None)` = ผู้ใช้ไม่แทน)
- preset นอกโฟลเดอร์ presets ยังโหลดได้: `reload_presets()` รวม preset ที่บันทึกนอกโฟลเดอร์ไว้ในรายการของ session นี้ (`panel.rs:667-676`, field `app.rs:200` / init `:309`) กดใช้ได้เหมือน preset ปกติ (หายจากรายการเมื่อปิดโปรแกรม) ส่วน `delete_preset` เอาไฟล์นอกออกจากรายการด้วย (`panel.rs:693-700`)
- คำถามก่อนทับ: dialog มี OFN_OVERWRITEPROMPT อยู่แล้ว และเพิ่ม confirm ของเราเองอีกชั้นสำหรับกรณีพิมพ์ชื่อโดยไม่ใส่นามสกุล (จะเห็นคำถามสองครั้งเฉพาะตอนเลือกไฟล์เดิมผ่าน dialog)
- test: `preset.rs:183` `a_preset_saved_at_a_chosen_path_asks_before_replacing` (path นอก presets dir, ตอบ No แล้วไฟล์ไม่เปลี่ยน, ตอบ Yes แล้วแทนที่) + ต่อ assertion ใน `presets_are_files_that_list_load_and_survive_odd_names` (`preset.rs:156`) ว่า save_at นอกโฟลเดอร์ไม่ถูก copy เข้า presets และ load ได้
- หมายเหตุ: ไม่ได้เพิ่ม e2e ของ dialog save ของ Windows เพราะ dialog เป็น Explorer-style (DirectUI) ที่ไม่มี Edit ธรรมดาให้ใส่ชื่อไฟล์แบบ deterministic (ลองแล้ว: WM_SETTEXT ไม่มีผลกับชื่อไฟล์) จึงปิดข้อนี้ด้วย unit test ของ logic ที่ panel เรียกจริง

## ไฟล์ที่แก้ทั้งหมด

- `nueditor/src/app.rs`
- `nueditor/src/app/view.rs`
- `nueditor/src/app/panel.rs`
- `crates/nv-editor/src/convert.rs`
- `crates/nv-editor/src/recipe.rs`
- `crates/nv-editor/src/engine.rs`
- `crates/nv-editor/src/preset.rs`
- `tools/test/e2e-editor.ps1` (เพิ่ม 10 checks, ไม่แก้ check เดิม)
- `docs/lang-staging/A.txt` (2 คู่ข้อความใหม่)
- `docs/fix-log-2026-12-18/A.md`, `docs/fix-log-2026-12-18/A-e1-e9-1280x800.png` (รายงานนี้)

## ให้ Z ทำต่อ

- รวม `docs/lang-staging/A.txt` เข้า `crates/nv-text/lang/en.txt` / `th.txt`: `editor.preset_overwrite`, `editor.preset_saved_at`
- รัน `e2e-editor.ps1` ในชุดรวมอีกครั้ง (ไฟล์นี้เพิ่มส่วน dock layout ที่ใช้ `NUEDITOR_TEST=dock` ชั่วคราวแล้วคืนค่า)
- ไม่มีไฟล์นอกเขตที่ต้องแตะ
