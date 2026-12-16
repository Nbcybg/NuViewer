//! What Ctrl+Z can take back in the gallery: deletes (the files are still in the Recycle Bin), moves and renames (put them
//! back), copies (remove the copies). The shell does the moving with its own dialogs, so after the fact we look at what is
//! on disk to learn what really happened; these helpers do that looking and have no window in them.

use std::path::{Path, PathBuf};

/// How many steps are kept.
pub const LIMIT: usize = 50;

#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    /// These went to the Recycle Bin from these paths.
    Deleted(Vec<PathBuf>),
    /// `(from, to)`: moved or renamed.
    Moved(Vec<(PathBuf, PathBuf)>),
    /// These are copies that did not exist before.
    Copied(Vec<PathBuf>),
    /// `(picture, backup)`: metadata was removed from the picture and its old self is in the backup folder.
    Stripped(Vec<(PathBuf, PathBuf)>),
    /// `(file, rating before)`: a batch was marked rejected (or rated) and Ctrl+Z puts the old ratings back.
    Rated(Vec<(PathBuf, nv_core::xmp::Meta)>),
}

impl Step {
    /// Every file stayed in its folder: only names changed.
    pub fn is_rename(&self) -> bool {
        matches!(self, Step::Moved(v) if !v.is_empty() && v.iter().all(|(a, b)| a.parent() == b.parent()))
    }

    /// "Undo delete (3 items)" and so on, for the menu.
    pub fn label(&self) -> String {
        let (what, n) = match self {
            Step::Deleted(v) => ("delete", v.len()),
            Step::Moved(v) if self.is_rename() => ("rename", v.len()),
            Step::Moved(v) => ("move", v.len()),
            Step::Copied(v) => ("copy", v.len()),
            Step::Stripped(v) => ("remove metadata", v.len()),
            Step::Rated(v) => ("reject", v.len()),
        };
        if n > 1 { format!("Undo {what} ({n} items)") } else { format!("Undo {what}") }
    }

    pub fn count(&self) -> usize {
        match self {
            Step::Deleted(v) => v.len(),
            Step::Moved(v) => v.len(),
            Step::Copied(v) => v.len(),
            Step::Stripped(v) => v.len(),
            Step::Rated(v) => v.len(),
        }
    }
}

/// After moving `sources` into `dest`: the pairs that really moved (the source is gone and the file is there).
pub fn moved_pairs(sources: &[PathBuf], dest: &Path) -> Vec<(PathBuf, PathBuf)> {
    sources
        .iter()
        .filter_map(|s| {
            let to = dest.join(s.file_name()?);
            (!s.exists() && to.exists()).then(|| (s.clone(), to))
        })
        .collect()
}

/// After copying `sources` into `dest`: the copies that exist now and did not before. `existed` lists the names that were
/// already in `dest` (lower case) before the copy, so a file that was replaced is not mistaken for a new copy.
pub fn copied_files(sources: &[PathBuf], dest: &Path, existed: &[String]) -> Vec<PathBuf> {
    sources
        .iter()
        .filter_map(|s| {
            let name = s.file_name()?;
            let to = dest.join(name);
            (to.exists() && !existed.contains(&name.to_string_lossy().to_lowercase())).then_some(to)
        })
        .collect()
}

/// What a file is recognised by under another name: its size and its date. A copy keeps both.
type Mark = (u64, std::time::SystemTime);

fn mark(p: &Path) -> Option<Mark> {
    std::fs::metadata(p).ok().filter(|m| m.is_file()).and_then(|m| m.modified().ok().map(|t| (m.len(), t)))
}

/// The same size, and the same date as far as the disk keeps it (FAT counts in steps of two seconds).
fn alike(a: Mark, b: Mark) -> bool {
    a.0 == b.0 && a.1.duration_since(b.1).unwrap_or_else(|e| e.duration()).as_secs() <= 2
}

fn lower_name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default()
}

/// What has to be known before the shell copies or moves, to tell afterwards where each file went.
pub struct Before {
    /// Of each source (None: a folder, or not there).
    sources: Vec<Option<Mark>>,
    /// Of what already had each source's name in the destination.
    targets: Vec<Option<Mark>>,
    /// The names (lower case) in the destination.
    pub names: Vec<String>,
}

pub fn look(sources: &[PathBuf], dest: &Path) -> Before {
    Before { sources: sources.iter().map(|s| mark(s)).collect(), targets: sources.iter().map(|s| s.file_name().and_then(|n| mark(&dest.join(n)))).collect(), names: names_in(dest) }
}

/// A file the shell has put in the destination.
#[derive(Debug, PartialEq)]
pub struct Arrival {
    pub from: PathBuf,
    pub to: PathBuf,
    /// Another file had that name and is gone.
    pub replaced: bool,
}

/// Where each of the files ended up, also under a name the shell chose to keep both ("a - Copy.jpg", "a (2).jpg"). One
/// that was skipped, or not got to, is left out.
pub fn arrivals(sources: &[PathBuf], before: &Before, dest: &Path, moved: bool) -> Vec<Arrival> {
    // Files in the destination that were not there before.
    let mut new: Vec<PathBuf> = std::fs::read_dir(dest).map(|rd| rd.flatten().map(|e| e.path()).filter(|p| p.is_file() && !before.names.contains(&lower_name(p))).collect()).unwrap_or_default();
    new.sort_by_key(|p| (lower_name(p).len(), lower_name(p)));
    let mut out = Vec::new();
    // The ones with a source that still counts: a file, and (when moving) gone from where it was.
    let mut open: Vec<usize> = (0..sources.len()).filter(|&i| before.sources[i].is_some() && !(moved && sources[i].exists())).collect();
    // First everything that kept its own name, so that nobody else takes it for a renamed one.
    open.retain(|&i| {
        let Some(name) = sources[i].file_name() else { return false };
        let to = dest.join(name);
        let Some(at) = new.iter().position(|p| lower_name(p) == lower_name(&to)) else { return true };
        new.remove(at);
        out.push(Arrival { from: sources[i].clone(), to, replaced: false });
        false
    });
    for i in open {
        let (source, Some(was), Some(name)) = (&sources[i], before.sources[i], sources[i].file_name()) else { continue };
        let part = |p: &Path, stem: bool| if stem { p.file_stem() } else { p.extension() }.map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default();
        let renamed = new.iter().position(|p| part(p, false) == part(source, false) && part(p, true).starts_with(&part(source, true)) && mark(p).is_some_and(|m| alike(m, was)));
        if let Some(at) = renamed {
            out.push(Arrival { from: source.clone(), to: new.remove(at), replaced: false });
            continue;
        }
        let exact = dest.join(name);
        let Some(now) = mark(&exact).filter(|m| alike(*m, was)) else { continue };
        if moved {
            out.push(Arrival { from: source.clone(), to: exact, replaced: before.targets[i].is_some() });
        } else if lower_name(&exact) != lower_name(source) || source.parent() != exact.parent() {
            out.push(Arrival { from: source.clone(), to: exact, replaced: before.targets[i].is_some_and(|t| !alike(t, now)) });
        }
    }
    out
}

/// What happened to the rating and edit files that had to follow a transfer.
#[derive(Debug, Default, PartialEq)]
pub struct Notes {
    /// Stayed where they were: something else is in their place.
    pub left: usize,
    /// Of replaced pictures, kept as "name.replaced".
    pub set_aside: usize,
}

impl Notes {
    /// What to add to the message of the transfer ("" when there is nothing to say).
    pub fn words(&self) -> String {
        let mut s = String::new();
        if self.left > 0 {
            s += &nv_text::tf("notes.left", &[&self.left]);
        }
        if self.set_aside > 0 {
            s += &nv_text::tf("notes.set_aside", &[&self.set_aside]);
        }
        s
    }
}

/// After the shell's copy or move: bring the rating and edit files after the pictures (see `nv_core::sidecars`).
pub fn bring_notes(sources: &[PathBuf], before: &Before, dest: &Path, moved: bool) -> Notes {
    let arrived = arrivals(sources, before, dest, moved);
    let set_aside = arrived.iter().filter(|a| a.replaced).map(|a| nv_core::sidecars::set_aside(&a.from, &a.to, &|p| before.names.contains(&lower_name(p)))).sum();
    let pairs: Vec<(PathBuf, PathBuf)> = arrived.into_iter().map(|a| (a.from, a.to)).collect();
    Notes { left: nv_core::sidecars::carry(&pairs, !moved).len(), set_aside }
}

/// The names (lower case) of what is in `dir` right now.
pub fn names_in(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir).map(|rd| rd.flatten().map(|e| e.file_name().to_string_lossy().to_lowercase()).collect()).unwrap_or_default()
}

/// Of the files that were sent to the Recycle Bin, the ones that are really gone from where they were.
pub fn gone(paths: &[PathBuf]) -> Vec<PathBuf> {
    paths.iter().filter(|p| !p.exists()).cloned().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn temp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("nv_gal_undo_{tag}_{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn labels_say_what_would_be_undone() {
        let p = |s: &str| PathBuf::from(s);
        assert_eq!(Step::Deleted(vec![p("C:\\a")]).label(), "Undo delete");
        assert_eq!(Step::Deleted(vec![p("C:\\a"), p("C:\\b")]).label(), "Undo delete (2 items)");
        assert_eq!(Step::Moved(vec![(p("C:\\x\\a.jpg"), p("C:\\x\\b.jpg"))]).label(), "Undo rename");
        assert_eq!(Step::Moved(vec![(p("C:\\x\\a.jpg"), p("C:\\y\\a.jpg"))]).label(), "Undo move");
        assert_eq!(Step::Copied(vec![p("C:\\y\\a.jpg")]).label(), "Undo copy");
        assert_eq!(Step::Stripped(vec![(p("C:\\y\\a.jpg"), p("C:\\b\\1_a.jpg"))]).label(), "Undo remove metadata");
    }

    /// "name=content" for every file, sorted.
    fn state(d: &Path) -> Vec<String> {
        let mut v: Vec<String> = fs::read_dir(d).unwrap().flatten().map(|e| format!("{}={}", e.file_name().to_string_lossy(), fs::read_to_string(e.path()).unwrap())).collect();
        v.sort();
        v
    }

    fn put(d: &Path, files: &[(&str, &str)]) {
        for (n, c) in files {
            fs::write(d.join(n), c).unwrap();
        }
    }

    #[test]
    fn what_the_shell_did_is_recognised_and_the_notes_follow() {
        let (src, dst) = (temp("arr_s"), temp("arr_d"));
        put(&src, &[("a.jpg", "picture a"), ("a.jpg.xmp", "stars a"), ("b.jpg", "picture bb"), ("b.jpg.xmp", "stars b"), ("c.jpg", "picture ccc"), ("c.jpg.nuedit", "edit c"), ("skip.jpg", "mine"), ("skip.jpg.xmp", "stars skip")]);
        put(&dst, &[("b.jpg", "the old b, another size"), ("b.jpg.xmp", "old stars"), ("c.jpg", "stays"), ("skip.jpg", "theirs, untouched")]);
        let sources: Vec<PathBuf> = ["a.jpg", "b.jpg", "c.jpg", "skip.jpg"].iter().map(|n| src.join(n)).collect();
        let before = look(&sources, &dst);
        // As the shell does a move: a arrives, b replaces, c is kept as well under a new name, the last one is skipped.
        fs::rename(src.join("a.jpg"), dst.join("a.jpg")).unwrap();
        fs::rename(src.join("b.jpg"), dst.join("b.jpg")).unwrap();
        fs::rename(src.join("c.jpg"), dst.join("c (2).jpg")).unwrap();
        let got = arrivals(&sources, &before, &dst, true);
        let short: Vec<(String, String, bool)> = got.iter().map(|a| (lower_name(&a.from), lower_name(&a.to), a.replaced)).collect();
        let s = |a: &str, b: &str, r: bool| (a.to_string(), b.to_string(), r);
        assert_eq!(short, [s("a.jpg", "a.jpg", false), s("b.jpg", "b.jpg", true), s("c.jpg", "c (2).jpg", false)]);
        assert_eq!(bring_notes(&sources, &before, &dst, true), Notes { left: 0, set_aside: 1 });
        assert_eq!(
            state(&dst),
            ["a.jpg.xmp=stars a", "a.jpg=picture a", "b.jpg.xmp.replaced=old stars", "b.jpg.xmp=stars b", "b.jpg=picture bb", "c (2).jpg.nuedit=edit c", "c (2).jpg=picture ccc", "c.jpg=stays", "skip.jpg=theirs, untouched"]
        );
        assert_eq!(state(&src), ["skip.jpg.xmp=stars skip", "skip.jpg=mine"]);
        let _ = fs::remove_dir_all(&src);
        let _ = fs::remove_dir_all(&dst);
    }

    #[test]
    fn a_copy_beside_the_original_gets_its_own_notes() {
        let d = temp("arr_same");
        put(&d, &[("a.jpg", "picture a"), ("a.jpg.xmp", "stars a")]);
        let sources = vec![d.join("a.jpg")];
        let before = look(&sources, &d);
        // Nothing done yet (cancelled): the original is not taken for its own copy.
        assert!(arrivals(&sources, &before, &d, false).is_empty());
        // The shell's name for a copy in the same folder, whatever the language of Windows calls it.
        fs::copy(d.join("a.jpg"), d.join("a - สำเนา.jpg")).unwrap();
        assert_eq!(bring_notes(&sources, &before, &d, false), Notes::default());
        assert_eq!(state(&d), ["a - สำเนา.jpg.xmp=stars a", "a - สำเนา.jpg=picture a", "a.jpg.xmp=stars a", "a.jpg=picture a"]);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_move_is_recognised_by_the_source_being_gone_and_the_target_being_there() {
        let (src, dst) = (temp("ms"), temp("md"));
        fs::write(src.join("a.jpg"), b"a").unwrap();
        fs::write(src.join("b.jpg"), b"b").unwrap();
        let sources = vec![src.join("a.jpg"), src.join("b.jpg")];
        fs::rename(src.join("a.jpg"), dst.join("a.jpg")).unwrap(); // only a was moved (b's move was cancelled)
        assert_eq!(moved_pairs(&sources, &dst), vec![(src.join("a.jpg"), dst.join("a.jpg"))]);
        let _ = fs::remove_dir_all(&src);
        let _ = fs::remove_dir_all(&dst);
    }

    #[test]
    fn a_copy_is_new_only_if_the_name_was_not_there_before() {
        let (src, dst) = (temp("cs"), temp("cd"));
        fs::write(src.join("a.jpg"), b"a").unwrap();
        fs::write(src.join("b.jpg"), b"b").unwrap();
        fs::write(dst.join("b.jpg"), b"old b").unwrap();
        let before = names_in(&dst);
        let sources = vec![src.join("a.jpg"), src.join("b.jpg")];
        fs::copy(src.join("a.jpg"), dst.join("a.jpg")).unwrap();
        fs::copy(src.join("b.jpg"), dst.join("b.jpg")).unwrap(); // replaced the old b
        assert_eq!(copied_files(&sources, &dst, &before), vec![dst.join("a.jpg")]);
        let _ = fs::remove_dir_all(&src);
        let _ = fs::remove_dir_all(&dst);
    }
}
