//! Web pages (`.html` `.htm` `.xhtml` `.mhtml` `.mht`) shown as a picture of the page as a browser draws it.
//!
//! There is no HTML engine in the program (and there should not be: it would be bigger than everything else together). Windows
//! always ships one, Microsoft Edge, and Chrome is often installed too, so the page is handed to a **headless browser** that
//! writes a screenshot, which is kept in the `pages` folder of `cachedir` (a page is drawn once, then it is a PNG).
//!
//! The browser runs with its name resolution switched off: a downloaded page is drawn from what is on the disk, it cannot
//! phone home or pull trackers just because it was previewed in a gallery. Scripts run (many pages draw themselves with
//! them) for at most a few virtual seconds. Without any browser the picture is a card with the page's title and text.

use crate::docthumb::{accent_for, fmt_bytes, render_card, text_lines, Card};
use crate::Image;
use std::path::{Path, PathBuf};

pub const EXTS: &[&str] = &["html", "htm", "xhtml", "mhtml", "mht"];

pub fn is_ext(ext: &str) -> bool {
    EXTS.contains(&ext.to_ascii_lowercase().as_str())
}

/// The page as a picture. Never fails for a readable file: no browser (or a page that hangs it) gives a text card.
#[allow(unused_assignments)]
pub(crate) fn decode(path: &Path, first_only: bool) -> Result<Image, String> {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let size = std::fs::metadata(path).map_err(|e| format!("stat: {e}"))?.len();
    let mut why = String::new();
    #[cfg(windows)]
    match shot(path) {
        Ok(png) => match crate::decode_image_bytes(&png, "png") {
            Ok(mut img) => {
                img.colour_note = Some("the page as Microsoft Edge / Chrome draws it (offline, first screen)".into());
                img.profile_assumable = true;
                return Ok(img);
            }
            Err(e) => why = e,
        },
        Err(e) => why = e,
    }
    let head = std::fs::read(path).map(|mut b| {
        b.truncate(512 * 1024);
        b
    });
    let text = head.map(|b| plain_text(&String::from_utf8_lossy(&b))).unwrap_or_default();
    let (title, body) = text;
    let lines = text_lines(&body, 14);
    let scale = if first_only { 1 } else { 2 };
    let mut img = render_card(&Card { badge: "HTML".into(), accent: accent_for("html"), title: if title.is_empty() { name } else { title }, subtitle: fmt_bytes(size), lines }, scale);
    img.colour_note = Some(if why.is_empty() { "a card made from the page's text".to_string() } else { format!("a card made from the page's text (the page could not be drawn: {why})") });
    Ok(img)
}

/// Title and visible text of an HTML source, roughly: scripts, styles and tags dropped, entities for the common characters
/// resolved, one line per block element.
pub(crate) fn plain_text(html: &str) -> (String, String) {
    let lower = html.to_ascii_lowercase();
    let title = lower
        .find("<title")
        .and_then(|s| lower[s..].find('>').map(|g| s + g + 1))
        .and_then(|from| lower[from..].find("</title").map(|e| html[from..from + e].trim().to_string()))
        .map(|t| unescape(&t))
        .unwrap_or_default();
    let mut out = String::new();
    let mut i = 0;
    let bytes = html.as_bytes();
    while i < bytes.len() {
        if bytes[i] == b'<' {
            // Skip whole <script> / <style> / <head> blocks.
            let mut skipped = false;
            for tag in ["script", "style", "head", "!--"] {
                if lower[i + 1..].starts_with(tag) {
                    let end_mark = if tag == "!--" { "-->".to_string() } else { format!("</{tag}") };
                    match lower[i..].find(&end_mark) {
                        Some(e) => {
                            let after = i + e;
                            i = lower[after..].find('>').map(|g| after + g + 1).unwrap_or(bytes.len());
                        }
                        None => i = bytes.len(),
                    }
                    skipped = true;
                    break;
                }
            }
            if skipped {
                continue;
            }
            let close = lower[i..].find('>').map(|g| i + g + 1).unwrap_or(bytes.len());
            let tag = lower[i + 1..close.saturating_sub(1).max(i + 1)].trim_start_matches('/').split(|c: char| c.is_whitespace() || c == '/').next().unwrap_or("");
            if matches!(tag, "p" | "br" | "div" | "li" | "tr" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "ul" | "ol" | "table" | "section" | "article" | "header" | "footer" | "pre" | "blockquote") {
                out.push('\n');
            }
            i = close;
        } else {
            let next = html[i..].find('<').map(|n| i + n).unwrap_or(html.len());
            let chunk = &html[i..next];
            out.push_str(&chunk.split_whitespace().collect::<Vec<_>>().join(" "));
            if chunk.ends_with(char::is_whitespace) {
                out.push(' ');
            }
            i = next;
        }
    }
    (title, unescape(&out))
}

fn unescape(s: &str) -> String {
    s.replace("&nbsp;", " ").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").replace("&amp;", "&")
}

// ---------------------------------------------------------------------------------------------------- the browser

#[cfg(windows)]
fn browser() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("NUVIEWER_BROWSER").map(PathBuf::from) {
        if p.is_file() {
            return Some(p);
        }
    }
    // The real local folder, also in portable mode (where LOCALAPPDATA points into the portable Data folder).
    let env = |k: &str| if k == "LOCALAPPDATA" { std::env::var_os("NUVIEWER_REAL_LOCALAPPDATA").or_else(|| std::env::var_os(k)).map(PathBuf::from) } else { std::env::var_os(k).map(PathBuf::from) };
    let mut c: Vec<PathBuf> = Vec::new();
    for root in [env("ProgramFiles(x86)"), env("ProgramFiles")].into_iter().flatten() {
        c.push(root.join("Microsoft").join("Edge").join("Application").join("msedge.exe"));
    }
    for root in [env("ProgramFiles"), env("ProgramFiles(x86)"), env("LOCALAPPDATA")].into_iter().flatten() {
        c.push(root.join("Google").join("Chrome").join("Application").join("chrome.exe"));
    }
    c.into_iter().find(|p| p.is_file())
}

/// `file:///C:/a%20b/c.html` for a Windows path.
#[cfg(windows)]
fn file_url(path: &Path) -> String {
    let full = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let s = full.to_string_lossy();
    let s = s.strip_prefix(r"\\?\").unwrap_or(&s).replace('\\', "/");
    let mut out = String::from("file:///");
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' | b':' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

#[cfg(windows)]
fn cache_path(src: &Path) -> PathBuf {
    let meta = std::fs::metadata(src).ok();
    let (size, mtime) = meta.map(|m| (m.len(), m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0))).unwrap_or((0, 0));
    let mut h: u64 = 0xCBF2_9CE4_8422_2325;
    for b in src.to_string_lossy().to_lowercase().bytes().chain(size.to_le_bytes()).chain(mtime.to_le_bytes()).chain(*b"v1") {
        h = (h ^ b as u64).wrapping_mul(0x0100_0000_01B3);
    }
    crate::cachedir::dir("pages").join(format!("{h:016x}.png"))
}

/// PNG bytes of the page: from the cache, else from the headless browser (one at a time: a gallery of pages would
/// otherwise start a dozen browsers at once).
#[cfg(windows)]
fn shot(path: &Path) -> Result<Vec<u8>, String> {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());

    let out = cache_path(path);
    if let Ok(b) = std::fs::read(&out) {
        if b.len() > 64 {
            return Ok(b);
        }
    }
    let exe = browser().ok_or("no Edge or Chrome found")?;
    let _lock = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    // Another thread may have made it while this one waited.
    if let Ok(b) = std::fs::read(&out) {
        if b.len() > 64 {
            return Ok(b);
        }
    }
    let dir = out.parent().ok_or("no cache folder")?.to_path_buf();
    std::fs::create_dir_all(&dir).map_err(|e| format!("cache folder: {e}"))?;
    // The browser is not part of the package and cannot see this program's private AppData folder: it is
    // given the folder's external path (which exists now, after create_dir_all) and the picture is read
    // back from that same path. Outside a package this is the folder itself, unchanged.
    let visible = outside_folder(&dir);
    let profile = visible.join(format!("profile-{}", std::process::id()));
    let tmp = visible.join(format!("tmp-{}.png", std::process::id()));
    let _ = std::fs::remove_file(&tmp);
    let mut c = Command::new(&exe);
    c.arg("--headless=new")
        .args(["--disable-gpu", "--no-first-run", "--no-default-browser-check", "--hide-scrollbars", "--disable-extensions", "--disable-sync", "--mute-audio"])
        .arg(format!("--user-data-dir={}", profile.display()))
        .arg("--window-size=1280,960")
        .arg("--virtual-time-budget=3000")
        // No name resolution: the page can only use what is on this disk.
        .arg("--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE localhost")
        .arg(format!("--screenshot={}", tmp.display()))
        .arg(file_url(path))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    let mut child = c.spawn().map_err(|e| format!("could not start the browser: {e}"))?;
    let start = std::time::Instant::now();
    let result = loop {
        match child.try_wait() {
            Ok(Some(_)) => break Ok(()),
            Ok(None) if start.elapsed() > std::time::Duration::from_secs(25) => {
                let _ = child.kill();
                let _ = child.wait();
                break Err("the browser took longer than 25 seconds".to_string());
            }
            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(40)),
            Err(e) => break Err(e.to_string()),
        }
    };
    let png = std::fs::read(&tmp);
    let _ = std::fs::remove_file(&tmp);
    let _ = std::fs::remove_dir_all(&profile);
    result?;
    let png = png.map_err(|_| "the browser wrote no picture".to_string())?;
    if png.len() < 64 {
        return Err("the browser wrote an empty picture".into());
    }
    let _ = std::fs::write(&out, &png);
    prune(&dir);
    Ok(png)
}

/// The folder another program can see. In an MSIX package this program's writes under `%LOCALAPPDATA%` stay
/// in the package's LocalCache folder, which is what Windows shows to other programs; outside a package, or
/// for a folder elsewhere (a chosen cache drive), the path is returned unchanged.
///
/// nv-codecs must not depend on nv-win (the window layer), so these few lines live here as well as in
/// nv-win::package. A registered function pointer was the other option, but no crate is shared by the two
/// (checked their dependency lists) and every program would have to register it at startup.
#[cfg(windows)]
fn outside_folder(path: &Path) -> PathBuf {
    let (Some(local), Some(cache)) = (std::env::var_os("LOCALAPPDATA").map(PathBuf::from), package_local_cache()) else { return path.to_path_buf() };
    mapped_to_cache(&cache, &local, path, |mapped| mapped.exists())
}

/// `%LOCALAPPDATA%\Packages\<package family name>\LocalCache` in a packaged process, None otherwise.
/// GetCurrentPackageFamilyName is a plain Win32 call: cheap, and safe on every thread.
#[cfg(windows)]
fn package_local_cache() -> Option<PathBuf> {
    use windows::Win32::Storage::Packaging::Appx::GetCurrentPackageFamilyName;
    let mut len = 0u32;
    // A null buffer only asks for the length: ERROR_INSUFFICIENT_BUFFER with a package.
    let rc = unsafe { GetCurrentPackageFamilyName(&mut len, None) };
    if rc.0 != 122 || len == 0 {
        return None;
    }
    let mut name = vec![0u16; len as usize];
    if unsafe { GetCurrentPackageFamilyName(&mut len, Some(windows::core::PWSTR(name.as_mut_ptr()))) }.0 != 0 {
        return None;
    }
    let end = name.iter().position(|&c| c == 0).unwrap_or(name.len());
    let family = String::from_utf16_lossy(&name[..end]);
    Some(std::env::var_os("LOCALAPPDATA").map(PathBuf::from)?.join("Packages").join(family).join("LocalCache"))
}

/// The pure part of `outside_folder`: a path under `local` goes into `cache\Local`, but only when that
/// mapped path exists (`exists` says so, a parameter so the decision can be tested): a folder that is
/// not in the cache is the user's own, in the original place, and that is the path to use.
fn mapped_to_cache(cache: &Path, local: &Path, path: &Path, exists: impl Fn(&Path) -> bool) -> PathBuf {
    if local.as_os_str().is_empty() {
        return path.to_path_buf();
    }
    let Some(rest) = path.strip_prefix(local).ok() else { return path.to_path_buf() };
    let mapped = cache.join("Local").join(rest);
    if exists(&mapped) {
        mapped
    } else {
        path.to_path_buf()
    }
}

/// Keep the page pictures to a few hundred: the oldest go first.
#[cfg(windows)]
fn prune(dir: &Path) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = rd.flatten().filter(|e| e.path().extension().is_some_and(|x| x == "png") && e.file_name().to_string_lossy().len() == 20).filter_map(|e| e.metadata().ok().and_then(|m| m.modified().ok()).map(|t| (t, e.path()))).collect();
    if files.len() <= 500 {
        return;
    }
    files.sort();
    for (_, p) in files.iter().take(files.len() - 400) {
        let _ = std::fs::remove_file(p);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_of_a_page() {
        let (title, text) = plain_text("<!doctype html><html><head><title>My &amp; page</title><style>p{color:red}</style></head><body><h1>Head</h1><p>one  two<br>three &lt;3</p><script>var x = '<p>no</p>';</script><!-- hidden --><div>last</div></body></html>");
        assert_eq!(title, "My & page");
        let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
        assert_eq!(lines, ["Head", "one two", "three <3", "last"]);
    }

    #[test]
    fn extensions() {
        assert!(is_ext("HTML") && is_ext("htm") && is_ext("mhtml") && !is_ext("xml"));
    }

    #[cfg(windows)]
    #[test]
    fn file_urls_are_escaped() {
        let p = std::env::temp_dir().join("a b").join("ü.html");
        let u = file_url(&p);
        assert!(u.starts_with("file:///") && u.contains("a%20b") && u.ends_with("%C3%BC.html"), "{u}");
    }

    #[test]
    fn a_folder_is_mapped_into_the_packages_local_cache_only_when_it_is_there() {
        let cache = Path::new("C:\\Users\\u\\AppData\\Local\\Packages\\Nu.PFN\\LocalCache");
        let local = Path::new("C:\\Users\\u\\AppData\\Local");
        let pages = local.join("NuViewer\\pages");
        let there = |_: &Path| true;
        let nowhere = |_: &Path| false;
        assert_eq!(mapped_to_cache(cache, local, &pages, there), cache.join("Local\\NuViewer\\pages"));
        // A folder the package did not write (the setup version's) is not in the cache: keep the real path.
        assert_eq!(mapped_to_cache(cache, local, &pages, nowhere), pages);
        // Anything else (the user's pictures, a chosen cache drive) is left exactly as it is.
        let pics = Path::new("D:\\Pictures\\a.jpg");
        assert_eq!(mapped_to_cache(cache, local, pics, there), pics);
        // A prefix that only looks alike is not a match, and an empty base matches nothing.
        let near = Path::new("C:\\Users\\u\\AppData\\LocalX\\x");
        assert_eq!(mapped_to_cache(cache, local, near, there), near);
        assert_eq!(mapped_to_cache(cache, Path::new(""), &pages, there), pages);
    }
}
