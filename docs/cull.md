# Culling tools in NuGallery: duplicate finder and contact sheet

Two ways to look at a folder before deciding what to keep. Both work from the gallery's existing thumbnail cache; the
finder writes nothing until you ask it to clean a group up, and the sheet is a new file.

## Find duplicate and similar pictures

**Where:** the toolbar's **Show** dropdown and **View > Similar pictures**. The flyout has three choices:

| Choice | What it keeps |
|---|---|
| **Off** | Everything (the normal folder view). |
| **Exact duplicates** | Pictures whose 64-bit dHash is identical. |
| **Similar pictures** | Pictures whose dHashes differ in at most 12 bits (a named constant in `crates/nv-core/src/simhash.rs`). |

Every picture that has at least one partner is kept, so a matching pair can never lose half of itself; a picture with no
partner is hidden. Folders stay visible. RAW + JPG pairs are not treated specially: their `path_id`s differ and their
thumbnails usually hash differently, so grouping them is the user's RAW+JPG switch, not this filter.

**What a dHash is.** The picture's cached thumbnail (at most 256 px) is shrunk to a 9 px grid, turned into grey with the
usual luma weights, and each row contributes one bit per horizontal neighbour (`left > right`). That is 8 rows × 8 bits =
64 bits. It is gradient-based, so a +10% brightness change gives the same hash, while a mirrored or unrelated picture
lands far away. Hamming distance is the number of differing bits.

**Cost and lifetime.** The first time the filter is used on a folder, every picture's hash is computed in the background
in chunks (the same pattern as the rating scan). A 500-picture folder costs one `make_thumb` per file, which is a cache
hit after the first time. The list stays usable and fills in as chunks arrive; while the scan runs the menu says
*Scanning…* and the toast reports the count when it finishes. The filter is **never persisted** — like shuffle it is a
per-run view state, so the next start is not silently hiding pictures.

**Grouping.** Exact groups identical hashes. Similar joins everything linked by a chain of hashes at most 12 bits
apart (union-find), so A~B and B~C stay one group even when A and C are 24 bits apart. The Similar search is multi-index
hashing (the 64-bit hash cut into 4 x 16-bit blocks, only nearby blocks compared and the exact distance checked after),
not every pair against every other: on this PC 100k synthetic hashes group in about 1.9 s instead of the old O(n²)
comparison (measure it with `cargo run --release -p nv-core --example dup_bench -- 100000`).

## Keep the best (duplicate cleanup)

**Where:** with *Exact duplicates* or *Similar pictures* on, **View > Similar pictures > Keep the best…** (the same
entry is in the toolbar's Show menu). It works on the group of the focused picture.

The window lists the whole group with the keeper first marked **KEEP**, the others **del**, and shows the keeper's
thumbnail, resolution, rating, file size and date. The keeper follows a rule you can change in the drop-down:

| Rule | It keeps |
|---|---|
| Resolution, rating, size, date (default) | the largest picture, then the best rated, then the largest file, then the newest |
| Highest rating first | the best rated, then the largest |
| Largest file first | the biggest file |
| Newest / Oldest first | by modification time |

Clicking a row in the list switches to *Manual* and keeps that row instead. The footer says what will happen
("Keeping X · deleting 2 pictures (2 files) · 12 MB"), and the check box offers **mark rejected** (`xmp:Rating` -1,
the same field the rating keys write) instead of deleting.

**Delete** (the default) moves the others to the Recycle Bin through the gallery's ordinary delete path, with their
`.xmp` / `.nuedit` files, and the whole batch is **one Ctrl+Z step**: one press brings every file back.

**RAW + JPG.** With pairs grouped (`Ctrl+Shift+G`) a pair is one row: the JPG's name and the RAW's, both sizes counted,
and keeping or deleting it acts on **both files**, so a cleanup can never split a pair. With pairs shown separately, a
RAW and its JPG in the same group are still put in one row for the same reason. A RAW hidden behind a JPG that is not
in the group is left alone and the window says so.

**Not in v1:** no cross-folder cleanup, no automatic cleanup of every group at once (one group at a time, with the
preview), and no colour-histogram or pHash hybrid.

## Contact sheet

**Where:** **More > Make a contact sheet (PNG)**, next to *Make a PDF*, and **Tools > Make a contact sheet…**. It uses the
selected pictures (or the pictures in selected folders); with nothing selected, it uses this folder. The dialog offers
2–8 columns (default 4), a 96–256 px cell (default 160) and file-name captions (on by default). The PNG is written beside
the pictures as `<folder or first selected>_sheet.png`; `fileops::unique_path` numbers a second one as `_sheet (2).png`.

**Layout.** 8 px margin and gap; a square picture box per cell with the picture letterboxed inside (aspect ratio kept); a
22 px caption strip below when captions are on, the file name drawn by the same white-with-shadow GDI text the
watermark tools use. An odd last row just stops — no empty cells are drawn. The background is the current skin's tile
colour.

**Why PNG and not PDF.** `pdf_make` has no text or multi-image layout machinery (no font object exists in it), and a
printable PNG needs no new format code: print it with the existing print flow. A PDF contact sheet is the listed
follow-up, not part of v1.

**Detail.** Cells come from the cached thumbnail (at most 256 px), so the sheet is fast even on a whole folder; the fine
detail follows the thumbnail, not the original file. That is stated in the dialog too.

Nothing here writes behind your back: the finder only reads the cache, and the sheet is a new file you asked for (the
"a new file next to the picture" row in `docs/TRUST.md`).
