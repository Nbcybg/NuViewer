//! Where the caches live: thumbnails, unpacked archives, drawn web pages, converted 3D models, rendered MIDI and video
//! proxies. All of it can be made again. By default `%LOCALAPPDATA%\NuViewer`; the setting `cache_dir` moves it to
//! another folder or drive.
//!
//! A chosen folder gets a sub-folder of our own (`NuViewer-cache`): the caches are trimmed by deleting what is in them,
//! so they must never be the user's folder itself. Copies of originals kept for undo are not a cache and don't move.

use std::path::{Path, PathBuf};
use std::sync::RwLock;

/// The folder made inside the one the user chose.
pub const SUBFOLDER: &str = "NuViewer-cache";

static CHOSEN: RwLock<Option<PathBuf>> = RwLock::new(None);

fn chosen_root(setting: &str) -> Option<PathBuf> {
    let text = setting.trim().trim_matches('"').trim();
    let folder = Path::new(text);
    if text.is_empty() || !folder.is_absolute() {
        return None;
    }
    let ours = folder.file_name().is_some_and(|n| n.eq_ignore_ascii_case(SUBFOLDER));
    Some(if ours { folder.to_path_buf() } else { folder.join(SUBFOLDER) })
}

/// Where the caches would be with this setting (nothing is made or changed).
pub fn root_for(setting: &str) -> PathBuf {
    chosen_root(setting).unwrap_or_else(default_root)
}

/// Take the setting (empty = the usual place). Every program does this when it loads the settings.
pub fn configure(setting: &str) {
    *CHOSEN.write().unwrap_or_else(|e| e.into_inner()) = chosen_root(setting);
}

/// The place used when nothing is chosen.
pub fn default_root() -> PathBuf {
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("NuViewer")
}

/// The folder the user chose, if any.
pub fn chosen() -> Option<PathBuf> {
    CHOSEN.read().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Where the caches are now.
pub fn root() -> PathBuf {
    chosen().unwrap_or_else(default_root)
}

/// One kind of cache.
pub fn dir(name: &str) -> PathBuf {
    root().join(name)
}

/// Check a setting before it is saved: the folder is made and written to. Returns where the caches will be.
pub fn prepare(setting: &str) -> Result<PathBuf, String> {
    let text = setting.trim().trim_matches('"').trim();
    if text.is_empty() {
        return Ok(default_root());
    }
    let root = chosen_root(text).ok_or("the cache folder must be a full path, such as D:\\Cache")?;
    std::fs::create_dir_all(&root).map_err(|e| format!("can't make {}: {e}", root.display()))?;
    let probe = root.join(format!(".write-test-{}", std::process::id()));
    std::fs::write(&probe, b"x").map_err(|e| format!("can't write in {}: {e}", root.display()))?;
    let _ = std::fs::remove_file(probe);
    Ok(root)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chosen_folder_gets_our_own_sub_folder() {
        assert_eq!(chosen_root(""), None);
        assert_eq!(chosen_root("relative\\place"), None);
        let base = std::env::temp_dir().join("nv_cache_pick");
        assert_eq!(chosen_root(&format!("\"{}\"", base.display())), Some(base.join(SUBFOLDER)));
        assert_eq!(chosen_root(&base.join(SUBFOLDER).display().to_string()), Some(base.join(SUBFOLDER)), "not nested twice");
    }

    #[test]
    fn a_setting_is_tried_before_it_is_saved() {
        let base = std::env::temp_dir().join(format!("nv_cache_prepare_{}", std::process::id()));
        let root = prepare(&base.display().to_string()).unwrap();
        assert!(root.is_dir() && root.ends_with(SUBFOLDER));
        assert!(prepare("not a full path").is_err());
        assert_eq!(prepare("  ").unwrap(), default_root());
        let _ = std::fs::remove_dir_all(base);
    }
}
