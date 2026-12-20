//! The right-click menu and the toolbar's drop-down menus. Menu items are numbered as they are added; the number picked
//! maps back to a `Cmd` through the list built with the menu, so the code that builds a menu and the code that
//! runs its choice can't drift apart.

use crate::app::App;
use crate::chrome::Btn;
use crate::columns::{Col, GallerySort};
use crate::keys::{cmd_action, GalleryKeys};
use crate::model::{Entry, Show, SimFilter};
use crate::search::Scope;
use crate::state::{ViewCmd, ViewMode};
use crate::groups::GroupBy;
use nv_core::folder::SortKey;
use nv_win::menu::{icon, popup, Entry as Item};
use nv_win::menubar::{Outcome, Press};

pub use nv_core::quick_edit::QuickOp;

/// A user-chosen name in a menu line: `&` marks the keyboard letter there, so a real one is doubled.
fn menu_name(s: &str) -> String {
    s.replace('&', "&&")
}

/// The picture in front of a menu line (Segoe MDL2 Assets), the gallery's own table of `Cmd`s. The viewer has the same idea
/// in `mouse.rs::action_icon`; every line the gallery builds gets one, so no line is left without.
fn cmd_icon(cmd: &Cmd) -> char {
    use Cmd::*;
    let quick = |op: QuickOp| match op {
        QuickOp::RotateLeft => icon::TURN_LEFT,
        QuickOp::RotateRight => icon::TURN_RIGHT,
        QuickOp::FlipH => icon::FLIP_H,
        QuickOp::FlipV => icon::FLIP_V,
    };
    match cmd {
        QuickPng | QuickJpeg | QuickUpscale | UpscaleModel | Convert(_) => icon::CONVERT,
        Open => icon::OPEN,
        Slideshow => icon::SLIDESHOW,
        Quick(op) => quick(*op),
        NuEditor => icon::EDIT,
        EditWith(_) => icon::OPEN_WITH,
        ChooseProgram => icon::OPEN_WITH,
        SetUpPrograms => icon::SETTINGS,
        ShowLocation | OpenFolderInExplorer | OpenFileFolder => icon::FOLDER,
        Refresh | ClearThumbs => icon::REFRESH,
        Shuffle => icon::SHUFFLE,
        SelectItem | SelectAll | SelectNone | SelectInvert => icon::SELECT,
        Scope(_) | AdvancedSearch | ClearSearch => icon::FILTER,
        CopyImage | CopyFile | CopyTo => icon::COPY,
        CopyPath => icon::LINK,
        Cut | MoveTo => icon::CUT,
        Paste => icon::PAGE,
        Print => icon::PRINT,
        Share => icon::SHARE,
        ExtractFrames => icon::SCAN,
        NewFolder => icon::ADD,
        Rename => icon::RENAME,
        Delete => icon::DELETE,
        Compress | Extract => icon::STACK,
        MakePdf | MakeContactSheet | MakeSlideshow => icon::PAGE,
        BatchRename | BatchConvert | ConvertVideo | BatchTimes | BatchStrip => icon::SLIDERS,
        Sort(_) | GroupDir(_) => icon::SORT,

        GroupBy(_) | GroupCycle | ToggleSequences => icon::LIBRARY,
        Show(_) | RatingFilter(_) | SimFilter(_) => icon::FILTER,
        KeepBest => icon::STAR,
        ToggleFolders => icon::FOLDER,
        ToggleHidden | ToggleNames => icon::VIEW,
        RawLook => icon::CAMERA,
        View(_) => icon::VIEW,
        PinTop | PinLeft | PinRight => icon::SIDEBAR,
        Fullscreen => icon::FULLSCREEN,
        Borderless => icon::WINDOW,
        PickColour => icon::DOT,
        Palette => icon::PALETTE,
        Help => icon::HELP,
        OpenWithApp(_) | OpenWithChoose => icon::OPEN_WITH,
        Properties => icon::INFO,
        Settings | ViewerSettings => icon::SETTINGS,
        Undo | UndoEdit => icon::UNDO,
        ZoomIn => icon::ZOOM_IN,
        ZoomOut => icon::ZOOM_OUT,
        ZoomReset => icon::ZOOM,
        TogglePairs => icon::STACK,
        Rate(_) => icon::STAR,
        Collection(_) => icon::STAR,
        Plugin(_, _) => icon::PLUGIN,
        PluginsFolder => icon::FOLDER,
        PluginsReload => icon::REFRESH,
        Importer => icon::DOWNLOAD,
        Exit => icon::CLOSE,
    }
}

/// What "Quick convert" can do in one click.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Preset {
    JpegHigh,
    JpegSmall,
    Png,
    Webp,
    Bmp,
    Resize(u32),
}

impl Preset {
    pub fn label(self) -> String {
        match self {
            Preset::JpegHigh => "JPEG — high quality (92)".into(),
            Preset::JpegSmall => "JPEG — small file (75)".into(),
            Preset::Png => "PNG".into(),
            Preset::Webp => "WebP (lossless)".into(),
            Preset::Bmp => "BMP".into(),
            Preset::Resize(n) => format!("JPEG, longest side {n} px"),
        }
    }

    pub fn target(self) -> nv_editor::convert::Out {
        use nv_editor::convert::Out;
        match self {
            Preset::JpegHigh => Out::Jpeg(92),
            Preset::JpegSmall | Preset::Resize(_) => Out::Jpeg(if matches!(self, Preset::Resize(_)) { 88 } else { 75 }),
            Preset::Png => Out::Png,
            Preset::Webp => Out::Webp,
            Preset::Bmp => Out::Bmp,
        }
    }

    pub fn max_edge(self) -> Option<u32> {
        if let Preset::Resize(n) = self { Some(n) } else { None }
    }
}

/// What the "Picks (collections)" menu can do. The work is in `collections_ui.rs`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CollectionCmd {
    /// Ask for a name and add the selection to it (a new name makes a new collection).
    Add,
    /// Ask for a name and make an empty collection.
    New,
    /// Add the selection to this collection (an existing one, by name).
    AddTo(String),
    /// Show this collection.
    Open(String),
    /// Rename the collection on screen.
    Rename,
    /// Delete the collection on screen (its pictures stay).
    Delete,
    /// The collection on screen as CSV.
    Export,
    /// Into the collection on screen, keeping what it has.
    ImportMerge,
    /// Into the collection on screen, throwing its old list away first.
    ImportReplace,
    /// Stat every entry on a worker thread and flag the missing ones.
    CheckMissing,
    /// Remove the entries the check found missing.
    CleanMissing,
    /// Read the `.lst` file again.
    Reload,
}

#[derive(Clone, Debug)]
pub enum Cmd {
    QuickPng,
    QuickJpeg,
    /// Every picked picture made larger in the background (NuTasks), with the factor and filter from Settings.
    QuickUpscale,
    /// The "Upscale by model" window for the picked pictures.
    UpscaleModel,
    Open,
    Slideshow,
    Quick(QuickOp),
    NuEditor,
    EditWith(usize),
    ChooseProgram,
    SetUpPrograms,
    ShowLocation,
    /// Open the folder of the selected hit (a search lists files from many folders) with the file selected.
    OpenFileFolder,
    /// Where the search looks (this folder / with subfolders / the whole computer).
    Scope(crate::search::Scope),
    /// The advanced search dialog.
    AdvancedSearch,
    /// Leave the search: the box empty, no criteria, the folder back.
    ClearSearch,
    Refresh,
    Shuffle,
    SelectItem,
    SelectAll,
    SelectNone,
    SelectInvert,
    CopyImage,
    CopyFile,
    CopyPath,
    Cut,
    Paste,
    CopyTo,
    MoveTo,
    Print,
    Share,
    ExtractFrames,
    NewFolder,
    Rename,
    Delete,
    Compress,
    Extract,
    MakePdf,
    MakeContactSheet,
    MakeSlideshow,
    Convert(Preset),
    BatchRename,
    BatchConvert,
    ConvertVideo,
    BatchTimes,
    BatchStrip,
    /// Sort by the shared folder key, or by a details column on top of it (see `GallerySort`).
    Sort(GallerySort),
    /// Group view: what to group by / in which direction the groups run / the next grouping.
    GroupBy(GroupBy),
    GroupDir(bool),
    GroupCycle,
    Show(Show),
    ToggleFolders,
    ToggleHidden,
    ToggleNames,
    RawLook,
    View(crate::state::ViewCmd),
    PinTop,
    PinLeft,
    PinRight,
    Fullscreen,
    Borderless,
    PickColour,
    Palette,
    Help,
    OpenFolderInExplorer,
    /// Open the file with a program Windows offers for it (`Handler::id`).
    OpenWithApp(String),
    /// Windows' own "choose an app" window.
    OpenWithChoose,
    Properties,
    Settings,
    ClearThumbs,
    ViewerSettings,
    Undo,
    /// Put back the original of a picture NuEditor burned an edit into (the shared burn-in journal).
    UndoEdit,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    ToggleSequences,
    TogglePairs,
    Rate(nv_core::xmp::RateChange),
    Collection(CollectionCmd),
    /// A plug-in's command: (plug-in, command) in `nv_core::plugins::current()`.
    Plugin(usize, usize),
    PluginsFolder,
    PluginsReload,
    RatingFilter(nv_core::xmp::Filter),
    /// Show only the exact duplicates / similar pictures (`Off` shows everything).
    SimFilter(SimFilter),
    /// Preview a similar group, keep the best and delete (or reject) the rest.
    KeepBest,
    Importer,
    Exit,
}

/// The menu bar's labels (`&` marks the Alt+letter).
pub const BAR_LABELS: [&str; 5] = ["&File", "&Edit", "&View", "&Tools", "&Help"];

#[derive(Default)]
struct Builder<'a> {
    cmds: Vec<Cmd>,
    /// The keys in force: a line whose command has one shows it, generated (so a remap shows up in the menu at once).
    keys: Option<&'a GalleryKeys>,
}

impl<'a> Builder<'a> {
    fn new(keys: &'a GalleryKeys) -> Builder<'a> {
        Builder { cmds: Vec::new(), keys: Some(keys) }
    }

    /// The line's text with the live shortcut hint: the caller's own hint (after a tab) is replaced by the key bound now.
    fn hinted(&self, cmd: &Cmd, text: impl Into<String>) -> String {
        let mut text = text.into();
        if let (Some(keys), Some(a)) = (self.keys, cmd_action(cmd)) {
            let hint = keys.hint(a);
            if !hint.is_empty() {
                if let Some((base, _)) = text.split_once('\t') {
                    text = base.to_string();
                }
                text.push('\t');
                text.push_str(&hint);
            }
        }
        text
    }

    fn item(&mut self, cmd: Cmd, text: impl Into<String>) -> Item {
        let text = self.hinted(&cmd, text);
        let icon = cmd_icon(&cmd);
        self.cmds.push(cmd);
        Item::item(self.cmds.len() as u32, text).icon(icon)
    }

    fn checked(&mut self, cmd: Cmd, text: impl Into<String>, on: bool) -> Item {
        let text = self.hinted(&cmd, text);
        let icon = cmd_icon(&cmd);
        self.cmds.push(cmd);
        Item::checked(self.cmds.len() as u32, text, on).icon(icon)
    }

    fn sub(&mut self, text: &str, items: Vec<Item>) -> Item {
        Item::sub(text, items)
    }
}

/// The columns the "Sort by" menu offers after the plain keys: every fact column, in the view's order
/// (Folder only when the listing is not one folder).
fn sort_columns(folder_col: bool) -> Vec<Col> {
    Col::ORDER.into_iter().filter(|c| c.base_key().is_none() && (*c != Col::Folder || folder_col)).collect()
}

/// The "Columns" menu's lines: every column in the view's order (Folder only when it means something) with
/// whether it is shown. The name is always shown and not switchable.
fn column_lines(columns: crate::columns::Columns, folder_col: bool) -> Vec<(Col, bool)> {
    Col::ORDER.into_iter().filter(|c| *c != Col::Folder || folder_col).map(|c| (c, c == Col::Name || columns.has(c))).collect()
}

impl App {
    /// "Open with": the programs Windows lists for the first selected file, and "Choose another app".
    fn open_with_menu(&self, b: &mut Builder, picked: &[&Entry]) -> Item {
        let first = picked.iter().find(|e| !e.is_dir()).map(|e| e.path.clone());
        let mut items: Vec<Item> = Vec::new();
        if let Some(p) = &first {
            for h in nv_win::openwith::handlers(p).into_iter().take(14) {
                items.push(b.item(Cmd::OpenWithApp(h.id.clone()), h.name));
            }
        }
        if !items.is_empty() {
            items.push(Item::Separator);
        }
        items.push(b.item(Cmd::OpenWithChoose, "Choose another app…"));
        Item::Submenu { text: "Open with".into(), items, enabled: first.is_some(), icon: icon::OPEN_WITH }
    }

    /// "Plug-ins": the commands that apply to the first selected file, then the plug-ins folder and a reload.
    fn plugins_menu(&self, b: &mut Builder, first: Option<&Entry>) -> Item {
        let loaded = nv_core::plugins::current();
        let mut items: Vec<Item> = match first {
            Some(e) => loaded.commands_for(&e.path).into_iter().map(|(pi, ci, name)| b.item(Cmd::Plugin(pi, ci), name)).collect(),
            None => Vec::new(),
        };
        if items.is_empty() {
            items.push(Item::item(u32::MAX, if loaded.plugins.is_empty() { "No plug-ins installed" } else { "No plug-in command for this file" }).enabled(false).icon(icon::INFO));
        }
        items.push(Item::Separator);
        items.push(b.item(Cmd::PluginsFolder, "Open the plug-ins folder…"));
        let reload = if loaded.skipped.is_empty() {
            nv_text::tf("menu.plugins_reload", &[&loaded.plugins.len()])
        } else {
            nv_text::tf("menu.plugins_reload_skipped", &[&loaded.plugins.len(), &loaded.skipped.len()])
        };
        items.push(b.item(Cmd::PluginsReload, reload));
        Item::Submenu { text: "Plug-ins".into(), items, enabled: true, icon: icon::PLUGIN }
    }

    /// "Rating": stars, reject and colour labels for the selected pictures (the checked ones are what the focused picture has).
    fn rate_menu(&self, b: &mut Builder, enabled: bool) -> Item {
        use nv_core::xmp::{Label, RateChange};
        let now = self.sel.cursor.and_then(|c| self.listing.get(c)).and_then(|e| self.listing.ratings.get(&e.id)).copied().unwrap_or_default();
        let mut items: Vec<Item> = (0..=5u8)
            .map(|n| {
                let text = if n == 0 { "No stars\tShift+0".to_string() } else { format!("{}\tShift+{n}", "\u{2605}".repeat(n as usize)) };
                b.checked(Cmd::Rate(RateChange::Stars(n)), text, !now.rejected && now.stars == n)
            })
            .collect();
        items.push(b.checked(Cmd::Rate(RateChange::ToggleReject), "Rejected\tCtrl+Shift+X", now.rejected));
        items.push(Item::Separator);
        for (l, key) in Label::ALL.into_iter().zip(["Shift+6", "Shift+7", "Shift+8", "Shift+9", "Shift+`"]) {
            items.push(b.checked(Cmd::Rate(RateChange::Label(Some(l))), format!("{}\t{key}", l.name()), now.label == Some(l)));
        }
        items.push(b.item(Cmd::Rate(RateChange::Label(None)), "No label\tCtrl+Shift+`"));
        Item::Submenu { text: "Rating (XMP)".into(), items, enabled, icon: icon::STAR }
    }

    /// "Show rating": only the pictures with at least so many stars, a colour label, not rated, rejected ...
    fn rating_filter_items(&self, b: &mut Builder) -> Vec<Item> {
        use nv_core::xmp::{Filter, Label};
        let cur = self.listing.rating_filter;
        let mut fs = vec![Filter::All, Filter::HideRejected];
        fs.extend((1..=5).rev().map(Filter::AtLeast));
        fs.extend([Filter::Unrated, Filter::Rejected]);
        fs.extend(Label::ALL.into_iter().map(Filter::Label));
        fs.into_iter().map(|f| b.checked(Cmd::RatingFilter(f), f.label(), cur == f)).collect()
    }

    /// "Picks (collections)": add the selection, open one, and on the one shown rename / delete / export / import /
    /// check missing. The list of collections is the folder's `.lst` files, read when the menu opens (a handful of names).
    fn collections_menu(&self, b: &mut Builder) -> Item {
        let has = !self.sel.entries(&self.listing).is_empty();
        let here = self.listing.collection.as_ref().map(|c| c.data.name.clone());
        let mut items = vec![
            b.item(Cmd::Collection(CollectionCmd::Add), "Add selection to collection…").enabled(has),
            b.item(Cmd::Collection(CollectionCmd::New), "New collection…"),
            Item::Separator,
        ];
        let files = nv_core::collections::list_files();
        if files.is_empty() {
            items.push(Item::item(u32::MAX, "No collections yet").enabled(false).icon(icon::INFO));
        } else {
            for p in files {
                let Some(name) = nv_core::collections::name_of(&p) else { continue };
                let mut sub = vec![b.item(Cmd::Collection(CollectionCmd::Open(name.clone())), "Open")];
                if has {
                    sub.push(b.item(Cmd::Collection(CollectionCmd::AddTo(name.clone())), "Add the selection"));
                }
                items.push(Item::sub(menu_name(&name), sub).icon(icon::STAR));
            }
        }
        if let Some(name) = here {
            items.push(Item::Separator);
            items.push(b.item(Cmd::Collection(CollectionCmd::Rename), nv_text::tf("collections.rename_menu", &[&menu_name(&name)])));
            items.push(b.item(Cmd::Collection(CollectionCmd::Delete), nv_text::tf("collections.delete_menu", &[&menu_name(&name)])));
            items.push(Item::Separator);
            items.push(b.item(Cmd::Collection(CollectionCmd::Export), "Export as CSV…"));
            items.push(b.item(Cmd::Collection(CollectionCmd::ImportMerge), "Import (merge)…"));
            items.push(b.item(Cmd::Collection(CollectionCmd::ImportReplace), "Import (replace)…"));
            items.push(Item::Separator);
            let n = self.listing.missing.len();
            items.push(b.item(Cmd::Collection(CollectionCmd::CheckMissing), "Check missing files"));
            items.push(b.item(Cmd::Collection(CollectionCmd::CleanMissing), if n > 0 { nv_text::tf("collections.remove_n_menu", &[&n]) } else { "Remove missing…".into() }).enabled(n > 0));
            items.push(b.item(Cmd::Collection(CollectionCmd::Reload), "Read the file again\tF5"));
        }
        Item::sub("Picks (collections)", items).icon(icon::STAR)
    }

    /// The "Similar pictures": off / exact duplicates / similar, plus a note while the hash scan is still running.
    fn sim_filter_items(&self, b: &mut Builder) -> Vec<Item> {
        let cur = self.listing.sim_filter;
        let scanning = cur.on() && self.hashing();
        let mut items: Vec<Item> = SimFilter::ALL
            .iter()
            .map(|&f| {
                let shown = nv_text::tr(f.label()).into_owned();
                let label = if scanning && f == cur { nv_text::tf("sim.scanning_now", &[&shown]) } else { shown };
                b.checked(Cmd::SimFilter(f), label, cur == f)
            })
            .collect();
        items.push(Item::Separator);
        let ready = cur.on() && !scanning;
        items.push(b.item(Cmd::KeepBest, "Keep the best…").enabled(ready));
        if scanning {
            items.push(Item::Separator);
            items.push(Item::item(u32::MAX, "Scanning…").enabled(false).icon(icon::INFO));
        }
        items
    }

    /// "Search": where to look (the scope), the advanced dialog and clearing it. In the scope button's menu and in
    /// the Edit menu, so both are the same list.
    fn search_items(&self, b: &mut Builder) -> Vec<Item> {
        let mut v: Vec<Item> = Scope::ALL.iter().map(|&s| b.checked(Cmd::Scope(s), nv_text::tr(s.label()).into_owned(), self.search.scope == s)).collect();
        v.push(Item::Separator);
        v.push(b.item(Cmd::AdvancedSearch, nv_text::tr("Advanced search…").into_owned()));
        v.push(b.item(Cmd::ClearSearch, nv_text::tr("Clear search").into_owned()).enabled(!self.listing.search.is_empty() || !self.search.criteria.is_empty() || self.search.active()));
        v
    }

    /// The right-click menu, in the order the gallery's design asks for.
    pub fn context_menu(&mut self, x: i32, y: i32) {
        let picked: Vec<&Entry> = self.sel.entries(&self.listing);
        let n = self.sel.count(&self.listing).max(picked.len().min(1));
        let has = !picked.is_empty();
        let many = self.sel.count(&self.listing) >= 2;
        let any_file = picked.iter().any(|e| !e.is_dir());
        let any_pic = picked.iter().any(|e| e.viewable());
        let any_text = picked.iter().any(|e| nv_core::textfiles::is_text_path(&e.path));
        let all_rewritable = !picked.is_empty() && picked.iter().all(|e| nv_editor::save::Format::of_extension(&e.ext).is_some());
        let paste_ok = nv_win::transfer::clipboard_has_content();
        let externals: Vec<String> = self.settings.external.iter().map(|e| e.name.clone()).collect();
        let shuffled = self.listing.order.shuffle.is_some();
        let focused = self.sel.cursor.and_then(|c| self.listing.get(c)).filter(|e| !e.is_dir()).map(|e| e.path.clone());
        let can_undo_edit = focused.as_ref().is_some_and(|p| nv_editor::journal::last_for(&crate::ops::backup_dir(), p).is_some());
        let _ = n;
        let mut b = Builder::new(&self.keys);

        let mut menu: Vec<Item> = Vec::new();
        // -- open
        menu.push(b.item(Cmd::Open, "Open\tSpace").enabled(has));
        menu.push(b.item(Cmd::Slideshow, "Slideshow\tF8").enabled(any_pic));
        let ow = self.open_with_menu(&mut b, &picked);
        menu.push(ow);
        menu.push(b.item(Cmd::ShowLocation, "Show file location\tCtrl+E").enabled(has));
        if self.listing.is_search() {
            menu.push(b.item(Cmd::OpenFileFolder, nv_text::tr("Open the file's folder").into_owned()).enabled(has && !many));
        }
        menu.push(Item::Separator);
        // -- change it
        menu.push(b.item(Cmd::NuEditor, "Edit in NuEditor\tF4").enabled(any_pic && !many));
        if any_text {
            menu.push(b.item(Cmd::NuEditor, "Edit text in NuNote\tF4").enabled(!many));
        }
        let mut with: Vec<Item> = externals.iter().enumerate().map(|(i, name)| b.item(Cmd::EditWith(i), name.clone())).collect();
        if !with.is_empty() {
            with.push(Item::Separator);
        }
        with.push(b.item(Cmd::ChooseProgram, "Choose a program…"));
        with.push(b.item(Cmd::SetUpPrograms, "Set up the list…"));
        menu.push(Item::sub("Edit with…", with).icon(icon::EDIT).enabled(any_file));
        let quick: Vec<Item> = [QuickOp::RotateLeft, QuickOp::RotateRight, QuickOp::FlipH, QuickOp::FlipV].iter().map(|&q| b.item(Cmd::Quick(q), q.label())).collect();
        menu.push(Item::sub("Rotate & flip", quick).icon(icon::ROTATE).enabled(all_rewritable));
        // A burn-in made in NuEditor is not a session step: it is restored from the shared journal (focused picture only).
        menu.push(b.item(Cmd::UndoEdit, "Undo edit").enabled(can_undo_edit));
        // One click, no questions: next to each file, same name, nothing lost (PNG is lossless, JPEG is quality 100 at full colour resolution).
        let mut convert: Vec<Item> = vec![b.item(Cmd::QuickPng, nv_core::i18n::t("menu.convert_png")).enabled(any_pic), b.item(Cmd::QuickJpeg, nv_core::i18n::t("menu.convert_jpeg")).enabled(any_pic), Item::Separator];
        convert.extend([Preset::JpegHigh, Preset::JpegSmall, Preset::Png, Preset::Webp, Preset::Bmp, Preset::Resize(1920), Preset::Resize(1280), Preset::Resize(800)].iter().map(|&p| b.item(Cmd::Convert(p), p.label())));
        menu.push(Item::sub("Quick convert", convert).icon(icon::CONVERT).enabled(any_pic));
        // Quick upscale and the model upscale are both "make it bigger": one level down keeps the menu short.
        let upscale = vec![
            b.item(Cmd::QuickUpscale, crate::ops::quick_upscale_label()).enabled(any_pic && self.archive.is_none()),
            b.item(Cmd::UpscaleModel, nv_core::i18n::t("menu.upscale_model")).enabled(any_pic && self.archive.is_none()),
        ];
        menu.push(Item::sub("Upscale", upscale).icon(icon::ZOOM_IN).enabled(any_pic && self.archive.is_none()));
        let plugins = self.plugins_menu(&mut b, picked.iter().find(|e| !e.is_dir()).copied());
        menu.push(plugins);
        menu.push(Item::Separator);
        // -- clipboard, copy, move
        menu.push(b.item(Cmd::Paste, "Paste\tCtrl+V").enabled(paste_ok && !self.listing.is_collection() && !self.listing.is_search()));
        let copy_move = vec![
            b.item(Cmd::CopyFile, "Copy file\tCtrl+C").enabled(has),
            b.item(Cmd::Cut, "Cut\tCtrl+X").enabled(has),
            Item::Separator,
            b.item(Cmd::CopyImage, "Copy picture").enabled(any_pic),
            b.item(Cmd::CopyPath, "Copy path\tCtrl+Shift+C").enabled(has),
            Item::Separator,
            b.item(Cmd::CopyTo, "Copy to…\tF7").enabled(has),
            b.item(Cmd::MoveTo, "Move to…\tF6").enabled(has),
        ];
        menu.push(Item::sub("Copy & move", copy_move).icon(icon::COPY).enabled(has));
        menu.push(Item::Separator);
        // -- the files
        menu.push(b.item(Cmd::NewFolder, "New folder\tCtrl+N").enabled(!self.listing.is_collection() && !self.listing.is_search()));
        menu.push(b.item(Cmd::Rename, "Rename\tF2").enabled(has && !many));
        menu.push(b.item(Cmd::Delete, "Delete\tDel").enabled(has));
        if self.listing.sim_filter.on() {
            menu.push(b.item(Cmd::KeepBest, "Keep the best of this group…").enabled(!self.hashing()));
        }
        if !self.undo.is_empty() {
            menu.push(b.item(Cmd::Undo, format!("{}\tCtrl+Z", self.undo_label())));
        }
        if many {
            let batch = vec![
                b.item(Cmd::BatchRename, "Rename…"),
                b.item(Cmd::BatchConvert, "Convert…"),
                b.item(Cmd::ConvertVideo, "Convert video…"),
                b.item(Cmd::BatchTimes, "Change time stamp…"),
                b.item(Cmd::BatchStrip, "Remove metadata…"),
            ];
            menu.push(Item::sub("Batch", batch).icon(icon::SLIDERS));
        }
        let select = vec![
            b.item(Cmd::SelectItem, "Item (toggle)").enabled(has),
            b.item(Cmd::SelectAll, "All\tCtrl+A"),
            b.item(Cmd::SelectNone, "None\tEsc"),
            b.item(Cmd::SelectInvert, "Invert"),
        ];
        menu.push(Item::sub("Select", select).icon(icon::SELECT));
        let rate = self.rate_menu(&mut b, any_pic);
        menu.push(rate);
        let picks = self.collections_menu(&mut b);
        menu.push(picks);
        let any_archive = picked.iter().any(|e| nv_core::archive_tools::is_archive(&e.path));
        let more = vec![
            b.item(Cmd::Print, "Print\tCtrl+P").enabled(any_pic),
            b.item(Cmd::Share, "Share to\u{2026}\tCtrl+Shift+H").enabled(any_file),
            b.item(Cmd::ExtractFrames, "Extract frames\u{2026}\tCtrl+Shift+M").enabled(any_file),
            Item::Separator,
            b.item(Cmd::Compress, nv_text::t("menu.compress")).enabled(has),
            b.item(Cmd::Extract, "Unpack here").enabled(any_archive),
            b.item(Cmd::MakePdf, "Make a PDF").enabled(true),
            b.item(Cmd::MakeContactSheet, "Make a contact sheet (PNG)").enabled(any_pic),
            b.item(Cmd::MakeSlideshow, "Make a slideshow (MP4 / WebM)").enabled(true),
            b.item(Cmd::ConvertVideo, "Convert video…").enabled(any_pic),
            Item::Separator,
            b.item(Cmd::Properties, "Properties"),
        ];
        menu.push(Item::sub("More", more).icon(icon::MORE));
        menu.push(Item::Separator);
        // -- the folder: how it is shown, and the program's settings
        let mut view: Vec<Item> = ViewMode::ALL.iter().map(|&v| b.checked(Cmd::View(ViewCmd::Mode(v)), v.label(), self.mode == v)).collect();
        view.push(Item::Separator);
        view.push(b.item(Cmd::ZoomIn, "Larger thumbnails\tCtrl +"));
        view.push(b.item(Cmd::ZoomOut, "Smaller thumbnails\tCtrl −"));
        view.push(b.item(Cmd::ZoomReset, "Default size\tCtrl 0"));
        view.push(Item::Separator);
        view.push(b.checked(Cmd::ToggleFolders, "Folders", self.listing.folders));
        view.push(b.checked(Cmd::ToggleHidden, "Hidden files", self.persist.hidden));
        view.push(b.checked(Cmd::ToggleNames, "File names under thumbnails", self.persist.names));
        let show: Vec<Item> = Show::ALL_CHOICES.iter().map(|&s| b.checked(Cmd::Show(s), s.label(), self.listing.show == s)).collect();
        view.push(Item::Separator);
        view.push(b.sub("Show only", show).icon(icon::FILTER));
        let cols = self.columns_menu(&mut b);
        view.push(b.sub("Columns", cols).icon(icon::VIEW));
        view.push(Item::Separator);
        view.push(b.item(Cmd::Refresh, "Refresh\tF5"));
        menu.push(b.sub("View", view).icon(icon::VIEW));
        let mut sort = self.sort_items(&mut b);
        sort.push(Item::Separator);
        sort.push(b.checked(Cmd::Shuffle, "Shuffle\tCtrl+R", shuffled));
        menu.push(b.sub("Sort by", sort).icon(icon::SORT));
        let mut group = self.group_items(&mut b);
        group.push(Item::Separator);
        group.push(b.checked(Cmd::ToggleSequences, "Group image sequences\tCtrl+G", self.settings.sequences));
        group.push(b.checked(Cmd::TogglePairs, "Group RAW + JPG pairs\tCtrl+Shift+G", self.settings.pair_group));
        menu.push(b.sub("Group by", group).icon(icon::LIBRARY));
        menu.push(b.item(Cmd::Settings, "Settings…"));
        if let Some(id) = popup(self.hwnd, x, y, &menu) {
            if let Some(cmd) = b.cmds.get(id as usize - 1).cloned() {
                self.run_cmd(cmd);
            }
        }
    }

    // ---- the menu bar --------------------------------------------------------------------------------

    /// A left press: on a label it opens that menu; elsewhere it lets go of a keyboard-opened bar. True if the press was the bar's.
    pub fn menubar_press(&mut self, x: i32, y: i32) -> bool {
        match self.menubar.press(x, y, self.dpi) {
            Press::Nav(n) => {
                match n {
                    // "<": the program before this one is the viewer: the picked picture opens there; a folder goes up one level.
                    nv_win::menubar::Nav::Back => {
                        let picked_picture = self.sel.entries(&self.listing).first().is_some_and(|e| !e.is_dir() && e.viewable());
                        if picked_picture {
                            self.open_selected(false);
                        } else {
                            self.go_up();
                        }
                    }
                    nv_win::menubar::Nav::Close => self.exit(),
                }
                nv_win::invalidate(self.hwnd);
                true
            }
            Press::Title(i) => {
                self.open_menubar_menu(i);
                true
            }
            Press::Strip => {
                nv_win::invalidate(self.hwnd);
                true
            }
            Press::LetGo => {
                nv_win::invalidate(self.hwnd);
                false
            }
            Press::Off => false,
        }
    }

    /// A key: Alt+letter opens a menu; while the bar has the keyboard its arrows / Enter / Esc are its own. True if used.
    pub fn menubar_key(&mut self, vk: u32) -> bool {
        if self.active.is_some() {
            return false;
        }
        let m = nv_win::modifiers();
        if m.alt && !m.ctrl {
            if let Some(i) = self.menubar.key(vk, true) {
                self.open_menubar_menu(i);
                return true;
            }
            return false; // Alt+arrows, Alt+Enter: the gallery's own
        }
        if self.menubar.keyboard() {
            if let Some(i) = self.menubar.key(vk, false) {
                self.open_menubar_menu(i);
            }
            nv_win::invalidate(self.hwnd);
            return true;
        }
        false
    }

    pub fn open_menubar_menu(&mut self, mut i: usize) {
        loop {
            self.menubar.mark_open(i);
            // An invalidate is not served while this handler is busy: draw the frame with the open title now.
            self.draw();
            // A fresh builder each round: the id picked belongs to the menu it came from.
            let mut b = Builder::new(&self.keys);
            let menu = self.bar_menu(i, &mut b);
            match self.menubar.run(self.hwnd, i, &menu) {
                // The pointer moved onto another title: show that menu at once.
                Outcome::Switch(j) => i = j,
                Outcome::Picked(id) => {
                    if let Some(cmd) = b.cmds.get(id as usize - 1).cloned() {
                        self.run_cmd(cmd);
                    }
                    break;
                }
                Outcome::Closed => break,
            }
        }
        nv_win::invalidate(self.hwnd);
    }

    fn sort_items(&self, b: &mut Builder) -> Vec<Item> {
        let o = self.listing.order;
        let mut v: Vec<Item> = SortKey::ALL.iter().map(|&k| b.checked(Cmd::Sort(GallerySort::Key(k)), k.label().to_string(), o.shuffle.is_none() && o.key == k && self.listing.fact_sort.is_none())).collect();
        v.push(Item::Separator);
        v.extend(self.fact_sort_items(b));
        v.push(Item::Separator);
        v.push(b.checked(Cmd::Shuffle, "Shuffle\tCtrl+R", o.shuffle.is_some()));
        v
    }

    /// The "Sort by" lines of the details columns that are not plain folder keys (Folder only where it shows).
    fn fact_sort_items(&self, b: &mut Builder) -> Vec<Item> {
        sort_columns(self.folder_column())
            .into_iter()
            .map(|c| b.checked(Cmd::Sort(GallerySort::Column(c)), c.label().to_string(), self.listing.fact_sort == Some(c) && self.listing.order.shuffle.is_none()))
            .collect()
    }

    /// The "Columns" list: a check per column (the name always on), then all / the default ones.
    fn columns_menu(&self, b: &mut Builder) -> Vec<Item> {
        let mut v: Vec<Item> = Vec::new();
        for (c, on) in column_lines(self.persist.columns, self.folder_column()) {
            if c == Col::Name {
                v.push(Item::checked(u32::MAX, c.label(), true).enabled(false).icon(icon::VIEW));
            } else {
                v.push(b.checked(Cmd::View(crate::state::ViewCmd::Column(c)), c.label(), on));
            }
        }
        v.push(Item::Separator);
        v.push(b.item(Cmd::View(ViewCmd::AllColumns), "All columns"));
        v.push(b.item(Cmd::View(ViewCmd::DefaultColumns), "Default columns"));
        v
    }

    /// The menu of the details header (a right click on it): which columns are shown.
    pub fn header_columns_menu(&mut self, x: i32, y: i32) {
        let mut b = Builder::new(&self.keys);
        let menu = self.columns_menu(&mut b);
        if let Some(id) = popup(self.hwnd, x, y, &menu) {
            if let Some(cmd) = b.cmds.get(id as usize - 1).cloned() {
                self.run_cmd(cmd);
            }
        }
    }

    /// The "Group by" choices: none / type / app / name / date / size, then ascending or descending.
    fn group_items(&self, b: &mut Builder) -> Vec<Item> {
        let g = self.listing.group;
        let mut v: Vec<Item> = GroupBy::ALL.iter().map(|&k| b.checked(Cmd::GroupBy(k), k.label().to_string(), g.by == k)).collect();
        v.push(Item::Separator);
        v.push(b.checked(Cmd::GroupDir(false), "Ascending", g.on() && !g.descending).enabled(g.on()));
        v.push(b.checked(Cmd::GroupDir(true), "Descending", g.on() && g.descending).enabled(g.on()));
        v.push(Item::Separator);
        v.push(b.item(Cmd::GroupCycle, "Next grouping\tCtrl+Shift+J"));
        v
    }

    /// The entries under menu bar label `i` (File, Edit, View, Tools, Help).
    fn bar_menu(&self, i: usize, b: &mut Builder) -> Vec<Item> {
        let picked: Vec<&Entry> = self.sel.entries(&self.listing);
        let has = !picked.is_empty();
        let many = self.sel.count(&self.listing) >= 2;
        let any_file = picked.iter().any(|e| !e.is_dir());
        let any_pic = picked.iter().any(|e| e.viewable());
        let any_text = picked.iter().any(|e| nv_core::textfiles::is_text_path(&e.path));
        let all_rewritable = !picked.is_empty() && picked.iter().all(|e| nv_editor::save::Format::of_extension(&e.ext).is_some());
        let paste_ok = nv_win::transfer::clipboard_has_content();
        let externals: Vec<String> = self.settings.external.iter().map(|e| e.name.clone()).collect();
        let focused = self.sel.cursor.and_then(|c| self.listing.get(c)).filter(|e| !e.is_dir()).map(|e| e.path.clone());
        let can_undo_edit = focused.as_ref().is_some_and(|p| nv_editor::journal::last_for(&crate::ops::backup_dir(), p).is_some());
        let mut m: Vec<Item> = Vec::new();
        match i {
            0 => {
                m.push(b.item(Cmd::Open, "Open\tSpace").enabled(has));
                m.push(b.item(Cmd::Slideshow, "Slideshow\tF8").enabled(any_pic));
                let ow = self.open_with_menu(b, &picked);
                m.push(ow);
                m.push(b.item(Cmd::NuEditor, "Edit in NuEditor\tF4").enabled(any_pic && !many));
                m.push(b.item(Cmd::NuEditor, "Edit text in NuNote\tF4").enabled(any_text && !many));
                let mut with: Vec<Item> = externals.iter().enumerate().map(|(k, name)| b.item(Cmd::EditWith(k), name.clone())).collect();
                if !with.is_empty() {
                    with.push(Item::Separator);
                }
                with.push(b.item(Cmd::ChooseProgram, "Choose a program…"));
                with.push(b.item(Cmd::SetUpPrograms, "Set up the list…"));
                m.push(Item::Submenu { text: "Edit with…".into(), items: with, enabled: any_file, icon: icon::EDIT });
                m.push(b.item(Cmd::ShowLocation, "Show file location\tCtrl+E").enabled(has));
                if self.listing.is_search() {
                    m.push(b.item(Cmd::OpenFileFolder, nv_text::tr("Open the file's folder").into_owned()).enabled(has && !many));
                }
                let rate = self.rate_menu(b, any_pic);
                m.push(rate);
                let picks = self.collections_menu(b);
                m.push(picks);
                m.push(Item::Separator);
                m.push(b.item(Cmd::NewFolder, "New folder\tCtrl+N").enabled(!self.listing.is_collection() && !self.listing.is_search()));
                m.push(b.item(Cmd::Rename, "Rename\tF2").enabled(has && !many));
                m.push(b.item(Cmd::Delete, "Delete\tDel").enabled(has));
                m.push(b.item(Cmd::Print, "Print\tCtrl+P").enabled(any_pic));
                m.push(b.item(Cmd::Share, "Share to\u{2026}\tCtrl+Shift+H").enabled(any_file));
                m.push(b.item(Cmd::ExtractFrames, "Extract frames\u{2026}\tCtrl+Shift+M").enabled(any_file));
                m.push(b.item(Cmd::Properties, "Properties"));
                m.push(Item::Separator);
                m.push(b.item(Cmd::Settings, "Settings…"));
                m.push(b.item(Cmd::Exit, "Close"));
            }
            1 => {
                m.push(b.item(Cmd::Undo, format!("{}\tCtrl+Z", self.undo_label())).enabled(!self.undo.is_empty() || can_undo_edit));
                m.push(Item::Separator);
                m.push(b.item(Cmd::Cut, "Cut\tCtrl+X").enabled(has));
                m.push(b.item(Cmd::CopyFile, "Copy file\tCtrl+C").enabled(has));
                m.push(b.item(Cmd::CopyImage, "Copy picture").enabled(any_pic));
                m.push(b.item(Cmd::CopyPath, "Copy path\tCtrl+Shift+C").enabled(has));
                m.push(b.item(Cmd::Paste, "Paste\tCtrl+V").enabled(paste_ok && !self.listing.is_collection() && !self.listing.is_search()));
                m.push(Item::Separator);
                m.push(b.item(Cmd::CopyTo, "Copy to…\tF7").enabled(has));
                m.push(b.item(Cmd::MoveTo, "Move to…\tF6").enabled(has));
                m.push(Item::Separator);
                let select = vec![b.item(Cmd::SelectItem, "Item (toggle)").enabled(has), b.item(Cmd::SelectAll, "All\tCtrl+A"), b.item(Cmd::SelectNone, "None\tEsc"), b.item(Cmd::SelectInvert, "Invert")];
                m.push(b.sub("Select", select));
                let search = self.search_items(b);
                m.push(b.sub("Search", search));
            }
            2 => {
                for v in ViewMode::ALL {
                    m.push(b.checked(Cmd::View(ViewCmd::Mode(v)), v.label(), self.mode == v));
                }
                m.push(Item::Separator);
                m.push(b.item(Cmd::ZoomIn, "Larger thumbnails (fewer columns)\tCtrl +"));
                m.push(b.item(Cmd::ZoomOut, "Smaller thumbnails (more columns)\tCtrl −"));
                m.push(b.item(Cmd::ZoomReset, "Default size\tCtrl 0"));
                m.push(Item::Separator);
                let sort = self.sort_items(b);
                m.push(b.sub("Sort by", sort));
                let group = self.group_items(b);
                m.push(b.sub("Group by", group));
                let cols = self.columns_menu(b);
                m.push(b.sub("Columns", cols));
                let show: Vec<Item> = Show::ALL_CHOICES.iter().map(|&s| b.checked(Cmd::Show(s), s.label(), self.listing.show == s)).collect();
                m.push(b.sub("Show only", show));
                let rf = self.rating_filter_items(b);
                m.push(b.sub("Show rating", rf));
                let sf = self.sim_filter_items(b);
                m.push(b.sub("Similar pictures", sf));
                m.push(b.checked(Cmd::ToggleFolders, "Folders", self.listing.folders));
                m.push(b.checked(Cmd::ToggleHidden, "Hidden files", self.persist.hidden));
                m.push(b.checked(Cmd::ToggleNames, "File names under thumbnails", self.persist.names));
                m.push(b.checked(Cmd::ToggleSequences, "Group image sequences\tCtrl+G", self.settings.sequences));
                m.push(b.checked(Cmd::TogglePairs, "Group RAW + JPG pairs\tCtrl+Shift+G", self.settings.pair_group));
                m.push(b.checked(Cmd::RawLook, "RAW: camera look (not sensor data)\tShift+R", self.settings.raw_mode.is_camera_look()));
                m.push(Item::Separator);
                m.push(b.checked(Cmd::PinTop, "Keep the toolbar open\tCtrl+T", self.panels.pin_top));
                m.push(b.checked(Cmd::PinLeft, "Keep folders open\tCtrl+B", self.panels.pin_left));
                m.push(b.checked(Cmd::PinRight, "Keep details open\tCtrl+I", self.panels.pin_right));
                m.push(b.checked(Cmd::Fullscreen, "Fullscreen\tF11", nv_win::is_fullscreen()));
                m.push(b.checked(Cmd::Borderless, "Borderless window\tShift+F11", nv_win::is_borderless()));
                m.push(Item::Separator);
                m.push(b.item(Cmd::Refresh, "Refresh\tF5"));
            }
            3 => {
                let batch = vec![b.item(Cmd::BatchRename, "Rename…"), b.item(Cmd::BatchConvert, "Convert…"), b.item(Cmd::BatchTimes, "Change time stamp…"), b.item(Cmd::BatchStrip, "Remove metadata…")];
                m.push(Item::Submenu { text: "Batch (selected files)".into(), items: batch, enabled: has, icon: icon::SLIDERS });
                let any_archive = picked.iter().any(|e| nv_core::archive_tools::is_archive(&e.path));
                m.push(b.item(Cmd::Compress, nv_text::t("menu.compress_selected")).enabled(has));
                m.push(b.item(Cmd::Extract, "Unpack the selected archive").enabled(any_archive));
                m.push(b.item(Cmd::MakePdf, "Make a PDF of the selected pictures or folder"));
                m.push(b.item(Cmd::MakeContactSheet, "Make a contact sheet of the selected pictures or folder"));
                m.push(b.item(Cmd::MakeSlideshow, "Make a slideshow (MP4 / WebM)"));
                m.push(b.item(Cmd::ConvertVideo, "Convert video…"));
                let convert: Vec<Item> = [Preset::JpegHigh, Preset::JpegSmall, Preset::Png, Preset::Webp, Preset::Bmp, Preset::Resize(1920), Preset::Resize(1280), Preset::Resize(800)].iter().map(|&p| b.item(Cmd::Convert(p), p.label())).collect();
                m.push(Item::Submenu { text: "Quick convert".into(), items: convert, enabled: any_pic, icon: icon::CONVERT });
                m.push(b.item(Cmd::QuickUpscale, crate::ops::quick_upscale_label()).enabled(any_pic && self.archive.is_none()));
                m.push(b.item(Cmd::UpscaleModel, nv_core::i18n::t("menu.upscale_model")).enabled(any_pic && self.archive.is_none()));
                let quick: Vec<Item> = [QuickOp::RotateLeft, QuickOp::RotateRight, QuickOp::FlipH, QuickOp::FlipV].iter().map(|&q| b.item(Cmd::Quick(q), q.label())).collect();
                m.push(Item::Submenu { text: "Quick edit".into(), items: quick, enabled: all_rewritable, icon: icon::ROTATE });
                m.push(Item::Separator);
                m.push(b.item(Cmd::Importer, "Import photos… (NuImporter)"));
                m.push(b.checked(Cmd::PickColour, "Pick a colour from the preview\tK", self.pick.on));
                m.push(b.checked(Cmd::Palette, "Palette of the preview picture\tCtrl+K", self.pick.palette_on));
                m.push(Item::Separator);
                m.push(b.item(Cmd::OpenFolderInExplorer, "Open this folder in Explorer"));
                m.push(b.item(Cmd::ClearThumbs, "Rebuild thumbnails of this folder"));
                m.push(b.item(Cmd::ViewerSettings, "NuViewer settings…"));
            }
            _ => m.push(b.item(Cmd::Help, "Keys, mouse and credits\tF1")),
        }
        m
    }

    /// Sort / Show / Tools drop-downs under their buttons.
    pub fn toolbar_menu(&mut self, btn: Btn) {
        let Some(rc) = self.chrome.rect_of(btn) else { return };
        let (x, y) = (rc[0] as i32, rc[3] as i32);
        let mut b = Builder::new(&self.keys);
        let mut menu: Vec<Item> = Vec::new();
        match btn {
            Btn::Sort => {
                let o = self.listing.order;
                for k in SortKey::ALL {
                    menu.push(b.checked(Cmd::Sort(GallerySort::Key(k)), format!("{}{}", k.label(), if o.shuffle.is_none() && o.key == k && self.listing.fact_sort.is_none() { if o.descending { "  (descending — click again for ascending)" } else { "  (ascending — click again to reverse)" } } else { "" }), o.shuffle.is_none() && o.key == k && self.listing.fact_sort.is_none()));
                }
                menu.push(Item::Separator);
                let facts = self.fact_sort_items(&mut b);
                menu.extend(facts);
                menu.push(Item::Separator);
                menu.push(b.checked(Cmd::Shuffle, "Shuffle\tCtrl+R", o.shuffle.is_some()));
                menu.push(Item::Separator);
                let group = self.group_items(&mut b);
                menu.push(b.sub("Group by", group));
            }
            Btn::Show => {
                for s in Show::ALL_CHOICES {
                    menu.push(b.checked(Cmd::Show(s), s.label(), self.listing.show == s));
                }
                menu.push(Item::Separator);
                let rf = self.rating_filter_items(&mut b);
                menu.push(b.sub("Show rating", rf));
                let sf = self.sim_filter_items(&mut b);
                menu.push(b.sub("Similar pictures", sf));
                menu.push(b.checked(Cmd::ToggleFolders, "Folders", self.listing.folders));
                menu.push(b.checked(Cmd::ToggleHidden, "Hidden files", self.persist.hidden));
            }
            Btn::Scope => {
                menu = self.search_items(&mut b);
            }
            Btn::Tools => {
                let batch = vec![
                    b.item(Cmd::BatchRename, "Rename…"),
                    b.item(Cmd::BatchConvert, "Convert…"),
                    b.item(Cmd::ConvertVideo, "Convert video…"),
                    b.item(Cmd::BatchTimes, "Change time stamp…"),
                    b.item(Cmd::BatchStrip, "Remove metadata…"),
                ];
                menu.push(b.sub("Batch (selected files)", batch));
                menu.push(b.item(Cmd::Compress, "Compress selected (.zip)"));
                menu.push(b.checked(Cmd::ToggleSequences, "Group image sequences\tCtrl+G", self.settings.sequences));
                menu.push(b.checked(Cmd::TogglePairs, "Group RAW + JPG pairs\tCtrl+Shift+G", self.settings.pair_group));
                menu.push(Item::Separator);
                for m in ViewMode::ALL {
                    menu.push(b.checked(Cmd::View(ViewCmd::Mode(m)), m.label(), self.mode == m));
                }
                let cols = self.columns_menu(&mut b);
                menu.push(b.sub("Columns", cols));
                menu.push(b.checked(Cmd::ToggleNames, "File names under thumbnails", self.persist.names));
                menu.push(Item::Separator);
                menu.push(b.checked(Cmd::PinTop, "Keep the toolbar open\tCtrl+T", self.panels.pin_top));
                menu.push(b.checked(Cmd::PinLeft, "Keep folders open\tCtrl+B", self.panels.pin_left));
                menu.push(b.checked(Cmd::PinRight, "Keep details open\tCtrl+I", self.panels.pin_right));
                menu.push(b.checked(Cmd::Fullscreen, "Fullscreen\tF11", nv_win::is_fullscreen()));
                menu.push(b.checked(Cmd::Borderless, "Borderless window\tShift+F11", nv_win::is_borderless()));
                menu.push(Item::Separator);
                menu.push(b.item(Cmd::OpenFolderInExplorer, "Open this folder in Explorer"));
                menu.push(b.item(Cmd::ClearThumbs, "Rebuild thumbnails of this folder"));
                menu.push(b.item(Cmd::Importer, "Import photos… (NuImporter)"));
                menu.push(b.checked(Cmd::PickColour, "Pick a colour from the preview\tK", self.pick.on));
                menu.push(b.checked(Cmd::Palette, "Palette of the preview picture\tCtrl+K", self.pick.palette_on));
                menu.push(b.item(Cmd::ViewerSettings, "NuViewer settings…"));
                menu.push(b.item(Cmd::Help, "Keys, mouse and credits\tF1"));
            }
            _ => return,
        }
        if let Some(id) = popup(self.hwnd, x, y, &menu) {
            if let Some(cmd) = b.cmds.get(id as usize - 1).cloned() {
                self.run_cmd(cmd);
            }
        }
    }

    pub fn run_cmd(&mut self, cmd: Cmd) {
        match cmd {
            Cmd::Open => self.open_selected(false),
            Cmd::Slideshow => self.open_selected(true),
            Cmd::Quick(op) => self.quick_edit(op),
            Cmd::NuEditor => self.launch_editor(),
            Cmd::EditWith(i) => self.edit_with(Some(i)),
            Cmd::ChooseProgram => self.edit_with(None),
            Cmd::SetUpPrograms => self.launch_viewer_settings(),
            Cmd::ShowLocation => self.show_location(),
            Cmd::OpenFileFolder => {
                if let Some(p) = self.sel.entries(&self.listing).first().map(|e| e.path.clone()) {
                    self.show_path(&p);
                }
            }
            Cmd::Scope(s) => self.choose_scope(s),
            Cmd::AdvancedSearch => self.advanced_search(),
            Cmd::ClearSearch => self.clear_search(),
            Cmd::Refresh => self.refresh_all(),
            Cmd::Shuffle => self.toggle_shuffle(),
            Cmd::SelectItem => {
                if let Some(c) = self.sel.cursor {
                    self.sel.toggle(&self.listing, c);
                    self.update_title();
                    nv_win::invalidate(self.hwnd);
                }
            }
            Cmd::SelectAll => {
                self.sel.all(&self.listing);
                self.update_title();
                nv_win::invalidate(self.hwnd);
            }
            Cmd::SelectNone => {
                self.sel.clear();
                self.update_title();
                nv_win::invalidate(self.hwnd);
            }
            Cmd::SelectInvert => {
                self.sel.invert(&self.listing);
                self.update_title();
                nv_win::invalidate(self.hwnd);
            }
            Cmd::CopyImage => self.copy_image(),
            Cmd::CopyFile => self.copy_files(false),
            Cmd::CopyPath => self.copy_path(),
            Cmd::Cut => self.copy_files(true),
            Cmd::Paste => self.paste(),
            Cmd::CopyTo => self.transfer_selected(false),
            Cmd::MoveTo => self.transfer_selected(true),
            Cmd::Print => self.print_selected(),
            Cmd::Share => self.share_selected(),
            Cmd::ExtractFrames => self.extract_frames_selected(),
            Cmd::NewFolder => self.new_folder(),
            Cmd::Rename => self.start_rename(),
            Cmd::Delete => self.delete_selected(false),
            Cmd::Compress => self.compress_selected(),
            Cmd::Extract => self.extract_selected(),
            Cmd::MakePdf => self.make_pdf(),
            Cmd::MakeContactSheet => self.make_contact_sheet(),
            Cmd::MakeSlideshow => self.make_slideshow(),
            Cmd::Convert(p) => self.quick_convert(p),
            Cmd::BatchRename => self.batch_rename(),
            Cmd::BatchConvert => self.batch_convert(),
            Cmd::ConvertVideo => self.batch_convert_video(None),
            Cmd::BatchTimes => self.batch_times(),
            Cmd::BatchStrip => self.batch_strip(),
            Cmd::Sort(s) => self.sort_by(s),
            Cmd::View(v) => self.run_view(v),
            Cmd::GroupBy(k) => self.set_group(k),
            Cmd::GroupDir(d) => self.set_group_dir(d),
            Cmd::GroupCycle => self.cycle_group(),
            Cmd::Show(s) => self.set_show(s),
            Cmd::ToggleFolders => {
                self.listing.folders = !self.listing.folders;
                self.rearrange_keeping_focus();
                self.save_state();
            }
            Cmd::ToggleHidden => {
                self.persist.hidden = !self.persist.hidden;
                // A search counted with the old choice: it runs again (a folder is just read again).
                self.refresh_all();
                self.save_state();
            }
            Cmd::RawLook => self.toggle_raw_look(),
            Cmd::ToggleNames => {
                self.persist.names = !self.persist.names;
                self.clamp_scroll();
                self.request_thumbs();
                nv_win::invalidate(self.hwnd);
                self.save_state();
            }

            Cmd::PinTop => {
                self.panels.pin_top = !self.panels.pin_top;
                self.panels_changed();
            }
            Cmd::PinLeft => {
                self.panels.pin_left = !self.panels.pin_left;
                self.panels_changed();
            }
            Cmd::PinRight => {
                self.panels.pin_right = !self.panels.pin_right;
                self.panels_changed();
            }
            Cmd::Fullscreen => crate::draw::toggle_fullscreen(self),
            Cmd::Borderless => crate::draw::toggle_borderless(self),
            Cmd::PickColour => self.toggle_pick(),
            Cmd::Palette => self.toggle_palette(),
            Cmd::Help => self.toggle_help(),
            Cmd::OpenWithApp(id) => self.open_with_app(&id),
            Cmd::OpenWithChoose => self.open_with_choose(),
            Cmd::Properties => self.show_properties(),
            Cmd::Settings => self.launch_viewer_settings(),
            Cmd::OpenFolderInExplorer => {
                let dir = self.real_dir().unwrap_or_else(|| self.listing.dir.clone());
                nv_win::shell::open_folder(&dir);
            }
            Cmd::ClearThumbs => self.rebuild_thumbs(),
            Cmd::ViewerSettings => self.launch_viewer_settings(),
            Cmd::Undo => self.undo_last(),
            Cmd::UndoEdit => self.undo_edit(),
            Cmd::ZoomIn => self.zoom_cells(1.0),
            Cmd::ZoomOut => self.zoom_cells(-1.0),
            Cmd::ZoomReset => self.reset_cell(),
            Cmd::ToggleSequences => self.toggle_sequences(),
            Cmd::TogglePairs => self.toggle_pairs(),
            Cmd::Rate(c) => self.rate_selected(c),
            Cmd::Collection(c) => self.run_collection(c),
            Cmd::Plugin(pi, ci) => self.run_plugin(pi, ci),
            Cmd::PluginsFolder => {
                let dir = nv_core::plugins::plugins_dir();
                let _ = std::fs::create_dir_all(&dir);
                // A folder, not a web address: open_url would do nothing with it.
                nv_win::shell::open_folder(&dir);
            }
            Cmd::PluginsReload => {
                let l = nv_core::plugins::load(self.settings.plugins);
                self.refresh(Vec::new());
                let loaded = l.plugins.len();
                if l.skipped.is_empty() {
                    self.toast(nv_text::tf("toast.plugins_loaded", &[&loaded]));
                } else {
                    let skipped = l.skipped.iter().map(|(id, why)| format!("{id} ({why})")).collect::<Vec<_>>().join("; ");
                    self.toast(nv_text::tf("toast.plugins_loaded_skipped", &[&loaded, &skipped]));
                }
            }
            Cmd::RatingFilter(f) => self.set_rating_filter(f),
            Cmd::SimFilter(f) => self.set_sim_filter(f),
            Cmd::KeepBest => self.keep_best_dialog(),
            Cmd::Importer => self.launch_importer(),
            Cmd::Exit => self.exit(),
            Cmd::QuickPng => self.quick_to(nv_core::quick::Target::Png),
            Cmd::QuickJpeg => self.quick_to(nv_core::quick::Target::Jpeg),
            Cmd::QuickUpscale => self.quick_upscale(),
            Cmd::UpscaleModel => self.upscale_by_model(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_numbers_map_back_to_commands() {
        let mut b = Builder::default();
        let a = b.item(Cmd::Open, "Open");
        let c = b.checked(Cmd::Shuffle, "Shuffle", true);
        match (a, c) {
            (Item::Item { id: 1, .. }, Item::Item { id: 2, checked: true, .. }) => {}
            _ => panic!("ids must start at 1 and count up (0 means 'dismissed')"),
        }
        assert!(matches!(b.cmds[0], Cmd::Open) && matches!(b.cmds[1], Cmd::Shuffle));
    }

    #[test]
    fn the_column_menus_follow_the_view_and_each_id_keeps_its_column() {
        let lines = column_lines(crate::columns::Columns::all(), true);
        let ids: Vec<&str> = lines.iter().map(|(c, _)| c.id()).collect();
        assert_eq!(ids, ["name", "folder", "type", "size", "modified", "dimensions", "length", "fps", "frames", "codec", "rating", "tags"]);
        let mut b = Builder::default();
        for (c, on) in &lines {
            if *c == Col::Name {
                continue; // the name line has no command: it cannot be switched off
            }
            match b.checked(Cmd::View(crate::state::ViewCmd::Column(*c)), c.label(), *on) {
                Item::Item { id, .. } => match b.cmds.get(id as usize - 1) {
                    // The menu hands back only the id: it must lead to the column the line was drawn for.
                    Some(Cmd::View(crate::state::ViewCmd::Column(k))) => assert_eq!(*k, *c, "id {id}"),
                    _ => panic!("id {id} does not lead to {}", c.id()),
                },
                _ => panic!("a column is a check line"),
            }
        }
        // The sort menu follows the same order, and a plain folder is not offered there or in the column menu.
        let sorted = sort_columns(true);
        assert_eq!(sorted, [Col::Folder, Col::Dimensions, Col::Length, Col::Fps, Col::Frames, Col::Codec, Col::Rating, Col::Tags]);
        assert_eq!(sort_columns(false), &sorted[1..]);
        let plain = column_lines(crate::columns::Columns::none(), false);
        assert!(plain.iter().all(|(c, on)| *c != Col::Folder && (*c != Col::Name || *on)), "the name stays on, Folder is not offered");
    }

    #[test]
    fn presets_describe_themselves() {
        assert_eq!(Preset::Resize(1920).max_edge(), Some(1920));
        assert_eq!(Preset::Png.max_edge(), None);
        assert!(Preset::JpegHigh.label().contains("92"));
        assert_eq!(Preset::Bmp.target().ext(), "bmp");
    }
}
