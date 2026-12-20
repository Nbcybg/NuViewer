//! The advanced search dialog (Ctrl+Shift+F, the Edit menu, the scope button): every box the search can ask for, in two
//! columns so it fits a 1280x720 window. It only collects the choices into a `Criteria`; `search.rs` runs it. A box
//! that cannot be read says so at the bottom and the dialog stays open. Opening it again shows the criteria in force
//! (kept for this run only).

use crate::app::App;
use crate::search::Scope;
use nv_core::criteria::{parse_date, parse_extensions, parse_fps, parse_length, parse_size, Criteria, DateBound, Kind, LabelChoice, Shape, TextError};
use nv_core::xmp::Label;
use nv_win::ui::{Form, ID_CANCEL};

const WHERE: u16 = 10;
const NAME: u16 = 11;
const NOT_NAME: u16 = 12;
const EXT: u16 = 13;
const SIZE_FROM: u16 = 30;
const SIZE_TO: u16 = 31;
const DATE_FROM: u16 = 32;
const DATE_TO: u16 = 33;
const W_FROM: u16 = 34;
const W_TO: u16 = 35;
const H_FROM: u16 = 36;
const H_TO: u16 = 37;
const SHAPE: u16 = 38;
const RATING: u16 = 40;
const LABEL: u16 = 41;
const TAGS: u16 = 42;
const NO_TAGS: u16 = 43;
const LEN_FROM: u16 = 44;
const LEN_TO: u16 = 45;
const FPS_FROM: u16 = 46;
const FPS_TO: u16 = 47;
const CODEC: u16 = 48;
const ERROR: u16 = 50;
const SEARCH: u16 = 60;
const CLEAR: u16 = 61;

/// The kind check boxes, in the order they are laid out.
const KINDS: [(u16, Kind); 7] = [(20, Kind::Picture), (21, Kind::Raw), (22, Kind::Video), (23, Kind::Sound), (24, Kind::Document), (25, Kind::Model), (26, Kind::Folder)];

// The dialog's one grid, in logical units (the form scales them by the dpi). Two equal columns; inside a group a
// label sits at LABEL_X, the first box at BOX_X, the "To" before the second box at TO_X, and the second box at
// BOX2_X with BOX2_W width. Rows are ROW apart, groups GROUP_GAP apart, and both columns end at the same y.
const MARGIN: i32 = 16;
const COL_GAP: i32 = 16;
const LABEL_X: i32 = 12;
/// The label slot: everything up to the first box.
const LABEL_W: i32 = BOX_X - LABEL_X;

const BOX_X: i32 = 100;
const BOX_W: i32 = 88;
const TO_X: i32 = 190;
const TO_W: i32 = 32;

const BOX2_X: i32 = 224;
const BOX2_W: i32 = 100;
const WIDE_W: i32 = BOX2_X + BOX2_W - BOX_X;
const ROW: i32 = 28;
const ROW_H: i32 = 24;
const CHECK_H: i32 = 22;
const HINT_H: i32 = 18;
/// From a group's top edge to its first row: below the caption, whose text reaches about 21 dips down
/// (the frame's caption is drawn `CAPTION_DROP` lower, see `crates/nv-win/src/ui.rs`).
const GROUP_TOP: i32 = 22;
const GROUP_BOTTOM: i32 = 8;
const GROUP_GAP: i32 = 10;
/// The top of the first group, under the Where row.
const TOP: i32 = 50;
const BTN_W: i32 = 96;
const BTN_H: i32 = 28;
const DIALOG_W: i32 = 720;
const DIALOG_H: i32 = 572;

/// What every left group holds: each row's height, and whether a hint follows it.
const LEFT_ROWS: [&[(i32, bool)]; 4] = [
    &[(ROW_H, false), (ROW_H, false)],                                                 // Name, Leave out
    &[(CHECK_H, false), (CHECK_H, false), (CHECK_H, false), (CHECK_H, false), (ROW_H, false)], // the kinds, Extensions
    &[(ROW_H, true)],                                                                 // Size
    &[(ROW_H, true)],                                                                 // Date
];
/// The right column's groups: picture size, rating / label / tags, video.
const RIGHT_ROWS: [&[(i32, bool)]; 3] = [
    &[(ROW_H, false), (ROW_H, false), (ROW_H, false)],   // Width, Height, Shape
    &[(ROW_H, false), (ROW_H, false), (CHECK_H, false)], // Rating / Label, Tags, Has no tags
    &[(ROW_H, true), (ROW_H, false), (ROW_H, false)],    // Length (with its hint), FPS, Codec
];

/// The height both columns share: from the first group to the error line, above the buttons.
fn column_height() -> i32 {
    let btn_y = DIALOG_H - MARGIN - BTN_H;
    let err_y = btn_y - 12 - 24;
    err_y - 12 - TOP
}


/// The height a group needs for its rows (each row's height, and whether a hint follows it).
fn group_h(rows: &[(i32, bool)]) -> i32 {
    let mut h = GROUP_TOP + GROUP_BOTTOM;
    for (i, (rh, hint)) in rows.iter().enumerate() {
        h += rh + if *hint { HINT_H } else { 0 };
        if i + 1 < rows.len() {
            h += ROW - rh;
        }
    }
    h
}

/// The top of every row of a group that starts at `top`.
fn row_tops(top: i32, rows: &[(i32, bool)]) -> Vec<i32> {
    let mut out = Vec::new();
    let mut y = top + GROUP_TOP;
    for (rh, hint) in rows {
        out.push(y);
        y += rh + if *hint { HINT_H } else { 0 } + (ROW - rh);
    }
    out
}

/// Group heights grown so that a column fills `total` exactly: the extra room is shared evenly (the last group
/// takes the rest), so no group is shorter than its rows and the two columns of the dialog end at the same y.
fn balanced(heights: &[i32], gap: i32, total: i32) -> Vec<i32> {
    let n = heights.len() as i32;
    let natural: i32 = heights.iter().sum::<i32>() + gap * (n - 1).max(0);
    let extra = (total - natural).max(0);
    let each = extra / n.max(1);
    heights.iter().enumerate().map(|(i, h)| h + each + if i as i32 == n - 1 { extra % n.max(1) } else { 0 }).collect()
}

fn words(text: &str) -> Vec<String> {
    text.split_whitespace().map(|w| w.to_string()).collect()
}

fn tags(text: &str) -> Vec<String> {
    text.split(',').map(|t| t.trim().to_string()).filter(|t| !t.is_empty()).collect()
}

/// A box that is empty means "any"; otherwise it is read.
fn opt<T>(text: &str, read: impl Fn(&str) -> Result<T, TextError>) -> Result<Option<T>, TextError> {
    if text.trim().is_empty() {
        Ok(None)
    } else {
        read(text).map(Some)
    }
}

fn number(text: &str) -> Result<u32, TextError> {
    text.trim().parse().map_err(|_| TextError { key: "search.bad_number", args: vec![text.trim().to_string()] })
}

/// The first letter in upper case, for a check box ("pictures" -> "Pictures"); the lower-case name stays in the
/// one-line description of the criteria. Languages without case are unchanged.
fn capitalised(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(c) => c.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// A day as the user typed it ("2025-06-01"), from seconds since 1970 in their zone.
fn day_text(secs: i64, offset: i32) -> String {
    let (y, m, d, _, _, _) = nv_core::batch::civil_from_unix(secs, offset);
    format!("{y:04}-{m:02}-{d:02}")
}

/// A box that could not be read: which control it is, and why.
type BoxError = (u16, TextError);

fn boxed<T>(id: u16, r: Result<T, TextError>) -> Result<T, BoxError> {
    r.map_err(|e| (id, e))
}

/// Everything in the dialog as a `Criteria`. The first box that cannot be read is the error, with its control.
fn criteria_from(f: &Form) -> Result<Criteria, BoxError> {
    let offset = nv_win::utc_offset_minutes();
    Ok(Criteria {
        name: words(&f.text(NAME)),
        not_name: words(&f.text(NOT_NAME)),
        kinds: KINDS.iter().filter(|(id, _)| f.is_checked(*id)).map(|(_, k)| *k).collect(),
        extensions: parse_extensions(&f.text(EXT)),
        size_from: boxed(SIZE_FROM, opt(&f.text(SIZE_FROM), parse_size))?,
        size_to: boxed(SIZE_TO, opt(&f.text(SIZE_TO), parse_size))?,
        modified_from: boxed(DATE_FROM, opt(&f.text(DATE_FROM), |t| parse_date(t, DateBound::From, offset)))?,
        modified_to: boxed(DATE_TO, opt(&f.text(DATE_TO), |t| parse_date(t, DateBound::To, offset)))?,
        width_from: boxed(W_FROM, opt(&f.text(W_FROM), number))?,
        width_to: boxed(W_TO, opt(&f.text(W_TO), number))?,
        height_from: boxed(H_FROM, opt(&f.text(H_FROM), number))?,
        height_to: boxed(H_TO, opt(&f.text(H_TO), number))?,
        shape: [Shape::Any, Shape::Landscape, Shape::Portrait, Shape::Square].get(f.combo_index(SHAPE)).copied().unwrap_or(Shape::Any),
        rating: match f.combo_index(RATING) {
            0 => None,
            n => Some((n as u8).min(5)),
        },
        label: match f.combo_index(LABEL) {
            0 => LabelChoice::Any,
            1 => LabelChoice::None,
            n => Label::ALL.get(n - 2).map(|l| LabelChoice::One(*l)).unwrap_or(LabelChoice::Any),
        },
        tags: tags(&f.text(TAGS)),
        no_tags: f.is_checked(NO_TAGS),
        length_from: boxed(LEN_FROM, opt(&f.text(LEN_FROM), parse_length))?,
        length_to: boxed(LEN_TO, opt(&f.text(LEN_TO), parse_length))?,
        fps_from: boxed(FPS_FROM, opt(&f.text(FPS_FROM), parse_fps))?,
        fps_to: boxed(FPS_TO, opt(&f.text(FPS_TO), parse_fps))?,
        codec: Some(f.text(CODEC).trim().to_string()).filter(|t| !t.is_empty()),
    })
}

/// The box a range that is the wrong way round is about (for the focus).
fn problem_box(c: &Criteria) -> Option<u16> {
    if matches!((c.size_from, c.size_to), (Some(a), Some(b)) if a > b) {
        return Some(SIZE_FROM);
    }
    if matches!((c.modified_from, c.modified_to), (Some(a), Some(b)) if a >= b) {
        return Some(DATE_FROM);
    }
    if matches!((c.width_from, c.width_to), (Some(a), Some(b)) if a > b) {
        return Some(W_FROM);
    }
    if matches!((c.height_from, c.height_to), (Some(a), Some(b)) if a > b) {
        return Some(H_FROM);
    }
    if matches!((c.length_from, c.length_to), (Some(a), Some(b)) if a > b) {
        return Some(LEN_FROM);
    }
    if matches!((c.fps_from, c.fps_to), (Some(a), Some(b)) if a > b) {
        return Some(FPS_FROM);
    }
    None
}

// The form is a plain Win32 window: the focus and the selection of a box are its own messages (nv_win's Form
// gives the control, not a focus call).
extern "system" {
    fn SetFocus(hwnd: *mut core::ffi::c_void) -> *mut core::ffi::c_void;
    fn SendMessageW(hwnd: *mut core::ffi::c_void, msg: u32, wparam: usize, lparam: isize) -> isize;
}

/// Put the keyboard in `id` and select what is in it (the error is about that text).
fn focus_box(f: &Form, id: u16) {
    let Some(h) = f.control(id) else { return };
    unsafe {
        SetFocus(h.0);
        SendMessageW(h.0, 0x00B1 /* EM_SETSEL */, 0, -1);
    }
}

impl App {
    /// Ctrl+Shift+F / the menus: the advanced search dialog, showing the criteria in force.
    pub fn advanced_search(&mut self) {
        let c = self.search.last_criteria.clone();
        let offset = nv_win::utc_offset_minutes();
        let Ok(form) = Form::new("Advanced search", DIALOG_W, DIALOG_H) else { return };
        // One grid for the whole dialog: two equal columns, and inside a group the same label slot, box, "To"
        // slot and second box everywhere (see the constants above).
        let cw = (DIALOG_W - 2 * MARGIN - COL_GAP) / 2;
        let (lx, rx) = (MARGIN, MARGIN + cw + COL_GAP);
        // Where: a row of its own across the dialog, the label on the left column's grid and the box at BOX_X.
        form.label(lx + LABEL_X, 20, 80, 18, "Where");
        let where_items: Vec<String> = Scope::ALL.iter().map(|s| nv_text::tr(s.label()).into_owned()).collect();
        let where_refs: Vec<&str> = where_items.iter().map(|s| s.as_str()).collect();
        form.combo(WHERE, lx + BOX_X, 16, DIALOG_W - MARGIN - (lx + BOX_X), 200, &where_refs, Scope::ALL.iter().position(|s| *s == self.search.scope).unwrap_or(0));
        let top = TOP;
        // The bottom line: the buttons, with "Empty means any" beside them; the error above it.
        let btn_y = DIALOG_H - MARGIN - BTN_H;
        let err_y = btn_y - 12 - 24;
        // Both columns end here: the groups share the height that is left.
        let col_h = column_height();
        let lh = balanced(&LEFT_ROWS.iter().map(|r| group_h(r)).collect::<Vec<_>>(), GROUP_GAP, col_h);
        let rh = balanced(&RIGHT_ROWS.iter().map(|r| group_h(r)).collect::<Vec<_>>(), GROUP_GAP, col_h);

        // Left column: name, types, size, date.
        let mut y = top;
        form.group(lx, y, cw, lh[0], "Name");
        let t = row_tops(y, LEFT_ROWS[0]);
        form.label(lx + LABEL_X, t[0] + 3, LABEL_W, 18, "Name");
        form.edit(NAME, lx + BOX_X, t[0], WIDE_W, ROW_H, &c.name.join(" "));
        form.label(lx + LABEL_X, t[1] + 3, LABEL_W, 18, "Leave out");
        form.edit(NOT_NAME, lx + BOX_X, t[1], WIDE_W, ROW_H, &c.not_name.join(" "));
        y += lh[0] + GROUP_GAP;

        form.group(lx, y, cw, lh[1], "Type");
        let t = row_tops(y, LEFT_ROWS[1]);
        for (i, (id, kind)) in KINDS.iter().enumerate() {
            let (col, row) = (i % 2, i / 2);
            form.check(*id, lx + LABEL_X + col as i32 * 160, t[row], 150, CHECK_H, &capitalised(kind.label()), c.kinds.contains(kind));
        }
        form.label(lx + LABEL_X, t[4] + 3, LABEL_W, 18, "Extensions");
        form.edit(EXT, lx + BOX_X, t[4], WIDE_W, ROW_H, &c.extensions.join(", "));
        y += lh[1] + GROUP_GAP;

        form.group(lx, y, cw, lh[2], "Size");
        let t = row_tops(y, LEFT_ROWS[2]);
        form.label(lx + LABEL_X, t[0] + 3, LABEL_W, 18, "From");
        form.edit(SIZE_FROM, lx + BOX_X, t[0], BOX_W, ROW_H, &c.size_from.map(nv_core::criteria::size_text).unwrap_or_default());
        form.label(lx + TO_X, t[0] + 3, TO_W, 18, "To");
        form.edit(SIZE_TO, lx + BOX2_X, t[0], BOX2_W, ROW_H, &c.size_to.map(nv_core::criteria::size_text).unwrap_or_default());
        // Examples, not words: the same text in every language (no keys), always under their row.
        form.hint(lx + LABEL_X, t[0] + ROW_H + 2, cw - 2 * LABEL_X, "10 MB, 1.5 GB");
        y += lh[2] + GROUP_GAP;

        form.group(lx, y, cw, lh[3], "Date");
        let t = row_tops(y, LEFT_ROWS[3]);
        form.label(lx + LABEL_X, t[0] + 3, LABEL_W, 18, "From");
        form.edit(DATE_FROM, lx + BOX_X, t[0], BOX_W, ROW_H, &c.modified_from.map(|v| day_text(v, offset)).unwrap_or_default());
        form.label(lx + TO_X, t[0] + 3, TO_W, 18, "To");
        form.edit(DATE_TO, lx + BOX2_X, t[0], BOX2_W, ROW_H, &c.modified_to.map(|v| day_text(v - 1, offset)).unwrap_or_default());
        form.hint(lx + LABEL_X, t[0] + ROW_H + 2, cw - 2 * LABEL_X, "2026-06-01, 2026");

        // Right column: picture size, rating / label / tags, video.
        let mut y = top;
        form.group(rx, y, cw, rh[0], "Dimensions");
        let t = row_tops(y, RIGHT_ROWS[0]);
        form.label(rx + LABEL_X, t[0] + 3, LABEL_W, 18, "Width");
        form.edit(W_FROM, rx + BOX_X, t[0], BOX_W, ROW_H, &c.width_from.map(|v| v.to_string()).unwrap_or_default());
        form.label(rx + TO_X, t[0] + 3, TO_W, 18, "To");
        form.edit(W_TO, rx + BOX2_X, t[0], BOX2_W, ROW_H, &c.width_to.map(|v| v.to_string()).unwrap_or_default());
        form.label(rx + LABEL_X, t[1] + 3, LABEL_W, 18, "Height");
        form.edit(H_FROM, rx + BOX_X, t[1], BOX_W, ROW_H, &c.height_from.map(|v| v.to_string()).unwrap_or_default());
        form.label(rx + TO_X, t[1] + 3, TO_W, 18, "To");
        form.edit(H_TO, rx + BOX2_X, t[1], BOX2_W, ROW_H, &c.height_to.map(|v| v.to_string()).unwrap_or_default());
        form.label(rx + LABEL_X, t[2] + 3, LABEL_W, 18, "Shape");
        let shapes = ["Any", "Landscape", "Portrait", "Square"].map(|s| nv_text::tr(s).into_owned());
        let shape_refs: Vec<&str> = shapes.iter().map(|s| s.as_str()).collect();
        form.combo(SHAPE, rx + BOX_X, t[2], WIDE_W, 200, &shape_refs, [Shape::Any, Shape::Landscape, Shape::Portrait, Shape::Square].iter().position(|s| *s == c.shape).unwrap_or(0));
        y += rh[0] + GROUP_GAP;

        form.group(rx, y, cw, rh[1], "Rating");
        let t = row_tops(y, RIGHT_ROWS[1]);
        form.label(rx + LABEL_X, t[0] + 3, LABEL_W, 18, "Rating");
        // The number is the least, the plus says "at least": no words to translate.
        let rating_items = ["Any", "1+", "2+", "3+", "4+", "5+"].map(|s| nv_text::tr(s).into_owned());
        let rating_refs: Vec<&str> = rating_items.iter().map(|s| s.as_str()).collect();
        form.combo(RATING, rx + BOX_X, t[0], BOX_W, 200, &rating_refs, c.rating.map(|r| r as usize).unwrap_or(0));
        form.label(rx + TO_X, t[0] + 3, TO_W, 18, "Label");
        let mut labels = vec![nv_text::tr("Any").into_owned(), nv_text::tr("No label").into_owned()];
        labels.extend(Label::ALL.iter().map(|l| nv_text::tr(l.name()).into_owned()));
        let label_refs: Vec<&str> = labels.iter().map(|s| s.as_str()).collect();
        let label_index = match c.label {
            LabelChoice::Any => 0,
            LabelChoice::None => 1,
            LabelChoice::One(l) => Label::ALL.iter().position(|x| *x == l).map(|i| i + 2).unwrap_or(0),
        };
        form.combo(LABEL, rx + BOX2_X, t[0], BOX2_W, 200, &label_refs, label_index);
        form.label(rx + LABEL_X, t[1] + 3, LABEL_W, 18, "Tags");
        form.edit(TAGS, rx + BOX_X, t[1], WIDE_W, ROW_H, &c.tags.join(", "));
        form.check(NO_TAGS, rx + LABEL_X, t[2], WIDE_W, CHECK_H, "Has no tags", c.no_tags);
        y += rh[1] + GROUP_GAP;

        form.group(rx, y, cw, rh[2], "Video");
        let t = row_tops(y, RIGHT_ROWS[2]);
        form.label(rx + LABEL_X, t[0] + 3, LABEL_W, 18, "Length");
        form.edit(LEN_FROM, rx + BOX_X, t[0], BOX_W, ROW_H, &c.length_from.map(nv_core::criteria::length_text).unwrap_or_default());
        form.label(rx + TO_X, t[0] + 3, TO_W, 18, "To");
        form.edit(LEN_TO, rx + BOX2_X, t[0], BOX2_W, ROW_H, &c.length_to.map(nv_core::criteria::length_text).unwrap_or_default());
        form.hint(rx + LABEL_X, t[0] + ROW_H + 2, cw - 2 * LABEL_X, "1:30, 2m");
        form.label(rx + LABEL_X, t[1] + 3, LABEL_W, 18, "FPS");
        form.edit(FPS_FROM, rx + BOX_X, t[1], BOX_W, ROW_H, &c.fps_from.map(|v| v.to_string()).unwrap_or_default());
        form.label(rx + TO_X, t[1] + 3, TO_W, 18, "To");
        form.edit(FPS_TO, rx + BOX2_X, t[1], BOX2_W, ROW_H, &c.fps_to.map(|v| v.to_string()).unwrap_or_default());
        form.label(rx + LABEL_X, t[2] + 3, LABEL_W, 18, "Codec");
        form.edit(CODEC, rx + BOX_X, t[2], WIDE_W, ROW_H, c.codec.as_deref().unwrap_or(""));

        form.label_id(ERROR, MARGIN, err_y, DIALOG_W - 2 * MARGIN, 24, "");
        form.label(lx + LABEL_X, btn_y + (BTN_H - 18) / 2, 320, 18, "Empty means any");
        // The buttons end at the groups' right edge, with the same margin.
        form.button(SEARCH, DIALOG_W - MARGIN - 3 * BTN_W - 16, btn_y, BTN_W, BTN_H, "Search", true);
        form.button(CLEAR, DIALOG_W - MARGIN - 2 * BTN_W - 8, btn_y, BTN_W, BTN_H, "Clear", false);
        form.button(ID_CANCEL, DIALOG_W - MARGIN - BTN_W, btn_y, BTN_W, BTN_H, "Cancel", false);

        let mut chosen: Option<(Scope, Criteria)> = None;
        form.run(&mut |f: &Form, id: u16| match id {
            // Enter in a box comes as the default button, whichever id it has.
            SEARCH | nv_win::ui::ID_OK => {
                let c = match criteria_from(f) {
                    Ok(c) => c,
                    Err((box_id, e)) => {
                        f.set_text(ERROR, &e.text());
                        focus_box(f, box_id);
                        return false;
                    }
                };
                match c.problem_at(offset) {
                    Some(e) => {
                        f.set_text(ERROR, &e.text());
                        if let Some(box_id) = problem_box(&c) {
                            focus_box(f, box_id);
                        }
                        false
                    }
                    None => {
                        let scope = Scope::ALL.get(f.combo_index(WHERE)).copied().unwrap_or(Scope::Folder);
                        chosen = Some((scope, c));
                        true
                    }
                }
            }
            CLEAR => {
                for id in [NAME, NOT_NAME, EXT, SIZE_FROM, SIZE_TO, DATE_FROM, DATE_TO, W_FROM, W_TO, H_FROM, H_TO, TAGS, LEN_FROM, LEN_TO, FPS_FROM, FPS_TO, CODEC] {
                    f.set_text(id, "");
                }
                for (id, _) in KINDS {
                    f.set_checked(id, false);
                }
                f.set_checked(NO_TAGS, false);
                f.combo_set(SHAPE, 0);
                f.combo_set(RATING, 0);
                f.combo_set(LABEL, 0);
                f.set_text(ERROR, "");
                false
            }
            ID_CANCEL => true,
            _ => false,
        });
        if let Some((scope, c)) = chosen {
            self.search.last_criteria = c.clone();
            self.set_search_criteria(c);
            // The dialog is gone: the keyboard goes to list (the box, if it was open, closes with it), so the
            // arrows, Home / End and Enter work on the hits at once.
            self.active = None;
            self.choose_scope(scope);
            nv_win::invalidate(self.hwnd);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_group_is_as_tall_as_its_rows_and_hints() {
        assert_eq!(group_h(&[(ROW_H, false)]), GROUP_TOP + ROW_H + GROUP_BOTTOM);
        assert_eq!(group_h(&[(ROW_H, false), (ROW_H, false)]), GROUP_TOP + 2 * ROW_H + (ROW - ROW_H) + GROUP_BOTTOM);
        assert_eq!(group_h(&[(ROW_H, true)]), GROUP_TOP + ROW_H + HINT_H + GROUP_BOTTOM);
    }

    #[test]
    fn rows_sit_on_one_pitch() {
        let rows = [(ROW_H, false), (CHECK_H, true), (ROW_H, false)];
        let t = row_tops(100, &rows);
        assert_eq!(t[0], 100 + GROUP_TOP);
        assert_eq!(t[1] - t[0], ROW);
        assert_eq!(t[2] - t[1], ROW + HINT_H);
    }

    #[test]
    fn both_columns_fill_the_same_height() {
        let total = column_height();
        for col in [&LEFT_ROWS[..], &RIGHT_ROWS[..]] {
            let natural: Vec<i32> = col.iter().map(|r| group_h(r)).collect();
            let h = balanced(&natural, GROUP_GAP, total);
            assert_eq!(h.iter().sum::<i32>() + GROUP_GAP * (h.len() as i32 - 1), total, "a column fills its height exactly");
            for (grown, need) in h.iter().zip(&natural) {
                assert!(grown >= need, "a group ({grown}) is shorter than its rows ({need})");
            }
            // The extra room is shared evenly: every group but the last got the same, the last took the rest.
            let extra: Vec<i32> = h.iter().zip(&natural).map(|(g, n)| g - n).collect();
            assert!(extra[..extra.len() - 1].iter().all(|e| *e == extra[0]));
            assert!(extra[extra.len() - 1] >= extra[0] && extra[extra.len() - 1] - extra[0] < h.len() as i32);
            // Whatever a group got, its rows keep the same distance from its caption.
            assert!(GROUP_TOP >= 22, "the caption's text reaches about 21 dips below the frame's top");
            for r in col {
                assert_eq!(row_tops(0, r)[0], GROUP_TOP);
            }
        }
        // A column that already fills its height is left as it is.
        assert_eq!(balanced(&[100, 100], GROUP_GAP, 100), vec![100, 100]);
    }

    #[test]
    fn the_left_column_fits_in_the_shared_height() {
        // 82 + 166 + 72 + 72 + 3 x 10 = 422 of the 430 the two columns share.
        let left: i32 = LEFT_ROWS.iter().map(|r| group_h(r)).sum::<i32>() + GROUP_GAP * (LEFT_ROWS.len() as i32 - 1);
        assert_eq!(left, 422);
        assert!(left <= column_height(), "the left column needs {left} of {}", column_height());
    }

    /// A phrase as one language file shows it: the file's own text, else English, else the phrase itself
    /// (what `nv_text::tr` does).
    fn shown(map: &std::collections::HashMap<String, &'static str>, en: &std::collections::HashMap<String, &'static str>, phrase: &str) -> String {
        map.get(phrase).or_else(|| en.get(phrase)).map(|s| s.to_string()).unwrap_or_else(|| phrase.to_string())
    }

    #[test]
    fn every_label_fits_its_slot_in_every_language() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("crates").join("nv-text").join("lang");
        let mut langs: Vec<(String, std::collections::HashMap<String, &'static str>)> = Vec::new();
        for f in std::fs::read_dir(&dir).expect("the language folder") {
            let p = f.expect("an entry").path();
            if p.extension().and_then(|e| e.to_str()) != Some("txt") {
                continue;
            }
            let text = std::fs::read_to_string(&p).expect("a language file");
            langs.push((p.file_name().unwrap().to_string_lossy().into_owned(), nv_text::parse(&text)));
        }
        assert!(langs.len() >= 8, "every language file is checked (found {})", langs.len());
        let en = &langs.iter().find(|(n, _)| n == "en.txt").expect("en.txt").1;
        // What sits in each slot of the dialog's grid.
        let labels = ["Where", "Name", "Leave out", "Extensions", "From", "Width", "Height", "Shape", "Rating", "Tags", "Length", "FPS", "Codec"];
        let to = ["To", "Label"];
        let checks: [(&str, i32); 8] = [("Pictures", 150), ("Raw", 150), ("Video", 150), ("Sound", 150), ("Document", 150), ("Model", 150), ("Folder", 150), ("Has no tags", WIDE_W)];
        let font = 12; // the form's 9 pt font at 100 %: the slots scale with the dpi like the text
        for (name, map) in &langs {
            for p in labels {
                let w = nv_win::text::measure(&shown(map, en, p), font);
                assert!(w <= LABEL_W, "{name}: '{p}' is {w} px in the {LABEL_W} px label slot");
            }
            for p in to {
                let w = nv_win::text::measure(&shown(map, en, p), font);
                assert!(w <= TO_W, "{name}: '{p}' is {w} px in the {TO_W} px slot");
            }
            for (p, slot) in checks {
                let w = nv_win::text::measure(&shown(map, en, p), font);
                assert!(w <= slot, "{name}: '{p}' is {w} px in its {slot} px check box");
            }
        }
    }
}
