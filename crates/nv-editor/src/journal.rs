//! The journal of burn-ins: one line per picture that NuEditor rewrote, with where its original was put. NuEditor, the viewer
//! (Ctrl+Z after coming back from the editor) and the editor itself (Ctrl+Alt+Z) read it, so a burn-in can be taken back from any
//! of them, not only from the program that made it. Plain text, tab separated: seconds since 1970, picture, backup.

use std::io::Write;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub when: u64,
    pub original: PathBuf,
    pub backup: PathBuf,
    /// Size and modified time (nanoseconds since 1970) of the picture just after the burn-in rewrote it; `None`
    /// for lines written by older versions. `restore` refuses to put the backup over a picture that changed since.
    pub stamp: Option<(u128, u128)>,
}

fn file(dir: &Path) -> PathBuf {
    dir.join("burn-in-journal.tsv")
}

fn clean(p: &Path) -> String {
    p.display().to_string().replace(['\t', '\r', '\n'], " ")
}

/// Size and modified time (nanoseconds since 1970) of a file: "is this still the picture the burn-in wrote?".
fn stamp(m: &std::fs::Metadata) -> (u128, u128) {
    let mtime = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_nanos()).unwrap_or(0);
    (m.len() as u128, mtime)
}

/// Note that `original` was rewritten and its old self is at `backup`.
pub fn add(dir: &Path, original: &Path, backup: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let when = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let _lock = lock(dir);
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(file(dir))?;
    match std::fs::metadata(original).ok().map(|m| stamp(&m)) {
        Some((size, mtime)) => writeln!(f, "{when}\t{}\t{}\t{size}\t{mtime}", clean(original), clean(backup)),
        None => writeln!(f, "{when}\t{}\t{}", clean(original), clean(backup)),
    }
}

/// Every entry whose backup is still there, oldest first.
pub fn list(dir: &Path) -> Vec<Entry> {
    let Ok(text) = std::fs::read_to_string(file(dir)) else { return Vec::new() };
    text.lines()
        .filter_map(|l| {
            let mut it = l.split('\t');
            let when = it.next()?.parse().ok()?;
            let (original, backup) = (PathBuf::from(it.next()?), PathBuf::from(it.next()?));
            // Lines of older versions stop after the backup: no stamp, so restore cannot check the picture.
            let stamp = match (it.next(), it.next()) {
                (Some(size), Some(mtime)) => match (size.parse::<u128>(), mtime.parse::<u128>()) {
                    (Ok(size), Ok(mtime)) => Some((size, mtime)),
                    _ => None,
                },
                _ => None,
            };
            backup.is_file().then_some(Entry { when, original, backup, stamp })
        })
        .collect()
}

fn same(a: &Path, b: &Path) -> bool {
    a.to_string_lossy().eq_ignore_ascii_case(&b.to_string_lossy())
}

/// The newest entry for `picture`.
pub fn last_for(dir: &Path, picture: &Path) -> Option<Entry> {
    list(dir).into_iter().rev().find(|e| same(&e.original, picture))
}

/// A lock beside the journal, so a rewrite never drops a line another program (the viewer, the gallery, another
/// NuEditor) appended at the same moment. Left behind by a crashed program, it counts as stale after 10 s.
struct LockFile(PathBuf);

impl Drop for LockFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn lock(dir: &Path) -> Option<LockFile> {
    let path = dir.join("burn-in-journal.lock");
    for _ in 0..400 {
        match std::fs::OpenOptions::new().create_new(true).write(true).open(&path) {
            Ok(mut f) => {
                let _ = writeln!(f, "{}", std::process::id());
                return Some(LockFile(path));
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                let stale = std::fs::metadata(&path)
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| t.elapsed().ok())
                    .is_some_and(|age| age.as_secs() >= 10);
                if stale {
                    let _ = std::fs::remove_file(&path);
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            Err(_) => return None,
        }
    }
    None
}

/// Rewrite the journal keeping only the lines `keep` accepts - under the lock and without a half-written file
/// (a crash mid-write leaves the old journal, never a truncated one).
fn rewrite(dir: &Path, keep: impl Fn(&str) -> bool) {
    let Some(_lock) = lock(dir) else { return };
    let Ok(text) = std::fs::read_to_string(file(dir)) else { return };
    let kept: Vec<&str> = text.lines().filter(|l| keep(l)).collect();
    let out = kept.join("\n") + if kept.is_empty() { "" } else { "\n" };
    let _ = crate::save::write_atomic(&file(dir), out.as_bytes());
}

/// Forget an entry (after it was restored, or its backup was used).
pub fn remove(dir: &Path, entry: &Entry) {
    rewrite(dir, |l| {
        let mut it = l.split('\t');
        let (when, o, b) = (it.next(), it.next(), it.next());
        !matches!((when, o, b), (Some(w), Some(o), Some(b))
            if w.parse::<u64>().ok() == Some(entry.when) && same(Path::new(o), &entry.original) && same(Path::new(b), &entry.backup))
    });
}

/// Forget the entry of this picture and backup, whatever time it was written with.
pub fn forget(dir: &Path, original: &Path, backup: &Path) {
    rewrite(dir, |l| {
        let mut it = l.split('\t');
        let (_, o, b) = (it.next(), it.next(), it.next());
        !matches!((o, b), (Some(o), Some(b)) if same(Path::new(o), original) && same(Path::new(b), backup))
    });
}

/// Put the backup back over the picture. The backup file is removed and the entry forgotten.
/// Refused when the picture was changed after the burn-in (its size or modified time differ): someone edited it
/// since, and the old original must not overwrite that work. A picture that is gone is restored.
pub fn restore(dir: &Path, entry: &Entry) -> Result<(), String> {
    if let Some((size, mtime)) = entry.stamp {
        if let Ok(m) = std::fs::metadata(&entry.original) {
            if stamp(&m) != (size, mtime) {
                return Err(format!("{} changed after the burn-in, so the old one was not put back", entry.original.display()));
            }
        }
    }
    let bytes = std::fs::read(&entry.backup).map_err(|e| format!("the backup can't be read: {e}"))?;
    crate::save::write_atomic(&entry.original, &bytes).map_err(|e| format!("{}: {e}", entry.original.display()))?;
    let _ = std::fs::remove_file(&entry.backup);
    remove(dir, entry);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_burn_in_is_noted_found_and_taken_back() {
        let d = std::env::temp_dir().join(format!("nv-journal-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let pic = d.join("A.jpg");
        let backup = d.join("1_A.jpg");
        std::fs::write(&pic, b"edited").unwrap();
        std::fs::write(&backup, b"original").unwrap();
        assert!(list(&d).is_empty());
        add(&d, &pic, &backup).unwrap();
        // A second one whose backup is gone is not listed.
        add(&d, &d.join("B.jpg"), &d.join("missing")).unwrap();
        assert_eq!(list(&d).len(), 1);
        let e = last_for(&d, &d.join("a.JPG")).unwrap();
        assert_eq!(e.backup, backup);
        restore(&d, &e).unwrap();
        assert_eq!(std::fs::read(&pic).unwrap(), b"original");
        assert!(!backup.exists());
        assert!(last_for(&d, &pic).is_none());
        // Forgetting by picture and backup (the gallery's Ctrl+Z after "remove metadata").
        add(&d, &pic, &backup).unwrap();
        forget(&d, &pic, &backup);
        assert!(last_for(&d, &pic).is_none());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn restore_refuses_when_the_picture_changed_since() {
        let d = std::env::temp_dir().join(format!("nv-journal-changed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let pic = d.join("A.jpg");
        let backup = d.join("1_A.jpg");
        std::fs::write(&pic, b"burned in").unwrap();
        std::fs::write(&backup, b"original").unwrap();
        add(&d, &pic, &backup).unwrap();
        std::fs::write(&pic, b"edited again by someone else").unwrap();
        let e = last_for(&d, &pic).unwrap();
        assert!(restore(&d, &e).is_err(), "a changed picture must not be overwritten");
        assert_eq!(std::fs::read(&pic).unwrap(), b"edited again by someone else");
        assert!(backup.exists(), "the backup is kept for another try");
        assert!(last_for(&d, &pic).is_some(), "the entry stays in the journal");
        // The picture gone: putting the original back is exactly what the user asked for.
        std::fs::remove_file(&pic).unwrap();
        restore(&d, &e).unwrap();
        assert_eq!(std::fs::read(&pic).unwrap(), b"original");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_line_without_a_stamp_still_restores() {
        let d = std::env::temp_dir().join(format!("nv-journal-old-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let pic = d.join("A.jpg");
        let backup = d.join("1_A.jpg");
        std::fs::write(&pic, b"changed").unwrap();
        std::fs::write(&backup, b"original").unwrap();
        std::fs::write(file(&d), format!("123\t{}\t{}\n", clean(&pic), clean(&backup))).unwrap();
        let e = list(&d).into_iter().next().unwrap();
        assert_eq!(e.stamp, None);
        restore(&d, &e).unwrap();
        assert_eq!(std::fs::read(&pic).unwrap(), b"original");
        let _ = std::fs::remove_dir_all(&d);
    }
}
