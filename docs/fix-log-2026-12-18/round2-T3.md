# Agent T3 — installer ไม่ได้ส่ง docs\error-codes.md ไปด้วย

Build: `$env:CARGO_PROFILE_DEV_DEBUG='0'; $env:CARGO_INCREMENTAL='0'; cargo build -j 2 -p nuviewer-setup` → Finished (`dev` profile), ไม่มี warning (เหลือแต่ข้อความเดิมของ build script ว่า `third_party/upscale is empty`)
Test: `cargo test -j 2 -p nuviewer-setup` → **ก่อนแก้ 7 passed / 0 failed** (รันด้วย `--skip` ตัวที่เพิ่มใหม่; 7 = 6 ใน `install::tests` + `tests::formats_switch`) · **หลังแก้ 8 passed / 0 failed** (เพิ่ม `the_docs_folder_goes_only_when_it_is_empty`)

## แก้แล้ว

- `setup/build.rs:76-81`: อ่าน `docs/error-codes.md` แล้ว push เข้า `extras` ชื่อ `docs/error-codes.md` (แบบเดียวกับ `lang/*.txt` และ notice ของ third-party) พร้อม `cargo:rerun-if-changed` ของไฟล์นั้น; ชื่อมี `/` จึงลง sub-folder ตอนติดตั้ง
- `setup/src/install.rs:327-335` (`write_files`) มี `create_dir_all(parent)` อยู่แล้ว จึงเขียนลง `<install dir>\docs\error-codes.md` ได้ทันที ไม่ต้องแก้
- `setup/src/install.rs:276`: หลังลบไฟล์จาก payload (loop `packed` ที่ `:270-274`) เพิ่ม `remove_dir(dir.join("docs"))` แบบเดียวกับ `lang` (`:275`) — ลบเฉพาะเมื่อโฟลเดอร์ว่าง ไฟล์อื่นที่ผู้ใช้วางไว้จึงอยู่ต่อ
- test ใน `install.rs`:
  - `install_then_uninstall_in_a_scratch_profile` (`:428`, `:462-466`): เพิ่ม `docs/error-codes.md` ใน fake payload, ตรวจว่าถูกเขียนลง `docs\`, สร้าง `docs\mine.txt` ก่อน uninstall, ส่ง name ใน `packed` (`:463`) แล้วตรวจว่า `error-codes.md` หายแต่ `mine.txt` ยังอยู่
  - `the_docs_folder_goes_only_when_it_is_empty` (`:557-584`): ติดตั้ง/ถอนสองรอบ — รอบแรกไม่มีไฟล์อื่นใน docs → โฟลเดอร์ `docs` ถูกลบด้วย; รอบสองมี `docs\mine.txt` ของผู้ใช้ → `error-codes.md` หาย แต่โฟลเดอร์และไฟล์ของผู้ใช้ยังอยู่

## ตรวจเพิ่มเติม

- แตก payload จริงจาก `target\debug\build\nuviewer-setup-f21efcb3af22f6d1\out\payload.bin` ด้วย DeflateStream: 117,652,280 bytes ตรงกับ `payload.len`, 87 entries, มี `docs/error-codes.md = 6761 bytes` เท่ากับ `docs\error-codes.md` บนดิสก์
- ไม่ได้รัน setup.exe หรือ installer จริง (ห้าม) — ตรวจเฉพาะ unit test ที่ใช้ temp folder กับ build

## หมายเหตุ

- สองรอบแรกรัน `cargo test` แล้ว rustc ตายด้วย `0xC0000409` (abort) ตอน compile `windows` / `nv-win` ขณะเครื่องมี commit memory เหลือน้อย (เกม + agent อื่นรันอยู่) ไม่ใช่จากโค้ดที่แก้; รันซ้ำตอนหน่วยความจำว่างขึ้นแล้วผ่านทั้ง build และ test
