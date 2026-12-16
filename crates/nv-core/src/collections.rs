//! Virtual collections ("Picks"): named lists of picture paths, so pictures from many folders can be browsed together
//! without moving anything. A collection is one plain text file, `<name>.lst`, one UTF-8 path per line: it can be read
//! and edited by hand (Notepad), and a path that no longer exists stays in it until the user removes it.
//!
//! The pure part (parsing, normalising, adding / removing, diffing, CSV in and out) has no window and no disk in it;
//! the few file helpers at the end are thin wrappers around it. Paths are compared the way Windows compares them:
//! ignoring case, with `/` and `\` the same, and `\\?\` (long paths) the same file as without it.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// The extension of a collection file.
pub const EXT: &str = "lst";

/// The header of an exported CSV.
pub const CSV_HEADER: &str = "path,rating,label,date_taken\n";

/// The key a path is recognised by: lower case (Windows is case-insensitive), backslashes, no trailing separator,
/// and the `\\?\` long-path prefix dropped (`\\?\C:\x` is the same file as `C:\x`).
pub fn normalize_key(p: &Path) -> String {
    let mut s = p.to_string_lossy().replace('/', "\\");
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        s = format!(r"\\{rest}");
    } else if let Some(rest) = s.strip_prefix(r"\\?\") {
        s = rest.to_string();
    }
    // A drive root keeps its backslash ("C:\"); everything else loses trailing ones.
    while s.len() > 3 && s.ends_with('\\') {
        s.pop();
    }
    s.to_lowercase()
}

/// Is this path named like a collection file (`.lst`)? Whether it exists is the caller's business.
pub fn is_list_path(p: &Path) -> bool {
    p.extension().map(|e| e.to_string_lossy().eq_ignore_ascii_case(EXT)).unwrap_or(false)
}

/// The name of a collection from its file: `Picks.lst` -> `Picks`.
pub fn name_of(path: &Path) -> Option<String> {
    if !is_list_path(path) {
        return None;
    }
    let stem = path.file_stem()?.to_string_lossy().into_owned();
    (!stem.is_empty()).then_some(stem)
}

/// Where collections live: `%LOCALAPPDATA%\NuViewer\collections` (`NUVIEWER_COLLECTIONS` overrides it for tests).
pub fn dir() -> PathBuf {
    if let Some(p) = std::env::var_os("NUVIEWER_COLLECTIONS") {
        return PathBuf::from(p);
    }
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    base.join("NuViewer").join("collections")
}

/// The file of a collection by name.
pub fn file_for(name: &str) -> PathBuf {
    dir().join(format!("{name}.{EXT}"))
}

/// A name that can be a file on Windows, trimmed; Err says what is wrong with it.
pub fn valid_name(name: &str) -> Result<String, String> {
    let n = name.trim();
    if n.is_empty() {
        return Err("A collection needs a name".into());
    }
    if n.chars().any(|c| matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control()) {
        return Err("A collection name can't contain \\ / : * ? \" < > |".into());
    }
    if n.ends_with('.') || n.ends_with(' ') {
        return Err("A collection name can't end with a dot or a space".into());
    }
    let stem = n.split('.').next().unwrap_or("").to_ascii_uppercase();
    let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) && stem[3..].parse::<u8>().map(|x| (1..=9).contains(&x)).unwrap_or(false));
    if device {
        return Err(format!("\"{n}\" is a name Windows keeps for a device"));
    }
    Ok(n.to_string())
}

/// Every collection file in the collections folder, in natural name order (an empty list if there is none yet).
pub fn list_files() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir())
        .map(|rd| rd.flatten().map(|e| e.path()).filter(|p| is_list_path(p) && p.is_file()).collect())
        .unwrap_or_default();
    v.sort_by(|a, b| {
        let name = |p: &Path| p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        crate::folder::natural_cmp(&name(a), &name(b))
    });
    v
}

/// Read a collection from its file. One read, nothing else: no entry is looked up on disk here.
pub fn load(path: &Path) -> Result<Collection, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let name = name_of(path).unwrap_or_else(|| "Collection".into());
    Ok(Collection::from_text(name, &text))
}

/// A named list of paths, kept in the order they were added (or the file has them).
#[derive(Clone, Debug, Default)]
pub struct Collection {
    pub name: String,
    /// As written: the spelling, slashes and case of each path are kept so a hand-edited file round-trips.
    entries: Vec<PathBuf>,
    /// The membership test: one entry per path, O(1).
    index: HashSet<String>,
}

impl Collection {
    pub fn new(name: impl Into<String>) -> Collection {
        Collection { name: name.into(), entries: Vec::new(), index: HashSet::new() }
    }

    /// Parse a `.lst` text: one path per line, blank lines skipped, and a path that repeats (in any case) kept once.
    pub fn from_text(name: impl Into<String>, text: &str) -> Collection {
        let mut c = Collection::new(name);
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            c.add(Path::new(line));
        }
        c
    }

    /// The file's text, one path per line (the spelling of each path is kept).
    pub fn to_text(&self) -> String {
        let mut s = String::new();
        for p in &self.entries {
            s.push_str(&p.to_string_lossy());
            s.push('\n');
        }
        s
    }

    /// Write the collection to `path` (the folder is made when it is not there yet).
    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
        }
        std::fs::write(path, self.to_text()).map_err(|e| format!("{}: {e}", path.display()))
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn paths(&self) -> &[PathBuf] {
        &self.entries
    }

    pub fn keys(&self) -> impl Iterator<Item = &String> {
        self.index.iter()
    }

    /// Is `p` in the collection? O(1), whatever the collection's size.
    pub fn contains(&self, p: &Path) -> bool {
        self.index.contains(&normalize_key(p))
    }

    /// Is a normalized key in the collection?
    pub fn contains_key(&self, key: &str) -> bool {
        self.index.contains(key)
    }

    /// Add `p`; false when the same file (in any case or spelling) is already there.
    pub fn add(&mut self, p: &Path) -> bool {
        if !self.index.insert(normalize_key(p)) {
            return false;
        }
        self.entries.push(p.to_path_buf());
        true
    }

    /// Add every path, skipping the ones already there; returns how many were new.
    pub fn add_many<'a>(&mut self, paths: impl IntoIterator<Item = &'a PathBuf>) -> usize {
        paths.into_iter().filter(|p| self.add(p)).count()
    }

    /// Remove `p` (in any case or spelling); false when it was not there.
    pub fn remove(&mut self, p: &Path) -> bool {
        let key = normalize_key(p);
        if !self.index.remove(&key) {
            return false;
        }
        self.entries.retain(|e| normalize_key(e) != key);
        true
    }

    /// Keep only the paths `f` says yes to (a clean-up the user asked for).
    pub fn retain(&mut self, mut f: impl FnMut(&Path) -> bool) {
        self.entries.retain(|p| f(p));
        self.index = self.entries.iter().map(|p| normalize_key(p)).collect();
    }

    /// Drop every path whose normalized key is in `keys`; returns how many went.
    pub fn remove_keys(&mut self, keys: &HashSet<String>) -> usize {
        let before = self.entries.len();
        if !keys.is_empty() {
            self.entries.retain(|p| !keys.contains(&normalize_key(p)));
            self.index = self.entries.iter().map(|p| normalize_key(p)).collect();
        }
        before - self.entries.len()
    }

    /// The paths no longer on disk, as `exists` sees it (the caller decides whether that is a real stat, a cache, or a test).
    pub fn missing(&self, exists: impl Fn(&Path) -> bool) -> Vec<PathBuf> {
        self.entries.iter().filter(|p| !exists(p)).cloned().collect()
    }

    /// What changed between this collection and `other`: paths only in `other` (added), only here (removed), and paths of
    /// `other` that are no longer on disk (missing).
    pub fn diff(&self, other: &Collection, exists: impl Fn(&Path) -> bool) -> Diff {
        Diff {
            added: other.entries.iter().filter(|p| !self.contains(p)).cloned().collect(),
            removed: self.entries.iter().filter(|p| !other.contains(p)).cloned().collect(),
            missing: other.missing(exists),
        }
    }

    /// CSV rows for every path: path, rating, label, date taken (as `meta` reads them for that file).
    pub fn to_csv(&self, mut meta: impl FnMut(&Path) -> CsvMeta) -> String {
        let mut s = String::from(CSV_HEADER);
        for p in &self.entries {
            s.push_str(&csv_line(p, &meta(p)));
        }
        s
    }

    /// Import a CSV (ours, or any whose first column is the path) or a plain path-per-line list, merging into this
    /// collection or replacing it.
    pub fn import_text(&mut self, text: &str, mode: ImportMode) -> ImportReport {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let mut report = ImportReport { replaced: mode == ImportMode::Replace, ..Default::default() };
        let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty()).peekable();
        let csv = lines.peek().map(|l| looks_like_csv(l)).unwrap_or(false);
        if csv && lines.peek().is_some_and(|l| csv_fields(l).first().map(|f| f.trim().eq_ignore_ascii_case("path")).unwrap_or(false)) {
            lines.next(); // the header
        }
        // Read everything first: a file that turns out to have no paths at all must not throw the old list away.
        let mut parsed: Vec<PathBuf> = Vec::new();
        for line in lines {
            let path = if csv { csv_fields(line).first().map(|f| f.trim().to_string()).unwrap_or_default() } else { line.to_string() };
            if path.is_empty() {
                report.skipped += 1;
            } else {
                parsed.push(PathBuf::from(path));
            }
        }
        if mode == ImportMode::Replace && !parsed.is_empty() {
            self.entries.clear();
            self.index.clear();
        }
        for p in parsed {
            if self.add(&p) {
                report.added += 1;
            } else {
                report.already += 1;
            }
        }
        report
    }
}

/// What `Collection::diff` found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Diff {
    /// In the other collection, not in this one.
    pub added: Vec<PathBuf>,
    /// In this one, not in the other.
    pub removed: Vec<PathBuf>,
    /// In the other collection, no longer on disk.
    pub missing: Vec<PathBuf>,
}

/// What a CSV says about one picture: the fields the gallery can read from the sidecar and EXIF.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CsvMeta {
    /// -1 rejected, 0 not rated, 1..=5 stars.
    pub rating: i8,
    pub label: Option<String>,
    /// The date taken as the camera wrote it, when the file has one.
    pub taken: Option<String>,
}

/// One CSV cell: quoted when it holds a comma, a quote or a line break.
pub fn csv_field(s: &str) -> String {
    if s.chars().any(|c| matches!(c, ',' | '"' | '\n' | '\r')) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

/// One CSV row for a picture, with a trailing newline.
pub fn csv_line(path: &Path, meta: &CsvMeta) -> String {
    format!(
        "{},{},{},{}\n",
        csv_field(&path.to_string_lossy()),
        meta.rating,
        csv_field(meta.label.as_deref().unwrap_or("")),
        csv_field(meta.taken.as_deref().unwrap_or(""))
    )
}

/// The fields of one CSV line (quoted fields may hold commas; a doubled quote is one quote).
fn csv_fields(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                cur.push('"');
                chars.next();
            }
            '"' => quoted = !quoted,
            ',' if !quoted => out.push(std::mem::take(&mut cur)),
            _ => cur.push(c),
        }
    }
    out.push(cur);
    out
}

/// Does the first line look like our CSV (a header, or a path and a rating) rather than a path with a comma in it?
fn looks_like_csv(line: &str) -> bool {
    if !line.contains(',') {
        return false;
    }
    let f = csv_fields(line);
    f.first().map(|s| s.trim().eq_ignore_ascii_case("path")).unwrap_or(false) || f.get(1).map(|s| s.trim().parse::<i8>().is_ok()).unwrap_or(false)
}

/// How an import treats what is already in the collection.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ImportMode {
    /// Keep the old paths and add the new ones.
    Merge,
    /// Throw the old paths away first.
    Replace,
}

/// What an import did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImportReport {
    pub added: usize,
    /// Already in the collection (in any case).
    pub already: usize,
    /// Lines without a path.
    pub skipped: usize,
    pub replaced: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn a_hand_edited_file_round_trips_spelling_and_order() {
        let text = "C:/Pics/a.jpg\nD:\\รูป\\b.png\n\\\\?\\C:\\very long\\c.dng\n";
        let c = Collection::from_text("picks", text);
        assert_eq!(c.len(), 3);
        assert_eq!(c.to_text(), text, "case, slashes and the long-path prefix are kept as written");
    }

    #[test]
    fn blank_lines_and_duplicates_in_any_case_are_one_entry() {
        let c = Collection::from_text("p", "\r\nC:\\Pics\\a.jpg\r\n\r\nc:/pics/A.JPG\r\nD:\\b.png\r\n");
        assert_eq!(c.paths(), [PathBuf::from("C:\\Pics\\a.jpg"), PathBuf::from("D:\\b.png")]);
        assert!(c.contains(Path::new("c:\\PICS\\a.jpg")));
    }

    #[test]
    fn windows_paths_compare_as_one() {
        let same = [
            (r"C:\Pics\a.jpg", r"c:\pics\A.JPG"),
            (r"C:\Pics\a.jpg", r"C:\Pics\a.jpg\"),
            (r"C:\Pics\a.jpg", r"C:/Pics/a.jpg"),
            (r"\\?\C:\Pics\a.jpg", r"C:\Pics\a.jpg"),
            (r"\\?\UNC\server\share\a.jpg", r"\\server\share\a.jpg"),
        ];
        for (a, b) in same {
            assert_eq!(normalize_key(Path::new(a)), normalize_key(Path::new(b)), "{a} / {b}");
        }
        assert_ne!(normalize_key(Path::new(r"C:\Pics\a.jpg")), normalize_key(Path::new(r"C:\Pics\ab.jpg")));
        assert_eq!(normalize_key(Path::new(r"C:\")), r"c:\", "a drive root keeps its backslash");
    }

    #[test]
    fn adding_and_removing_uses_the_index() {
        let mut c = Collection::new("p");
        assert!(c.add(Path::new(r"C:\a\one.jpg")));
        assert!(!c.add(Path::new(r"c:\A\ONE.JPG")), "the same file in another case");
        assert!(c.add(Path::new(r"D:\two.jpg")));
        assert_eq!(c.len(), 2);
        assert!(c.contains(Path::new(r"c:\a\one.JPG")));
        assert!(c.remove(Path::new(r"C:\A\one.jpg")));
        assert!(!c.remove(Path::new(r"C:\A\one.jpg")));
        assert_eq!(c.paths(), [PathBuf::from(r"D:\two.jpg")]);
        assert!(!c.contains(Path::new(r"C:\a\one.jpg")));
    }

    #[test]
    fn diff_says_what_is_added_removed_and_missing() {
        let a = Collection::from_text("a", "C:\\keep.jpg\nC:\\gone.jpg\nC:\\same.jpg\n");
        let b = Collection::from_text("b", "C:\\same.jpg\nC:\\new.jpg\nC:\\lost.jpg\n");
        let exists = |p: &Path| !p.to_string_lossy().contains("lost") && !p.to_string_lossy().contains("gone");
        let d = a.diff(&b, exists);
        assert_eq!(d.added, [PathBuf::from("C:\\new.jpg"), PathBuf::from("C:\\lost.jpg")]);
        assert_eq!(d.removed, [PathBuf::from("C:\\keep.jpg"), PathBuf::from("C:\\gone.jpg")]);
        assert_eq!(d.missing, [PathBuf::from("C:\\lost.jpg")], "what the other collection names but the disk does not have");
        assert_eq!(a.diff(&a, |_| true), Diff::default());
    }

    #[test]
    fn a_file_can_be_checked_missing_without_a_disk() {
        let c = Collection::from_text("c", "C:\\there.jpg\nC:\\not.jpg\n");
        assert_eq!(c.missing(|p| p.to_string_lossy().contains("there")), [PathBuf::from("C:\\not.jpg")]);
    }

    #[test]
    fn csv_escapes_commas_quotes_and_thai_paths() {
        let mut c = Collection::new("p");
        c.add(Path::new(r"C:\a, b\รูป.jpg"));
        c.add(Path::new(r"C:\plain\q.jpg"));
        let text = c.to_csv(|p| {
            if p.to_string_lossy().contains("รูป") {
                CsvMeta { rating: 5, label: Some("Red".into()), taken: Some("2025-06-01 14:30:05".into()) }
            } else {
                CsvMeta { rating: -1, label: None, taken: None }
            }
        });
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[0], "path,rating,label,date_taken");
        assert_eq!(lines[1], r#""C:\a, b\รูป.jpg",5,Red,2025-06-01 14:30:05"#);
        assert_eq!(lines[2], r"C:\plain\q.jpg,-1,,");
        // A quote inside a path is doubled.
        assert_eq!(csv_field(r#"C:\a"b.jpg"#), r#""C:\a""b.jpg""#);
    }

    #[test]
    fn import_reads_back_our_csv_and_plain_lists() {
        let original = Collection::from_text("o", "C:\\a, b\\one.jpg\nC:\\two.jpg\nD:\\รูป\\three.png\n");
        let csv = original.to_csv(|_| CsvMeta { rating: 3, label: Some("Green".into()), taken: None });
        let mut c = Collection::new("c");
        let r = c.import_text(&csv, ImportMode::Merge);
        assert_eq!((r.added, r.already, r.skipped), (3, 0, 0));
        assert_eq!(c.paths(), original.paths(), "the first column is the path, commas and all");
        // Merging again adds nothing.
        let r = c.import_text(&csv, ImportMode::Merge);
        assert_eq!((r.added, r.already), (0, 3));
        // A plain list, and replacing.
        let r = c.import_text("E:\\new.jpg\ne:/NEW.jpg\n\nF:\\other.jpg\n", ImportMode::Replace);
        assert_eq!((r.added, r.already, r.replaced), (2, 1, true));
        assert_eq!(c.paths(), [PathBuf::from("E:\\new.jpg"), PathBuf::from("F:\\other.jpg")]);
        // An empty file "replacing" the list would be data loss: nothing is thrown away.
        let r = c.import_text("\n\n", ImportMode::Replace);
        assert_eq!(r.added, 0);
        assert_eq!(c.len(), 2);
    }

    #[test]
    fn a_plain_path_with_a_comma_is_not_taken_for_csv() {
        let mut c = Collection::new("c");
        let r = c.import_text("C:\\photos, 2024\\a.jpg\nC:\\b.jpg\n", ImportMode::Merge);
        assert_eq!((r.added, r.skipped), (2, 0));
        assert!(c.contains(Path::new("C:\\photos, 2024\\a.jpg")));
    }

    #[test]
    fn removing_keys_is_only_what_was_asked_for() {
        let mut c = Collection::from_text("c", "C:\\a.jpg\nC:\\b.jpg\nC:\\c.jpg\n");
        let keys: HashSet<String> = [normalize_key(Path::new("c:\\B.jpg"))].into();
        assert_eq!(c.remove_keys(&keys), 1);
        assert_eq!(c.paths(), [PathBuf::from("C:\\a.jpg"), PathBuf::from("C:\\c.jpg")]);
        assert_eq!(c.remove_keys(&keys), 0);
    }

    #[test]
    fn a_collection_file_is_read_and_written_once() {
        let d = std::env::temp_dir().join(format!("nv_collections_{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        let file = d.join("Picks.lst");
        let c = Collection::from_text("Picks", "C:\\a.jpg\nD:\\รูป\\b.png\n");
        c.save(&file).unwrap();
        let back = load(&file).unwrap();
        assert_eq!(back.name, "Picks");
        assert_eq!(back.paths(), c.paths());
        assert_eq!(fs::read_to_string(&file).unwrap(), c.to_text());
        assert!(load(&d.join("nope.lst")).is_err());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn names_are_checked_before_a_file_is_made() {
        assert_eq!(valid_name("  Picks 2026 ").unwrap(), "Picks 2026");
        assert_eq!(valid_name("รูปไทย").unwrap(), "รูปไทย");
        for bad in ["", "a/b", "a\\b", "a:b", "a*b", "a?", "a\"b", "a<b", "a>b", "a|b", "end.", "CON", "lpt1.txt"] {
            assert!(valid_name(bad).is_err(), "{bad:?} must be refused");
        }
        assert_eq!(name_of(Path::new(r"C:\x\Picks.lst")), Some("Picks".into()));
        assert_eq!(name_of(Path::new(r"C:\x\Picks.txt")), None);
        assert!(is_list_path(Path::new("A.LST")));
    }

    #[test]
    fn listing_a_folder_needs_no_collections_to_exist() {
        // The real folder may not be there; an empty list is the answer, not a panic.
        assert!(list_files().iter().all(|p| is_list_path(p)));
    }
}
