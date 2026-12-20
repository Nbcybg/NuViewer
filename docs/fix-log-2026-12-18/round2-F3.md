# F3 - indented phrases are never translated

File: `crates/nv-text/src/lib.rs` only. No other file was touched (besides this log).

## The change

- `crates/nv-text/src/lib.rs:124-129`: `tr()` keeps its guard (not translating / empty phrase -> the phrase itself)
  and now hands the work to `translate()` with the loaded table.
- `crates/nv-text/src/lib.rs:134-159` (new private `translate`): the lookup itself, moved out of `tr()` so it can be
  tested with a small table instead of the global one (the existing tests already share the global table and would
  race with a new one). Behaviour:
  - the key is the text before a tab, as before; an exact match is tried first and wins;
  - only when there is no exact match and the text starts with whitespace, the text is looked up again trimmed
    (`trim_start`, the same whitespace `parse()` trims from every line) and the removed indent is put back in front
    of the translation;
  - the tab tail is appended exactly as before (`{translation}\t{tail}`), and an unknown phrase still comes back
    unchanged (indent and tail included).
  - Why: `parse()` trims keys (`lib.rs:33,56`), so a language file can never hold a key with a leading space;
    NuEditor's F1 help maps every `chrome::HELP` line through `tr()` (`nueditor/src/app.rs:1663`) and has
    continuation lines starting with alignment spaces, e.g. `          F fit ...` (`th.txt:2134` has that entry
    without the indent). Those lines stayed English in Thai.
- `crates/nv-text/src/lib.rs:234-241`: new test `an_indented_phrase_is_translated_without_losing_its_indent`
  (in `mod tests`, next to the existing ones) with a small parsed table: indented phrase -> indented translation,
  non-indented phrase -> plain translation (no indent added), tab tail kept, unknown indented phrase unchanged.

## Checks

- `$env:CARGO_PROFILE_DEV_DEBUG='0'; $env:CARGO_INCREMENTAL='0'; cargo test -j 1 -p nv-text`:
  `16 passed; 0 failed` (was 15; the new test is among them), including the existing
  `a_translation_replaces_keys_and_phrases_and_keeps_shortcuts` which checks `tr("Fit to screen\tF")` through the
  real th.txt.
- `$env:CARGO_PROFILE_DEV_DEBUG='0'; $env:CARGO_INCREMENTAL='0'; cargo build -j 1 -p nueditor`:
  `Finished dev profile [optimized] target(s) in 48.68s`, 0 warnings.
- No e2e / GUI script was run (the task says another agent is running GUI tests).

## Not done

- Nothing left open. The `&` note in the old comment is kept as it was; there was no `&` code to change.
