//! The columns of NuGallery's details view: which ones there are, which are shown, and where each one goes.
//! Pure tables and arithmetic (no window, no drawing): `draw.rs` draws what `layout` says and the header hits use it too,
//! so what is drawn and what is clicked can never disagree.

use nv_core::folder::SortKey;

/// One column of the details view. The order of the variants is the order of their bit in `Columns` (a saved set
/// is a list of names, so it does not depend on it); `Col::ORDER` is the order they are laid out in.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Col {
    Name,
    Folder,
    Size,
    Type,
    Modified,
    Dimensions,
    Length,
    Fps,
    Frames,
    Codec,
    Rating,
    Tags,
}

/// How a column's text sits in its box.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Align {
    /// From the left edge (a name, a type, a date).
    Left,
    /// Against the right edge (a number).
    Right,
    /// Around an alignment point: what comes before it ends there, what comes after it starts there (a
    /// dimension's "×", the decimal point of an fps, the seconds of a length).
    Point,
}

impl Col {
    pub const ALL: [Col; 12] = [Col::Name, Col::Folder, Col::Size, Col::Type, Col::Modified, Col::Dimensions, Col::Length, Col::Fps, Col::Frames, Col::Codec, Col::Rating, Col::Tags];
    /// The details view's order: the file name and its type first, then the numbers, so a row reads
    /// "name  type  size  date" and a number is never glued to the text after it.
    pub const ORDER: [Col; 12] = [Col::Name, Col::Folder, Col::Type, Col::Size, Col::Modified, Col::Dimensions, Col::Length, Col::Fps, Col::Frames, Col::Codec, Col::Rating, Col::Tags];

    pub fn index(self) -> usize {
        self as usize
    }

    /// The name in `gallery.ini` and on the test line.
    pub fn id(self) -> &'static str {
        match self {
            Col::Name => "name",
            Col::Folder => "folder",
            Col::Size => "size",
            Col::Type => "type",
            Col::Modified => "modified",
            Col::Dimensions => "dimensions",
            Col::Length => "length",
            Col::Fps => "fps",
            Col::Frames => "frames",
            Col::Codec => "codec",
            Col::Rating => "rating",
            Col::Tags => "tags",
        }
    }

    pub fn from_id(s: &str) -> Option<Col> {
        let s = s.trim().to_ascii_lowercase();
        Col::ALL.into_iter().find(|c| c.id() == s)
    }

    /// The header text (an English phrase, translated where it is drawn).
    pub fn label(self) -> &'static str {
        match self {
            Col::Name => "Name",
            Col::Folder => "Folder",
            Col::Size => "Size",
            Col::Type => "Type",
            Col::Modified => "Modified",
            Col::Dimensions => "Dimensions",
            Col::Length => "Length",
            Col::Fps => "FPS",
            Col::Frames => "Frames",
            Col::Codec => "Codec",
            Col::Rating => "Rating",
            Col::Tags => "Tags",
        }
    }

    /// The width it asks for, in logical pixels (Tags may grow, see `max_width`). Wide enough for the longest
    /// normal value the column shows at any dpi - measured in the tests, not guessed.
    pub fn width(self) -> f32 {
        match self {
            Col::Name => 180.0, // the minimum: the name takes what is left
            Col::Folder => 160.0,
            Col::Type => 64.0,
            Col::Size => 88.0,
            Col::Modified => 132.0,
            Col::Dimensions => 112.0,
            Col::Length => 72.0,
            Col::Fps => 68.0,
            Col::Frames => 76.0,
            Col::Codec => 76.0,
            Col::Rating => 88.0,
            Col::Tags => 120.0,
        }
    }

    /// The most it may grow to when there is spare room (only Tags takes spare room).
    pub fn max_width(self) -> f32 {
        match self {
            Col::Tags => 260.0,
            c => c.width(),
        }
    }

    /// How the text of this column sits in its box.
    pub fn align(self) -> Align {
        match self {
            Col::Size | Col::Frames => Align::Right,
            Col::Dimensions | Col::Length | Col::Fps => Align::Point,
            _ => Align::Left,
        }
    }

    pub fn right(self) -> bool {
        self.align() == Align::Right
    }

    /// Where the alignment point of a `Point` column sits, in logical pixels from the left of its text room: far
    /// enough right for the widest text that ends there and far enough left for the widest that starts there
    /// (the tests measure both at every dpi).
    pub fn point_at(self) -> f32 {
        match self {
            Col::Dimensions => 44.0,
            Col::Fps => 24.0,
            Col::Length => 44.0,
            _ => 0.0,
        }
    }

    /// A value split around its alignment point: (what ends at the point, the point itself, what starts after
    /// it). A column without a point, or a text without one, gives the whole text first.
    pub fn at_point(self, text: &str) -> (&str, &str, &str) {
        match self {
            Col::Dimensions => match text.find('\u{00d7}') {
                Some(i) => (&text[..i], "\u{00d7}", &text[i + '\u{00d7}'.len_utf8()..]),
                None => (text, "", ""),
            },
            Col::Fps | Col::Length => match text.rfind('.') {
                Some(i) => (&text[..i], ".", &text[i + 1..]),
                None => (text, "", ""),
            },
            _ => (text, "", ""),
        }
    }

    /// Can it only be shown with facts read from the file (so the details view must start the reader)?
    pub fn needs_facts(self) -> bool {
        matches!(self, Col::Dimensions | Col::Length | Col::Fps | Col::Frames | Col::Codec | Col::Tags)
    }

    /// The plain folder sort it is the same as, if any (`SortKey` is shared with the viewer and stays as it is).
    pub fn base_key(self) -> Option<SortKey> {
        match self {
            Col::Name => Some(SortKey::Name),
            Col::Size => Some(SortKey::Size),
            Col::Type => Some(SortKey::Type),
            Col::Modified => Some(SortKey::Modified),
            _ => None,
        }
    }

    /// Which column gives up its room last when the window is narrow: the higher, the longer it stays.
    /// The order the design asks for: Tags goes first ... Size last, and Folder (only there when it means
    /// something) stays even longer.
    fn keep_rank(self) -> u8 {
        match self {
            Col::Tags => 0,
            Col::Codec => 1,
            Col::Frames => 2,
            Col::Fps => 3,
            Col::Rating => 4,
            Col::Length => 5,
            Col::Dimensions => 6,
            Col::Type => 7,
            Col::Modified => 8,
            Col::Size => 9,
            Col::Folder => 10,
            Col::Name => u8::MAX,
        }
    }
}

/// The gallery's sort key: the shared folder key, or a details column on top of it. `nv_core::folder::SortKey` is
/// shared with the viewer and stays as it is; a menu line carries either.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum GallerySort {
    Key(SortKey),
    Column(Col),
}

/// Which columns are shown (a bit per column). Name is always one of them: `set(Col::Name, false)` does nothing.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Columns(u32);

impl Default for Columns {
    fn default() -> Self {
        Self::default_set()
    }
}

impl Columns {
    /// The columns a fresh `gallery.ini` (or "Default columns") shows: the ones the user asked for; Rating is off.
    pub fn default_set() -> Columns {
        let mut c = Columns(0);
        for col in [Col::Name, Col::Folder, Col::Size, Col::Type, Col::Modified, Col::Dimensions, Col::Length, Col::Fps, Col::Frames, Col::Codec, Col::Tags] {
            c = c.set(col, true);
        }
        c
    }

    pub fn all() -> Columns {
        let mut c = Columns(0);
        for col in Col::ALL {
            c = c.set(col, true);
        }
        c
    }

    /// Only the name (an old or hand-edited file may say nothing else).
    pub fn none() -> Columns {
        Columns(0).set(Col::Name, true)
    }

    pub fn has(self, col: Col) -> bool {
        self.0 & (1 << col.index()) != 0
    }

    pub fn set(self, col: Col, on: bool) -> Columns {
        if col == Col::Name {
            return Columns(self.0 | 1); // the name can't be switched off
        }
        if on {
            Columns(self.0 | (1 << col.index()))
        } else {
            Columns(self.0 & !(1 << col.index()))
        }
    }

    pub fn toggle(self, col: Col) -> Columns {
        self.set(col, !self.has(col))
    }

    /// The shown columns in column order.
    pub fn ids(self) -> Vec<Col> {
        Col::ALL.into_iter().filter(|c| self.has(*c)).collect()
    }

    /// "size,type,modified": what `gallery.ini` stores.
    pub fn names(self) -> String {
        self.ids().iter().map(|c| c.id()).collect::<Vec<_>>().join(",")
    }

    /// From "size,type,modified". Unknown names are ignored; the name is always in it.
    pub fn parse(text: &str) -> Columns {
        let mut c = Columns::none();
        for part in text.split(',') {
            if let Some(col) = Col::from_id(part) {
                c = c.set(col, true);
            }
        }
        c.set(Col::Name, true)
    }
}

/// Room for the icon before the name, from the left edge of the area.
pub const NAME_INDENT: f32 = 52.0;
/// The name never gets less than this (unless the window itself is narrower).
pub const NAME_MIN: f32 = 180.0;
/// Free space kept between two column texts: a column's own text keeps half of it from its box edge, so two boxes
/// one after the other keep 16 between the end of one text and the start of the next.
pub const TEXT_GAP: f32 = 16.0;
/// The same where a right-aligned text is followed by a left-aligned one: 28, so a size and the type after it
/// ("3.0 KB" and "PNG") never read as one text.
pub const TEXT_GAP_WIDE: f32 = 28.0;
/// Half of `TEXT_GAP`: what a column's text keeps from its box edge (header and rows alike).
pub const TEXT_PAD: f32 = TEXT_GAP / 2.0;

/// The free space between two neighbouring column texts, in logical pixels (see `TEXT_GAP`).
pub fn text_gap(prev: Col, next: Col) -> f32 {
    if prev.align() == Align::Right && next.align() == Align::Left {
        TEXT_GAP_WIDE
    } else {
        TEXT_GAP
    }
}

/// Where the columns of the details view are: (column, left, right) for each shown one, in order, in physical pixels.
/// `area` is what the items live in (docked panels already taken out); `folder_col` says the listing is not one folder,
/// so the Folder column may show; `tags_wanted` says a listed file has a tag (the Tags column only grows when one
/// could be shown). The name takes what is left; when the window is too narrow the columns that do not
/// fit are left out from the low-priority end, so nothing ever overlaps or runs out of the area or under the scroll bar.
pub fn layout(area: [f32; 4], dpi: f32, shown: &Columns, folder_col: bool, tags_wanted: bool) -> Vec<(Col, f32, f32)> {
    let d = dpi;
    let left = area[0] + NAME_INDENT * d;
    // The scroll bar takes the last 16 logical pixels when it shows: keep every text out of it.
    let right = area[2] - 22.0 * d;
    let avail = (right - left).max(0.0);
    let mut cols: Vec<Col> = Col::ORDER.into_iter().filter(|&c| c != Col::Name && shown.has(c) && (c != Col::Folder || folder_col)).collect();
    // The room the wider gap between a right-aligned text and a left-aligned one takes on top of the plain one.
    let extra = |cols: &[Col]| -> f32 {
        let mut e = 0.0;
        let mut prev = Col::Name;
        for &c in cols {
            e += text_gap(prev, c) - TEXT_GAP;
            prev = c;
        }
        e * d
    };
    let fixed = |cols: &[Col]| -> f32 { cols.iter().map(|c| c.width() * d).sum::<f32>() + extra(cols) };
    // Give up the least wanted column until the name keeps its minimum (or nothing is left to give up).
    while !cols.is_empty() && avail - fixed(&cols) < NAME_MIN * d {
        if let Some((i, _)) = cols.iter().enumerate().min_by_key(|(_, c)| c.keep_rank()) {
            cols.remove(i);
        }
    }
    let mut widths: Vec<(Col, f32)> = cols.iter().map(|&c| (c, c.width() * d)).collect();
    let mut spare = (avail - fixed(&cols) - NAME_MIN * d).max(0.0);
    // The Folder column is a path and gets cut: it takes up to twice its width before the name grows.
    if let Some(f) = widths.iter_mut().find(|(c, _)| *c == Col::Folder) {
        let grow = spare.min(f.1);
        f.1 += grow;
        spare -= grow;
    }
    // Tags takes what is left, up to its maximum - but not when no listed file has a tag.
    if let Some(t) = widths.iter_mut().find(|(c, _)| *c == Col::Tags) {
        let most = if tags_wanted { Col::Tags.max_width() } else { Col::Tags.width() };
        t.1 += spare.min((most - Col::Tags.width()) * d);
    }
    let name_w = (avail - widths.iter().map(|(_, w)| *w).sum::<f32>() - extra(&cols)).max(0.0);
    let mut out = vec![(Col::Name, left, left + name_w)];
    let mut x = left + name_w;
    let mut prev = Col::Name;
    for (c, w) in widths {
        x += (text_gap(prev, c) - TEXT_GAP) * d;
        out.push((c, x, x + w));
        x += w;
        prev = c;
    }
    out
}

/// Which column a window x falls in (the header and the rows share this).
pub fn hit(lay: &[(Col, f32, f32)], x: f32) -> Option<Col> {
    lay.iter().find(|(_, a, b)| x >= *a && x < *b).map(|(c, _, _)| *c)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_column_order_is_the_design_order() {
        let ids: Vec<&str> = Col::ORDER.iter().map(|c| c.id()).collect();
        assert_eq!(ids, ["name", "folder", "type", "size", "modified", "dimensions", "length", "fps", "frames", "codec", "rating", "tags"]);
        for c in Col::ALL {
            assert!(Col::ORDER.contains(&c), "{} is missing from the layout order", c.id());
            assert_eq!(Col::from_id(c.id()), Some(c));
        }
        assert_eq!(Col::from_id("NOPE"), None);
    }

    #[test]
    fn the_default_set_is_the_one_the_user_asked_for() {
        let c = Columns::default_set();
        assert!(c.has(Col::Name) && c.has(Col::Size) && c.has(Col::Type) && c.has(Col::Modified));
        for f in [Col::Dimensions, Col::Length, Col::Fps, Col::Frames, Col::Codec, Col::Tags] {
            assert!(c.has(f), "{} is on by default", f.id());
        }
        assert!(!c.has(Col::Rating), "the rating starts off");
    }

    #[test]
    fn a_stored_list_round_trips_and_ignores_what_it_does_not_know() {
        let c = Columns::parse("size,type,banana,,fps");
        assert_eq!(c.ids(), [Col::Name, Col::Size, Col::Type, Col::Fps], "the name is always there, unknown names are dropped");
        assert_eq!(Columns::parse(&c.names()), c);
        assert_eq!(Columns::parse(""), Columns::none());
        assert_eq!(Columns::all().ids().len(), Col::ALL.len());
    }

    #[test]
    fn the_name_cannot_be_switched_off() {
        let c = Columns::default_set().set(Col::Name, false);
        assert!(c.has(Col::Name));
        assert!(c.toggle(Col::Name).has(Col::Name), "toggling the name keeps it");
    }

    #[test]
    fn every_width_keeps_the_columns_inside_and_apart() {
        for w in [400.0f32, 700.0, 1000.0, 1600.0, 2400.0, 4000.0] {
            for dpi in [1.0f32, 1.25, 1.5, 2.0] {
                for shown in [Columns::default_set(), Columns::all(), Columns::none()] {
                    for folder_col in [false, true] {
                        let area = [0.0, 0.0, w, 800.0];
                        let lay = layout(area, dpi, &shown, folder_col, true);
                        let d = dpi;
                        let left = area[0] + NAME_INDENT * d;
                        let right = area[2] - 22.0 * d;
                        assert_eq!(lay[0].0, Col::Name, "the name is first");
                        assert!((lay[0].1 - left).abs() < 0.01);
                        for pair in lay.windows(2) {
                            assert!(pair[0].2 <= pair[1].1 + 0.01, "{} overlaps {} at {w} x {dpi}", pair[0].0.id(), pair[1].0.id());
                        }
                        for (c, a, b) in &lay {
                            assert!(*a >= area[0] && *b <= right + 0.01 && b > a, "{} runs out at {w} x {dpi}: {a}..{b}", c.id());
                        }
                        // The order is always the design order.
                        let order: Vec<usize> = lay.iter().map(|(c, _, _)| Col::ORDER.iter().position(|k| k == c).unwrap()).collect();
                        assert!(order.windows(2).all(|p| p[0] < p[1]));
                        // Folder only when it means something.
                        assert!(folder_col || lay.iter().all(|(c, _, _)| *c != Col::Folder));
                    }
                }
            }
        }
    }

    /// Every dpi from 100 % to 250 % in 5 % steps: text is hinted, so its width is not exactly linear in the dpi.
    fn dpi_sweep() -> impl Iterator<Item = f32> {
        (20..=50).map(|i| i as f32 / 20.0)
    }

    #[test]
    fn every_column_fits_what_it_can_show() {
        // The longest normal value of every column, and its header, measured at every dpi.
        let widest = [
            (Col::Size, "1023.9 MB"),
            (Col::Length, "1:02:03"),
            (Col::Fps, "23.976"),
            (Col::Frames, "1234567"),
            (Col::Modified, "2025-12-31 23:59"),
            (Col::Dimensions, "12000 \u{00d7} 9000"),
            (Col::Type, "Folder"),
            (Col::Codec, "H.264"),
        ];
        for dpi in dpi_sweep() {
            let font = (13.0 * dpi).round() as i32;
            let room = |c: Col| (c.width() - 2.0 * TEXT_PAD) * dpi;
            for c in Col::ALL {
                let w = nv_win::text::measure(c.label(), font) as f32;
                assert!(w <= room(c), "the {} header is {w} px wide and would be cut ({} px) at {dpi}", c.id(), room(c));
            }
            for (c, s) in widest {
                let w = nv_win::text::measure(s, font) as f32;
                assert!(w <= room(c), "{s} is {w} px wide and does not fit {} ({} px) at {dpi}", c.id(), room(c));
            }
        }
    }

    #[test]
    fn a_value_is_split_around_its_point() {
        assert_eq!(Col::Dimensions.at_point("640 \u{00d7} 480"), ("640 ", "\u{00d7}", " 480"));
        assert_eq!(Col::Dimensions.at_point("4 \u{00d7} 4"), ("4 ", "\u{00d7}", " 4"));
        assert_eq!(Col::Fps.at_point("29.97"), ("29", ".", "97"));
        assert_eq!(Col::Fps.at_point("25"), ("25", "", ""), "a whole rate ends where the point would be");
        assert_eq!(Col::Length.at_point("0:00.3"), ("0:00", ".", "3"));
        assert_eq!(Col::Length.at_point("1:02:03"), ("1:02:03", "", ""));
        assert_eq!(Col::Name.at_point("a.png"), ("a.png", "", ""));
    }

    #[test]
    fn every_point_fits_on_both_sides_at_every_dpi() {
        // The widest normal values of the columns with an alignment point: the widest part before the point and
        // the widest after it must both fit around it.
        let cases: [(Col, &[&str]); 3] = [(Col::Dimensions, &["12000 \u{00d7} 9000", "1920 \u{00d7} 1080", "4 \u{00d7} 4"]), (Col::Fps, &["23.976", "119.88", "25"]), (Col::Length, &["1:02:03", "0:00.3"])];
        for dpi in dpi_sweep() {
            let font = (13.0 * dpi).round() as i32;
            for (c, texts) in cases {
                let inner = (c.width() - 2.0 * TEXT_PAD) * dpi;
                let at = c.point_at() * dpi;
                assert!(at >= 0.0 && at <= inner, "{} has its point at {at} of {inner} at {dpi}", c.id());
                for t in texts {
                    let (a, p, b) = c.at_point(t);
                    let before = nv_win::text::measure(a, font) as f32;
                    let point = nv_win::text::measure(p, font) as f32;
                    let after = nv_win::text::measure(b, font) as f32;
                    assert!(before <= at + 0.01, "{t}: {before} px before the point of {} at {at} ({dpi})", c.id());
                    assert!(at + point + after <= inner + 0.01, "{t}: ends at {} past {inner} ({dpi})", at + point + after);
                }
            }
        }
    }

    #[test]
    fn a_number_and_the_text_after_it_keep_more_room() {
        assert_eq!(text_gap(Col::Size, Col::Modified), TEXT_GAP_WIDE);
        assert_eq!(text_gap(Col::Frames, Col::Codec), TEXT_GAP_WIDE);
        assert_eq!(text_gap(Col::Name, Col::Type), TEXT_GAP);
        assert_eq!(text_gap(Col::Type, Col::Size), TEXT_GAP);
        assert_eq!(text_gap(Col::Modified, Col::Dimensions), TEXT_GAP);
        assert_eq!(text_gap(Col::Length, Col::Fps), TEXT_GAP, "two point columns are not a right-to-left pair");
        assert_eq!(text_gap(Col::Size, Col::Fps), TEXT_GAP, "a point column does not start at its left edge");
    }

    #[test]
    fn a_column_text_keeps_its_distance_from_the_next() {
        // The text rectangle of a column at its widest: right-aligned text ends at the right padding, the rest
        // starts at the left one, and both are cut to the room between them.
        for w in [700.0f32, 1600.0] {
            for dpi in [1.0f32, 1.25, 1.5, 2.0] {
                let d = dpi;
                let lay = layout([0.0, 0.0, w, 800.0], d, &Columns::default_set(), true, true);
                let limit = |a: f32, b: f32| (b - a) - 2.0 * TEXT_PAD * d;
                let rect = |(c, a, b): (Col, f32, f32)| -> (f32, f32) {
                    if c.right() {
                        (b - TEXT_PAD * d - limit(a, b), b - TEXT_PAD * d)
                    } else {
                        (a + TEXT_PAD * d, a + TEXT_PAD * d + limit(a, b))
                    }
                };
                for pair in lay.windows(2) {
                    let end = rect(pair[0]).1;
                    let start = rect(pair[1]).0;
                    let want = text_gap(pair[0].0, pair[1].0) * d;
                    assert!(start - end >= want - 0.01, "{} and {} are only {} px apart at {w} x {dpi} ({want} wanted)", pair[0].0.id(), pair[1].0.id(), start - end);
                }
            }
        }
    }

    #[test]
    fn clicks_hit_the_column_that_is_drawn_there() {
        for w in [700.0f32, 1600.0] {
            let lay = layout([0.0, 0.0, w, 800.0], 1.0, &Columns::default_set(), false, true);
            for (c, a, b) in &lay {
                assert_eq!(hit(&lay, (a + b) / 2.0), Some(*c));
                assert_eq!(hit(&lay, a + 0.5), Some(*c));
            }
            assert_eq!(hit(&lay, lay[0].1 - 5.0), None, "left of everything is nothing");
        }
    }

    #[test]
    fn a_narrow_window_shows_fewer_columns_and_a_wide_one_grows_tags() {
        let wide = layout([0.0, 0.0, 1600.0, 800.0], 1.0, &Columns::default_set(), false, true);
        let narrow = layout([0.0, 0.0, 700.0, 800.0], 1.0, &Columns::default_set(), false, true);
        assert!(narrow.len() < wide.len());
        let tags = |l: &[(Col, f32, f32)]| l.iter().find(|(c, _, _)| *c == Col::Tags).map(|(_, a, b)| b - a);
        assert!(tags(&wide).unwrap() > Col::Tags.width(), "Tags takes the spare room");
        assert!(tags(&wide).unwrap() <= Col::Tags.max_width());
        // The low-priority ones are the ones that go: Tags, Codec, Frames ...
        assert!(narrow.iter().all(|(c, _, _)| !matches!(c, Col::Tags | Col::Codec)));
    }

    #[test]
    fn the_folder_column_grows_before_the_name_and_tags_only_when_wanted() {
        let width_of = |l: &[(Col, f32, f32)], c: Col| l.iter().find(|(k, _, _)| *k == c).map(|(_, a, b)| b - a);
        let wide = layout([0.0, 0.0, 1600.0, 800.0], 1.0, &Columns::default_set(), true, true);
        let folder = width_of(&wide, Col::Folder).unwrap();
        assert!(folder > Col::Folder.width(), "the Folder column takes spare room: {folder}");
        assert!(folder <= 2.0 * Col::Folder.width(), "but only up to twice its width: {folder}");
        assert_eq!(width_of(&wide, Col::Tags), Some(Col::Tags.max_width()), "Tags still reaches its maximum after it");
        // No listed file has a tag: Tags keeps its plain width and the name gets the rest.
        let no_tags = layout([0.0, 0.0, 1600.0, 800.0], 1.0, &Columns::default_set(), true, false);
        assert_eq!(width_of(&no_tags, Col::Tags), Some(Col::Tags.width()));
        assert!(width_of(&no_tags, Col::Name).unwrap() > width_of(&wide, Col::Name).unwrap());
        // 1280 px: less to give, but Folder still grows before the name does.
        let mid = layout([0.0, 0.0, 1280.0, 800.0], 1.0, &Columns::default_set(), true, true);
        assert!(width_of(&mid, Col::Folder).unwrap() > Col::Folder.width());
    }
}
