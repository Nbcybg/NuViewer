//! What the gallery remembers between runs (`gallery.ini` next to the viewer's `settings.ini`): the last folder, the
//! view, the sizes, which panels are pinned. A plain `key = value` file like the viewer's; unknown keys are kept out of the way.

use crate::columns::{Col, Columns};
use crate::model::Show;
use crate::groups::GroupBy;
use crate::search::Scope;
use nv_core::folder::SortKey;
use std::path::PathBuf;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum ViewMode {
    #[default]
    Thumbs,
    Details,
    List,
}

impl ViewMode {
    pub const ALL: [ViewMode; 3] = [ViewMode::Thumbs, ViewMode::Details, ViewMode::List];

    pub fn id(self) -> &'static str {
        match self {
            ViewMode::Thumbs => "thumbs",
            ViewMode::Details => "details",
            ViewMode::List => "list",
        }
    }

    pub fn from_id(v: &str) -> Option<ViewMode> {
        Self::ALL.into_iter().find(|m| m.id() == v.trim().to_ascii_lowercase())
    }

    pub fn label(self) -> &'static str {
        match self {
            ViewMode::Thumbs => "Thumbnails",
            ViewMode::Details => "Details",
            ViewMode::List => "List",
        }
    }
}

/// What a View line does: switch the view, or show / hide the details columns.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ViewCmd {
    Mode(ViewMode),
    Column(Col),
    AllColumns,
    DefaultColumns,
}

/// Thumbnail cell widths for the keys 1..5, in logical pixels; the middle one is the default (`~` returns to it).
pub const CELL_LEVELS: [f32; 5] = [88.0, 128.0, 176.0, 224.0, 264.0];
pub const CELL_DEFAULT: f32 = 176.0;
pub const CELL_MIN: f32 = 72.0;
pub const CELL_MAX: f32 = 264.0;

#[derive(Clone, Debug, PartialEq)]
pub struct Persist {
    pub dir: Option<PathBuf>,
    pub view: ViewMode,
    /// Thumbnail cell width in logical pixels.
    pub cell: f32,
    pub show: Show,
    pub folders: bool,
    pub hidden: bool,
    pub sort: SortKey,
    pub sort_desc: bool,
    /// The column the details view is sorted by, when it is not a plain folder key (its own line, so an older
    /// program still reads `sort` it knows).
    pub fact_sort: Option<Col>,
    /// Which details columns are shown.
    pub columns: Columns,
    pub pin_top: bool,
    pub pin_left: bool,
    pub pin_right: bool,
    pub names: bool,
    /// The group view: what the files are grouped by, and in which direction the groups run.
    pub group: GroupBy,
    pub group_desc: bool,
    /// The one-time first-run hint (where the menus and panels are) has been shown on this PC.
    pub seen_hint: bool,
    /// Where the search box looks (remembered, but a start never begins a search by itself).
    pub search_scope: Scope,
}

impl Default for Persist {
    fn default() -> Self {
        Persist { dir: None, view: ViewMode::Thumbs, cell: CELL_DEFAULT, show: Show::Media, folders: true, hidden: false, sort: SortKey::Name, sort_desc: false, fact_sort: None, columns: Columns::default_set(), pin_top: false, pin_left: false, pin_right: false, names: true, group: GroupBy::None, group_desc: false, seen_hint: false, search_scope: Scope::Folder }
    }
}

fn parse_bool(v: &str) -> Option<bool> {
    match v.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Some(true),
        "0" | "false" | "no" | "off" => Some(false),
        _ => None,
    }
}

impl Persist {
    pub fn path() -> PathBuf {
        // The unit tests build a whole App, and that saves its state: never into the real gallery.ini of this PC.
        if cfg!(test) {
            return std::env::temp_dir().join(format!("nugallery-test-{}.ini", std::process::id()));
        }
        if let Some(p) = std::env::var_os("NUGALLERY_STATE") {
            return PathBuf::from(p);
        }
        let base = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
        base.join("NuViewer").join("gallery.ini")
    }

    pub fn load() -> Persist {
        std::fs::read_to_string(Self::path()).map(|t| Self::parse(&t)).unwrap_or_default()
    }

    pub fn save(&self) {
        let path = Self::path();
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(path, self.serialize());
    }

    pub fn parse(text: &str) -> Persist {
        let mut p = Persist::default();
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            let (k, v) = (k.trim().to_ascii_lowercase(), v.trim());
            match k.as_str() {
                "dir" => p.dir = (!v.is_empty()).then(|| PathBuf::from(v)),
                "view" => p.view = ViewMode::from_id(v).unwrap_or(p.view),
                "cell" => p.cell = v.parse::<f32>().ok().map(|c| c.clamp(CELL_MIN, CELL_MAX)).unwrap_or(p.cell),
                "show" => p.show = Show::from_id(v).unwrap_or(p.show),
                "folders" => p.folders = parse_bool(v).unwrap_or(p.folders),
                "hidden" => p.hidden = parse_bool(v).unwrap_or(p.hidden),
                "sort" => p.sort = SortKey::from_id(v).unwrap_or(p.sort),
                "sort_desc" => p.sort_desc = parse_bool(v).unwrap_or(p.sort_desc),
                "fact_sort" => p.fact_sort = Col::from_id(v),
                "columns" => p.columns = Columns::parse(v),
                "pin_top" => p.pin_top = parse_bool(v).unwrap_or(p.pin_top),
                "pin_left" => p.pin_left = parse_bool(v).unwrap_or(p.pin_left),
                "pin_right" => p.pin_right = parse_bool(v).unwrap_or(p.pin_right),
                "names" => p.names = parse_bool(v).unwrap_or(p.names),
                "group" => p.group = GroupBy::from_id(v).unwrap_or(p.group),
                "group_desc" => p.group_desc = parse_bool(v).unwrap_or(p.group_desc),
                "seen_hint" => p.seen_hint = parse_bool(v).unwrap_or(p.seen_hint),
                "search_scope" => p.search_scope = Scope::from_id(v).unwrap_or(p.search_scope),
                _ => {}
            }
        }
        p
    }

    pub fn serialize(&self) -> String {
        let b = |v: bool| if v { "1" } else { "0" };
        format!(
            "# NuGallery state (written by the program)\ndir = {}\nview = {}\ncell = {}\nshow = {}\nfolders = {}\nhidden = {}\nsort = {}\nsort_desc = {}\nfact_sort = {}\ncolumns = {}\npin_top = {}\npin_left = {}\npin_right = {}\nnames = {}\ngroup = {}\ngroup_desc = {}\nseen_hint = {}\nsearch_scope = {}\n",
            self.dir.as_ref().map(|d| d.display().to_string()).unwrap_or_default(),
            self.view.id(),
            self.cell,
            self.show.id(),
            b(self.folders),
            b(self.hidden),
            self.sort.id(),
            b(self.sort_desc),
            self.fact_sort.map(|c| c.id()).unwrap_or_default(),
            self.columns.names(),
            b(self.pin_top),
            b(self.pin_left),
            b(self.pin_right),
            b(self.names),
            self.group.id(),
            b(self.group_desc),
            b(self.seen_hint),
            self.search_scope.id(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let p = Persist { dir: Some(PathBuf::from("D:\\รูป\\2025")), view: ViewMode::Details, cell: 128.0, show: Show::Raw, folders: false, hidden: true, sort: SortKey::Size, sort_desc: true, fact_sort: Some(Col::Dimensions), columns: Columns::parse("size,fps,tags"), pin_top: true, pin_left: true, pin_right: false, names: false, group: GroupBy::Date, group_desc: true, seen_hint: true, search_scope: Scope::Computer };
        assert_eq!(Persist::parse(&p.serialize()), p);
    }

    #[test]
    fn an_older_file_loads_and_the_new_lines_do_not_disturb_it() {
        // What an older version wrote: no fact_sort, no columns.
        let old = Persist::parse("dir = C:\\pics\nview = details\nsort = date\nsort_desc = 1\n");
        assert_eq!((old.view, old.sort, old.sort_desc), (ViewMode::Details, SortKey::Modified, true));
        assert_eq!(old.fact_sort, None);
        assert_eq!(old.columns, Columns::default_set());
        // The new file keeps `sort` a value the older program knows, on its own line.
        let new = Persist::parse("sort = name\nsort_desc = 0\nfact_sort = dimensions\ncolumns = size,type\n");
        assert_eq!(SortKey::from_id("name"), Some(new.sort), "an older program still reads its key");
        assert_eq!((new.fact_sort, new.columns.ids()), (Some(Col::Dimensions), vec![Col::Name, Col::Size, Col::Type]));
        assert_eq!(Persist::parse("fact_sort = nonsense\ncolumns = banana").fact_sort, None);
    }

    #[test]
    fn bad_values_fall_back_to_defaults() {
        let p = Persist::parse("view = banana\ncell = 5000\nshow = ?\nsort = zzz\nfolders = maybe\nnoise\n= x\n");
        let d = Persist::default();
        assert_eq!((p.view, p.show, p.sort, p.folders), (d.view, d.show, d.sort, d.folders));
        assert_eq!(p.cell, CELL_MAX, "sizes are clamped");
        assert_eq!(Persist::parse(""), d);
    }

    #[test]
    fn levels_are_sensible() {
        assert!(CELL_LEVELS.windows(2).all(|w| w[0] < w[1]));
        assert!(CELL_LEVELS[0] >= CELL_MIN && CELL_LEVELS[4] <= CELL_MAX);
        assert_eq!(CELL_LEVELS[2], CELL_DEFAULT);
    }
}
