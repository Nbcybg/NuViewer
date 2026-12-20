//! The gallery's keyboard: every command has a name in `settings.ini` (`copy_image`, `rename`, ...) and built-in keys, and the
//! keys actually in force are read from the shared settings file, so a remap made in Settings > Mouse & keyboard changes the
//! viewer and the gallery alike. Galleries and the viewer bind some of the same commands to different keys (the viewer's
//! copy-to is F5, the gallery's F7), which is why this is a table of its own rather than the viewer's `nv_core::keys::Keymap`.

use crate::menus::Cmd;
use crate::state::ViewMode;
use nv_core::keys::{parse_chords, Chord};
use nv_core::settings::Settings;
use std::collections::HashMap;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum GAction {
    Open,
    Slideshow,
    Next,
    Prev,
    PageNext,
    PagePrev,
    First,
    Last,
    Edit,
    Rename,
    Delete,
    DeletePermanent,
    CopyFile,
    CopyPicture,
    CopyPath,
    Cut,
    Paste,
    CopyTo,
    MoveTo,
    Undo,
    Refresh,
    Settings,
    Help,
    Fullscreen,
    Borderless,
    NewFolder,
    Search,
    /// The advanced search dialog (name, type, size, date, rating ...).
    AdvancedSearch,
    FocusPath,
    Print,
    MakePdf,
    MakeSlideshow,
    ExtractArchive,
    Share,
    ExtractFrames,
    PickColour,
    Palette,
    RawLook,
    SelectAll,
    SelectNone,
    ToggleSequences,
    TogglePairs,
    Shuffle,
    SortNext,
    GroupCycle,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    ViewThumbs,
    ViewDetails,
    ViewList,
    PinTop,
    PinLeft,
    PinRight,
}

struct Def {
    action: GAction,
    /// The name in `settings.ini` (the viewer uses the same names where the command is the same).
    id: &'static str,
    defaults: &'static [&'static str],
}

macro_rules! d {
    ($action:ident, $id:expr, [$($k:expr),*]) => {
        Def { action: GAction::$action, id: $id, defaults: &[$($k),*] }
    };
}

const GALLERY_ACTIONS: &[Def] = &[
    d!(Open, "gallery.open", ["Space"]),
    d!(Slideshow, "slideshow", ["F8"]),
    d!(Next, "next", ["Right", "Enter"]),
    d!(Prev, "prev", ["Left"]),
    d!(PageNext, "page_next", ["PgDn"]),
    d!(PagePrev, "page_prev", ["PgUp"]),
    d!(First, "first", ["Home"]),
    d!(Last, "last", ["End"]),
    d!(Edit, "edit", ["F4"]),
    d!(Rename, "rename", ["F2"]),
    d!(Delete, "delete", ["Delete"]),
    d!(DeletePermanent, "delete_permanently", ["Shift+Delete"]),
    d!(CopyFile, "copy_image", ["Ctrl+C"]),
    d!(CopyPicture, "gallery.copy_picture", []),
    d!(CopyPath, "copy_path", ["Ctrl+Shift+C"]),
    d!(Cut, "cut_file", ["Ctrl+X"]),
    d!(Paste, "paste", ["Ctrl+V"]),
    d!(CopyTo, "copy_to", ["F7"]),
    d!(MoveTo, "move_to", ["F6"]),
    d!(Undo, "undo", ["Ctrl+Z"]),
    d!(Refresh, "refresh", ["F5"]),
    d!(Settings, "settings", ["Ctrl+,", "F9"]),
    d!(Help, "help", ["F1"]),
    d!(Fullscreen, "fullscreen", ["F11", "Alt+Enter"]),
    d!(Borderless, "borderless", ["Shift+F11"]),
    d!(NewFolder, "gallery.new_folder", ["Ctrl+N"]),
    d!(Search, "gallery.search", ["Ctrl+F"]),
    d!(AdvancedSearch, "gallery.search_advanced", ["Ctrl+Shift+F"]),
    d!(FocusPath, "gallery.focus_path", ["Ctrl+L"]),
    d!(Print, "gallery.print", ["Ctrl+P"]),
    d!(MakePdf, "gallery.make_pdf", ["Ctrl+Shift+P"]),
    d!(MakeSlideshow, "gallery.make_slideshow", []),
    d!(ExtractArchive, "gallery.extract_archive", ["Ctrl+Shift+E"]),
    d!(Share, "share", ["Ctrl+Shift+H"]),
    d!(ExtractFrames, "extract_frames", ["Ctrl+Shift+M"]),
    d!(PickColour, "pick_colour", ["K"]),
    d!(Palette, "palette", ["Ctrl+K"]),
    d!(RawLook, "raw_look", ["Shift+R"]),
    d!(SelectAll, "gallery.select_all", ["Ctrl+A"]),
    d!(SelectNone, "gallery.select_none", []),
    d!(ToggleSequences, "sequences", ["Ctrl+G"]),
    d!(TogglePairs, "pairs", ["Ctrl+Shift+G"]),
    d!(Shuffle, "shuffle", ["Ctrl+R"]),
    d!(SortNext, "sort_cycle", ["Ctrl+J"]),
    d!(GroupCycle, "gallery.group_cycle", ["Ctrl+Shift+J"]),
    d!(ZoomIn, "zoom_in", ["Ctrl+=", "Ctrl+Num+"]),
    d!(ZoomOut, "zoom_out", ["Ctrl+-", "Ctrl+Num-"]),
    d!(ZoomReset, "zoom_reset", ["Ctrl+0"]),
    d!(ViewThumbs, "gallery.view_thumbs", ["Ctrl+1"]),
    d!(ViewDetails, "gallery.view_details", ["Ctrl+2"]),
    d!(ViewList, "gallery.view_list", ["Ctrl+3"]),
    d!(PinTop, "gallery.pin_top", ["Ctrl+T"]),
    d!(PinLeft, "gallery.pin_left", ["Ctrl+B"]),
    d!(PinRight, "gallery.pin_right", ["Ctrl+I"]),
];

/// The keys in force: built-in keys, with the user's overrides (action id -> chord list) replacing them per action.
pub struct GalleryKeys {
    map: HashMap<Chord, GAction>,
    ordered: Vec<(Chord, GAction)>,
}

impl GalleryKeys {
    pub fn new(overrides: &HashMap<String, String>) -> GalleryKeys {
        let mut map = HashMap::new();
        let mut ordered = Vec::new();
        // The user's overrides are laid down first: an override takes its key from another command's default instead
        // of being dropped because that default came earlier in the table. A broken override falls back to the
        // built-in key (the command is never lost).
        let mut remapped: HashMap<GAction, Vec<Chord>> = HashMap::new();
        for def in GALLERY_ACTIONS {
            if let Some(text) = overrides.get(def.id) {
                remapped.insert(def.action, parse_chords(text).unwrap_or_else(|_| default_chords(def)));
            }
        }
        for pass in [true, false] {
            for def in GALLERY_ACTIONS {
                let is_remapped = remapped.contains_key(&def.action);
                if is_remapped != pass {
                    continue;
                }
                let chords = remapped.get(&def.action).cloned().unwrap_or_else(|| default_chords(def));
                for c in chords {
                    if !map.contains_key(&c) {
                        map.insert(c, def.action);
                        ordered.push((c, def.action));
                    }
                }
            }
        }
        GalleryKeys { map, ordered }
    }

    pub fn lookup(&self, vk: u32, ctrl: bool, shift: bool, alt: bool) -> Option<GAction> {
        self.map.get(&Chord { vk, ctrl, shift, alt }).copied()
    }

    /// The chords bound to `action` right now, for menus.
    pub fn chords_of(&self, action: GAction) -> Vec<Chord> {
        self.ordered.iter().filter(|(_, a)| *a == action).map(|(c, _)| *c).collect()
    }

    /// The first key bound to `action`, for a menu hint ("" when it has none).
    pub fn hint(&self, action: GAction) -> String {
        self.chords_of(action).first().map(|c| c.format()).unwrap_or_default()
    }
}

fn default_chords(def: &Def) -> Vec<Chord> {
    def.defaults.iter().filter_map(|d| Chord::parse(d)).collect()
}

impl crate::app::App {
    /// Run a command the keymap named. This is the one place the gallery's keys turn into commands.
    pub fn run_gallery(&mut self, a: GAction) {
        use GAction::*;
        match a {
            Open => self.open_selected(false),
            Slideshow => self.open_selected(true),
            Next => self.move_cursor(1),
            Prev => self.move_cursor(-1),
            PageNext => self.move_cursor(self.page_items() as isize),
            PagePrev => self.move_cursor(-(self.page_items() as isize)),
            First => self.move_cursor_to(0),
            Last => self.move_cursor_to(usize::MAX),
            Edit => self.launch_editor(),
            Rename => self.start_rename(),
            Delete => self.delete_selected(false),
            DeletePermanent => self.delete_selected(true),
            CopyFile => self.copy_files(false),
            CopyPicture => self.copy_image(),
            CopyPath => self.copy_path(),
            Cut => self.copy_files(true),
            Paste => self.paste(),
            CopyTo => self.transfer_selected(false),
            MoveTo => self.transfer_selected(true),
            Undo => self.undo_last(),
            Refresh => self.refresh_all(),
            Settings => self.launch_viewer_settings(),
            Help => self.toggle_help(),
            Fullscreen => crate::draw::toggle_fullscreen(self),
            Borderless => crate::draw::toggle_borderless(self),
            NewFolder => self.new_folder(),
            Search => self.focus_search(),
            AdvancedSearch => self.advanced_search(),
            FocusPath => self.focus_path_box(),
            Print => self.print_selected(),
            MakePdf => self.make_pdf(),
            MakeSlideshow => self.make_slideshow(),
            ExtractArchive => self.extract_selected(),
            Share => self.share_selected(),
            ExtractFrames => self.extract_frames_selected(),
            PickColour => self.toggle_pick(),
            Palette => self.toggle_palette(),
            RawLook => self.toggle_raw_look(),
            SelectAll => {
                self.sel.all(&self.listing);
                self.update_title();
                nv_win::invalidate(self.hwnd);
            }
            SelectNone => {
                self.sel.clear();
                self.update_title();
                nv_win::invalidate(self.hwnd);
            }
            ToggleSequences => self.toggle_sequences(),
            TogglePairs => self.toggle_pairs(),
            Shuffle => self.toggle_shuffle(),
            SortNext => self.set_sort(self.listing.order.key.next()),
            GroupCycle => self.cycle_group(),
            ZoomIn => self.zoom_cells(1.0),
            ZoomOut => self.zoom_cells(-1.0),
            ZoomReset => self.reset_cell(),
            ViewThumbs => self.set_mode(ViewMode::Thumbs),
            ViewDetails => self.set_mode(ViewMode::Details),
            ViewList => self.set_mode(ViewMode::List),
            PinTop => {
                self.panels.pin_top = !self.panels.pin_top;
                self.panels_changed();
            }
            PinLeft => {
                self.panels.pin_left = !self.panels.pin_left;
                self.panels_changed();
            }
            PinRight => {
                self.panels.pin_right = !self.panels.pin_right;
                self.panels_changed();
            }
        }
    }

}

/// The action behind a menu command, so a menu line can show the key that is really bound.
pub fn cmd_action(cmd: &Cmd) -> Option<GAction> {
    use Cmd::*;
    use GAction as G;
    match cmd {
        QuickPng | QuickJpeg | QuickUpscale | UpscaleModel | Convert(_) | Quick(_) => None,
        Open => Some(G::Open),
        Slideshow => Some(G::Slideshow),
        NuEditor => Some(G::Edit),
        EditWith(_) | ChooseProgram | SetUpPrograms => None,
        ShowLocation | OpenFolderInExplorer | OpenFileFolder => None,
        Refresh | ClearThumbs => Some(G::Refresh),
        Shuffle => Some(G::Shuffle),
        SelectItem | SelectInvert => None,
        SelectAll => Some(G::SelectAll),
        SelectNone => Some(G::SelectNone),
        CopyImage => Some(G::CopyPicture),
        CopyFile => Some(G::CopyFile),
        CopyPath => Some(G::CopyPath),
        Cut => Some(G::Cut),
        Paste => Some(G::Paste),
        CopyTo => Some(G::CopyTo),
        MoveTo => Some(G::MoveTo),
        Print => Some(G::Print),
        Share => Some(G::Share),
        ExtractFrames => Some(G::ExtractFrames),
        NewFolder => Some(G::NewFolder),
        Rename => Some(G::Rename),
        Delete => Some(G::Delete),
        Compress | BatchRename | BatchConvert | ConvertVideo | BatchTimes | BatchStrip => None,
        Extract => Some(G::ExtractArchive),
        MakePdf => Some(G::MakePdf),
        MakeContactSheet => None,
        MakeSlideshow => Some(G::MakeSlideshow),
        Sort(_) => None,
        GroupBy(_) | GroupDir(_) => None,
        GroupCycle => Some(G::GroupCycle),
        Show(_) | ToggleFolders | ToggleHidden | ToggleNames => None,
        Scope(_) | ClearSearch => None,
        AdvancedSearch => Some(G::AdvancedSearch),
        RawLook => Some(G::RawLook),
        View(_) => None,
        PinTop => Some(G::PinTop),
        PinLeft => Some(G::PinLeft),
        PinRight => Some(G::PinRight),
        Fullscreen => Some(G::Fullscreen),
        Borderless => Some(G::Borderless),
        PickColour => Some(G::PickColour),
        Palette => Some(G::Palette),
        Help => Some(G::Help),
        OpenWithApp(_) | OpenWithChoose | Properties => None,
        Settings | ViewerSettings => Some(G::Settings),
        Undo => Some(G::Undo),
        UndoEdit => None,
        ZoomIn => Some(G::ZoomIn),
        ZoomOut => Some(G::ZoomOut),
        ZoomReset => Some(G::ZoomReset),
        ToggleSequences => Some(G::ToggleSequences),
        TogglePairs => Some(G::TogglePairs),
        Rate(_) | Collection(_) | Plugin(_, _) | PluginsFolder | PluginsReload | RatingFilter(_) | SimFilter(_) | KeepBest => None,
        Importer | Exit => None,
    }
}

impl Default for GalleryKeys {
    fn default() -> Self {
        GalleryKeys::new(&Settings::default().keys)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_look_like_the_gallery_always_did() {
        let k = GalleryKeys::default();
        assert_eq!(k.lookup(0x43, true, false, false), Some(GAction::CopyFile));
        assert_eq!(k.lookup(0x58, true, false, false), Some(GAction::Cut));
        assert_eq!(k.lookup(0x56, true, false, false), Some(GAction::Paste));
        assert_eq!(k.lookup(0x71, false, false, false), Some(GAction::Rename));
        assert_eq!(k.lookup(0x74, false, false, false), Some(GAction::Refresh));
        assert_eq!(k.lookup(0x75, false, false, false), Some(GAction::MoveTo));
        assert_eq!(k.lookup(0x76, false, false, false), Some(GAction::CopyTo));
        assert_eq!(k.lookup(0x52, true, false, false), Some(GAction::Shuffle));
        assert_eq!(k.lookup(0x27, false, false, false), Some(GAction::Next));
        assert_eq!(k.lookup(0x0D, false, false, false), Some(GAction::Next));
        assert_eq!(k.lookup(0x20, false, false, false), Some(GAction::Open));
    }

    #[test]
    fn defaults_do_not_clash() {
        let mut seen: HashMap<Chord, GAction> = HashMap::new();
        for def in GALLERY_ACTIONS {
            for c in default_chords(def) {
                if let Some(other) = seen.insert(c, def.action) {
                    panic!("{} is bound to both {other:?} and {:?}", c.format(), def.action);
                }
            }
        }
    }

    #[test]
    fn a_remap_replaces_only_that_command() {
        let mut o = HashMap::new();
        o.insert("copy_image".to_string(), "Ctrl+Shift+C".to_string());
        let k = GalleryKeys::new(&o);
        assert_eq!(k.lookup(0x43, true, true, false), Some(GAction::CopyFile));
        assert_eq!(k.lookup(0x43, true, false, false), None, "the old key no longer copies");
        assert_eq!(k.lookup(0x58, true, false, false), Some(GAction::Cut));
        // A broken override falls back to the built-in key instead of losing the command.
        o.insert("copy_image".to_string(), "Nonsense".to_string());
        assert_eq!(GalleryKeys::new(&o).lookup(0x43, true, false, false), Some(GAction::CopyFile));
    }

    #[test]
    fn an_override_wins_over_another_commands_default() {
        // Rename takes Delete: Delete's own default must give way (it used to be kept, silently dropping the override).
        let mut o = HashMap::new();
        o.insert("rename".to_string(), "Delete".to_string());
        let k = GalleryKeys::new(&o);
        assert_eq!(k.lookup(0x2E, false, false, false), Some(GAction::Rename));
        assert_eq!(k.lookup(0x71, false, false, false), None, "the old F2 of rename is gone");
        assert!(k.chords_of(GAction::Delete).is_empty(), "Delete lost its key");
        assert_eq!(k.hint(GAction::Rename), "Delete");
        assert_eq!(k.hint(GAction::Delete), "");
    }

    #[test]
    fn an_override_also_wins_over_an_earlier_commands_default() {
        // Open is the first command in the table: F2 still goes to Open, not to Rename's default.
        let mut o = HashMap::new();
        o.insert("gallery.open".to_string(), "F2".to_string());
        let k = GalleryKeys::new(&o);
        assert_eq!(k.lookup(0x71, false, false, false), Some(GAction::Open));
        assert!(k.chords_of(GAction::Rename).is_empty());
        assert_eq!(k.lookup(0x20, false, false, false), None, "Space is no longer open");
    }

    #[test]
    fn hints_come_from_the_live_keys() {
        let k = GalleryKeys::default();
        assert_eq!(k.hint(GAction::CopyFile), "Ctrl+C");
        assert_eq!(k.hint(GAction::Refresh), "F5");
        let mut o = HashMap::new();
        o.insert("copy_image".to_string(), "Ctrl+Shift+C".to_string());
        assert_eq!(GalleryKeys::new(&o).hint(GAction::CopyFile), "Ctrl+Shift+C");
    }
}
