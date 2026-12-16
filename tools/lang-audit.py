#!/usr/bin/env python3
"""Translation audit for the NuViewer family.

It reports three things:

* how much of `crates/nv-text/lang/en.txt` each translation covers;
* English literals that are passed to a window/menu/toast/drawing call but are not in en.txt
  (those can never be translated, whatever a translation file says);
* a per-program smell report: display calls against `tr()` calls.

Run it in the repository root:

    python tools/lang-audit.py
    python tools/lang-audit.py --check      exit 1 when a hardcoded literal is found
    python tools/lang-audit.py --only nugallery
"""
from __future__ import annotations

import argparse
import re
import sys
from collections import Counter
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
LANG = ROOT / "crates" / "nv-text" / "lang"
EN = LANG / "en.txt"

PROGRAMS = {
    "nuviewer": ROOT / "nuviewer/src",
    "nugallery": ROOT / "nugallery/src",
    "nueditor": ROOT / "nueditor/src",
    "nuimporter": ROOT / "nuimporter/src",
    "nuquick": ROOT / "nuquick/src",
    "nunote": ROOT / "nunote/src",
    "nv-win": ROOT / "crates/nv-win/src",
}

# Calls whose text a person reads. Form labels / menu entries are translated by nv-win itself;
# draw calls are the ones that still need an explicit nv_text::tr() in the program.
CALLS = re.compile(
    r"\.(label|label_id|button|check|group|combo|tab|side_tab|toast|say|message|item|checked|sub)\("
    r"|Entry::(item|checked|enabled|sub)\("
    r"|action_entry\("
    r"|Item::(item|checked)\("
    r"|\.text\.draw(_right|_centered)?\("
    r"|text\.draw(_right|_centered)?\("
    r"|\.overlay(_small)?\("
    r"|nv_win::text::render_lines\("
    r"|DrawTextW"
    r"|TextOutW"
    r"|SetWindowTextW"
)
# Calls that paint the text themselves: nv-win cannot translate these for the program.
DRAWN = re.compile(
    r"\.text\.draw(_right|_centered)?\("
    r"|text\.draw(_right|_centered)?\("
    r"|\.overlay(_small)?\("
    r"|nv_win::text::render_lines\("
    r"|DrawTextW"
    r"|TextOutW"
    r"|SetWindowTextW"
)
LITERAL = re.compile(r'"((?:[^"\\]|\\.)*)"')
ALREADY_WRAPPED = re.compile(r"\b(?:nv_text::tr|nv_core::i18n::tr|nv_text::t|nv_core::i18n::t|tr|t|tf)\(\s*$")
SHORTCUTS = re.compile(r"^(?:Ctrl|Alt|Shift|Win)(?:[+\-][A-Za-z0-9`\[\],.;']+)*$|^F\d+$|^[+\-]$")


def load_keys(path: Path) -> dict[str, str]:
    out: dict[str, str] = {}
    for line in path.read_text(encoding="utf-8").splitlines():
        line = line.strip()
        if not line or line.startswith("#") or "=" not in line:
            continue
        key, value = line.split("=", 1)
        out[key.strip()] = value.strip()
    return out


def usable(text: str) -> bool:
    """Is this literal a phrase a translator would translate?"""
    if len(text) < 3 or text != text.strip():
        return False
    if "\\" in text or "\n" in text or "\t" in text:
        return False
    if "{" not in text and "%" in text:
        return False
    if not re.search(r"[A-Za-z]{2}", text):
        return False
    if text.startswith(("http://", "https://", "--", ".")):
        return False
    if SHORTCUTS.fullmatch(text):
        return False
    # A single capitalised word ("Folders", "Reading") is a label; "JPG" / "MP4" are data.
    if re.fullmatch(r"[A-Z][a-z]+", text):
        return True
    # "JPG", "MP4", "H.264" and file names are data, not text.
    if re.fullmatch(r"[A-Za-z0-9_.:/,#+ -]+", text) and not re.search(r"[A-Za-z]{3}\s+[A-Za-z]{2}", text):
        return False
    return True


def hardcoded(programs: dict[str, Path], english: set[str]):
    rows: list[tuple[str, int, str]] = []
    unrouted: list[tuple[str, int, str]] = []
    for name, folder in programs.items():
        for file in sorted(folder.rglob("*.rs")):
            for no, line in enumerate(file.read_text(encoding="utf-8", errors="replace").splitlines(), 1):
                stripped = line.strip()
                if stripped.startswith("//"):
                    continue
                if not CALLS.search(line):
                    continue
                for match in LITERAL.finditer(line):
                    text = match.group(1)
                    if not usable(text):
                        continue
                    if ALREADY_WRAPPED.search(line[: match.start()]):
                        continue
                    row = (str(file.relative_to(ROOT)).replace("\\", "/"), no, text)
                    if text not in english:
                        rows.append(row)
                    elif DRAWN.search(line):
                        # In en.txt but painted directly: still English until the call site asks tr().
                        unrouted.append(row)
    return rows, unrouted


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--only", choices=sorted(PROGRAMS), help="scan one program")
    parser.add_argument("--check", action="store_true", help="exit 1 when a hardcoded literal is found")
    parser.add_argument("--limit", type=int, default=0, help="print at most N hardcoded literals (0 = all)")
    args = parser.parse_args()

    if hasattr(sys.stdout, "reconfigure"):
        sys.stdout.reconfigure(encoding="utf-8")

    en = load_keys(EN)
    print(f"English keys: {len(en)}")

    print("\nTranslation coverage")
    for path in sorted(LANG.glob("*.txt")):
        if path.name == "en.txt":
            continue
        other = load_keys(path)
        have = sum(1 for key in en if key in other)
        pct = 100.0 * have / max(1, len(en))
        extra = sum(1 for key in other if key not in en)
        note = f", {extra} unknown key(s)" if extra else ""
        print(f"  {path.stem:6} {have:4}/{len(en)}  {pct:5.1f}%{note}")

    programs = {args.only: PROGRAMS[args.only]} if args.only else PROGRAMS
    rows, unrouted = hardcoded(programs, set(en))
    print(f"\nHardcoded UI literals (in a display call, not in en.txt): {len(rows)}")
    by_file = Counter(row[0] for row in rows)
    for name, count in by_file.most_common():
        print(f"  {count:4}  {name}")

    shown = rows if not args.limit else rows[: args.limit]
    if shown:
        print()
        for file, no, text in shown:
            print(f"  {file}:{no}: {text}")

    print(f"\nKnown phrases painted directly (in en.txt, but the call site never asks tr()): {len(unrouted)}")
    by_file = Counter(row[0] for row in unrouted)
    for name, count in by_file.most_common():
        print(f"  {count:4}  {name}")
    shown = unrouted if not args.limit else unrouted[: args.limit]
    if shown:
        print()
        for file, no, text in shown:
            print(f"  {file}:{no}: {text}")

    print("\nDisplay calls / tr() calls (a low ratio means custom-drawn text bypasses translation)")
    for name, folder in programs.items():
        display = tr = 0
        for file in folder.rglob("*.rs"):
            source = file.read_text(encoding="utf-8", errors="replace")
            display += len(CALLS.findall(source))
            tr += len(re.findall(r"\b(?:nv_text::tr|nv_core::i18n::tr)\(", source))
        ratio = "  -  " if tr == 0 else f"{display / tr:5.1f}"
        print(f"  {name:10} display {display:5}   tr {tr:4}   display/tr {ratio}")

    return 1 if args.check and (rows or unrouted) else 0


if __name__ == "__main__":
    sys.exit(main())
