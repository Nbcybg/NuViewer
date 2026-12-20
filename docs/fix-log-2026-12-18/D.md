# D - Core / NuTasks / brittle tests (2026-12-18)

Package: `nv-core`, `nuviewer` (เฉพาะ `nuviewer/src/tasks/**`), `nv-codecs` examples, wait line ของ batch convert ใน `tools/test/e2e-gallery.ps1`

| # | สถานะ | สรุป |
|---|---|---|
| 4 | แก้แล้ว | `load_checked`: NotFound = ว่างจริง, error อื่น retry 40x10ms, ยังไม่ได้ = Err (ไม่เขียนทับ), คิวเสียย้ายเป็น `queue.bad-<เวลา>` |
| 17 | แก้แล้ว | เพิ่ม `ArcError::Partial(String)`; exit 1/2 ที่มีไฟล์ = Partial พร้อมเหตุผลจาก 7-Zip, รหัสผ่านผิดยังเป็น `Password` |
| 14 | แก้แล้ว | เทสต์ AVIF อ่าน alpha จาก stream 1 (gray) แทน `-pix_fmt rgba`; JXL/WebP คงเดิม |
| 15 | แก้แล้ว | ลบ `mut` ที่ไม่ใช้ (`archive_tools.rs` test), แก้ `t` ที่ไม่ใช้ + เวลา light copy ผิด (`modelbench.rs`), e2e รอแบบ Wait-Until |

## #4 [สำคัญ] คิวงานอาจหายถ้าอ่านไฟล์คิวไม่ได้ชั่วคราว

สถานะ: **แก้แล้ว**

- `crates/nv-core/src/jobs.rs:812` `read_queue()` - อ่าน `queue.txt` แบบ retry 40 ครั้ง x 10 ms เฉพาะ error ที่ไม่ใช่ `NotFound` (แนวเดียวกับ `store` ที่ retry rename)
- `crates/nv-core/src/jobs.rs:831` `Loaded { queue, kept_bad }`
- `crates/nv-core/src/jobs.rs:843` `load_checked()` - `NotFound` = คิวว่างจริง; error ที่ยังเหลือ = `Err` และไม่แตะไฟล์เลย; ไฟล์ที่ parse ไม่ได้ (ไม่มี header `nutasks 1` หรือเหลือ item/batch ทั้งที่มีบรรทัดงาน) ถูก rename เป็น `queue.bad-<millis>[-n]` ก่อนเริ่มคิวใหม่ (ไม่ลบ)
- `crates/nv-core/src/jobs.rs:876` `load()` เดิมยังอยู่สำหรับ caller ที่แค่อ่านคิว (แสดงผล) - ไม่มี side effect
- `nuviewer/src/tasks/mod.rs:850` NuTasks ใช้ `load_checked`; ถ้าอ่านไม่ได้จะแจ้งผู้ใช้ (`say`, `nuviewer/src/tasks/mod.rs:568`) แล้ว `return` ก่อนสร้าง agent - ไม่เริ่มงานและไม่มี `store` ทับ; ถ้ามี `kept_bad` จะแจ้งว่าคิวเสียถูกเก็บไว้ชื่อไหน

Test ที่เพิ่ม:
- `jobs.rs:1354` `a_held_queue_file_is_an_error_not_an_empty_queue_and_is_not_overwritten` - เปิด `queue.txt` ค้างแบบ share-deny (`share_mode(0)`) แล้ว `load_checked` ต้อง `Err` และไบต์เดิมยังครบ; ปล่อยแล้วโหลดได้ครบ; ไม่มีไฟล์ = คิวว่าง
- `jobs.rs:1377` `a_damaged_queue_is_kept_as_a_backup_before_a_fresh_one_starts` - ไฟล์เสียถูกย้าย (ไม่ copy/ไม่ลบ) และคิวดีไม่ถูกย้าย

ผลรัน: `cargo test -j 2 -p nv-core` → 268 passed / 0 failed (lib), integration tests 2/1/1/3/2/0 passed, exit 0

## #17 7-Zip exit 2 + มีไฟล์บางส่วน ถือว่าสำเร็จ

สถานะ: **แก้แล้ว**

- `crates/nv-core/src/archive_tools.rs:20` เพิ่ม variant `ArcError::Partial(String)` (backward compatible: call sites เดิมใน nugallery match `Err(ArcError::Password)` / `Err(ArcError::Other)` / `Err(_)` มี wildcard ครบ ไม่ต้องแก้)
- `crates/nv-core/src/archive_tools.rs:26` `Display` ของ Partial = `"only part of it was unpacked:" <reason>` (ผ่าน `nv_text::tr`)
- `crates/nv-core/src/archive_tools.rs:330` `extract()` - ไม่คืน `Ok` เงียบเมื่อ exit 1/2 อีก; เรียก `seven_unpack_error(...)` แล้วคืน `Err`
- `crates/nv-core/src/archive_tools.rs:375` `seven_unpack_error()` - password ก่อน; exit 1 (warning) หรือ 2 (error) ที่มีไฟล์ = `Partial(reason จาก stderr/stdout)`; ไม่มีไฟล์ = `Other(reason)`

Test ที่เพิ่ม:
- `archive_tools.rs:813` `seven_zip_warnings_and_errors_with_files_are_partial_not_success` - จำลอง exit 2 + files, exit 1 + files, exit 2 ไม่มี stderr, wrong password, ไม่มีไฟล์

หมายเหตุเรื่อง fake 7-Zip exe: ไม่มี infrastructure fake tool ในโปรเจกต์ และบน Windows `CreateProcess` รัน `.cmd`/`.bat` เป็น tool ไม่ได้ (ต้องผ่าน `cmd.exe` ซึ่ง command line ของ `extract` กำหนดเองไม่ได้) จึงทดสอบฟังก์ชันตัดสินผลด้วย exit code/stderr จำลองแทน - repro รันซ้ำได้ ถ้าต้องการทดสอบผ่าน exe จริงต้องมี helper binary ซึ่งอยู่นอกเขตของผม

ผลรัน: รวมใน 268 passed ข้างบน

## #14 unit test encode_still_real_ffmpeg ตกกับ ffmpeg 9.0.2

สถานะ: **แก้แล้ว** (แก้ที่เทสต์ ไม่แตะ encoder)

- `crates/nv-core/src/ffmpeg.rs:685` `encode_still_real_ffmpeg` - สำหรับ AVIF อ่าน alpha จาก `-map 0:1 -pix_fmt gray` (alpha track แยก) แล้วตรวจแถบเดิม 255/128/0 ที่ y=24, x=5/32/60; ถ้าไม่มี stream 1 หรือค่าผิด จะ fallback ไปตรวจ alpha จาก rgba ซึ่งถ้า alpha หายจริงจะได้ 255 ทั้งหมดและตกเหมือนเดิม; JXL/WebP ยังตรวจ rgba แบบเดิม

ผลรัน: `cargo test -j 2 -p nv-core` ผ่าน 268/268 (รวมเทสต์นี้กับ ffmpeg 9.0.2 บนเครื่องนี้)

## #15 ความเรียบร้อยของเทสต์และ warning

สถานะ: **แก้แล้ว**

- `crates/nv-core/src/archive_tools.rs:752` ลบ `mut` ที่ไม่ใช้ (`let enc = |...|` ใน test helper `encrypted_zip`)
- `crates/nv-codecs/examples/modelbench.rs:20-25` ลบ `Instant::now()` ที่ไม่ถูกใช้ และแก้เวลา "light copy" ที่พิมพ์ค่าของ fine copy (เก็บ `light_ms` แยก)
- `tools/test/e2e-gallery.ps1:138` หลัง Press OK ของ batch convert: `Wait-Until` รอ `*_web.jpg` >= 2 ไม่เกิน 15 วิ (แทน `Start-Sleep 1800`)
- `tools/test/e2e-gallery.ps1:162` section skip รอ `*_web.jpg` = 3 ไม่เกิน 15 วิ
- `tools/test/e2e-gallery.ps1:173-176` section skip รอบสองรอ log summary ที่ `skipped=[1-9]` ไม่เกิน 15 วิ (แทน `Start-Sleep 2200`)

ผลรัน:
- `cargo test -j 2 -p nv-core` ไม่มี warning (268 passed)
- `cargo test -j 2 -p nv-codecs --examples` ไม่มี warning
- `cargo build -j 2 -p nuviewer` ไม่มี warning
- `tools/test/e2e-gallery.ps1 -Dir <temp bin ของผม>` บน debug build → `pass=48 fail=0` รวม `PASS batch convert wrote the JPEGs`, `PASS the first pass writes the files`, `PASS skip already converted: ...`

## ไฟล์ทั้งหมดที่แก้

- `crates/nv-core/src/jobs.rs`
- `crates/nv-core/src/archive_tools.rs`
- `crates/nv-core/src/ffmpeg.rs`
- `crates/nv-codecs/examples/modelbench.rs`
- `nuviewer/src/tasks/mod.rs`
- `tools/test/e2e-gallery.ps1`
- `docs/lang-staging/D.txt` (ใหม่ - 4 คู่ EN/TH)
- `docs/fix-log-2026-12-18/D.md` (ไฟล์นี้)

## ฝาก Z / จุดที่ต้องตัดสิน

1. รวม `docs/lang-staging/D.txt` เข้า `crates/nv-text/lang/en.txt` + `th.txt` (4 คู่: ข้อความ NuTasks อ่านคิวไม่ได้ / คิวเสียถูกเก็บสำรอง / partial unpack / 7-Zip error)
2. `ArcError::Partial` เป็น variant ใหม่ - nugallery เดิมแสดงผ่าน wildcard `Err(e)` เป็น "Couldn't unpack ..." อยู่แล้ว ถ้า agent C ต้องการข้อความ/toast แยกต้องแก้ `nugallery/src/tools.rs` (นอกเขตผม)
3. `jobs::load` (แบบคิวว่างเมื่ออ่านไม่ได้) ยังใช้ที่ `nuviewer/src/upscale_window.rs:278` และ `nugallery/src/ops.rs:50,1682` ซึ่งแค่อ่าน - ถ้าอยากให้ย้ายไป `load_checked` ด้วยต้องแก้ไฟล์นอกเขตผม
4. #17: ถ้าต้องการ unit test ผ่าน 7-Zip ปลอมที่เป็น exe จริง ต้องมี helper binary/build target เพิ่ม - ตอนนี้ทดสอบฟังก์ชันตัดสินผลด้วย exit code/stderr แทน
