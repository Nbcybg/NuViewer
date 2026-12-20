# L1: "language = auto" followed the regional format instead of the Windows display language

## Cause

`ui_language()` (`crates/nv-win/src/lib.rs`) called `GetUserDefaultLocaleName`, which returns the
user's *regional format* (dates, numbers, currency), not the display language. Measured on this PC
(direct Win32 calls): `GetUserDefaultLocaleName` = **th-TH**, while `GetUserPreferredUILanguages`
= **en-US** (1 language) and `GetUserDefaultUILanguage` = 0x0409 -> `LCIDToLocaleName` = **en-US**.
So with a `lang\` folder next to the exes (Thai is a complete translation) every program opened in
Thai although Windows itself is English.

## What I changed

1. `crates/nv-win/src/lib.rs:1263` `ui_language()` (signature unchanged):
   - first entry of `GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, ...)` (two calls: size, then buffer);
   - fallback `GetUserDefaultUILanguage()` -> `LCIDToLocaleName` (85 chars, `LOCALE_NAME_MAX_LENGTH`);
   - then `"en"`.
   - No `Cargo.toml` change was needed: `Win32_Globalization` is already a feature of `nv-win` and
     holds all three functions.
2. `crates/nv-win/src/lib.rs:1236` new unit test
   `ui_language_tests::ui_language_is_the_first_preferred_ui_language`: the tag is non-empty, has the
   shape of a language tag, and equals the first entry of the preferred UI languages when Windows
   gives a list (the fallback path cannot be pinned by a test, and this is written in the test).

All callers were checked (`grep ui_language`): nueditor, nugallery, nuimporter, nunote, setup,
nuquick, nuviewer each pass it as the `system` argument of `nv_text::init` together with the user's
`language` setting, i.e. exactly "what auto follows": all still make sense.

3. `tools/test/e2e-upscale.ps1:43-44`: the settings file the script writes now has `language = en`.
   The script looks up English menu labels, so it must not depend on the language of the PC.

## Checks

- `cargo test -j 1 -p nv-win` (with `CARGO_PROFILE_DEV_DEBUG=0`, `CARGO_INCREMENTAL=0`):
  **65 passed, 0 failed, 1 ignored**, including the new test.
- `cargo build -j 1 -p nuviewer -p nugallery`: Finished, **0 warnings**.
- e2e-upscale on exes that have the `lang\` folder next to them (release `nu*.exe` copied to
  `<TEMP>\binlang`, `crates\nv-text\lang\*.txt` to `binlang\lang\`):
  - before (a TEMP copy of the script without the `language = en` line): **passed 14, failed 12**
    (the gallery / viewer / editor menus came up in Thai);
  - after, run 1: **passed 26, failed 0**;
  - after, run 2: **passed 26, failed 0**.

## Needs another file

None.

## Not done

No `--release` build (disk on P: is almost full, as the task says). The TEMP copies were deleted.
