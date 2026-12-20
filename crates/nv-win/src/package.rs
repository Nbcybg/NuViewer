//! Running from an MSIX package (the Microsoft Store version) and what changes then.
//!
//! Inside a package the install folder is read-only, HKEY_CURRENT_USER writes are private to the package (so file types,
//! the Run key and the Explorer menu written by the programs would do nothing, although they report success), and
//! `%APPDATA%` / `%LOCALAPPDATA%` writes land in the package's private folder: this program reads them back, but another
//! program handed such a path (Explorer, a browser, an editor) would look in the real folder and see nothing.
//! The decisions are pure functions of a flag, so they can be tested without a package; `is_packaged` asks Windows once.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// `GetCurrentPackageFullName`'s code when the process has no package identity (APPMODEL_ERROR_NO_PACKAGE); the test
/// pins it, the check below only trusts success and "length asked".
#[cfg(test)]
const NO_PACKAGE: u32 = 15700;
/// ERROR_INSUFFICIENT_BUFFER: the code when the length is asked with no buffer, which is what a packaged process gets.
const INSUFFICIENT_BUFFER: u32 = 122;

static PACKAGED: OnceLock<bool> = OnceLock::new();

/// True when this process runs from an installed MSIX/AppX package (the Microsoft Store version). Asked of Windows
/// once and remembered. No environment variable can change it: tests use the pure functions below.
pub fn is_packaged() -> bool {
    *PACKAGED.get_or_init(|| {
        use windows::Win32::Storage::Packaging::Appx::GetCurrentPackageFullName;
        let mut len = 0u32;
        // A null buffer only asks for the length: with a package that is ERROR_INSUFFICIENT_BUFFER, without one
        // APPMODEL_ERROR_NO_PACKAGE.
        let rc = unsafe { GetCurrentPackageFullName(&mut len, None) };
        packaged_from_code(rc.0)
    })
}

/// The decision of `is_packaged`, as a pure function of the call's result code.
fn packaged_from_code(code: u32) -> bool {
    code == 0 || code == INSUFFICIENT_BUFFER
}

/// What the "File types" places can do here.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FileTypes {
    /// Ordinary or portable copy: NuViewer's own registration under HKCU decides.
    OwnRegistry,
    /// In a package: the manifest declares the types and Windows Settings decides; HKCU writes do nothing.
    StoreManaged,
}

/// Which file-type controls to show (pure: `packaged` is `is_packaged()`).
pub fn file_types(packaged: bool) -> FileTypes {
    if packaged {
        FileTypes::StoreManaged
    } else {
        FileTypes::OwnRegistry
    }
}

/// May the programs write their own entries to HKCU (file types, Run key, Explorer menu)? Not in a package: Windows
/// shows the package a private copy of HKEY_CURRENT_USER, so the entry would never be seen. Pure.
pub fn may_write_user_registry(packaged: bool) -> bool {
    !packaged
}

/// The path another program (Explorer, a browser, an editor) must be given for a file this program wrote under
/// `%APPDATA%` / `%LOCALAPPDATA%`. In a package Windows keeps those writes in the package's LocalCache folder
/// (`Roaming` for `%APPDATA%`, `Local` for `%LOCALAPPDATA%`), which is where other programs can see them.
/// Only a file that is really in the LocalCache is mapped: a user who had the setup version has real files in
/// `%APPDATA%\NuViewer`, which Windows also shows to the package, and those must keep their real path.
pub fn external_path(path: &Path) -> PathBuf {
    if !is_packaged() {
        return path.to_path_buf();
    }
    let Some(cache) = local_cache_folder() else { return path.to_path_buf() };
    external_path_in(
        std::env::var_os("APPDATA").map(PathBuf::from).as_deref(),
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from).as_deref(),
        &cache,
        path,
        |mapped| mapped.exists(),
    )
}

/// The package's real folder for what it writes under `%APPDATA%` / `%LOCALAPPDATA%` (only inside a package):
/// `%LOCALAPPDATA%\Packages\<package family name>\LocalCache`. Asked with plain Win32 calls instead of WinRT
/// (`ApplicationData`), so it is cheap and safe on every thread, the panic path included.
fn local_cache_folder() -> Option<PathBuf> {
    use windows::Win32::Storage::Packaging::Appx::GetCurrentPackageFamilyName;
    let mut len = 0u32;
    // A null buffer only asks for the length (null-terminator included): ERROR_INSUFFICIENT_BUFFER with a package.
    let rc = unsafe { GetCurrentPackageFamilyName(&mut len, None) };
    if rc.0 != INSUFFICIENT_BUFFER || len == 0 {
        return None;
    }
    let mut name = vec![0u16; len as usize];
    let rc = unsafe { GetCurrentPackageFamilyName(&mut len, Some(windows::core::PWSTR(name.as_mut_ptr()))) };
    if rc.0 != 0 {
        return None;
    }
    let end = name.iter().position(|&c| c == 0).unwrap_or(name.len());
    let family = String::from_utf16_lossy(&name[..end]);
    Some(std::env::var_os("LOCALAPPDATA").map(PathBuf::from)?.join("Packages").join(family).join("LocalCache"))
}

/// The pure part of `external_path`: map a path under `roaming` / `local` into `cache\Roaming` / `cache\Local`,
/// but only when the mapped path exists (`exists` says so, a parameter so the decision can be tested): a file
/// that is not in the cache is the user's own, in the original folder, and that is the path to hand over.
fn external_path_in(roaming: Option<&Path>, local: Option<&Path>, cache: &Path, path: &Path, exists: impl Fn(&Path) -> bool) -> PathBuf {
    let mapped = if let Some(rest) = roaming.and_then(|r| path.strip_prefix(r).ok()) {
        Some(cache.join("Roaming").join(rest))
    } else if let Some(rest) = local.and_then(|l| path.strip_prefix(l).ok()) {
        Some(cache.join("Local").join(rest))
    } else {
        None
    };
    match mapped {
        Some(mapped) if exists(&mapped) => mapped,
        _ => path.to_path_buf(),
    }
}

/// Was this program started by its package's startup task? Windows gives such a start no command line, so the
/// program must behave as if it was started with `--silent`. False outside a package.
pub fn started_by_startup_task() -> bool {
    if !is_packaged() {
        return false;
    }
    use windows::ApplicationModel::{Activation::ActivationKind, AppInstance};
    AppInstance::GetActivatedEventArgs().ok().and_then(|a| a.Kind().ok()).map(|k| k == ActivationKind::StartupTask).unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_package_identity_counts_as_packaged() {
        assert!(packaged_from_code(0), "success");
        assert!(packaged_from_code(INSUFFICIENT_BUFFER), "the length was asked with no buffer");
        assert!(!packaged_from_code(NO_PACKAGE), "APPMODEL_ERROR_NO_PACKAGE");
        assert!(!packaged_from_code(5), "access denied is not a package");
    }

    #[test]
    fn a_package_owns_the_file_types_and_the_registry() {
        assert_eq!(file_types(false), FileTypes::OwnRegistry);
        assert_eq!(file_types(true), FileTypes::StoreManaged);
        assert!(may_write_user_registry(false));
        assert!(!may_write_user_registry(true));
    }

    #[test]
    fn external_paths_are_resolved_into_the_packages_local_cache() {
        let cache = Path::new("C:\\Users\\u\\AppData\\Local\\Packages\\Nu.PFN\\LocalCache");
        let roaming = Path::new("C:\\Users\\u\\AppData\\Roaming");
        let local = Path::new("C:\\Users\\u\\AppData\\Local");
        let there = |_: &Path| true;
        assert_eq!(
            external_path_in(Some(roaming), Some(local), cache, &roaming.join("NuViewer\\lang"), there),
            cache.join("Roaming\\NuViewer\\lang")
        );
        assert_eq!(
            external_path_in(Some(roaming), Some(local), cache, &local.join("NuViewer\\pages"), there),
            cache.join("Local\\NuViewer\\pages")
        );
        // A file the package did not write (the setup version's) is not in the cache: keep the real path.
        let nowhere = |_: &Path| false;
        assert_eq!(
            external_path_in(Some(roaming), Some(local), cache, &roaming.join("NuViewer\\lang"), nowhere),
            roaming.join("NuViewer\\lang")
        );
        // Anything else (the user's pictures, the programs themselves) is left exactly as it is.
        let pics = Path::new("C:\\Users\\u\\Pictures\\a.jpg");
        assert_eq!(external_path_in(Some(roaming), Some(local), cache, pics, there), pics);
        // A prefix that only looks alike is not a match.
        let near = Path::new("C:\\Users\\u\\AppData\\RoamingX\\x");
        assert_eq!(external_path_in(Some(roaming), Some(local), cache, near, there), near);
    }
}
