//! What NuGallery's advanced search can ask for, and how an entry answers it. Every box is optional and they are
//! combined with AND. The answer is three-valued: Yes, No, or Unknown when only a fact or a rating that has not been
//! read yet could decide - the caller reads the header (see [`crate::facts`]) or the sidecar (see [`crate::xmp`]) and
//! asks again.
//!
//! The dialog's text boxes go through `parse_*` (forgiving: "1.5gb", "2568" as a Buddhist year, "1:30" ...) and come
//! back as an [`TextError`] naming an nv_text key with arguments, so the program can show the complaint in the
//! user's language. [`Criteria::to_line`] / [`Criteria::from_line`] is the one-line form kept in gallery.ini.

use crate::batch::{civil_from_unix, days_from_civil};
use crate::facts::Facts;
use crate::xmp::{self, Label};
use nv_text::{t, tf};

/// The small file kinds the search can ask for. The caller maps its own kind / extension to this.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Picture,
    /// Camera RAW.
    Raw,
    Video,
    Sound,
    Document,
    /// 3D model.
    Model,
    Folder,
}

impl Kind {
    pub const ALL: [Kind; 7] = [Kind::Picture, Kind::Raw, Kind::Video, Kind::Sound, Kind::Document, Kind::Model, Kind::Folder];

    /// The kind of a file extension ("jpg", ".JPG", lower or upper). `None` for an extension nothing knows;
    /// a folder is [`Kind::Folder`] whatever its name, so ask that first.
    pub fn of_ext(ext: &str) -> Option<Kind> {
        let e = ext.trim().trim_start_matches('.').to_ascii_lowercase();
        if e.is_empty() {
            return None;
        }
        if nv_codecs::is_raw_ext(&e) {
            Some(Kind::Raw)
        } else if nv_codecs::model::EXTS.contains(&e.as_str()) {
            Some(Kind::Model)
        } else if matches!(nv_codecs::media::media_kind(&e), Some(nv_codecs::media::MediaKind::Video | nv_codecs::media::MediaKind::Pro)) {
            Some(Kind::Video)
        } else if matches!(nv_codecs::media::media_kind(&e), Some(nv_codecs::media::MediaKind::Audio)) {
            Some(Kind::Sound)
        } else if nv_codecs::is_document_ext(&e) {
            Some(Kind::Document)
        } else if nv_codecs::is_supported_ext(&e) {
            Some(Kind::Picture)
        } else {
            None
        }
    }

    /// For gallery.ini and [`Criteria::to_line`].
    pub fn id(self) -> &'static str {
        match self {
            Kind::Picture => "picture",
            Kind::Raw => "raw",
            Kind::Video => "video",
            Kind::Sound => "sound",
            Kind::Document => "document",
            Kind::Model => "model",
            Kind::Folder => "folder",
        }
    }

    pub fn from_id(v: &str) -> Option<Kind> {
        Some(match v.trim().to_ascii_lowercase().as_str() {
            "picture" | "image" => Kind::Picture,
            "raw" => Kind::Raw,
            "video" | "movie" => Kind::Video,
            "sound" | "audio" => Kind::Sound,
            "document" | "doc" => Kind::Document,
            "model" | "3d" => Kind::Model,
            "folder" | "dir" => Kind::Folder,
            _ => return None,
        })
    }

    /// The words in a sentence about the search ("pictures", "3D models").
    pub fn label(self) -> &'static str {
        match self {
            Kind::Picture => t("search.kind.picture"),
            Kind::Raw => t("search.kind.raw"),
            Kind::Video => t("search.kind.video"),
            Kind::Sound => t("search.kind.sound"),
            Kind::Document => t("search.kind.document"),
            Kind::Model => t("search.kind.model"),
            Kind::Folder => t("search.kind.folder"),
        }
    }
}

/// The shape of a picture, from its width and height.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Shape {
    #[default]
    Any,
    Landscape,
    Portrait,
    Square,
}

impl Shape {
    pub fn id(self) -> &'static str {
        match self {
            Shape::Any => "any",
            Shape::Landscape => "landscape",
            Shape::Portrait => "portrait",
            Shape::Square => "square",
        }
    }

    pub fn from_id(v: &str) -> Option<Shape> {
        Some(match v.trim().to_ascii_lowercase().as_str() {
            "any" | "" => Shape::Any,
            "landscape" | "wide" => Shape::Landscape,
            "portrait" | "tall" => Shape::Portrait,
            "square" => Shape::Square,
            _ => return None,
        })
    }

    fn holds(self, width: u32, height: u32) -> bool {
        match self {
            Shape::Any => true,
            Shape::Landscape => width > height,
            Shape::Portrait => height > width,
            Shape::Square => width == height,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Shape::Any => t("search.shape.any"),
            Shape::Landscape => t("search.shape.landscape"),
            Shape::Portrait => t("search.shape.portrait"),
            Shape::Square => t("search.shape.square"),
        }
    }
}

/// What colour label to ask for.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum LabelChoice {
    #[default]
    Any,
    /// No label at all.
    None,
    One(Label),
}

/// Everything the advanced search can ask. `Default` = nothing asked (every entry matches).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Criteria {
    /// Every word must be in the name; a word with `*` / `?` is a pattern for the whole name.
    pub name: Vec<String>,
    /// None of these may be in the name (same `*` / `?` rule).
    pub not_name: Vec<String>,
    /// Any of these kinds.
    pub kinds: Vec<Kind>,
    /// Any of these extensions, lower case without the dot.
    pub extensions: Vec<String>,
    pub size_from: Option<u64>,
    pub size_to: Option<u64>,
    /// Seconds since 1970 (UTC); the start of the first day, from [`parse_date`].
    pub modified_from: Option<i64>,
    /// Seconds since 1970 (UTC), exclusive: the start of the day after the last one (whole days count).
    pub modified_to: Option<i64>,
    pub width_from: Option<u32>,
    pub width_to: Option<u32>,
    pub height_from: Option<u32>,
    pub height_to: Option<u32>,
    pub shape: Shape,
    /// At least this many stars, 0..=5.
    pub rating: Option<u8>,
    pub label: LabelChoice,
    /// Every one of these tags must be there (whole tag, any case).
    pub tags: Vec<String>,
    /// Has no tags at all.
    pub no_tags: bool,
    /// Length in milliseconds.
    pub length_from: Option<u64>,
    pub length_to: Option<u64>,
    pub fps_from: Option<f32>,
    pub fps_to: Option<f32>,
    /// Part of the codec's name ("h.264", "hevc").
    pub codec: Option<String>,
}

/// One entry as the search sees it before anything is read: what a folder listing already knows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Item {
    /// The file name only (no folder).
    pub name: String,
    /// Lower case, no dot.
    pub ext: String,
    pub is_dir: bool,
    /// Bytes; 0 for a folder.
    pub size: u64,
    /// Seconds since 1970 (UTC).
    pub modified: Option<i64>,
}

impl Item {
    pub fn kind(&self) -> Option<Kind> {
        if self.is_dir {
            Some(Kind::Folder)
        } else {
            Kind::of_ext(&self.ext)
        }
    }

    /// The item a walk entry (see [`crate::filesearch::Entry`]) stands for.
    pub fn from_entry(e: &crate::filesearch::Entry) -> Item {
        Item {
            name: e.name.clone(),
            ext: e.path.extension().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default(),
            is_dir: e.is_dir,
            size: e.size,
            modified: e.modified,
        }
    }
}

/// The answer to one question about one entry.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Match {
    Yes,
    No,
    Unknown,
}

impl Match {
    pub fn is_no(self) -> bool {
        self == Match::No
    }

    pub fn is_yes(self) -> bool {
        self == Match::Yes
    }
}

/// Frame rates are read from a file and typed by a person: 23.976 is the same as 23.98.
pub const FPS_TOLERANCE: f32 = 0.02;

impl Criteria {
    /// Nothing asked.
    pub fn is_empty(&self) -> bool {
        *self == Criteria::default()
    }

    /// Would reading the file's facts (width, length, codec, tags) change an answer?
    pub fn needs_facts(&self) -> bool {
        self.width_from.is_some()
            || self.width_to.is_some()
            || self.height_from.is_some()
            || self.height_to.is_some()
            || self.shape != Shape::Any
            || self.length_from.is_some()
            || self.length_to.is_some()
            || self.fps_from.is_some()
            || self.fps_to.is_some()
            || self.codec.is_some()
            || !self.tags.is_empty()
            || self.no_tags
    }

    /// Would reading the rating sidecar change an answer?
    pub fn needs_meta(&self) -> bool {
        self.rating.is_some() || self.label != LabelChoice::Any
    }

    /// The part a walker can test from a directory entry alone (name, size, date, extension, kind), for filtering
    /// while walking: `No` drops the entry, `Yes` and `Unknown` keep it for [`Criteria::matches`].
    pub fn name_only(&self, item: &Item) -> Match {
        self.cheap(item)
    }

    fn cheap(&self, item: &Item) -> Match {
        if !self.name.iter().all(|w| word_matches(&item.name, w)) {
            return Match::No;
        }
        if self.not_name.iter().any(|w| word_matches(&item.name, w)) {
            return Match::No;
        }
        if !self.kinds.is_empty() && !item.kind().is_some_and(|k| self.kinds.contains(&k)) {
            return Match::No;
        }
        if !self.extensions.is_empty() {
            let ext = item.ext.trim_start_matches('.').to_lowercase();
            if !self.extensions.iter().any(|e| e.trim_start_matches('.').eq_ignore_ascii_case(&ext)) {
                return Match::No;
            }
        }
        if self.size_from.is_some() || self.size_to.is_some() {
            // A folder has no size: a size question is about files, so a folder is No ("smaller than 10 MB" is
            // not every folder).
            if item.is_dir {
                return Match::No;
            }
            if self.size_from.is_some_and(|v| item.size < v) || self.size_to.is_some_and(|v| item.size > v) {
                return Match::No;
            }
        }
        if self.modified_from.is_some() || self.modified_to.is_some() {
            match item.modified {
                Some(m) => {
                    if self.modified_from.is_some_and(|v| m < v) || self.modified_to.is_some_and(|v| m >= v) {
                        return Match::No;
                    }
                }
                None => return Match::Unknown,
            }
        }
        Match::Yes
    }

    /// Does `item` match? `facts` is the header facts once read, `meta` the rating sidecar once read: `None` means
    /// not read yet, so a criterion that needs it gives `Unknown` instead of a wrong `No`. When they are read and a
    /// value is `None`, a criterion about that value is `No` (the file has none).
    pub fn matches(&self, item: &Item, facts: Option<&Facts>, meta: Option<&xmp::Meta>) -> Match {
        let mut unknown = match self.cheap(item) {
            Match::No => return Match::No,
            Match::Yes => false,
            Match::Unknown => true,
        };

        let asks_size = self.width_from.is_some() || self.width_to.is_some() || self.height_from.is_some() || self.height_to.is_some() || self.shape != Shape::Any;
        if asks_size {
            match facts {
                None => unknown = true,
                Some(f) => {
                    if self.width_from.is_some() || self.width_to.is_some() {
                        let Some(w) = f.width else { return Match::No };
                        if self.width_from.is_some_and(|v| w < v) || self.width_to.is_some_and(|v| w > v) {
                            return Match::No;
                        }
                    }
                    if self.height_from.is_some() || self.height_to.is_some() {
                        let Some(h) = f.height else { return Match::No };
                        if self.height_from.is_some_and(|v| h < v) || self.height_to.is_some_and(|v| h > v) {
                            return Match::No;
                        }
                    }
                    if self.shape != Shape::Any {
                        let (Some(w), Some(h)) = (f.width, f.height) else { return Match::No };
                        if !self.shape.holds(w, h) {
                            return Match::No;
                        }
                    }
                }
            }
        }

        if self.length_from.is_some() || self.length_to.is_some() {
            match facts {
                None => unknown = true,
                Some(f) => match f.duration_ms {
                    None => return Match::No,
                    Some(ms) => {
                        if self.length_from.is_some_and(|v| ms < v) || self.length_to.is_some_and(|v| ms > v) {
                            return Match::No;
                        }
                    }
                },
            }
        }

        if self.fps_from.is_some() || self.fps_to.is_some() {
            match facts {
                None => unknown = true,
                Some(f) => match f.fps {
                    None => return Match::No,
                    // The tolerance is on the value: 23.98 passes "from 23.976".
                    Some(fps) => {
                        if self.fps_from.is_some_and(|v| fps + FPS_TOLERANCE < v) || self.fps_to.is_some_and(|v| fps - FPS_TOLERANCE > v) {
                            return Match::No;
                        }
                    }
                },
            }
        }

        if let Some(want) = &self.codec {
            let want = want.trim().to_lowercase();
            match facts {
                None => unknown = true,
                Some(f) => match &f.codec {
                    None => return Match::No,
                    Some(c) if !c.to_lowercase().contains(&want) => return Match::No,
                    Some(_) => {}
                },
            }
        }

        if !self.tags.is_empty() || self.no_tags {
            match facts {
                None => unknown = true,
                Some(f) => {
                    if self.no_tags && !f.tags.is_empty() {
                        return Match::No;
                    }
                    for want in &self.tags {
                        let want = want.trim().to_lowercase();
                        if !f.tags.iter().any(|tag| tag.trim().to_lowercase() == want) {
                            return Match::No;
                        }
                    }
                }
            }
        }

        if self.rating.is_some() || self.label != LabelChoice::Any {
            match meta {
                None => unknown = true,
                Some(m) => {
                    if let Some(want) = self.rating {
                        if m.rejected || m.stars < want.min(5) {
                            return Match::No;
                        }
                    }
                    match self.label {
                        LabelChoice::Any => {}
                        LabelChoice::None => {
                            if m.label.is_some() {
                                return Match::No;
                            }
                        }
                        LabelChoice::One(want) => {
                            if m.label != Some(want) {
                                return Match::No;
                            }
                        }
                    }
                }
            }
        }

        if unknown {
            Match::Unknown
        } else {
            Match::Yes
        }
    }

    /// The first range that is the wrong way round (its from larger than its to), as a text box complaint, or None.
    /// The dialog asks this before it searches. Dates are shown in UTC, like [`Criteria::describe`] (this is pure;
    /// the day the user typed comes back with [`Criteria::problem_at`] and the local offset).
    pub fn problem(&self) -> Option<TextError> {
        self.problem_at(0)
    }

    /// [`Criteria::problem`] with dates shown in the user's own time zone (`utc_offset_minutes`, as
    /// [`Criteria::describe_at`] takes it): the day they typed, not the UTC one.
    pub fn problem_at(&self, utc_offset_minutes: i32) -> Option<TextError> {
        if let Some(e) = range_problem(self.size_from, self.size_to, &size_text) {
            return Some(e);
        }
        if let (Some(a), Some(b)) = (self.modified_from, self.modified_to) {
            // The "to" side is the start of the day after the last one it takes: from 2 June to 1 June
            // gives a == b, which is the wrong way round too (an empty range nobody asked for).
            if a >= b {
                return Some(TextError { key: "search.bad_range", args: vec![date_text(a, utc_offset_minutes), date_text(b - 1, utc_offset_minutes)] });
            }
        }
        if let Some(e) = range_problem(self.width_from, self.width_to, &px_wide) {
            return Some(e);
        }
        if let Some(e) = range_problem(self.height_from, self.height_to, &px_high) {
            return Some(e);
        }
        if let Some(e) = range_problem(self.length_from, self.length_to, &length_text) {
            return Some(e);
        }
        range_problem(self.fps_from, self.fps_to, &|v: f32| format!("{v} fps"))
    }

    /// A short sentence for the status line: "JPG, PNG · larger than 10 MB · at least 4 stars". Dates are shown in
    /// UTC; use [`Criteria::describe_at`] with the local offset to show the day the user typed.
    pub fn describe(&self) -> String {
        self.describe_at(0)
    }

    pub fn describe_at(&self, utc_offset_minutes: i32) -> String {
        let mut parts: Vec<String> = Vec::new();
        if !self.extensions.is_empty() {
            parts.push(self.extensions.iter().map(|e| e.trim_start_matches('.').to_uppercase()).collect::<Vec<_>>().join(", "));
        }
        if !self.kinds.is_empty() {
            parts.push(self.kinds.iter().map(|k| k.label()).collect::<Vec<_>>().join(", "));
        }
        if !self.name.is_empty() {
            parts.push(tf("search.desc.name", &[&self.name.join(" ")]));
        }
        if !self.not_name.is_empty() {
            parts.push(tf("search.desc.not_name", &[&self.not_name.join(" ")]));
        }
        // One small set of phrases serves every range: the values carry their own unit ("10 MB", "1:30", "24 fps").
        match (self.size_from, self.size_to) {
            (Some(a), Some(b)) => parts.push(tf("search.desc.range", &[&size_text(a), &size_text(b)])),
            (Some(a), None) => parts.push(tf("search.desc.larger", &[&size_text(a)])),
            (None, Some(b)) => parts.push(tf("search.desc.smaller", &[&size_text(b)])),
            (None, None) => {}
        }
        match (self.modified_from, self.modified_to) {
            (Some(a), Some(b)) => parts.push(tf("search.desc.range", &[&date_text(a, utc_offset_minutes), &date_text(b - 1, utc_offset_minutes)])),
            (Some(a), None) => parts.push(tf("search.desc.after", &[&date_text(a, utc_offset_minutes)])),
            (None, Some(b)) => parts.push(tf("search.desc.before", &[&date_text(b - 1, utc_offset_minutes)])),
            (None, None) => {}
        }
        match (self.width_from, self.width_to) {
            (Some(a), Some(b)) => parts.push(tf("search.desc.range", &[&px_wide(a), &px_wide(b)])),
            (Some(a), None) => parts.push(tf("search.desc.min", &[&px_wide(a)])),
            (None, Some(b)) => parts.push(tf("search.desc.max", &[&px_wide(b)])),
            (None, None) => {}
        }
        match (self.height_from, self.height_to) {
            (Some(a), Some(b)) => parts.push(tf("search.desc.range", &[&px_high(a), &px_high(b)])),
            (Some(a), None) => parts.push(tf("search.desc.min", &[&px_high(a)])),
            (None, Some(b)) => parts.push(tf("search.desc.max", &[&px_high(b)])),
            (None, None) => {}
        }
        if self.shape != Shape::Any {
            parts.push(self.shape.label().to_string());
        }
        if let Some(r) = self.rating {
            parts.push(tf("search.desc.rating", &[&r]));
        }
        match self.label {
            LabelChoice::Any => {}
            LabelChoice::None => parts.push(t("search.desc.label_none").to_string()),
            LabelChoice::One(l) => parts.push(tf("search.desc.label", &[&l.name()])),
        }
        if !self.tags.is_empty() {
            parts.push(tf("search.desc.tags", &[&self.tags.join(", ")]));
        }
        if self.no_tags {
            parts.push(t("search.desc.no_tags").to_string());
        }
        match (self.length_from, self.length_to) {
            (Some(a), Some(b)) => parts.push(tf("search.desc.range", &[&length_text(a), &length_text(b)])),
            (Some(a), None) => parts.push(tf("search.desc.longer", &[&length_text(a)])),
            (None, Some(b)) => parts.push(tf("search.desc.shorter", &[&length_text(b)])),
            (None, None) => {}
        }
        let fps = |v: f32| format!("{v} fps");
        match (self.fps_from, self.fps_to) {
            (Some(a), Some(b)) => parts.push(tf("search.desc.range", &[&fps(a), &fps(b)])),
            (Some(a), None) => parts.push(tf("search.desc.min", &[&fps(a)])),
            (None, Some(b)) => parts.push(tf("search.desc.max", &[&fps(b)])),
            (None, None) => {}
        }
        if let Some(c) = &self.codec {
            parts.push(tf("search.desc.codec", &[c]));
        }
        if parts.is_empty() {
            return t("search.desc.nothing").to_string();
        }
        parts.join(" \u{b7} ")
    }

    /// One line of text for gallery.ini: `key=value` pairs separated by `;`, in a fixed order. Values escape
    /// `\`, `;`, `=`, `,` and `:`; a range is `from:to` with either side left out.
    pub fn to_line(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        let mut put = |key: &str, value: String| parts.push(format!("{key}={value}"));
        if !self.name.is_empty() {
            put("name", list_text(&self.name));
        }
        if !self.not_name.is_empty() {
            put("not", list_text(&self.not_name));
        }
        if !self.kinds.is_empty() {
            put("kind", self.kinds.iter().map(|k| k.id()).collect::<Vec<_>>().join(","));
        }
        if !self.extensions.is_empty() {
            put("ext", list_text(&self.extensions));
        }
        if self.size_from.is_some() || self.size_to.is_some() {
            put("size", range_text(self.size_from.map(|v| v.to_string()), self.size_to.map(|v| v.to_string())));
        }
        if self.modified_from.is_some() || self.modified_to.is_some() {
            put("date", range_text(self.modified_from.map(|v| v.to_string()), self.modified_to.map(|v| v.to_string())));
        }
        if self.width_from.is_some() || self.width_to.is_some() {
            put("width", range_text(self.width_from.map(|v| v.to_string()), self.width_to.map(|v| v.to_string())));
        }
        if self.height_from.is_some() || self.height_to.is_some() {
            put("height", range_text(self.height_from.map(|v| v.to_string()), self.height_to.map(|v| v.to_string())));
        }
        if self.shape != Shape::Any {
            put("shape", self.shape.id().to_string());
        }
        if let Some(r) = self.rating {
            put("rating", r.to_string());
        }
        match self.label {
            LabelChoice::Any => {}
            LabelChoice::None => put("label", "none".to_string()),
            LabelChoice::One(l) => put("label", l.name().to_ascii_lowercase()),
        }
        if !self.tags.is_empty() {
            put("tags", list_text(&self.tags));
        }
        if self.no_tags {
            put("notags", "1".to_string());
        }
        if self.length_from.is_some() || self.length_to.is_some() {
            put("length", range_text(self.length_from.map(|v| v.to_string()), self.length_to.map(|v| v.to_string())));
        }
        if self.fps_from.is_some() || self.fps_to.is_some() {
            put("fps", range_text(self.fps_from.map(|v| v.to_string()), self.fps_to.map(|v| v.to_string())));
        }
        if let Some(c) = &self.codec {
            put("codec", esc(c));
        }
        parts.join(";")
    }

    /// The line [`Criteria::to_line`] wrote back. Unknown keys and unreadable values are ignored.
    pub fn from_line(line: &str) -> Criteria {
        let mut c = Criteria::default();
        for token in split_escaped(line, ';') {
            let Some((key, value)) = split_once_escaped(&token, '=') else { continue };
            let key = key.trim().to_lowercase();
            let value = value.trim();
            match key.as_str() {
                "name" => c.name = list_value(value),
                "not" => c.not_name = list_value(value),
                "kind" => c.kinds = split_escaped(value, ',').iter().filter_map(|k| Kind::from_id(k)).collect(),
                "ext" => c.extensions = list_value(value).iter().map(|e| e.trim_start_matches('.').to_lowercase()).collect(),
                "size" => {
                    let (a, b) = range_value(value);
                    c.size_from = a.and_then(|v| v.parse().ok());
                    c.size_to = b.and_then(|v| v.parse().ok());
                }
                "date" => {
                    let (a, b) = range_value(value);
                    c.modified_from = a.and_then(|v| v.parse().ok());
                    c.modified_to = b.and_then(|v| v.parse().ok());
                }
                "width" => {
                    let (a, b) = range_value(value);
                    c.width_from = a.and_then(|v| v.parse().ok());
                    c.width_to = b.and_then(|v| v.parse().ok());
                }
                "height" => {
                    let (a, b) = range_value(value);
                    c.height_from = a.and_then(|v| v.parse().ok());
                    c.height_to = b.and_then(|v| v.parse().ok());
                }
                "shape" => c.shape = Shape::from_id(value).unwrap_or_default(),
                "rating" => c.rating = value.parse().ok().map(|r: u8| r.min(5)),
                "label" => {
                    c.label = if value.eq_ignore_ascii_case("none") {
                        LabelChoice::None
                    } else {
                        Label::from_name(value).map(LabelChoice::One).unwrap_or_default()
                    }
                }
                "tags" => c.tags = list_value(value),
                "notags" => c.no_tags = value == "1" || value.eq_ignore_ascii_case("true"),
                "length" => {
                    let (a, b) = range_value(value);
                    c.length_from = a.and_then(|v| v.parse().ok());
                    c.length_to = b.and_then(|v| v.parse().ok());
                }
                "fps" => {
                    let (a, b) = range_value(value);
                    c.fps_from = a.and_then(|v| v.parse().ok());
                    c.fps_to = b.and_then(|v| v.parse().ok());
                }
                "codec" => c.codec = Some(unesc(value)).filter(|v| !v.is_empty()),
                _ => {}
            }
        }
        c
    }
}

// ---- matching helpers --------------------------------------------------------------------------------------------

/// Is `word` in `name`? Without wildcards: a part of it, any case. With `*` / `?`: a pattern for the whole name.
fn word_matches(name: &str, word: &str) -> bool {
    let word = word.trim();
    if word.is_empty() {
        return true;
    }
    let name = name.to_lowercase();
    let word = word.to_lowercase();
    if word.contains('*') || word.contains('?') {
        wildcard(&name, &word)
    } else {
        name.contains(&word)
    }
}

/// `*` = any run of characters, `?` = one character. No recursion (a long pattern is just a loop).
fn wildcard(text: &str, pattern: &str) -> bool {
    let t: Vec<char> = text.chars().collect();
    let p: Vec<char> = pattern.chars().collect();
    let (mut ti, mut pi) = (0usize, 0usize);
    let mut star: Option<usize> = None;
    let mut mark = 0usize;
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            ti += 1;
            pi += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = ti;
            pi += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ti = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

// ---- text <-> value ----------------------------------------------------------------------------------------------

/// A text box's complaint: an nv_text key plus its arguments, so it can be shown in the user's language (and
/// another language later) instead of a fixed sentence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextError {
    pub key: &'static str,
    pub args: Vec<String>,
}

impl TextError {
    fn new(key: &'static str, text: &str) -> TextError {
        TextError { key, args: vec![text.trim().to_string()] }
    }

    /// The complaint in the current language.
    pub fn text(&self) -> String {
        let args: Vec<&dyn std::fmt::Display> = self.args.iter().map(|a| a as &dyn std::fmt::Display).collect();
        tf(self.key, &args)
    }
}

impl std::fmt::Display for TextError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.text())
    }
}

/// Which side of a day a typed date is for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DateBound {
    /// The first moment of that day (month, year).
    From,
    /// Everything up to the end: the start of the next day is returned, so compare with `<`.
    To,
}

fn number_unit(text: &str) -> Option<(f64, String)> {
    let text = text.trim().replace(',', ".");
    let split = text.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(text.len());
    let (num, unit) = text.split_at(split);
    if num.is_empty() {
        return None;
    }
    let v: f64 = num.parse().ok()?;
    Some((v, unit.trim().to_lowercase()))
}

fn scaled(v: f64, unit: &str, table: &[(&[&str], u64)], zero_unit: u64) -> Option<u64> {
    let factor = if unit.is_empty() {
        zero_unit
    } else {
        table.iter().find(|(names, _)| names.contains(&unit))?.1
    };
    let out = v * factor as f64;
    if !out.is_finite() || out < 0.0 || out > u64::MAX as f64 {
        return None;
    }
    Some(out.round() as u64)
}

/// "10", "10 MB", "1.5gb", "500k", "1,5 GB" -> bytes. No unit means MB. Powers of 1024.
pub fn parse_size(text: &str) -> Result<u64, TextError> {
    const TABLE: &[(&[&str], u64)] = &[(&["b", "byte", "bytes"], 1), (&["k", "kb", "kib"], 1 << 10), (&["m", "mb", "mib"], 1 << 20), (&["g", "gb", "gib"], 1 << 30), (&["t", "tb", "tib"], 1 << 40)];
    number_unit(text).and_then(|(v, u)| scaled(v, &u, TABLE, 1 << 20)).ok_or_else(|| TextError::new("search.bad_size", text))
}

/// "90", "1:30", "1:02:03", "2m", "1h", "1.5h" -> milliseconds. A bare number is seconds.
pub fn parse_length(text: &str) -> Result<u64, TextError> {
    let bad = || TextError::new("search.bad_length", text);
    let text = text.trim();
    if text.is_empty() {
        return Err(bad());
    }
    if !text.contains(':') {
        const TABLE: &[(&[&str], u64)] = &[(&["s", "sec", "secs", "second", "seconds"], 1000), (&["m", "min", "mins", "minute", "minutes"], 60_000), (&["h", "hr", "hrs", "hour", "hours"], 3_600_000)];
        let (v, u) = number_unit(text).ok_or_else(bad)?;
        return scaled(v, &u, TABLE, 1000).ok_or_else(bad);
    }
    // "1:30" is 1 min 30 s, "1:02:03" 1 h 2 min 3 s; only the seconds may pass 59 ("1:90" = 2:30).
    let parts: Vec<&str> = text.split(':').map(str::trim).collect();
    if !(2..=3).contains(&parts.len()) {
        return Err(bad());
    }
    let n = parts.len();
    let mut secs = 0.0f64;
    for (i, p) in parts.iter().enumerate() {
        let v: f64 = p.parse().map_err(|_| bad())?;
        if !v.is_finite() || v < 0.0 || (v >= 60.0 && i + 1 < n) {
            return Err(bad());
        }
        secs = secs * 60.0 + v;
    }
    let ms = secs * 1000.0;
    if ms > u64::MAX as f64 {
        return Err(bad());
    }
    Ok(ms.round() as u64)
}

/// "24", "23.976", "23,976" -> a frame rate.
pub fn parse_fps(text: &str) -> Result<f32, TextError> {
    let v: f32 = text.trim().replace(',', ".").parse().map_err(|_| TextError::new("search.bad_fps", text))?;
    if !v.is_finite() || !(0.0..1000.0).contains(&v) {
        return Err(TextError::new("search.bad_fps", text));
    }
    Ok(v)
}

/// A year above 2400 is a Buddhist year (2568 -> 2025): the user is Thai and types them.
fn gregorian_year(y: i64) -> i64 {
    if y > 2400 {
        y - 543
    } else {
        y
    }
}

/// "2025-06-01", "2025-06", "2025" (Buddhist years work too: "2568") -> seconds since 1970, the first moment of the
/// day for [`DateBound::From`], the start of the next day for [`DateBound::To`] (so `< to` includes that whole day).
/// The caller gives the local UTC offset, since the user types local dates.
pub fn parse_date(text: &str, bound: DateBound, utc_offset_minutes: i32) -> Result<i64, TextError> {
    let bad = || TextError::new("search.bad_date", text);
    let text = text.trim();
    if text.chars().any(|c| !(c.is_ascii_digit() || matches!(c, '-' | '/' | '.' | ' '))) {
        return Err(bad());
    }
    let parts: Vec<&str> = text.split(|c: char| !c.is_ascii_digit()).filter(|s| !s.is_empty()).collect();
    if parts.is_empty() || parts.len() > 3 {
        return Err(bad());
    }
    // Year first ("2025-06-01") or, when the year is the last part, day first ("1/6/2025", the Thai and European
    // way): never month first. A two-part date with a four-digit last part is month/year ("6/2568").
    let four = |s: &str| s.len() == 4;
    let (y, mo, d) = match parts.len() {
        1 => (parts[0], "1", "1"),
        2 if four(parts[1]) && !four(parts[0]) => (parts[1], parts[0], "1"),
        2 => (parts[0], parts[1], "1"),
        _ if four(parts[2]) && !four(parts[0]) => (parts[2], parts[1], parts[0]),
        _ => (parts[0], parts[1], parts[2]),
    };
    let y: i64 = y.parse().map_err(|_| bad())?;
    let mo: i64 = mo.parse().map_err(|_| bad())?;
    let d: i64 = d.parse().map_err(|_| bad())?;
    let y = gregorian_year(y);
    if !(1601..=9999).contains(&y) || !(1..=12).contains(&mo) || !(1..=31).contains(&d) {
        return Err(bad());
    }
    let day = days_from_civil(y, mo, d);
    let back = civil_from_unix(day * 86_400, 0);
    if (back.0, back.1, back.2) != (y, mo, d) {
        return Err(bad());
    }
    // "to" is the start of the day after the last one, so `< to` takes the whole day; a month or a year typed
    // without a day (month) means its end, not the end of its first day.
    let after = match bound {
        DateBound::From => day,
        DateBound::To => match parts.len() {
            1 => days_from_civil(y + 1, 1, 1),
            2 if mo == 12 => days_from_civil(y + 1, 1, 1),
            2 => days_from_civil(y, mo + 1, 1),
            _ => day + 1,
        },
    };
    Ok(after * 86_400 - utc_offset_minutes as i64 * 60)
}

/// A size for the dialog and [`Criteria::describe`]: "10 MB", "512 KB", "1.5 GB".
pub fn size_text(bytes: u64) -> String {
    human(bytes, &["B", "KB", "MB", "GB", "TB"], 1024)
}

/// A length for the dialog and [`Criteria::describe`]: "0:45", "1:30", "1:02:03".
pub fn length_text(ms: u64) -> String {
    let secs = ms / 1000;
    let (h, m, s) = (secs / 3600, secs / 60 % 60, secs % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

fn px_wide(v: u32) -> String {
    tf("search.desc.px_wide", &[&v])
}

fn px_high(v: u32) -> String {
    tf("search.desc.px_high", &[&v])
}

/// A from/to pair with from larger than to: the two values as the user sees them.
fn range_problem<T: PartialOrd + Copy>(from: Option<T>, to: Option<T>, text: &dyn Fn(T) -> String) -> Option<TextError> {
    let (a, b) = (from?, to?);
    (a > b).then(|| TextError { key: "search.bad_range", args: vec![text(a), text(b)] })
}

fn human(value: u64, units: &[&str], step: u64) -> String {
    let mut v = value as f64;
    let mut unit = 0;
    while v >= step as f64 && unit + 1 < units.len() {
        v /= step as f64;
        unit += 1;
    }
    if v.fract() == 0.0 || unit == 0 {
        format!("{} {}", v as u64, units[unit])
    } else {
        format!("{v:.1} {}", units[unit])
    }
}

fn date_text(secs: i64, utc_offset_minutes: i32) -> String {
    let (y, m, d, _, _, _) = civil_from_unix(secs, utc_offset_minutes);
    format!("{y:04}-{m:02}-{d:02}")
}

/// "jpg, png" -> ["jpg", "png"]: lower case, no dot, no empty ones.
pub fn parse_extensions(text: &str) -> Vec<String> {
    text.split(|c: char| c == ',' || c == ';' || c.is_whitespace())
        .map(|e| e.trim().trim_start_matches('.').to_lowercase())
        .filter(|e| !e.is_empty())
        .collect()
}

// ---- the one-line form ------------------------------------------------------------------------------------------

fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if matches!(c, '\\' | ';' | '=' | ',' | ':') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

fn unesc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            if let Some(next) = chars.next() {
                out.push(next);
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Split on `sep` where it is not escaped by a backslash.
fn split_escaped(s: &str, sep: char) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            cur.push(c);
            if let Some(next) = chars.next() {
                cur.push(next);
            }
        } else if c == sep {
            out.push(std::mem::take(&mut cur));
        } else {
            cur.push(c);
        }
    }
    out.push(cur);
    out
}

fn split_once_escaped(s: &str, sep: char) -> Option<(String, String)> {
    let mut chars = s.chars();
    let mut key = String::new();
    while let Some(c) = chars.next() {
        if c == '\\' {
            key.push(c);
            if let Some(next) = chars.next() {
                key.push(next);
            }
        } else if c == sep {
            return Some((key, chars.collect()));
        } else {
            key.push(c);
        }
    }
    None
}

fn list_text(items: &[String]) -> String {
    items.iter().map(|i| esc(i)).collect::<Vec<_>>().join(",")
}

fn list_value(value: &str) -> Vec<String> {
    split_escaped(value, ',').iter().map(|i| unesc(i)).filter(|i| !i.is_empty()).collect()
}

fn range_text(from: Option<String>, to: Option<String>) -> String {
    match (from, to) {
        (Some(a), Some(b)) => format!("{}:{}", esc(&a), esc(&b)),
        (Some(a), None) => esc(&a),
        (None, Some(b)) => format!(":{}", esc(&b)),
        (None, None) => String::new(),
    }
}

fn range_value(value: &str) -> (Option<String>, Option<String>) {
    match split_once_escaped(value, ':') {
        Some((a, b)) => ((!a.is_empty()).then(|| unesc(&a)), (!b.is_empty()).then(|| unesc(&b))),
        None => ((!value.is_empty()).then(|| unesc(value)), None),
    }
}

// ---- tests --------------------------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn facts() -> Facts {
        Facts { width: Some(1920), height: Some(1080), duration_ms: Some(90_000), fps: Some(23.976), frames: Some(2160), codec: Some("H.264".into()), tags: vec!["Holiday".into(), "Beach".into()] }
    }

    fn item(name: &str) -> Item {
        let ext = std::path::Path::new(name).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        Item { name: name.to_string(), ext, is_dir: false, size: 2_000_000, modified: Some(1_750_000_000) }
    }

    #[test]
    fn sizes_are_forgiving() {
        assert_eq!(parse_size("10"), Ok(10 << 20));
        assert_eq!(parse_size("10 MB"), Ok(10 << 20));
        assert_eq!(parse_size("500k"), Ok(500 << 10));
        assert_eq!(parse_size("1.5gb"), Ok((1.5 * (1u64 << 30) as f64) as u64));
        assert_eq!(parse_size("1,5 GB"), parse_size("1.5 GB"));
        assert_eq!(parse_size(" 2048 b "), Ok(2048));
        assert!(parse_size("").is_err());
        assert!(parse_size("abc").is_err());
        assert!(parse_size("10 miles").is_err());
    }

    #[test]
    fn dates_are_whole_days() {
        // 2025-06-01 00:00 in UTC+7 is 2025-05-31 17:00 UTC.
        let from = parse_date("2025-06-01", DateBound::From, 420).expect("a date");
        let (y, m, d, h, _, _) = civil_from_unix(from, 420);
        assert_eq!((y, m, d, h), (2025, 6, 1, 0));
        let to = parse_date("2025-06-01", DateBound::To, 420).expect("a date");
        assert_eq!(to - from, 86_400);
        // A month and a year end on their last day.
        assert_eq!(parse_date("2025-06", DateBound::To, 0).unwrap() - parse_date("2025-06", DateBound::From, 0).unwrap(), 30 * 86_400);
        assert_eq!(parse_date("2025", DateBound::To, 0).unwrap() - parse_date("2025", DateBound::From, 0).unwrap(), 365 * 86_400);
        // Buddhist years: 2568 = 2025.
        assert_eq!(parse_date("2568-06-01", DateBound::From, 0), parse_date("2025-06-01", DateBound::From, 0));
        assert!(parse_date("2025-02-31", DateBound::From, 0).is_err());
        assert!(parse_date("", DateBound::From, 0).is_err());
    }

    #[test]
    fn dates_are_day_first_when_the_year_is_last() {
        let from = |t: &str| parse_date(t, DateBound::From, 0);
        assert_eq!(from("1/6/2025"), from("2025-06-01"));
        assert_eq!(from("01-06-2568"), from("2025-06-01"), "Buddhist year last");
        assert_eq!(from("6/2568"), from("2025-06"), "month/year");
        // Never month first: 6/1/2025 is the 6th of January.
        assert_eq!(from("6/1/2025"), from("2025-01-06"));
        assert!(from("32/1/2025").is_err());
    }

    #[test]
    fn lengths_take_colons_and_units() {
        assert_eq!(parse_length("90"), Ok(90_000));
        assert_eq!(parse_length("1:30"), Ok(90_000));
        assert_eq!(parse_length("1:02:03"), Ok(3_723_000));
        assert_eq!(parse_length("2m"), Ok(120_000));
        assert_eq!(parse_length("1h"), Ok(3_600_000));
        assert_eq!(parse_length("1.5h"), Ok(5_400_000));
        assert!(parse_length("1:2:3:4").is_err());
        assert!(parse_length("soon").is_err());
    }

    #[test]
    fn text_of_values_reads_back() {
        assert_eq!(length_text(3_723_000), "1:02:03");
        assert_eq!(length_text(90_000), "1:30");
        assert_eq!(size_text(10 << 20), "10 MB");
        assert_eq!(size_text(1536), "1.5 KB");
        assert_eq!(parse_size(&size_text(123 << 20)), Ok(123 << 20));
    }

    #[test]
    fn fps_takes_a_comma() {
        assert_eq!(parse_fps("24"), Ok(24.0));
        assert_eq!(parse_fps("23.976"), Ok(23.976));
        assert_eq!(parse_fps("23,976"), Ok(23.976));
        assert!(parse_fps("fast").is_err());
        assert!(parse_fps("-1").is_err());
    }

    #[test]
    fn name_words_and_wildcards() {
        let c = Criteria { name: vec!["beach".into()], ..Criteria::default() };
        assert_eq!(c.matches(&item("Beach sunset.jpg"), None, None), Match::Yes);
        assert_eq!(c.matches(&item("forest.jpg"), None, None), Match::No);
        let c = Criteria { name: vec!["beach*".into()], ..Criteria::default() };
        assert_eq!(c.matches(&item("beach sunset.jpg"), None, None), Match::Yes);
        assert_eq!(c.matches(&item("my beach.jpg"), None, None), Match::No, "a pattern is for the whole name");
        let c = Criteria { name: vec!["img?.jpg".into()], ..Criteria::default() };
        assert_eq!(c.matches(&item("img1.jpg"), None, None), Match::Yes);
        assert_eq!(c.matches(&item("img10.jpg"), None, None), Match::No);
        let c = Criteria { not_name: vec!["blur".into()], ..Criteria::default() };
        assert_eq!(c.matches(&item("sharp.jpg"), None, None), Match::Yes);
        assert_eq!(c.matches(&item("very blurred.jpg"), None, None), Match::No);
        assert!(wildcard("aaaaab", "*a*b"));
        assert!(!wildcard("aaaaac", "*a*b"));
    }

    #[test]
    fn kinds_extensions_size_and_date() {
        let c = Criteria { kinds: vec![Kind::Picture], ..Criteria::default() };
        assert_eq!(c.matches(&item("a.jpg"), None, None), Match::Yes);
        assert_eq!(c.matches(&item("a.mp4"), None, None), Match::No);
        assert_eq!(Kind::of_ext("NEF"), Some(Kind::Raw));
        assert_eq!(Kind::of_ext("mp3"), Some(Kind::Sound));
        assert_eq!(Kind::of_ext("obj"), Some(Kind::Model));
        let folder = Item { is_dir: true, name: "holiday".into(), ..Item::default() };
        let c = Criteria { kinds: vec![Kind::Folder], ..Criteria::default() };
        assert_eq!(c.matches(&folder, None, None), Match::Yes);

        let c = Criteria { extensions: vec!["jpg".into(), "png".into()], ..Criteria::default() };
        assert_eq!(c.matches(&item("a.PNG"), None, None), Match::Yes);
        assert_eq!(c.matches(&item("a.gif"), None, None), Match::No);

        let c = Criteria { size_from: Some(1_000_000), size_to: Some(3_000_000), ..Criteria::default() };
        assert_eq!(c.matches(&item("a.jpg"), None, None), Match::Yes);
        assert_eq!(c.matches(&Item { size: 10, ..item("a.jpg") }, None, None), Match::No);

        let from = parse_date("2025-01-01", DateBound::From, 0).unwrap();
        let to = parse_date("2025-12-31", DateBound::To, 0).unwrap();
        let c = Criteria { modified_from: Some(from), modified_to: Some(to), ..Criteria::default() };
        assert_eq!(c.matches(&item("a.jpg"), None, None), Match::Yes);
        assert_eq!(c.matches(&Item { modified: Some(to), ..item("a.jpg") }, None, None), Match::No, "the end is exclusive, the whole last day is inside");
    }

    #[test]
    fn facts_give_unknown_until_read() {
        let c = Criteria { width_from: Some(1000), shape: Shape::Landscape, length_to: Some(60_000), ..Criteria::default() };
        let it = item("a.mp4");
        assert_eq!(c.matches(&it, None, None), Match::Unknown);
        assert_eq!(c.matches(&it, Some(&facts()), None), Match::No, "longer than a minute");
        let c = Criteria { width_from: Some(1000), shape: Shape::Landscape, ..Criteria::default() };
        assert_eq!(c.matches(&it, Some(&facts()), None), Match::Yes);
        // Read, but the file has no width (a sound): a width criterion is No, not Unknown.
        let sound = Facts::default();
        assert_eq!(c.matches(&it, Some(&sound), None), Match::No);
    }

    #[test]
    fn fps_compares_with_tolerance() {
        let c = Criteria { fps_from: Some(24.0), fps_to: Some(24.0), ..Criteria::default() };
        assert_eq!(c.matches(&item("a.mp4"), Some(&facts()), None), Match::No, "23.976 is not 24");
        let c = Criteria { fps_from: Some(23.96), fps_to: Some(23.99), ..Criteria::default() };
        assert_eq!(c.matches(&item("a.mp4"), Some(&facts()), None), Match::Yes);
    }

    #[test]
    fn tags_and_codec() {
        let c = Criteria { tags: vec!["beach".into()], ..Criteria::default() };
        assert_eq!(c.matches(&item("a.jpg"), None, None), Match::Unknown);
        assert_eq!(c.matches(&item("a.jpg"), Some(&facts()), None), Match::Yes, "any case, whole tag");
        let c = Criteria { tags: vec!["bea".into()], ..Criteria::default() };
        assert_eq!(c.matches(&item("a.jpg"), Some(&facts()), None), Match::No, "not part of a tag");
        let c = Criteria { no_tags: true, ..Criteria::default() };
        assert_eq!(c.matches(&item("a.jpg"), Some(&facts()), None), Match::No);
        assert_eq!(c.matches(&item("a.jpg"), Some(&Facts::default()), None), Match::Yes);
        let c = Criteria { codec: Some("264".into()), ..Criteria::default() };
        assert_eq!(c.matches(&item("a.mp4"), Some(&facts()), None), Match::Yes);
        let c = Criteria { codec: Some("hevc".into()), ..Criteria::default() };
        assert_eq!(c.matches(&item("a.mp4"), Some(&facts()), None), Match::No);
    }

    #[test]
    fn rating_and_label_need_the_sidecar() {
        let c = Criteria { rating: Some(4), ..Criteria::default() };
        assert_eq!(c.matches(&item("a.jpg"), None, None), Match::Unknown);
        assert_eq!(c.matches(&item("a.jpg"), Some(&facts()), Some(&xmp::Meta { stars: 3, ..xmp::Meta::default() })), Match::No);
        assert_eq!(c.matches(&item("a.jpg"), Some(&facts()), Some(&xmp::Meta { stars: 4, ..xmp::Meta::default() })), Match::Yes);
        assert_eq!(c.matches(&item("a.jpg"), Some(&facts()), Some(&xmp::Meta { stars: 5, rejected: true, ..xmp::Meta::default() })), Match::No);
        let c = Criteria { label: LabelChoice::None, ..Criteria::default() };
        assert_eq!(c.matches(&item("a.jpg"), None, Some(&xmp::Meta::default())), Match::Yes);
        assert_eq!(c.matches(&item("a.jpg"), None, Some(&xmp::Meta { label: Some(Label::Red), ..xmp::Meta::default() })), Match::No);
        let c = Criteria { label: LabelChoice::One(Label::Red), ..Criteria::default() };
        assert_eq!(c.matches(&item("a.jpg"), None, Some(&xmp::Meta { label: Some(Label::Red), ..xmp::Meta::default() })), Match::Yes);
    }

    #[test]
    fn a_folder_has_no_size() {
        let folder = Item { is_dir: true, ..item("holiday") };
        let file = item("a.jpg");
        let smaller = Criteria { size_to: Some(10 << 20), ..Criteria::default() };
        assert_eq!(smaller.matches(&folder, None, None), Match::No, "a folder is not smaller than 10 MB");
        assert_eq!(smaller.matches(&file, None, None), Match::Yes);
        let bigger = Criteria { size_from: Some(1), ..Criteria::default() };
        assert_eq!(bigger.matches(&folder, None, None), Match::No);
        assert_eq!(bigger.name_only(&folder), Match::No);
        assert_eq!(Criteria::default().matches(&folder, None, None), Match::Yes, "no size question: a folder still matches");
    }

    #[test]
    fn problem_finds_a_range_the_wrong_way_round() {
        assert!(Criteria::default().problem().is_none());
        let c = Criteria { size_from: Some(20 << 20), size_to: Some(10 << 20), ..Criteria::default() };
        let e = c.problem().expect("20 MB to 10 MB is a problem");
        assert_eq!((e.key, e.args), ("search.bad_range", vec!["20 MB".to_string(), "10 MB".to_string()]));
        assert!(Criteria { size_from: Some(10 << 20), size_to: Some(20 << 20), ..Criteria::default() }.problem().is_none());
        assert!(Criteria { size_from: Some(10 << 20), size_to: Some(10 << 20), ..Criteria::default() }.problem().is_none(), "equal is empty, not wrong");
        let a = parse_date("2025-06-01", DateBound::From, 0).expect("date");
        let b = parse_date("2025-05-01", DateBound::To, 0).expect("date");
        // The "to" side shows the last day it takes (2025-05-01, inclusive).
        assert_eq!(Criteria { modified_from: Some(a), modified_to: Some(b), ..Criteria::default() }.problem().map(|e| e.args), Some(vec!["2025-06-01".to_string(), "2025-05-01".to_string()]));
        // From 2 June to 1 June: the to side is the start of 2 June, the same as the from side - still wrong.
        let a2 = parse_date("2025-06-02", DateBound::From, 0).expect("date");
        let b2 = parse_date("2025-06-01", DateBound::To, 0).expect("date");
        assert_eq!(a2, b2);
        assert_eq!(Criteria { modified_from: Some(a2), modified_to: Some(b2), ..Criteria::default() }.problem().map(|e| e.args), Some(vec!["2025-06-02".to_string(), "2025-06-01".to_string()]));
        // The same day on both sides is one whole day, not a problem.
        assert!(Criteria { modified_from: Some(a2), modified_to: Some(parse_date("2025-06-02", DateBound::To, 0).unwrap()), ..Criteria::default() }.problem().is_none());
        // The message shows the day the user typed in their own zone, not the UTC one.
        let from_local = parse_date("2025-06-02", DateBound::From, 420).expect("date");
        let to_local = parse_date("2025-06-01", DateBound::To, 420).expect("date");
        let c = Criteria { modified_from: Some(from_local), modified_to: Some(to_local), ..Criteria::default() };
        assert_eq!(c.problem_at(420).map(|e| e.args), Some(vec!["2025-06-02".to_string(), "2025-06-01".to_string()]));
        assert_ne!(c.problem().map(|e| e.args), c.problem_at(420).map(|e| e.args), "UTC days differ from local ones here");
        assert!(Criteria { width_from: Some(200), width_to: Some(100), ..Criteria::default() }.problem().is_some());
        assert!(Criteria { height_from: Some(200), height_to: Some(100), ..Criteria::default() }.problem().is_some());
        assert!(Criteria { length_from: Some(2000), length_to: Some(1000), ..Criteria::default() }.problem().is_some());
        assert!(Criteria { fps_from: Some(30.0), fps_to: Some(24.0), ..Criteria::default() }.problem().is_some());
    }

    #[test]
    fn name_only_is_the_cheap_part() {
        let c = Criteria { name: vec!["beach".into()], width_from: Some(1000), ..Criteria::default() };
        assert_eq!(c.name_only(&item("beach.jpg")), Match::Yes, "the width is not its business");
        assert_eq!(c.name_only(&item("forest.jpg")), Match::No);
        assert!(c.needs_facts());
        assert!(!c.needs_meta());
        let c = Criteria { rating: Some(3), ..Criteria::default() };
        assert!(c.needs_meta());
        assert!(!c.needs_facts());
        assert!(Criteria::default().is_empty());
        assert!(!c.is_empty());
    }

    #[test]
    fn line_round_trip() {
        let c = Criteria {
            name: vec!["beach sunset".into(), "a=b;c".into()],
            not_name: vec!["blur".into()],
            kinds: vec![Kind::Picture, Kind::Raw],
            extensions: vec!["jpg".into(), "png".into()],
            size_from: Some(1024),
            size_to: Some(2048),
            modified_from: Some(1_700_000_000),
            modified_to: Some(1_700_086_400),
            width_from: Some(100),
            width_to: None,
            height_from: None,
            height_to: Some(2000),
            shape: Shape::Portrait,
            rating: Some(4),
            label: LabelChoice::One(Label::Red),
            tags: vec!["a, b".into(), "cat".into()],
            no_tags: true,
            length_from: Some(1000),
            length_to: Some(90_000),
            fps_from: Some(23.976),
            fps_to: Some(30.0),
            codec: Some("H.264: main".into()),
        };
        let back = Criteria::from_line(&c.to_line());
        assert_eq!(back, c);
        assert_eq!(Criteria::from_line("name=x;unknown=1;size=junk"), Criteria { name: vec!["x".into()], ..Criteria::default() });
        assert_eq!(Criteria::from_line("").to_line(), "");
    }

    #[test]
    fn describe_says_what_is_asked() {
        // The English words live in en.txt (not edited here), so a part is checked by its place, not its text.
        let c = Criteria { extensions: vec!["jpg".into(), "png".into()], size_from: Some(10 << 20), modified_from: parse_date("2025-06-01", DateBound::From, 0).ok(), rating: Some(4), ..Criteria::default() };
        let d = c.describe();
        assert!(d.starts_with("JPG, PNG"), "{d}");
        assert_eq!(d.matches(" \u{b7} ").count(), 3, "one part per criterion: {d}");
        let one = Criteria { codec: Some("H.264".into()), ..Criteria::default() };
        assert_eq!(one.describe().matches(" \u{b7} ").count(), 0);
        assert!(!Criteria::default().describe().contains('\u{b7}'), "nothing asked: one short text, no parts");
    }

    #[test]
    fn item_from_entry() {
        let e = crate::filesearch::Entry { path: "C:\\pics\\a.JPG".into(), name: "a.JPG".into(), is_dir: false, size: 7, modified: Some(5), attributes: 0 };
        let i = Item::from_entry(&e);
        assert_eq!((i.name.as_str(), i.ext.as_str(), i.size, i.modified), ("a.JPG", "jpg", 7, Some(5)));
    }

    #[test]
    fn extensions_are_split_forgivingly() {
        assert_eq!(parse_extensions("jpg, .PNG; gif"), ["jpg", "png", "gif"]);
        assert!(parse_extensions(" ").is_empty());
    }
}
