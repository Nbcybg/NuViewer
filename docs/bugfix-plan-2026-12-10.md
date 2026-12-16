# แผนแก้บั๊ก (2026-12-10)

เอกสารนี้ต่อจาก [bughunt-2026-11-29.md](bughunt-2026-11-29.md) (รอบก่อน แก้ไปแล้วหลายข้อ) และจากผลตรวจรอบใหม่ทั้ง workspace

**ระดับหลักฐาน**
- ✅ = เปิดโค้ดบรรทัดนั้นยืนยันแล้ว
- ◻ = ตรวจจากโค้ดโดย agent ย่อย ยังไม่ได้เปิดยืนยันซ้ำ
- ทุกข้อในเอกสารนี้มาจากการอ่านโค้ด ยังไม่ได้ build/run ในรอบที่พบ

**กติกาการทำงาน**
- หนึ่งเรื่อง = หนึ่ง commit (หรือชุดเล็กที่เกี่ยวกัน) และต้องมี test ใหม่หรือ repro ก่อนปิดข้อ
- แก้ shared code ก่อน (nv-win, nv-codecs, nv-core, nv-editor) เพราะได้หลายแอปพร้อมกัน
- ห้ามเขียนทับ/ลบไฟล์ผู้ใช้จริงใน test ให้ใช้โฟลเดอร์ชั่วคราวเสมอ
- ห้ามส่ง real mouse/keyboard input เว้นแต่ผู้ใช้สั่งและยืนยันว่าหน้าต่างเป้าหมายอยู่หน้า (ดู HANDOFF.md "Incident to remember")
- ถ้าข้อไหนเป็น ◻ ต้อง reproduce หรือเขียน test ให้เห็นก่อน แล้วค่อยแก้

---

## 0. Drag & drop ก่อน (ถูกที่สุด)

### หลักฐานเวอร์ชัน
เทียบ SHA-256 บนเครื่องนี้:

```
FB4B31E4…DE6FFE  dist\NuViewer-0.8.0-setup.exe
FB4B31E4…DE6FFE  %LOCALAPPDATA%\Programs\NuViewer\uninstall.exe   ← ตรงกัน
7A0357B0…        %LOCALAPPDATA%\Programs\NuViewer\nuviewer.exe
BBE9013E…        dist\NuViewer-0.9.0-portable-win64\nuviewer.exe   ← คนละตัว
```

ที่ติดตั้งอยู่คือ **0.8.0** แต่ drag & drop ข้ามโปรแกรมเพิ่งเข้ามาใน **0.9.0-alpha1** (`CHANGELOG.md:69`) การที่ "ลากจาก app ไป Explorer / จาก Explorer ไป app ไม่ได้" อาจไม่ใช่บั๊กของโค้ดปัจจุบันเลย

### D1. ทดสอบกับ 0.9.0 ก่อน
ใช้ `dist\NuViewer-0.9.0-portable-win64\nuviewer.exe` (build 12/10) หรือ `target\release`
- Viewer: กด **Alt ค้างแล้วลาก** ไฟล์ออก (ลากเปล่า = zoom/pan)
- Gallery: ลาก tile ออกจากหน้าต่าง แล้วปล่อยบน Explorer
- Explorer → App: ลากไฟล์มาวางบนหน้าต่าง
- ทำแบบ windowed ก่อน fullscreen

### D2–D7. ถ้ายังไม่ work
| # | งาน | จุด / แนวทาง |
|---|---|---|
| D2 | Hint discoverability: viewer ต้อง Alt+ลาก | เพิ่ม hint ครั้งแรก / toast "Alt+ลากเพื่อส่งไฟล์ออก" (`nuviewer/src/mouse.rs:192-196`) |
| D3 | Debug log `NUVIEWER_DND_DEBUG=1`: ผล OleInitialize / RegisterDragDrop, format ที่ DragEnter เห็น, effect ที่ตอบ, HRESULT ของ DoDragDrop, integrity level | `nv-win/src/transfer.rs:373-425`, `nv-win/src/files.rs:399-457` |
| D4 | `cut` (Ctrl+X / Preferred DropEffect=MOVE) ถูกทิ้ง → drop กลายเป็น copy | `transfer.rs:294-297` อ่านแล้ว `:399` ทิ้ง; `Dropped` ไม่มีฟิลด์ cut |
| D5 | `Drop` ตอบ COPY เสมอ ไม่เคยตอบ MOVE | `transfer.rs:363-371, :409` |
| D6 | `OleInitialize` ล้มเหลวถูกกลืน และ DoDragDrop ล้มเงียบ ไม่มีข้อความ | `files.rs:408, :436-447`; `nuviewer/src/ops.rs:884-888` |
| D7 | Elevated process: Explorer ส่ง drop เข้ามาไม่ได้ (UIPI) และลากออกก็ไม่ได้ แต่แอปเงียบ | ตรวจ `TokenElevation` แล้วขึ้นข้อความอธิบาย (ทั้งโปรเจกต์ยังไม่มี) |
| D8 | `data.cast::<IUnknown>()` เป็น no-op | `files.rs:437` ลบหรือปล่อย reference ให้จริง |

**Test ที่ควรมี:** fake `IDataObject` (มี infrastructure อยู่ใน `transfer.rs` tests) ที่ให้ HDROP + Preferred DropEffect=MOVE → ต้องได้ `Incoming::Files { cut: true }` และ Drop ต้องตอบ `DROPEFFECT_MOVE`; virtual file ผ่าน FileGroupDescriptorW + FileContents stream → เขียนลง incoming dir ถูกต้อง

---

## 1. Phase 1 (P0): ข้อมูลหาย / แอป abort / แอปค้าง

### 1.1 Decoder จองหน่วยความจำจาก header ระดับ GB → โปรเซส abort ✅
`catch_unwind` ใน loader จับ panic ได้ แต่ OOM abort จับไม่ได้

| จุด | ตัวอย่างไฟล์ | จองประมาณ |
|---|---|---|
| `crates/nv-codecs/src/wave.rs:108` | WAV 100 ไบต์ (ch=65535, 64-bit) | ~12.9 GB (`WINDOW_FRAMES` 24576 × 524 KB) |
| `crates/nv-codecs/src/pcx.rs:32` | PCX 128 ไบต์ (stride 65535 × 4 planes × 65535 rows) | ~17 GB (`check_size` เห็นแค่ w×h) |
| `crates/nv-anim/src/json.rs:558-560` | Spine JSON | `Vec::with_capacity(n)` จาก float ไม่มีขอบเขต |
| `crates/nv-anim/src/binary.rs:675` (caller `:713`) | Spine binary | `r.var()` เป็นจำนวน vertex โดยตรง |
| `crates/nv-codecs/src/model.rs:1697,1702` | glTF accessor | `count * comps` ล้นได้และจองได้มหาศาล |

แนวแก้: ใช้ `resources::need_memory(...)` (มีอยู่แล้วใน nv-codecs) และตรวจ count เทียบข้อมูลที่เหลือ (`r.left()`, buffer view size) ก่อนจอง
Test: header ปลอมต้องได้ `Err` จากจุดตรวจ ก่อนถึง allocation

### 1.2 NuGallery: พิมพ์ข้อความอยู่ แต่ Ctrl+Z / Ctrl+N / Ctrl+Shift+E ไปสั่งงานกับไฟล์จริง ✅
`nugallery/src/app.rs:1914-1922` คืน `false` เมื่อ text box ไม่รู้จักคีย์ Ctrl/Alt แล้ว `on_key` (`:1973`) ตกลงไป global keymap (`:2016`)
- Ctrl+Z = undo rename/ลบ, Ctrl+N = เปิดกล่องโฟลเดอร์ใหม่ทิ้งข้อความ, Ctrl+Shift+E = แตก archive, Ctrl+R = shuffle, Alt+Up = เปลี่ยนโฟลเดอร์

แนวแก้: `if self.active.is_some() { return; }` หลัง `input_key` (viewer ทำแบบนี้แล้ว)
Test: จำลองพิมพ์ใน rename box แล้วส่ง Ctrl+Z → ไฟล์ต้องไม่เปลี่ยน

### 1.3 `WM_CLOSE` ระหว่างฟอร์มโมดัลเปิดอยู่ → DestroyWindow + แอปค้าง ✅
`crates/nv-win/src/lib.rs:1078-1085` ไม่สนผล `dispatch(Event::Close)` ซึ่งคืน `false` ขณะ handler busy, แล้ว `DestroyWindow` ต่อ → `WM_DESTROY` → `PostQuitMessage`
`WM_QUIT` ถูกกลืนในลูปซ้อนของฟอร์ม (`ui.rs:696`) กลับมาลูปหลัก (`lib.rs:790`) ก็ค้างที่ `GetMessage` เพราะไม่มีหน้าต่างแล้ว
แนวแก้: ถ้า dispatch คืน false ให้เก็บ pending close แล้วทำเมื่อว่าง หรือไม่ DestroyWindow
Test: เปิดฟอร์มโมดัล, ส่ง WM_CLOSE ให้หน้าต่างหลัก, แอปต้องไม่ค้าง

### 1.4 Progress window ปิดไม่ได้ถ้า worker panic ✅
`crates/nv-win/src/progress.rs:51-55` post `ID_FINISHED` เฉพาะเมื่อ `job()` คืนค่า ถ้า panic ไม่มีอะไรมา post; Cancel (`:82-85`) และ X (`ui.rs:834-844` ปิดเฉพาะเมื่อ handler คืน true) จึงค้าง ต้องฆ่าโปรเซส
แนวแก้: drop guard ที่ post `ID_FINISHED` แม้ unwind

### 1.5 GPU texture `live` ไม่เคยถูก evict ✅
`crates/nv-render/src/lib.rs:595-611` `retain()` / `clear_cache()` ไม่แตะ `live` ซึ่งเก็บ texture จริง (Spine/Live2D frames) → VRAM โตทั้ง session
แนวแก้: `live.retain(...)` เงื่อนไขเดียวกับ `textures` และ `live.clear()` ใน `clear_cache`

### 1.6 Setup uninstall: `/D=` ชี้โฟลเดอร์ไหนก็ได้ แล้วลบไฟล์ในนั้น ✅
`setup/src/main.rs:242` ใช้ `args.dir` ตรง ๆ (`:81` รับทั้ง install และ uninstall), `setup/src/install.rs:244-288` ลบไฟล์ชื่อตรงกับ payload, ถอน registry/file types จริง, purge cache ตาม flag
`uninstall.exe /uninstall /D=D:\backup` จึงลบข้อมูลใน backup เงียบ ๆ และรายงานสำเร็จ
แนวแก้: ตรวจ absolute, มี parent, ไม่ใช่ drive root, และมี `uninstall.exe`/`nuviewer.exe`
Test: `/D` ชี้โฟลเดอร์แปลก → refusal, ไม่มีไฟล์ถูกลบ

### 1.7 NuNote: UTF-8 BOM ที่ไม่ใช่ UTF-8 ถูกเซฟทับแบบ lossy ✅
`nunote/src/textfile.rs:75-76` ใช้ `from_utf8_lossy` แต่สาขาไม่มี BOM (`:89`) ยอมรับเฉพาะ decode ที่ round-trip ได้; `encode` (`:208`) เขียน U+FFFD ทับไบต์เดิม
แนวแก้: ใช้ BOM path เฉพาะเมื่อ `std::str::from_utf8(rest)` สำเร็จ ไม่งั้นตกไป logic ANSI/Western
Test: ไบต์ผสม BOM → decode/encode ได้ไบต์เดิม

### 1.8 ชื่อ temp ของ atomic write ซ้ำกันข้ามโปรเซส ✅
`crates/nv-core/src/xmp.rs:431-435` (`.nutmp`), `crates/nv-editor/src/save.rs:226` (`.nuviewer-tmp`), settings ใช้ตัวเดียวกัน
Viewer + Gallery ให้ดาวภาพเดียวกันพร้อมกัน → sidecar ครึ่ง ๆ / save ล้มหลัง rename
แนวแก้: temp name ไม่ซ้ำ (pid + counter) และเปิดแบบ `create_new`
Test: เขียนพร้อมกันสองทางแล้วไฟล์ต้องสมบูรณ์

### 1.9 Journal: rewrite ไม่ atomic + restore เขียนทับไฟล์ที่ชื่อเดิมแต่คนละไฟล์ ✅
`crates/nv-editor/src/journal.rs:54-73` อ่านทั้งไฟล์ → filter → `fs::write` (ทิ้ง error) ขณะที่โปรเซสอื่น append อยู่; `:76-82` restore เขียน backup ทับ path โดยไม่ตรวจ identity
แนวแก้: `save::write_atomic` + lock (หรือ tombstone แบบ append-only); เก็บ size/mtime ของไฟล์ที่ burn-in แล้วปฏิเสธถ้าไฟล์ตอนนี้ไม่ตรง

**ผลแก้ (2026-12-16):**
- `add` / `remove` / `forget` ทำงานภายใต้ lock ไฟล์ `burn-in-journal.lock` (ถ้าโปรเซสตายทิ้งไว้ ถือว่า stale หลัง 10 วินาที) และ rewrite ผ่าน `save::write_atomic` - บรรทัดที่โปรเซสอื่น append ระหว่าง rewrite ไม่หาย และไฟดับกลางเขียนไม่ทำให้ journal ขาดครึ่ง
- บรรทัด journal เก็บ size + mtime (ns) ของภาพหลัง burn-in; `restore` ปฏิเสธถ้าภาพเปลี่ยนไปแล้ว (แก้/แทนที่จากที่อื่น) โดยไม่แตะภาพใหม่และเก็บ backup ไว้ลองใหม่ได้ แต่ยังคืนได้ถ้าภาพถูกลบไปแล้ว; บรรทัดแบบเก่า 3 ช่องยังอ่านได้ (ไม่มี stamp = ไม่ตรวจ identity)
- Test: `cargo test -p nv-editor --lib journal` 3/3 (เพิ่ม `restore_refuses_when_the_picture_changed_since`, `a_line_without_a_stamp_still_restores`), `e2e-editor` 42/0, `e2e-editor-pair` 10/0 (Ctrl+Z ใน viewer คืนงาน burn-in ผ่าน journal ที่แชร์กัน)

### 1.10 EXIF ของ JPEG ที่ save ใหม่: thumbnail เก่าติดไป + IFD0 dimensions ไม่ถูก patch ✅
`crates/nv-editor/src/save.rs:116-118` คัดลอก TIFF block ทั้งก้อน; `:128-177` patch เฉพาะ Orientation และ Exif PixelX/YDimension
ผล: ภาพท��่ crop ออกยังเห็นใน thumbnail ของ Explorer (privacy) และ thumbnail อาจกลับหัวเพราะ Orientation ถูกตั้งเป็น 1
แนวแก้: ตัด IFD1/offset ของ preview (หรือสร้าง thumbnail ใหม่) + patch 0x0100/0x0101

---

## 2. Phase 2 (P1): ทำงานผิด

| # | งาน | จุด | แนวแก้ |
|---|---|---|---|
| 2.1 | 7-Zip exit 2 ถือว่าสำเร็จถ้ามีไฟล์บางส่วน | `nv-core/src/archive_tools.rs:327` | รหัสผ่านผิด/แตกไม่ครบต้องรายงาน ไม่ใช่ Ok |
| 2.2 | Zip native ไม่ตรวจ CRC/size ก่อน rename | `archive_tools.rs:633-642` | คำนวณ CRC ระหว่าง copy เทียบ `e.crc`/`e.size`, ลบ `.nvpart` ถ้าไม่ตรง |
| 2.3 | Lock ของ quick convert ไม่ถูก touch จริง | `nv-core/src/quick.rs:259-279` | เขียนไบต์/`set_modified` เพื่อ refresh mtime |
| 2.4 | `jobs::load` กลืน error เป็นคิวว่าง | `nv-core/src/jobs.rs:406-408` | `NotFound` = ว่างเท่านั้น error อื่นห้ามเขียนทับ |
| 2.5 | Save preset ทิ้ง path จาก dialog + เขียนทับไม่ถาม | `nueditor/src/app/panel.rs:701-704`, `nv-editor/src/preset.rs:87` | ใช้ `save_at(&path)` + confirm ถ้ามีอยู่ |
| 2.6 | Burn-in ทิ้ง error ของ sidecar/journal | `nueditor/src/flow.rs:210-211` | ถ้า reset sidecar ไม่ได้ต้องแจ้ง (ไม่งั้น apply ซ้ำ) |
| 2.7 | Extract เลือกหลาย archive แตกแค่อันแรก | `nugallery/src/tools.rs:273-281` | วนทุกอัน (คิวทีละตัว) |
| 2.8 | Key override ของ Gallery ถูกทิ้งเมื่อชน | `nugallery/src/keys.rs:148-159` | override ชนะ default หรือรายงาน conflict |
| 2.9 | Canvas background ที่ decode ไม่ได้ spawn thread ใหม่ทุก poll | `nuviewer/src/display.rs:124-145` | จำ failure จน setting เปลี่ยน |
| 2.10 | DnD: cut หาย, ตอบ COPY เสมอ | `transfer.rs`, `nugallery/src/treeui.rs:630-640` | ดู §0 D4–D5 |
| 2.11 | Panic บนไฟล์สั้น/เสีย | `artfmt.rs:117`, `webfont.rs:77`, `legacy.rs:310`, `vrml.rs:463-469`, `archives.rs:955` | ใช้ `get()` + `ok_or` แทน index |
| 2.12 | Cap ที่ขัดนโยบาย "no ceilings" | SAI 4096 layers `sai.rs:360`, MIDI 400k notes `midi.rs:184`, Unity 16384 px `unityfs.rs:794`, audio 7200 s `ffmpeg.rs:363` | ตัดสินทีละตัว: เอาออก/ใช้ need_memory/ทำเป็น setting |
| 2.13 | TGA export ตัดขนาด u16 | `nv-editor/src/convert.rs:152-153` | ตรวจ ≤65535 ก่อนเขียน |
| 2.14 | Live2D ปุ่ม Play กดไม่ได้ที่ท้าย motion | `nuviewer/src/live2d.rs:207-214` | ถ้า time อยู่ที่ท้าย ให้ reset time/dir |
| 2.15 | Gamma ติดลบได้ inf | `nv-editor/src/engine.rs:252-254` | clamp ผล `powf` |

---

## 3. Phase 3: Hardcode

### 3A. ค��รเป็น setting
- JPEG quality ของการเขียนทับในที่ — `nv-editor/src/save.rs:8` (ตอนนี้ 95 ตายตัว ขณะที่ Settings ส่งไปแค่ export)
- Thumbnail cache cap 512 MB / 256 px — `nv-core/src/thumbs.rs:12,17`
- Volume/mute ของ preview ใน Gallery — `nugallery/src/preview.rs:441,463`
- พื้นหลังตอน convert เป็น JPEG — `nugallery/src/ops.rs:120-122` (ใช้สี canvas)
- Loop count ของ GIF ที่ encode ใหม่ — `nv-editor/src/gifenc.rs:25`
- PDF raster / 3D turntable size — `nv-core/src/frames.rs:117,120`, `pdf_make.rs:12`

### 3B. แก้ให้ตรงกัน (ไม่ใช่ setting)
- ป้ายเมนู ANSI แสดง code page จริง — `nunote/src/main.rs:330`
- Seek Shift+←/→ 5 s กับปุ่ม 10 s → ใช้ค่าเดียวและเข้าระบบ keymap — `nuviewer/src/actions.rs:21`, `controls.rs:20`
- Tooltip ของ Gallery ดึง key จาก keymap — `nugallery/src/hints.rs:33-50`
- Rating keys ของ Gallery เข้า `GALLERY_ACTIONS` ให้ remap ได้เหมือน viewer — `nugallery/src/rating.rs:212-229`
- เวอร์ชัน: `Cargo.toml` = 0.9.0 แต่ `CHANGELOG.md:24` / `website/index.html:564` = 0.9.0-alpha1 → ให้เหลือแหล่งเดียว

### 3C. คงเป็นค่าคงที่ แต่ต้องมี error ที่ชัดเจน
- Zip 4 GB / 65k entries (`archive.rs:16,101`) → เกินแล้วได้ข้อความ ไม่ใช่ไฟล์เสีย
- Aspect tolerance 3% (`pair.rs:46`), simhash 12 (`simhash.rs:14`), spread 1.2 (`spread.rs:9`)
- `size`/`mtime` ใน pair file ถูกเขียนแต่ `matches` ไม่เคยตรวจ (`nv-editor/src/sidecar.rs:52-59`) → ตรวจหรือเลิกเขียน

---

## 4. Phase 4: UI / UX

| # | เรื่อง | จุด | แนวแก้ |
|---|---|---|---|
| 4.1 | ฟอร์ม focus ที่ label แรก (static focus ไม่ได้) | `nv-win/src/ui.rs:691-694` | หา control แรกที่มี `WS_TABSTOP` |
| 4.2 | ฟอร์มไม่รับ `WM_DPICHANGED` | `nv-win/src/ui.rs:180-183` | scale ตาม DPI ใหม่ |
| 4.3 | F1 help ไม่กลืนคีย์ (Delete ลบภาพที่อยู่ข้างหลังได้) | `nuviewer/src/hud.rs:163-188`, `nugallery/src/app.rs:2037-2053` | กลืนทุกคีย์ยกเว้นของ help |
| 4.4 | ป้ายเมนูทับปุ่ม Close ในหน้าต่างแคบ | `nv-win/src/menubar.rs:101-111` + `nuviewer/src/menubar.rs:38-51` | clip ก่อน 2×NAV_W |
| 4.5 | Checklist นามสกุลไฟล์ถูกตัด อ่านไม่ได้ | `nv-win/src/assoc.rs:134-137` | tooltip / หลายบรรทัด |
| 4.6 | DPI ที่เหลือ: scrollbar metric, region picker, font Segoe UI 9pt, NuQuick | `ui.rs:224-239,375-377`, `regionpick.rs`, `nuquick/src/view.rs:248,491` | ใช้ `lfMessageFont` + metric ต่อ DPI |
| 4.7 | ลำดับโฟลเดอร์ภาษา: exe ชนะ APPDATA ชนะ env (docs บอก env override) | `nv-text/src/lib.rs:99-108` | ให้ env ชนะหรือแก้ docs |
| 4.8 | `t()` leak ต่อการเรียกเมื่อ key ไม่มี | `nv-text/src/lib.rs:118` | cache miss |
| 4.9 | MouseUp ถูกส่งสองครั้ง | `nv-win/src/lib.rs:1026-1052` | `WM_CAPTURECHANGED` ส่ง MouseUp เฉพาะเมื่อ capture ถูกคนอื่นเอาไป |

---

## 5. Definition of done

- `cargo test --release --workspace` ผ่าน และมี test ใหม่ต่อข้อที่แก้
- DnD ผ่าน matrix (§0) หรือมี log ที่ชี้ชัดว่า Windows/UIPI บล็อก
- ไม่มีข้อไหนปิดด้วย "น่าจะแก้แล้ว" โดยไม่มี test/repro
- Test ต้องไม่แตะไฟล์จริงของผู้ใช้
- รายงานสั้น ๆ ต่อข้อ: file:line ที่แก้, test ที่เพิ่ม, ผลที่ได้

## 6. ลำดับที่แนะนำ

1. **D1** (ลอง 0.9.0) — อาจจบเรื่อง DnD โดยไม่ต้องแก้โค้ด
2. **1.1 + 1.2 + 1.3** (abort / ไฟล์เปลี่ยนตอนพิมพ์ / แอปค้าง)
3. **1.4–1.10** แล้วเข้าสู่ Phase 2
4. Phase 3–4 แยกรอบตามเวลา
