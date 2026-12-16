//! What was done to a picture is kept in files beside it that are found by its name: the rating and label (`.xmp`, see
//! `xmp`) and NuEditor's edits (`.nuedit`). Whatever renames, moves or copies a picture takes them along. Left behind
//! they are lost to it, and after a renumbering the picture that gets the old name takes them over.
//!
//! `IMG.jpg.xmp` and `IMG.jpg.nuedit` belong to `IMG.jpg`. `IMG.xmp` belongs to the camera RAW of that name; two RAW files
//! (`IMG.CR2` + `IMG.DNG`) share it, so while one of them stays it is copied, not moved.
//!
//! Nothing here writes over a file. A rating or edit file whose place already holds the very same bytes counts as there.

use std::path::{Path, PathBuf};

/// Which of the files beside a picture.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// `IMG.jpg.xmp`
    Rating,
    /// `IMG.jpg.nuedit`
    Edit,
    /// `IMG.xmp` of a camera RAW (Adobe's way)
    RawRating,
}

impl Kind {
    pub const ALL: [Kind; 3] = [Kind::Rating, Kind::Edit, Kind::RawRating];

    /// Where `picture`'s file of this kind is, or would be.
    pub fn path(self, picture: &Path) -> PathBuf {
        match self {
            Kind::Rating => {
                let mut name = picture.as_os_str().to_os_string();
                name.push(".xmp");
                PathBuf::from(name)
            }
            Kind::Edit => nv_editor::sidecar::sidecar_path(picture),
            Kind::RawRating => picture.with_extension("xmp"),
        }
    }

    /// Does a file in that place count for `picture`? `IMG.xmp` is only read for a camera RAW.
    fn applies(self, picture: &Path) -> bool {
        self != Kind::RawRating || is_raw(picture)
    }
}

fn is_raw(p: &Path) -> bool {
    p.extension().is_some_and(|e| nv_codecs::is_raw_ext(&e.to_string_lossy().to_lowercase()))
}

/// The same name as Windows sees it (case does not count).
pub(crate) fn same_path(a: &Path, b: &Path) -> bool {
    a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
}

fn same_bytes(a: &Path, b: &Path) -> bool {
    let len = |p: &Path| std::fs::metadata(p).map(|m| m.len()).ok();
    len(a).is_some() && len(a) == len(b) && matches!((std::fs::read(a), std::fs::read(b)), (Ok(x), Ok(y)) if x == y)
}

fn name_of(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// The files beside `picture` that are there. A folder has none.
pub fn of(picture: &Path) -> Vec<(Kind, PathBuf)> {
    if picture.is_dir() {
        return Vec::new();
    }
    Kind::ALL.into_iter().filter(|k| k.applies(picture)).map(|k| (k, k.path(picture))).filter(|(_, p)| !same_path(p, picture) && p.is_file()).collect()
}

/// Is the `IMG.xmp` of the RAW file `picture` also that of another RAW, one that is not among `leaving`?
fn shared(picture: &Path, leaving: &[&Path]) -> bool {
    let stem = |p: &Path| p.file_stem().map(|s| s.to_string_lossy().to_lowercase());
    let dir = picture.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let Ok(rd) = std::fs::read_dir(dir) else { return false };
    rd.flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_file())).any(|e| {
        let other = picture.with_file_name(e.file_name());
        is_raw(&other) && stem(&other) == stem(picture) && !same_path(&other, picture) && !leaving.iter().any(|l| same_path(l, &other))
    })
}

/// The files that are these pictures' and nobody else's: what goes when copies of pictures are taken away again.
pub fn belonging(pictures: &[PathBuf]) -> Vec<PathBuf> {
    let leaving: Vec<&Path> = pictures.iter().map(PathBuf::as_path).collect();
    let mut out: Vec<PathBuf> = Vec::new();
    for picture in pictures {
        for (kind, file) in of(picture) {
            if (kind != Kind::RawRating || !shared(picture, &leaving)) && !out.contains(&file) && !pictures.contains(&file) {
                out.push(file);
            }
        }
    }
    out
}

/// A picture at `to` has been replaced by the one that came from `from`: what was noted about the old picture must not
/// pass to the new one. Each such file (`was_there` says which were there before) is kept as "name.replaced". Returns how
/// many.
pub fn set_aside(from: &Path, to: &Path, was_there: &dyn Fn(&Path) -> bool) -> usize {
    let theirs = belonging(&[to.to_path_buf()]);
    let coming = of(from);
    of(to)
        .into_iter()
        .filter(|(kind, there)| theirs.contains(there) && was_there(there) && !coming.iter().any(|(k, p)| k == kind && same_bytes(p, there)))
        .filter(|(_, there)| {
            let mut name = there.file_name().map(|n| n.to_os_string()).unwrap_or_default();
            name.push(".replaced");
            let dir = there.parent().unwrap_or(Path::new("."));
            std::fs::rename(there, crate::fileops::unique_path(dir, &name)).is_ok()
        })
        .count()
}

/// One file to move or copy.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Step {
    pub from: PathBuf,
    pub to: PathBuf,
    pub copy: bool,
    /// None for the picture itself.
    pub kind: Option<Kind>,
    /// Which of the pictures asked about it goes with.
    pub of: usize,
}

impl Step {
    pub(crate) fn picture(from: &Path, to: &Path, copy: bool, of: usize) -> Step {
        Step { from: from.to_path_buf(), to: to.to_path_buf(), copy, kind: None, of }
    }
}

/// The rating and edit files that go along when each picture goes from its first path to its second (`copying`: the
/// pictures stay where they are as well). The pictures may have been moved already.
pub(crate) fn following(moves: &[(PathBuf, PathBuf)], copying: bool) -> Vec<Step> {
    let leaving: Vec<&Path> = moves.iter().map(|m| m.0.as_path()).collect();
    let mut out: Vec<Step> = Vec::new();
    for (i, (from, to)) in moves.iter().enumerate() {
        if to.is_dir() {
            continue;
        }
        for (kind, file) in of(from) {
            let dest = kind.path(to);
            // One that was picked along with its picture is moved as itself.
            if dest == file || leaving.iter().any(|l| same_path(l, &file)) {
                continue;
            }
            let copy = copying || (kind == Kind::RawRating && shared(from, &leaving));
            out.push(Step { from: file, to: dest, copy, kind: Some(kind), of: i });
        }
    }
    // One file can go with several pictures (a shared `IMG.xmp`): all but the last of them take a copy.
    for a in 0..out.len() {
        if out[a + 1..].iter().any(|b| same_path(&b.from, &out[a].from)) {
            out[a].copy = true;
        }
    }
    // Two of them that get one name (CR2 + DNG renamed together) need it once: the last stands, which is the one that moves.
    let all = out.clone();
    let mut at = 0;
    out.retain(|s| {
        at += 1;
        !all[at..].iter().any(|b| same_path(&b.from, &s.from) && same_path(&b.to, &s.to))
    });
    out
}

/// A rating or edit file of something else that is where `from` is about to be, as `to`: the picture would take it over,
/// or could not bring its own. `leaving` says which files are about to move out of the way.
pub fn in_the_way(from: &Path, to: &Path, leaving: &dyn Fn(&Path) -> bool) -> Option<PathBuf> {
    if from.is_dir() {
        return None;
    }
    let mine = of(from);
    Kind::ALL.into_iter().find_map(|kind| {
        let there = kind.path(to);
        let incoming = mine.iter().find(|(k, _)| *k == kind).map(|(_, p)| p);
        let counts = incoming.is_some() || kind.applies(to);
        let others = counts && !same_path(&there, to) && there.is_file() && !leaving(&there) && !mine.iter().any(|(_, p)| same_path(p, &there)) && !incoming.is_some_and(|p| same_bytes(p, &there));
        others.then_some(there)
    })
}

/// What `all_or_none` has done with one step, to be able to take it back.
enum Did {
    Nothing,
    Moved,
    Copied,
    /// The file was removed because its place already held the same bytes.
    Dropped,
}

/// Move (or copy) these files: all of them, or none. Never over a file.
pub(crate) fn all_or_none(steps: &[Step]) -> Result<(), String> {
    let mut done: Vec<(&Step, Did)> = Vec::new();
    for s in steps {
        let respelled = same_path(&s.from, &s.to) && !s.copy;
        let result = if s.to.exists() && !respelled {
            if s.kind.is_some() && same_bytes(&s.from, &s.to) {
                if s.copy {
                    Ok(Did::Nothing)
                } else {
                    std::fs::remove_file(&s.from).map(|_| Did::Dropped).map_err(|e| format!("{}: {e}", name_of(&s.from)))
                }
            } else {
                Err(format!("{} is there already", name_of(&s.to)))
            }
        } else if s.copy {
            std::fs::copy(&s.from, &s.to).map(|_| Did::Copied).map_err(|e| e.to_string())
        } else {
            crate::fileops::relocate(&s.from, &s.to).map(|_| Did::Moved)
        };
        match result {
            Ok(did) => done.push((s, did)),
            Err(e) => {
                for (s, did) in done.into_iter().rev() {
                    let _ = match did {
                        Did::Nothing => Ok(()),
                        Did::Moved => crate::fileops::relocate(&s.to, &s.from),
                        Did::Copied => std::fs::remove_file(&s.to).map_err(|e| e.to_string()),
                        Did::Dropped => std::fs::copy(&s.to, &s.from).map(|_| ()).map_err(|e| e.to_string()),
                    };
                }
                // Which file it was: the picture's name alone would leave a rating file's trouble unexplained.
                return Err(if s.kind.is_some() { format!("its file {}: {e}", name_of(&s.from)) } else { e });
            }
        }
    }
    Ok(())
}

/// Move (or copy) one picture with its files. `to` has been checked to be free.
pub(crate) fn transfer(from: &Path, to: &Path, copy: bool) -> Result<(), String> {
    let mut steps = vec![Step::picture(from, to, copy, 0)];
    steps.extend(following(&[(from.to_path_buf(), to.to_path_buf())], copy));
    all_or_none(&steps)
}

/// A picture and its files, out of the way under other names while names change hands.
pub(crate) struct Parked {
    pub picture: PathBuf,
    notes: Vec<(Kind, PathBuf)>,
}

impl Parked {
    /// Move (or copy, as each step says) the files of `steps` (the picture first) to the names `temp` gives: all or none.
    pub(crate) fn park(steps: &[Step], temp: impl Fn(usize) -> PathBuf) -> Result<Parked, String> {
        let away: Vec<Step> = steps.iter().enumerate().map(|(n, s)| Step { to: temp(n), ..s.clone() }).collect();
        all_or_none(&away)?;
        let notes = away.iter().filter_map(|s| s.kind.map(|k| (k, s.to.clone()))).collect();
        Ok(Parked { picture: away[0].to.clone(), notes })
    }

    /// Is `at` free for it: no picture there, and nothing beside it that is somebody else's?
    pub(crate) fn fits(&self, at: &Path) -> bool {
        !at.exists()
            && Kind::ALL.into_iter().all(|kind| {
                let there = kind.path(at);
                match self.notes.iter().find(|(k, _)| *k == kind) {
                    Some((_, mine)) => !there.exists() || same_bytes(mine, &there),
                    None => !kind.applies(at) || !there.is_file(),
                }
            })
    }

    /// Move it to `at`, which it `fits`.
    pub(crate) fn put(&self, at: &Path) -> Result<(), String> {
        let mut steps = vec![Step::picture(&self.picture, at, false, 0)];
        steps.extend(self.notes.iter().map(|(kind, mine)| Step { from: mine.clone(), to: kind.path(at), copy: false, kind: Some(*kind), of: 0 }));
        all_or_none(&steps)
    }
}

/// After another program (the Windows shell) has moved or copied pictures: bring their files after them. `arrived` says
/// for each where it was and where it is now. Returns the files that stayed where they were, because something else is in
/// their place or they could not be moved.
pub fn carry(arrived: &[(PathBuf, PathBuf)], copying: bool) -> Vec<PathBuf> {
    following(arrived, copying).into_iter().filter(|s| all_or_none(std::slice::from_ref(s)).is_err()).map(|s| s.from).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::batch::{self, PlanItem, RenameSpec, Source};
    use crate::fileops;
    use std::fs;

    fn temp_dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("nv_side_{tag}_{}_{}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        fs::create_dir_all(&d).unwrap();
        d
    }

    /// Each file holds `name=what`; a picture holds its own first name.
    fn put(d: &Path, files: &[(&str, &str)]) {
        for (name, what) in files {
            fs::write(d.join(name), what).unwrap();
        }
    }

    /// "name=what" for every file, sorted.
    fn state(d: &Path) -> Vec<String> {
        let mut v: Vec<String> = fs::read_dir(d).unwrap().flatten().filter(|e| e.path().is_file()).map(|e| format!("{}={}", e.file_name().to_string_lossy(), fs::read_to_string(e.path()).unwrap())).collect();
        v.sort();
        v
    }

    fn want(list: &[&str]) -> Vec<String> {
        let mut v: Vec<String> = list.iter().map(|s| s.to_string()).collect();
        v.sort();
        v
    }

    fn sources(d: &Path, names: &[&str]) -> Vec<Source> {
        names.iter().map(|n| Source { path: d.join(n), modified: 0, taken: None }).collect()
    }

    #[test]
    fn a_renumbering_takes_each_pictures_own_files_along_and_brings_them_back() {
        let d = temp_dir("renumber");
        put(&d, &[("2.jpg", "two"), ("2.jpg.xmp", "stars of two"), ("2.jpg.nuedit", "edit of two"), ("3.jpg", "three"), ("3.jpg.xmp", "stars of three"), ("4.jpg", "four")]);
        let before = state(&d);
        let plan = batch::plan_rename(&RenameSpec { template: "{n}".into(), start: 1, ..Default::default() }, &sources(&d, &["2.jpg", "3.jpg", "4.jpg"]), 0);
        assert!(plan.iter().all(|p| p.error.is_none()), "{plan:?}");
        let results = batch::apply_rename(&plan);
        assert!(results.iter().all(|r| r.is_ok()), "{results:?}");
        assert_eq!(state(&d), want(&["1.jpg=two", "1.jpg.xmp=stars of two", "1.jpg.nuedit=edit of two", "2.jpg=three", "2.jpg.xmp=stars of three", "3.jpg=four"]), "the one without a rating gets nobody else's");
        assert!(batch::rename_back(&batch::renamed_pairs(&plan, &results)).iter().all(|r| r.is_ok()));
        assert_eq!(state(&d), before);
        fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn what_another_picture_left_behind_is_never_taken_over() {
        let d = temp_dir("orphan");
        // 1.jpg is gone; its rating is still here.
        put(&d, &[("1.jpg.xmp", "stars of a deleted one"), ("5.jpg", "five"), ("6.jpg", "six"), ("6.jpg.xmp", "stars of six")]);
        let before = state(&d);
        // With a rating of its own or without one: neither may become 1.jpg.
        for name in ["5.jpg", "6.jpg"] {
            let plan = batch::plan_rename(&RenameSpec { template: "{n}".into(), ..Default::default() }, &sources(&d, &[name]), 0);
            assert!(plan[0].error.as_ref().unwrap().starts_with("1.jpg.xmp is there already"), "{plan:?}");
            assert!(fileops::rename_file(&d.join(name), "1.jpg").unwrap_err().starts_with("1.jpg.xmp"));
            assert!(batch::rename_with_companions(&d.join(name), "1.jpg", &[]).unwrap_err().starts_with("1.jpg.xmp"));
        }
        assert_eq!(state(&d), before);
        // A move or a copy into such a folder takes a free number instead.
        let from = temp_dir("orphan_from");
        put(&from, &[("1.jpg", "new one"), ("1.jpg.xmp", "its stars")]);
        let moved = fileops::move_file(&from.join("1.jpg"), &d).unwrap();
        assert_eq!(moved, d.join("1 (2).jpg"));
        assert_eq!(fs::read_to_string(d.join("1 (2).jpg.xmp")).unwrap(), "its stars");
        assert_eq!(fs::read_to_string(d.join("1.jpg.xmp")).unwrap(), "stars of a deleted one");
        assert!(state(&from).is_empty());
        fs::remove_dir_all(&d).ok();
        fs::remove_dir_all(&from).ok();
    }

    #[test]
    fn one_file_moved_copied_and_taken_back_keeps_its_files() {
        let (d, other) = (temp_dir("one"), temp_dir("one_other"));
        put(&d, &[("a.jpg", "a"), ("a.jpg.xmp", "stars"), ("a.jpg.nuedit", "edit")]);
        let before = state(&d);
        let copy = fileops::copy_file(&d.join("a.jpg"), &other).unwrap();
        assert_eq!((state(&other), state(&d)), (before.clone(), before.clone()));
        assert_eq!(belonging(&[copy]).len(), 2);
        // Into its own folder: a second set under the copy's name.
        let twin = fileops::copy_file(&d.join("a.jpg"), &d).unwrap();
        assert_eq!(fs::read_to_string(Kind::Edit.path(&twin)).unwrap(), "edit");
        for p in belonging(std::slice::from_ref(&twin)).into_iter().chain([twin]) {
            fs::remove_file(p).unwrap();
        }
        // A move that has to take a "(2)" name, and the way back.
        let moved = fileops::move_file(&d.join("a.jpg"), &other).unwrap();
        assert_eq!(moved, other.join("a (2).jpg"));
        assert!(state(&d).is_empty());
        assert_eq!(fileops::put_back(&moved, &d.join("a.jpg")).unwrap(), d.join("a.jpg"));
        assert_eq!((state(&d), state(&other)), (before.clone(), before.clone()));
        // A change of case is the same picture with the same files.
        let upper = fileops::rename_file(&d.join("a.jpg"), "A.jpg").unwrap();
        assert!(state(&d).contains(&"A.jpg.xmp=stars".to_string()), "{:?}", state(&d));
        assert_eq!(fileops::put_back(&upper, &d.join("a.jpg")).unwrap(), d.join("a.jpg"));
        assert_eq!(state(&d), before);
        fs::remove_dir_all(&d).ok();
        fs::remove_dir_all(&other).ok();
    }

    #[test]
    fn a_pair_keeps_every_file_through_a_rename() {
        let d = temp_dir("pair");
        put(&d, &[("a.jpg", "jpg"), ("a.cr3", "raw"), ("a.jpg.xmp", "jpg stars"), ("a.xmp", "raw stars"), ("a.cr3.nuedit", "raw edit")]);
        let before = state(&d);
        let renamed = batch::rename_with_companions(&d.join("a.jpg"), "z.jpg", &[d.join("a.cr3")]).unwrap();
        assert_eq!(renamed.len(), 2);
        assert_eq!(state(&d), want(&["z.jpg=jpg", "z.cr3=raw", "z.jpg.xmp=jpg stars", "z.xmp=raw stars", "z.cr3.nuedit=raw edit"]));
        // All of the pair or none of it: here the RAW's rating has a stranger in its way.
        put(&d, &[("q.xmp", "a stranger")]);
        let now = state(&d);
        let err = batch::rename_with_companions(&d.join("z.jpg"), "q.jpg", &[d.join("z.cr3")]).unwrap_err();
        assert!(err.starts_with("z.cr3: q.xmp"), "{err}");
        assert_eq!(state(&d), now);
        fs::remove_file(d.join("q.xmp")).unwrap();
        assert!(batch::rename_back(&renamed).iter().all(|r| r.is_ok()));
        assert_eq!(state(&d), before);
        fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn a_raw_rating_that_two_raws_share_is_copied_while_one_stays() {
        let d = temp_dir("shared");
        put(&d, &[("a.cr2", "cr2"), ("a.dng", "dng"), ("a.xmp", "stars")]);
        let before = state(&d);
        assert!(belonging(&[d.join("a.cr2")]).is_empty(), "not one picture's to throw away");
        assert_eq!(belonging(&[d.join("a.cr2"), d.join("a.dng")]), [d.join("a.xmp")], "both pictures' together");
        let renamed = batch::rename_with_companions(&d.join("a.cr2"), "b.cr2", &[]).unwrap();
        assert_eq!(state(&d), want(&["a.dng=dng", "a.xmp=stars", "b.cr2=cr2", "b.xmp=stars"]));
        assert!(batch::rename_back(&renamed).iter().all(|r| r.is_ok()));
        assert_eq!(state(&d), before, "the copy goes again, the shared one stays");
        // Both renamed in one go: it moves with them, once.
        let plan = batch::plan_rename(&RenameSpec { template: "new".into(), ..Default::default() }, &sources(&d, &["a.cr2"]), 0);
        let mut both: Vec<PlanItem> = plan;
        both.push(PlanItem { from: d.join("a.dng"), to: d.join("new.dng"), unchanged: false, error: None });
        let results = batch::apply_rename(&both);
        assert!(results.iter().all(|r| r.is_ok()), "{results:?}");
        assert_eq!(state(&d), want(&["new.cr2=cr2", "new.dng=dng", "new.xmp=stars"]));
        assert!(batch::rename_back(&batch::renamed_pairs(&both, &results)).iter().all(|r| r.is_ok()));
        assert_eq!(state(&d), before);
        fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn a_file_that_cant_move_keeps_its_picture_where_it_is() {
        use std::os::windows::fs::OpenOptionsExt;
        let d = temp_dir("held");
        put(&d, &[("a.jpg", "a"), ("a.jpg.xmp", "stars"), ("a.jpg.nuedit", "edit")]);
        let before = state(&d);
        // Shared for reading only: another program has the edit file open.
        let held = fs::OpenOptions::new().read(true).share_mode(1).open(d.join("a.jpg.nuedit")).unwrap();
        let err = fileops::rename_file(&d.join("a.jpg"), "b.jpg").unwrap_err();
        assert!(err.starts_with("its file a.jpg.nuedit"), "{err}");
        drop(held);
        assert_eq!(state(&d), before);
        fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn the_notes_of_a_replaced_picture_are_set_aside() {
        let (d, other) = (temp_dir("replaced"), temp_dir("replaced_other"));
        put(&d, &[("a.jpg", "new"), ("a.jpg.xmp", "new stars")]);
        put(&other, &[("a.jpg", "old"), ("a.jpg.xmp", "old stars"), ("a.jpg.nuedit", "old edit")]);
        // As the shell's "Replace" does.
        fs::rename(d.join("a.jpg"), other.join("a.jpg")).unwrap();
        assert_eq!(set_aside(&d.join("a.jpg"), &other.join("a.jpg"), &|_| true), 2);
        assert!(carry(&[(d.join("a.jpg"), other.join("a.jpg"))], false).is_empty());
        assert_eq!(state(&other), want(&["a.jpg=new", "a.jpg.xmp=new stars", "a.jpg.xmp.replaced=old stars", "a.jpg.nuedit.replaced=old edit"]));
        fs::remove_dir_all(&d).ok();
        fs::remove_dir_all(&other).ok();
    }

    #[test]
    fn files_follow_what_the_shell_has_moved() {
        let (d, other) = (temp_dir("shell"), temp_dir("shell_other"));
        put(&d, &[("a.jpg", "a"), ("a.jpg.xmp", "stars"), ("b.jpg", "b"), ("b.jpg.nuedit", "edit")]);
        put(&other, &[("b.jpg.nuedit", "someone else's")]);
        fs::rename(d.join("a.jpg"), other.join("a.jpg")).unwrap();
        fs::rename(d.join("b.jpg"), other.join("b.jpg")).unwrap();
        let left = carry(&[(d.join("a.jpg"), other.join("a.jpg")), (d.join("b.jpg"), other.join("b.jpg"))], false);
        assert_eq!(left, [d.join("b.jpg.nuedit")]);
        assert_eq!(state(&other), want(&["a.jpg=a", "a.jpg.xmp=stars", "b.jpg=b", "b.jpg.nuedit=someone else's"]));
        assert_eq!(state(&d), want(&["b.jpg.nuedit=edit"]));
        fs::remove_dir_all(&d).ok();
        fs::remove_dir_all(&other).ok();
    }
}
