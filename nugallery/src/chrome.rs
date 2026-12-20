//! Where the panels and toolbar buttons are. A pure function of the window size, the DPI and which panels are shown, used
//! by drawing and by mouse hit-testing alike, so what you see is what you click.

use crate::columns::Col;
use crate::gfx::contains;
use nv_core::folder::SortKey;

pub const TOP_H: f32 = 44.0;
pub const LEFT_W: f32 = 300.0;
pub const RIGHT_W: f32 = 360.0;
pub const BTN: f32 = 34.0;
pub const PAD: f32 = 8.0;
/// The gap between two buttons of the toolbar (and between a button and a box).
pub const GAP: f32 = 4.0;
/// Room at each side of a button's text: the same on both sides, whatever the language.
pub const BTN_PAD: f32 = 8.0;
/// Pointer within this many (logical) pixels of the window edge brings the panel there.
pub const EDGE_ZONE: f32 = 5.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Btn {
    Prev,
    Next,
    Back,
    Forward,
    Up,
    Sort,
    Show,
    /// Inside the search box's left end: where to search, and its menu (with the advanced search).
    Scope,
    ViewThumbs,
    ViewDetails,
    ViewList,
    Tools,
    PinTop,
    PinLeft,
    PinRight,
}

#[derive(Clone, Copy, Default, Debug)]
pub struct Panels {
    pub top_open: bool,
    pub left_open: bool,
    pub right_open: bool,
    pub pin_top: bool,
    pub pin_left: bool,
    pub pin_right: bool,
    /// Height of the menu bar while it shows: the toolbar and the side panels are pushed down by it instead of being covered.
    pub top_inset: f32,
}

impl Panels {
    pub fn top_shown(&self) -> bool {
        self.top_open || self.pin_top
    }
    pub fn left_shown(&self) -> bool {
        self.left_open || self.pin_left
    }
    pub fn right_shown(&self) -> bool {
        self.right_open || self.pin_right
    }
}

#[derive(Clone, Debug)]
pub struct Chrome {
    pub top: Option<[f32; 4]>,
    pub left: Option<[f32; 4]>,
    pub right: Option<[f32; 4]>,
    /// Where the items live: the window minus the panels that are pinned (open-but-unpinned panels float over it).
    pub area: [f32; 4],
    pub buttons: Vec<(Btn, [f32; 4])>,
    pub path_box: [f32; 4],
    pub search_box: [f32; 4],
}

impl Chrome {
    pub fn button_at(&self, x: f32, y: f32) -> Option<Btn> {
        self.buttons.iter().find(|(_, r)| contains(*r, x, y)).map(|(b, _)| *b)
    }

    pub fn rect_of(&self, b: Btn) -> Option<[f32; 4]> {
        self.buttons.iter().find(|(k, _)| *k == b).map(|(_, r)| *r)
    }

    /// Is the point on any visible panel or the toolbar?
    pub fn over_panel(&self, x: f32, y: f32) -> bool {
        [self.top, self.left, self.right].into_iter().flatten().any(|r| contains(r, x, y))
    }
}

/// Most the search area may take (scope button + box): the address box keeps the rest.
const SEARCH_MAX: f32 = 280.0;

/// The small font of the toolbar's worded buttons.
fn small(d: f32) -> i32 {
    (13.0 * d).round() as i32
}

/// The width a button with a text needs: the text measured at the small font plus the same padding on both
/// sides, and never less than a square button (the icon ones).
fn word_width(text: &str, d: f32) -> f32 {
    (nv_win::text::measure(text, small(d)) as f32 + 2.0 * BTN_PAD * d).max(BTN * d)
}

/// The widest the Sort button's label gets (any sort key or column, in the language in force): the toolbar is laid
/// out before the current sort is known, so the button must fit the widest one and never cut it.
fn sort_width(d: f32) -> f32 {
    let font = small(d);
    let mut widest = 0;
    for k in SortKey::ALL {
        widest = widest.max(nv_win::text::measure(&format!("{} ▾", nv_text::tr(k.label())), font));
    }
    for c in Col::ALL {
        widest = widest.max(nv_win::text::measure(&format!("{} ▾", nv_text::tr(c.label())), font));
    }
    (widest as f32 + 2.0 * BTN_PAD * d).max(BTN * d)
}

/// The widest the Show button's label gets ("Show ▾" or "Show • ▾" when a Show or a criteria narrows the list).
fn show_width(d: f32) -> f32 {
    let font = small(d);
    let plain = nv_win::text::measure(&format!("{} ▾", nv_text::tr("Show")), font);
    let marked = nv_win::text::measure(&format!("{} • ▾", nv_text::tr("Show")), font);
    (plain.max(marked) as f32 + 2.0 * BTN_PAD * d).max(BTN * d)
}

/// The scope button is as wide as its longest label needs (every scope, in the language in force), so no text is
/// ever cut - Thai is often wider than English.
fn scope_width(d: f32) -> f32 {
    let font = small(d);
    let widest = crate::search::Scope::ALL
        .iter()
        .map(|s| nv_win::text::measure(&format!("{} ▾", nv_text::tr(s.short())), font))
        .max()
        .unwrap_or(0) as f32;
    (widest + 2.0 * BTN_PAD * d).clamp(44.0 * d, 130.0 * d)
}

pub fn layout(w: f32, h: f32, d: f32, p: &Panels) -> Chrome {
    let top_h = TOP_H * d;
    let oy = p.top_inset.max(0.0);
    let top = p.top_shown().then_some([0.0, oy, w, oy + top_h]);
    // Side panels start under the toolbar when it is shown, so the two never overlap.
    let side_top = if p.top_shown() { oy + top_h } else { oy };
    let left_w = (LEFT_W * d).min(w * 0.4);
    let right_w = (RIGHT_W * d).min(w * 0.45);
    let left = p.left_shown().then_some([0.0, side_top, left_w, h]);
    let right = p.right_shown().then_some([w - right_w, side_top, w, h]);

    let area = [
        if p.pin_left { left_w } else { 0.0 },
        if p.pin_top { top_h } else { 0.0 },
        if p.pin_right { w - right_w } else { w },
        h,
    ];

    let mut buttons = Vec::new();
    let (mut path_box, mut search_box) = ([0.0; 4], [0.0; 4]);
    if top.is_some() {
        let (b, pad, gap) = (BTN * d, PAD * d, GAP * d);
        // Every button of the bar is this tall, and every gap between two of them (or a box) is `GAP`.
        let (y0, y1) = (oy + (top_h - b) / 2.0, oy + (top_h + b) / 2.0);
        let mut x = pad;
        let pin_w = word_width(&nv_text::tr("Pin"), d);
        buttons.push((Btn::PinTop, [x, y0, x + pin_w, y1]));
        x += pin_w + gap;
        for k in [Btn::Prev, Btn::Next, Btn::Back, Btn::Forward, Btn::Up] {
            buttons.push((k, [x, y0, x + b, y1]));
            x += b + gap;
        }
        let left_end = x;
        // Right group, from the right edge inwards.
        let mut r = w - pad;
        let tools_w = word_width(&format!("{} ▾", nv_text::tr("Tools")), d);
        buttons.push((Btn::Tools, [r - tools_w, y0, r, y1]));
        r -= tools_w + gap;
        // A window too narrow for everything drops a button instead of drawing it over its neighbour (the address
        // box keeps its 80 to the left of the right group).
        let fits = |r: f32, width: f32| r - width >= left_end + 80.0 * d + gap;
        for k in [Btn::ViewList, Btn::ViewDetails, Btn::ViewThumbs] {
            if fits(r, b) {
                buttons.push((k, [r - b, y0, r, y1]));
            }
            r -= b + gap;
        }
        let show_w = show_width(d);
        if fits(r, show_w) {
            buttons.push((Btn::Show, [r - show_w, y0, r, y1]));
        }
        r -= show_w + gap;
        let sort_w = sort_width(d);
        if fits(r, sort_w) {
            buttons.push((Btn::Sort, [r - sort_w, y0, r, y1]));
        }
        r -= sort_w + gap;
        // The search area (the scope button at the box's left end and the box) takes what is left, up to
        // SEARCH_MAX; the address box keeps 80 beside it.
        let scope_w = scope_width(d);
        let room = r - left_end - 80.0 * d - gap;
        let search_w = if room < 80.0 * d + scope_w { 0.0 } else { room.min(SEARCH_MAX * d) };
        if search_w > 0.0 {
            buttons.push((Btn::Scope, [r - search_w, y0, r - search_w + scope_w, y1]));
            search_box = [r - search_w + scope_w, y0, r, y1];
            r -= search_w + gap;
        }
        path_box = [left_end, y0, r.max(left_end + 80.0 * d), y1];
    }
    if let Some(l) = left {
        let pw = 40.0 * d;
        buttons.push((Btn::PinLeft, [l[2] - pw - 6.0 * d, l[1] + 4.0 * d, l[2] - 6.0 * d, l[1] + 28.0 * d]));
    }
    if let Some(r) = right {
        let pw = 40.0 * d;
        buttons.push((Btn::PinRight, [r[2] - pw - 6.0 * d, r[1] + 4.0 * d, r[2] - 6.0 * d, r[1] + 28.0 * d]));
    }
    Chrome { top, left, right, area, buttons, path_box, search_box }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_shown_means_the_whole_window_is_for_the_items() {
        let c = layout(1920.0, 1080.0, 1.0, &Panels::default());
        assert!(c.top.is_none() && c.left.is_none() && c.right.is_none());
        assert_eq!(c.area, [0.0, 0.0, 1920.0, 1080.0]);
        assert!(c.buttons.is_empty());
    }

    #[test]
    fn open_panels_float_and_pinned_panels_dock() {
        let open = Panels { top_open: true, left_open: true, right_open: true, ..Default::default() };
        let c = layout(1920.0, 1080.0, 1.0, &open);
        assert!(c.top.is_some() && c.left.is_some() && c.right.is_some());
        assert_eq!(c.area, [0.0, 0.0, 1920.0, 1080.0], "floating panels cover the items");
        let pinned = Panels { pin_top: true, pin_left: true, pin_right: true, ..Default::default() };
        let c = layout(1920.0, 1080.0, 1.0, &pinned);
        assert_eq!(c.area, [LEFT_W, TOP_H, 1920.0 - RIGHT_W, 1080.0]);
        assert_eq!(c.left.unwrap()[1], TOP_H, "side panels start under the toolbar");
    }

    #[test]
    fn toolbar_buttons_fit_and_do_not_overlap() {
        for (w, d) in [(1600.0, 1.0), (1280.0, 1.0), (1280.0, 1.5), (800.0, 1.0), (800.0, 1.5), (1920.0, 1.0)] {            let c = layout(w, 800.0, d, &Panels { top_open: true, ..Default::default() });
            let mut rects: Vec<[f32; 4]> = c.buttons.iter().map(|(_, r)| *r).collect();
            rects.push(c.path_box);
            if c.search_box[2] > c.search_box[0] {
                rects.push(c.search_box);
            }
            for (i, a) in rects.iter().enumerate() {
                assert!(a[0] >= 0.0 && a[2] <= w && a[2] > a[0], "{a:?} in {w}");
                for b in &rects[i + 1..] {
                    assert!(a[2] <= b[0] + 0.5 || b[2] <= a[0] + 0.5, "overlap {a:?} / {b:?} at {w}");
                }
            }
            assert!(c.path_box[2] - c.path_box[0] >= 80.0 * d);
            // The scope button is as wide as its widest label (any scope, any language) needs.
            if let Some(scope) = c.rect_of(Btn::Scope) {
                let font = (13.0 * d).round() as i32;
                for s in crate::search::Scope::ALL {
                    let text_w = nv_win::text::measure(&format!("{} ▾", nv_text::tr(s.short())), font) as f32;
                    assert!(text_w + 8.0 * d <= scope[2] - scope[0], "the {} label ({text_w} px) is cut in {} px at {w} x {d}", s.id(), scope[2] - scope[0]);
                }
                assert!(c.search_box[2] - c.search_box[0] >= 80.0 * d, "the box keeps room to type at {w} x {d}");
            }
        }
    }

    #[test]
    fn a_worded_button_fits_its_text() {
        for d in [1.0f32, 1.25, 1.5, 2.0] {
            let c = layout(1920.0, 900.0, d, &Panels { top_open: true, ..Default::default() });
            let font = small(d);
            let check = |b: Btn, text: &str| {
                let rc = c.rect_of(b).unwrap_or_else(|| panic!("{b:?} is there at {d}"));
                let tw = nv_win::text::measure(text, font) as f32;
                assert!(rc[2] - rc[0] >= tw + 2.0 * BTN_PAD * d - 0.01, "{b:?}: '{text}' is {tw} px in {} px at {d}", rc[2] - rc[0]);
            };
            check(Btn::PinTop, &nv_text::tr("Pin"));
            check(Btn::Tools, &format!("{} ▾", nv_text::tr("Tools")));
            check(Btn::Show, &format!("{} • ▾", nv_text::tr("Show")));
            for k in SortKey::ALL {
                check(Btn::Sort, &format!("{} ▾", nv_text::tr(k.label())));
            }
            for col in Col::ALL {
                check(Btn::Sort, &format!("{} ▾", nv_text::tr(col.label())));
            }
        }
    }

    #[test]
    fn every_button_of_the_bar_has_the_same_height_and_the_same_gaps() {
        for (w, d) in [(1600.0f32, 1.0f32), (2400.0, 1.25), (2880.0, 1.5), (3840.0, 2.0)] {
            let c = layout(w, 900.0, d, &Panels { top_open: true, ..Default::default() });
            let y0 = c.rect_of(Btn::Prev).unwrap()[1];
            let mut units: Vec<[f32; 4]> = c.buttons.iter().filter(|(b, r)| *b != Btn::Scope && (r[1] - y0).abs() < 0.01).map(|(_, r)| *r).collect();
            units.push(c.path_box);
            match c.rect_of(Btn::Scope) {
                // The scope button and the box are one unit (the button sits at the box's left end).
                Some(s) => units.push([s[0], s[1], c.search_box[2], s[3]]),
                None if c.search_box[2] > c.search_box[0] => units.push(c.search_box),
                None => {}
            }
            units.sort_by(|a, b| a[0].partial_cmp(&b[0]).unwrap());
            for u in &units {
                assert!((u[3] - u[1] - BTN * d).abs() < 0.01, "the height of {u:?} at {w} x {d}");
            }
            for pair in units.windows(2) {
                let (gap, want) = (pair[1][0] - pair[0][2], GAP * d);
                assert!((gap - want).abs() < 0.01, "gap {gap} between {:?} and {:?} at {w} x {d}", pair[0], pair[1]);
            }
        }
    }

    #[test]
    fn the_menu_bar_pushes_the_toolbar_and_the_side_panels_down() {
        let open = Panels { top_open: true, left_open: true, ..Default::default() };
        let plain = layout(1600.0, 900.0, 1.0, &open);
        let pushed = layout(1600.0, 900.0, 1.0, &Panels { top_inset: 28.0, ..open });
        assert_eq!(pushed.top.unwrap()[1], plain.top.unwrap()[1] + 28.0);
        assert_eq!(pushed.left.unwrap()[1], plain.left.unwrap()[1] + 28.0);
        for (a, b) in plain.buttons.iter().zip(&pushed.buttons) {
            assert!((b.1[1] - a.1[1] - 28.0).abs() < 0.01 && (b.1[3] - a.1[3] - 28.0).abs() < 0.01, "{:?}", a.0);
        }
        assert!((pushed.path_box[1] - plain.path_box[1] - 28.0).abs() < 0.01);
    }

    #[test]
    fn buttons_are_found_by_position() {
        let c = layout(1600.0, 900.0, 1.0, &Panels { top_open: true, left_open: true, ..Default::default() });
        let up = c.rect_of(Btn::Up).unwrap();
        assert_eq!(c.button_at((up[0] + up[2]) / 2.0, (up[1] + up[3]) / 2.0), Some(Btn::Up));
        assert!(c.over_panel(10.0, 10.0) && c.over_panel(10.0, 500.0) && !c.over_panel(900.0, 500.0));
        assert!(c.rect_of(Btn::PinLeft).is_some() && c.rect_of(Btn::PinRight).is_none());
    }

    #[test]
    fn the_scope_button_sits_at_the_search_boxs_left_end() {
        let c = layout(1600.0, 800.0, 1.0, &Panels { top_open: true, ..Default::default() });
        let scope = c.rect_of(Btn::Scope).expect("a scope button");
        assert!((scope[1] - c.search_box[1]).abs() < 0.01 && (scope[3] - c.search_box[3]).abs() < 0.01);
        assert!(scope[2] <= c.search_box[0] + 0.01, "the box starts where the button ends");
        assert!(c.search_box[2] - c.search_box[0] >= 80.0, "the box keeps room to type");
        // A window too narrow for both keeps neither (the path box matters more).
        let tiny = layout(760.0, 500.0, 1.0, &Panels { top_open: true, ..Default::default() });
        assert!(tiny.rect_of(Btn::Scope).is_none() || tiny.search_box[2] - tiny.search_box[0] >= 80.0);
    }
}
