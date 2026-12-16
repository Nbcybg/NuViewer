//! File operations on the current image: pure `std::fs` logic with no UI, so it can be unit-tested.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

const RESERVED: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8", "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7",
    "LPT8", "LPT9",
];

/// Windows file-name rules (also fine on other platforms). Err carries a short user-facing reason.
pub fn valid_file_name(name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err("name is empty".into());
    }
    if name.chars().count() > 255 {
        return Err("name is too long".into());
    }
    if name.ends_with(' ') || name.ends_with('.') {
        return Err("name can't end with a space or dot".into());
    }
    if name.chars().any(|c| c.is_control() || "<>:\"/\\|?*".contains(c)) {
        return Err("name can't contain \\ / : * ? \" < > |".into());
    }
    let stem = name.split('.').next().unwrap_or("").to_ascii_uppercase();
    if RESERVED.contains(&stem.as_str()) {
        return Err("that name is reserved by Windows".into());
    }
    Ok(())
}

/// `dir/file_name`, or `dir/stem (2).ext`, `(3)`, ... if it already exists.
pub fn unique_path(dir: &Path, file_name: &OsStr) -> PathBuf {
    let first = dir.join(file_name);
    if !first.exists() {
        return first;
    }
    let p = Path::new(file_name);
    let stem = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let ext = p.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    (2..)
        .map(|n| dir.join(format!("{stem} ({n}){ext}")))
        .find(|c| !c.exists())
        .expect("unbounded range always yields a free name")
}

fn same_dir(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(x), Ok(y)) => x == y,
        _ => a == b,
    }
}

/// `path` with number `n` put after its name: "stem (n).ext" (1: as it is).
pub(crate) fn numbered(path: &Path, n: u32) -> PathBuf {
    if n == 1 {
        return path.to_path_buf();
    }
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let ext = path.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    path.with_file_name(format!("{stem} ({n}){ext}"))
}

/// `unique_path` for the picture `src` coming there with its rating and edit files: the name must be free for those too.
fn free_name(src: &Path, dir: &Path, file_name: &OsStr) -> PathBuf {
    let first = dir.join(file_name);
    (1..).map(|n| numbered(&first, n)).find(|c| !c.exists() && crate::sidecars::in_the_way(src, c, &|_| false).is_none()).expect("unbounded range always yields a free name")
}

/// Move a file with its rating and edit files (see `sidecars`) to `dst`, which is free; a folder moves as it is.
fn take_along(src: &Path, dst: &Path) -> Result<(), String> {
    if src.is_dir() {
        relocate(src, dst)
    } else {
        crate::sidecars::transfer(src, dst, false)
    }
}

/// Move `src` into `dst_dir` (never overwriting: a clash gets a " (2)" suffix). Works across drives. Its rating and edit
/// files go with it, here and in the other operations of this module.
pub fn move_file(src: &Path, dst_dir: &Path) -> Result<PathBuf, String> {
    let name = src.file_name().ok_or("no file name")?;
    if src.parent().map(|p| same_dir(p, dst_dir)).unwrap_or(false) {
        return Err("already in that folder".into());
    }
    let dst = free_name(src, dst_dir, name);
    take_along(src, &dst)?;
    Ok(dst)
}

/// Move `src` to `dst`, which the caller has made sure is free (a plain rename would replace what is there).
pub(crate) fn relocate(src: &Path, dst: &Path) -> Result<(), String> {
    match std::fs::rename(src, dst) {
        Ok(()) => Ok(()),
        // ERROR_NOT_SAME_DEVICE: rename can't cross volumes, so copy then delete.
        Err(e) if e.raw_os_error() == Some(17) => {
            std::fs::copy(src, dst).map_err(|e| e.to_string())?;
            std::fs::remove_file(src).map_err(|e| e.to_string())
        }
        Err(e) => Err(e.to_string()),
    }
}

/// Taking a rename or a move back: the file at `current` returns to `original`. Never over a file: when another one has
/// that name by now, it comes back beside it as "name (2).ext". Returns where it is now.
pub fn put_back(current: &Path, original: &Path) -> Result<PathBuf, String> {
    let name = original.file_name().ok_or("no file name")?;
    let dir = original.parent().unwrap_or(Path::new("."));
    // After a case-only rename (a.jpg -> A.jpg) the file that "has the old name" is this one.
    let case_only = current.to_string_lossy().to_lowercase() == original.to_string_lossy().to_lowercase();
    let dst = if case_only { original.to_path_buf() } else { free_name(current, dir, name) };
    take_along(current, &dst)?;
    Ok(dst)
}

/// Copy `src` into `dst_dir` (never overwriting). Copying into its own folder makes " (2)".
pub fn copy_file(src: &Path, dst_dir: &Path) -> Result<PathBuf, String> {
    let name = src.file_name().ok_or("no file name")?;
    let dst = free_name(src, dst_dir, name);
    crate::sidecars::transfer(src, &dst, true)?;
    Ok(dst)
}

/// Rename within the same folder. A case-only change (`a.jpg` -> `A.jpg`) is allowed.
pub fn rename_file(src: &Path, new_name: &str) -> Result<PathBuf, String> {
    valid_file_name(new_name)?;
    let dst = src.with_file_name(new_name);
    if dst == src {
        return Ok(dst);
    }
    let case_only = dst.to_string_lossy().to_lowercase() == src.to_string_lossy().to_lowercase();
    if dst.exists() && !case_only {
        return Err("a file with that name already exists".into());
    }
    if let Some(theirs) = crate::sidecars::in_the_way(src, &dst, &|_| false) {
        return Err(format!("{} is there already (another picture's rating or edits)", theirs.file_name().unwrap_or_default().to_string_lossy()));
    }
    take_along(src, &dst)?;
    Ok(dst)
}

/// Something the user did that Ctrl+Z can reverse.
#[derive(Debug, Clone, PartialEq)]
pub enum UndoOp {
    /// File renamed or moved: put `to` back at `from`.
    Moved { from: PathBuf, to: PathBuf },
    /// File copied: remove the copy at `copy`.
    Copied { copy: PathBuf },
    /// File sent to the Recycle Bin from `original`; its rating / edit files (`notes`) went with it.
    Deleted { original: PathBuf, notes: Vec<PathBuf> },
    /// File rewritten in place (a rotation was saved): `backup` holds what it was before.
    Rewritten { path: PathBuf, backup: PathBuf },
    /// Several files that were one step (a RAW + JPG pair that is grouped): one Ctrl+Z takes all of them back.
    Group(Vec<UndoOp>),
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn temp_dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("nv_fileops_{tag}_{}_{}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn name_validation() {
        for ok in ["a.jpg", "รูป 1.png", "my photo (2).jpeg", "x"] {
            assert!(valid_file_name(ok).is_ok(), "{ok}");
        }
        for bad in ["", "a/b.jpg", "a:b", "what?.png", "trail.", "trail ", "con.txt", "NUL", "a\tb", "a|b"] {
            assert!(valid_file_name(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn unique_names_count_up() {
        let d = temp_dir("uniq");
        fs::write(d.join("a.jpg"), b"1").unwrap();
        assert_eq!(unique_path(&d, OsStr::new("b.jpg")), d.join("b.jpg"));
        assert_eq!(unique_path(&d, OsStr::new("a.jpg")), d.join("a (2).jpg"));
        fs::write(d.join("a (2).jpg"), b"2").unwrap();
        assert_eq!(unique_path(&d, OsStr::new("a.jpg")), d.join("a (3).jpg"));
        fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn rename_rules() {
        let d = temp_dir("ren");
        let a = d.join("a.jpg");
        fs::write(&a, b"A").unwrap();
        fs::write(d.join("b.jpg"), b"B").unwrap();
        assert!(rename_file(&a, "b.jpg").is_err(), "must not overwrite");
        assert!(rename_file(&a, "bad/name.jpg").is_err());
        let c = rename_file(&a, "c.jpg").unwrap();
        assert!(c.exists() && !a.exists());
        let up = rename_file(&c, "C.jpg").unwrap(); // case-only change
        assert_eq!(fs::read(&up).unwrap(), b"A");
        fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn taking_a_rename_or_a_move_back_never_overwrites() {
        let (d, other) = (temp_dir("back"), temp_dir("back_other"));
        let a = d.join("a.jpg");
        fs::write(&a, b"first").unwrap();
        // Nothing in the way: back to the old name.
        let b = rename_file(&a, "b.jpg").unwrap();
        assert_eq!(put_back(&b, &a).unwrap(), a);
        // Another file has the old name by now: both stay.
        let b = rename_file(&a, "b.jpg").unwrap();
        fs::write(&a, b"second").unwrap();
        let back = put_back(&b, &a).unwrap();
        assert_eq!(back, d.join("a (2).jpg"));
        assert_eq!((fs::read(&a).unwrap(), fs::read(&back).unwrap()), (b"second".to_vec(), b"first".to_vec()));
        assert!(!b.exists());
        // A change of case alone is its own old name, not a file in the way.
        let upper = rename_file(&a, "A.jpg").unwrap();
        assert_eq!(put_back(&upper, &a).unwrap(), a);
        let names: Vec<String> = fs::read_dir(&d).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        assert!(names.contains(&"a.jpg".to_string()) && !names.contains(&"A.jpg".to_string()), "{names:?}");
        // A move that had to take a "(2)" name comes back under the name it had before.
        fs::write(other.join("a.jpg"), b"theirs").unwrap();
        let moved = move_file(&a, &other).unwrap();
        assert_eq!(moved, other.join("a (2).jpg"));
        assert_eq!(put_back(&moved, &a).unwrap(), a);
        assert_eq!(fs::read(&a).unwrap(), b"second");
        assert_eq!(fs::read(other.join("a.jpg")).unwrap(), b"theirs");
        assert!(put_back(&d.join("gone.jpg"), &d.join("x.jpg")).is_err());
        fs::remove_dir_all(&d).ok();
        fs::remove_dir_all(&other).ok();
    }

    #[test]
    fn move_and_copy_never_overwrite() {
        let (src_dir, dst_dir) = (temp_dir("src"), temp_dir("dst"));
        let f = src_dir.join("p.png");
        fs::write(&f, b"new").unwrap();
        fs::write(dst_dir.join("p.png"), b"old").unwrap();

        let copied = copy_file(&f, &dst_dir).unwrap();
        assert_eq!(copied, dst_dir.join("p (2).png"));
        assert!(f.exists(), "copy keeps the source");
        assert_eq!(fs::read(dst_dir.join("p.png")).unwrap(), b"old");

        let moved = move_file(&f, &dst_dir).unwrap();
        assert_eq!(moved, dst_dir.join("p (3).png"));
        assert!(!f.exists(), "move removes the source");
        assert_eq!(fs::read(&moved).unwrap(), b"new");

        assert!(move_file(&moved, &dst_dir).is_err(), "same folder is refused");
        fs::remove_dir_all(&src_dir).ok();
        fs::remove_dir_all(&dst_dir).ok();
    }
}
