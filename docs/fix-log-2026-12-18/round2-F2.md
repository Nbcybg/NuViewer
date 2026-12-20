# F2 - leftover texts after the clone key move and the gallery menu change

Files: `nueditor/src/app/chrome.rs` (only the help table), `crates/nv-text/lang/en.txt`,
`crates/nv-text/lang/th.txt`, `docs/nueditor.md`. No other file was touched.

## 1. docs/nueditor.md: clone is L, K is the colour picker

- `docs/nueditor.md:102` (the Heal row of the feature table): `keys K J M P E` -> `keys L J M P E ... (K is the colour picker)`.
- `docs/nueditor.md:203` (the Heal tools section): `keys K clone` -> `keys L clone ... Esc leaves; K is the colour picker`.
- The code agrees: clone is `0x4C` (L) in `nueditor/src/app/heal.rs:72`, the colour picker is `0x4B` (K) in `nueditor/src/app/tools.rs:238`.

## 2. NuEditor F1 help page

How it is translated: `nueditor/src/app.rs:1663` maps every `chrome::HELP` line through `nv_text::tr()`, and
`tr()` uses the whole line (the part before a tab) as the key (`crates/nv-text/src/lib.rs:124-140`). So a line
is shown in Thai only when `en.txt`/`th.txt` has an entry whose key is that line exactly.

- `nueditor/src/app/chrome.rs:76`: the Tools line now reads `W white balance picker  ·  K colour picker  ·  G colour checker ...`
  (K added right after W, the other pickers; all other spacing is unchanged).
- `en.txt:1362` and `th.txt:1025`: the Tools entry was the older text (`K clone`, no G / A, different spacing), so it
  never matched the line and Thai showed English. Replaced with the exact current line, and Thai re-translated.
- `en.txt:1113` / `th.txt:855`: the Panel entry was also older (`right-click or double-click a slider ...`) than the
  code (`right-click a slider ... double click ... triple click zero ...`). Replaced with the exact line + Thai.
- Lines that had no entry at all were added to both files (`en.txt:2147-2151`, `th.txt:2132-2136`):
  the title `NuEditor 0.10.0-alpha1 — keys and mouse` (it carries the version, so it must be updated when the
  version changes), `          F fit  ·  1 2 4 ...`, `          Composition (Rotate / Pitch / Yaw / Zoom / Fisheye) ...`
  and `          F1  this page`.
- Every non-empty HELP line is now a key in both files (checked with a scratch script that parses `chrome.rs`
  and the two lang files); the alignment spaces are kept exactly as in the code.
- The two old English Tools / Panel lines stay at `en.txt:2156-2157` (and the old Thai at `th.txt:2141-2142`):
  the other language files still carry those keys and nv-text's registry test requires every key of every
  language file to exist in English. Editing those files is outside my files.

## 3. NuGallery menu labels

- `nugallery/src/menus.rs:485` `Item::sub("Upscale", ...)`: no entry existed. Added `Upscale = Upscale` (`en.txt:2154`)
  and `Upscale = ขยายภาพ` (`th.txt:2139`), the same word the existing upscale entries use
  (`menu.quick_upscale = ขยายภาพด่วน`, `menu.upscale_model = ขยายภาพด้วยโมเดล…`).
- The labels moved this round: `Show only` (`th: แสดงเฉพาะ`), `Refresh` (`th: รีเฟรช`) and `Cut` (`th: ตัด`) already
  had Thai; `tr()` looks up the text before the tab, so `Refresh\tF5` and `Cut\tCtrl+X` use them. `Copy file` and
  `Copy & move` had no entry: added `Copy file = คัดลอกไฟล์` (`en.txt:2153`, `th.txt:2138`) and
  `Copy & move = คัดลอกและย้าย` (`en.txt:2152`, `th.txt:2137`).

## Checks

- `py -I tools\lang-audit.py`:
  `th 2091/2092 100.0%`, `Hardcoded UI literals (in a display call, not in en.txt): 0`,
  `Known phrases painted directly ...: 0` (English keys: 2092). The one key Thai lacks is
  `Shift+←  Shift+→`, a key-only help row left English on purpose (see round2-T2.md).
- `$env:CARGO_PROFILE_DEV_DEBUG='0'; $env:CARGO_INCREMENTAL='0'; cargo test -j 1 -p nv-text`:
  `15 passed; 0 failed` (includes `english_has_no_duplicate_or_empty_keys`,
  `the_thai_file_parses_and_only_uses_known_keys_or_phrases` and the registry language test).
- `cargo build -j 1 -p nueditor` (same env): `Finished dev profile`, 0 warnings.
- A scratch program linked against the built `nv-text` (no new crate in the repo) confirmed that the new Tools line
  resolves to Thai, and that the unindented `F1  this page` resolves while the indented `          F1  this page` does not.
- No e2e / GUI script was run (another agent is running GUI tests, as the task says).

## Needs another file

- `nv-text` trims keys when it loads a lang file (`crates/nv-text/src/lib.rs:33,56`) but `tr()` looks the phrase up
  untrimmed (`lib.rs:134`). The HELP lines that start with alignment spaces can therefore never match a
  translation, whatever the lang files say. A one-line fix in `nueditor/src/app.rs:1663` (look up
  `s.trim_start()` and keep the indent) or in `nv-text`'s `tr()` would make those lines show Thai. Both files are
  outside my task, so the lines and their entries are left as they are.
- The title line is versioned (`NuEditor 0.10.0-alpha1 — keys and mouse`): a version bump silently turns it back
  into English until the entry is renamed.
