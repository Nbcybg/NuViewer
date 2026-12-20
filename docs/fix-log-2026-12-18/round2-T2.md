# T2 - NuViewer help page: key caps overlap, Thai help still has English rows

Files: `nuviewer/src/hud.rs`, `crates/nv-core/src/keys.rs` (only the three ModelRot descriptions),
`crates/nv-text/lang/en.txt`, `crates/nv-text/lang/th.txt`, `tools/test/e2e-help.ps1`. No other file was touched.

## Bug 1: the key caps painted over the row below

Cause: each cap was drawn with `overlay()` (pad = 7 px * dpi), so a one-line cap bitmap was
`round(15*dpi*1.35) + 14*dpi` ~ 34 px at 100%, while rows were only `px * 1.35` ~ 20.25 px apart, and the cap
rectangle filled the whole bitmap. The next cap (and the section headers) covered the lower half of the text above.

Fix:
- `nuviewer/src/hud.rs:258` `help_line_h(px, d)`: the row step is `round(px*1.35) + 2*round(2d) + 2d` - one cap
  plus a 2 px gap at any scale.
- `nuviewer/src/hud.rs:510`: the row step uses it, and `cap_pad = round(2d)` replaces the 7 px pad for the cap,
  the action text and the header (`overlay_px` at `hud.rs:590`, `595`, `599`), so all three stay aligned.
  The layout is otherwise unchanged: `help_rows`/scrolling still count lines and multiply by this same step.
- A one-line cap is now 24 px in a 26 px row at 100%, 37 in 40 at 150%, 49 in 53 at 200%: the next cap can never
  touch it.
- `nuviewer/src/hud.rs:841` unit test `help_rows_are_at_least_a_key_cap_apart_at_every_scale` checks the gap at
  1.0, 1.5 and 2.0.

e2e: `tools/test/e2e-help.ps1` has a new section [2] with the `Cap-Bands` helper (`e2e-help.ps1:58`): in the left
column it reads the two flat colours (panel = the most common, cap = the lighter one), groups consecutive rows
of cap colour into bands and records the bright text pixels in the upper and lower half of each. A cap painted
over the next row merges the bands into one tall block. It checks that there are at least 6 bands, that none is
taller than 3 rows, and that every band has text in both halves.

Before the fix (`target\round2\T2tmp\bin\before.exe`, the exe copied from `target\debug` before any edit):

```
[2] the key caps do not overlap the row below
  FAIL  the caps are separate (none is taller than a row)  caps 6, tallest 217, row 30
  PASS  every cap has text in its upper and lower half
...
passed 19, failed 1, skipped 0
```

After the fix (`after.exe`):

```
[2] the key caps do not overlap the row below
  PASS  the caps are separate (none is taller than a row)
  PASS  every cap has text in its upper and lower half
...
passed 20, failed 0, skipped 0
```

## Bug 2: Thai help showed English words

- `th.txt` identity lines translated: `fullscreen`, `gallery`, `help`, `info`, `rename`, `settings`, `slideshow`,
  `zoom` (the help page shows them as actions).
- Help strings that had no entry at all, added to `en.txt` (`en.txt:2127`) and `th.txt` (`th.txt:2065`):
  `reset`, `info / EXIF`, `close`, `save the rotation`, `film strip`, `play / pause`, `disk speed`, `no label`,
  `delete permanently`, `copy to…`, `move to…`, `show in Explorer`, `take it back`,
  `undo a delete / move / rename / copy`, `Shift+←  Shift+→` (English only: a key-only row needs no translation).
- Phrase keys that contained " = " (the lang parser splits at the first "=") reworded and then translated:
  `hud.rs:77` "(Shift = back)" -> "(Shift: back)"; `crates/nv-core/src/keys.rs:413-415`
  "(Shift = other way)" -> "(Shift: other way)".
- Also in `th.txt`: `Plug-ins, settings and help` -> "... และช่วยเหลือ"; `this help` -> "ช่วยเหลือนี้";
  the viewer controls row -> "ตัวดูภาพ" / "ตัวชี้"; `Settings > Viewer` -> "ตั้งค่า > ตัวดูภาพ"; the view-lock row
  now quotes the info bar's real Thai label ("มุมมองถูกล็อก", key `viewer.view_locked`).

## Checks

Build (rules command):

```
$env:CARGO_PROFILE_DEV_DEBUG='0'; $env:CARGO_INCREMENTAL='0'; cargo build -j 2 -p nuviewer
-> Finished `dev` profile [optimized] target(s)   (0 warnings)
```

Unit tests:

```
cargo test -j 2 -p nv-text -p nv-core -p nuviewer
-> nuviewer: 28 passed (27 before + help_rows_are_at_least_a_key_cap_apart_at_every_scale), 1 formats test
   nv-core:  268 passed + 2 + 1 + 1 + 3 + 2 (pairs, plugin_decoder, plugin_examples, trust, video_colour)
   nv-text:  15 passed
   0 failed, 0 ignored
```

e2e (`tools\test\e2e-help.ps1 -Exe ...`, scratch `%TEMP%` set to `target\round2\T2tmp\temp`): before -> 19 passed /
1 failed; after -> 20 passed / 0 failed (shown above).

Thai help screenshot (last e2e run, Thai section): `target\round2\T2tmp\04-help-th.png` - it shows "รีเซ็ต",
"ข้อมูล / EXIF", "มุมมองถูกล็อก", "ซูม", "เต็มหน้าจอ" where English was before.
English help screenshot after the fix: `target\round2\T2tmp\01-help-en.png` (before: `01-help-en-before.png`).

`th.txt` duplicate check (case-sensitive, same parser rules as nv-text): 0 duplicate keys.

## Not done / notes

- `tools/lang-audit.py` could not be run: this machine has no Python (only the Microsoft Store stub) and WSL is
  not installed. Its language-file checks are covered by the nv-text tests
  (`english_has_no_duplicate_or_empty_keys`, `the_thai_file_parses_and_only_uses_known_keys_or_phrases`) and by
  the duplicate check above.
- The overlap was checked on screen at the machine's DPI (96 = 100%). 150% and 200% are covered by the unit test,
  not by a screenshot: the monitor DPI cannot be changed from a test.
- `docs/lang-staging/B.txt` still holds the old "(Shift = back)" line; it is dead now that the phrase changed and
  I did not edit it (not one of my files).
