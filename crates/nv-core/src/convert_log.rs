//! One plain-text log file per convert run (convert-plan §7): a `# ` header (start time, app version, spec,
//! ffmpeg), one tab-separated line per file flushed as it is written, power events, and a summary line.
//! UTF-8 with `\n` endings. Logging is best-effort: `file_line`/`file_error`/`power_line`/`finish` return
//! `()` (frozen interface), so a write error is dropped rather than failing the conversion itself.

use crate::batch::{civil_from_unix, days_from_civil, format_local, unix_of};
use crate::convert::{AlphaResult, Outcome};
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

fn alpha_label(a: AlphaResult) -> &'static str {
    match a {
        AlphaResult::Kept => "kept",
        AlphaResult::ForcedPng => "forced-png",
        AlphaResult::Flattened => "flattened",
    }
}

// ---- local time: no datetime crate. Reuse batch.rs (`civil_from_unix`/`format_local`/`unix_of`); the UTC
// offset comes from kernel32 `GetLocalTime` minus the UTC instant (the OS applies DST for us).

#[repr(C)]
struct SystemTimeParts {
    year: u16,
    month: u16,
    day_of_week: u16,
    day: u16,
    hour: u16,
    minute: u16,
    second: u16,
    milliseconds: u16,
}

extern "system" {
    fn GetLocalTime(t: *mut SystemTimeParts);
}

/// Minutes to add to UTC to get the local time right now.
fn local_offset_minutes(unix_now: i64) -> i32 {
    let mut t = SystemTimeParts { year: 0, month: 0, day_of_week: 0, day: 0, hour: 0, minute: 0, second: 0, milliseconds: 0 };
    unsafe {
        GetLocalTime(&mut t);
    }
    if t.year == 0 || t.month == 0 || t.day == 0 {
        return 0; // cannot happen on Windows; UTC is the safe fallback
    }
    let local_as_unix = days_from_civil(t.year as i64, t.month as i64, t.day as i64) * 86_400 + t.hour as i64 * 3600 + t.minute as i64 * 60 + t.second as i64;
    let diff = local_as_unix - unix_now;
    // The two samples are a moment apart, so round to the nearest minute.
    (if diff >= 0 { diff + 30 } else { diff - 30 }) as i32 / 60
}

/// (`"YYYY-MM-DD HH:MM:SS"`, `"YYYYMMDD-HHMMSS"`) of the current local time.
fn local_now() -> (String, String) {
    let unix = unix_of(SystemTime::now());
    let off = local_offset_minutes(unix);
    let (y, mo, d, h, mi, s) = civil_from_unix(unix, off);
    (format_local(unix, off), format!("{y:04}{mo:02}{d:02}-{h:02}{mi:02}{s:02}"))
}

/// Tabs/newlines become spaces (jobs.rs's `clean`): one event stays one line, paths and notes included.
fn clean(s: &str) -> String {
    s.replace(['\t', '\r', '\n'], " ")
}

fn fmt_bytes(n: u64) -> String {
    if n < 1_000 {
        format!("{n}B")
    } else if n < 1_000_000 {
        format!("{:.1}KB", n as f64 / 1_000.0)
    } else if n < 1_000_000_000 {
        format!("{:.1}MB", n as f64 / 1_000_000.0)
    } else {
        format!("{:.1}GB", n as f64 / 1_000_000_000.0)
    }
}

fn fmt_secs(d: Duration) -> String {
    format!("{:.1}s", d.as_secs_f64())
}

/// Where convert logs go: `%LOCALAPPDATA%\NuViewer\logs`, or `$NUVIEWER_LOGS_DIR` (the `jobs::dir` pattern).
pub fn logs_dir() -> PathBuf {
    std::env::var_os("NUVIEWER_LOGS_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("NuViewer").join("logs"))
}

/// "ffmpeg path + first line of `ffmpeg -version`", for the log header's `# ffmpeg:` line:
/// `None` when ffmpeg is not installed, the bare path when its version cannot be read.
/// Best-effort like the log itself (spawn failure is `None`, never an error).
pub fn ffmpeg_description() -> Option<String> {
    use std::os::windows::process::CommandExt;
    let ff = crate::ffmpeg::find()?;
    let version = std::process::Command::new(&ff)
        .arg("-version")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW, as in ffmpeg::quiet()
        .output()
        .ok()
        .and_then(|o| String::from_utf8_lossy(&o.stdout).lines().next().map(|s| s.trim().to_string()))
        .filter(|s| !s.is_empty());
    Some(match version {
        Some(v) => format!("{} {v}", ff.display()),
        None => ff.display().to_string(),
    })
}

/// One run's log file. Lines are written through a `BufWriter` and flushed after every per-file line and
/// power event, so the log on disk is complete up to the file being converted even if the program dies.
pub struct ConvertLog {
    path: PathBuf,
    w: BufWriter<File>,
}

impl ConvertLog {
    /// Create `convert-YYYYMMDD-HHMMSS.log` in `logs_dir()` (` (2)`, ` (3)`… via `fileops::unique_path` on a
    /// collision within the same second) and write the `# ` header. `ffmpeg_desc` is the caller's one-line
    /// description (ffmpeg path + first line of `ffmpeg -version`); `None` writes "not available".
    pub fn create(spec_summary: &str, ffmpeg_desc: Option<&str>) -> Result<ConvertLog, String> {
        let dir = logs_dir();
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let (started, stamp) = local_now();
        let want = format!("convert-{stamp}.log");
        let mut tries = 0;
        let (path, file) = loop {
            let cand = crate::fileops::unique_path(&dir, std::ffi::OsStr::new(&want));
            match std::fs::OpenOptions::new().write(true).create_new(true).open(&cand) {
                Ok(f) => break (cand, f),
                // Lost a race with another log in the same second: pick the next free name and retry.
                Err(_) if cand.exists() && tries < 10 => tries += 1,
                Err(e) => return Err(format!("{}: {e}", cand.display())),
            }
        };
        let mut log = ConvertLog { path, w: BufWriter::new(file) };
        let spec = clean(spec_summary.trim());
        let ffmpeg = ffmpeg_desc.map(clean).filter(|s| !s.trim().is_empty()).unwrap_or_else(|| "not available".into());
        for line in [
            "# NuViewer convert log".to_string(),
            format!("# started: {started}"),
            format!("# version: {}", env!("CARGO_PKG_VERSION")),
            format!("# spec: {}", if spec.is_empty() { "(none)".into() } else { spec }),
            format!("# ffmpeg: {ffmpeg}"),
        ] {
            writeln!(log.w, "{line}").map_err(|e| format!("{}: {e}", log.path.display()))?;
        }
        log.w.flush().map_err(|e| format!("{}: {e}", log.path.display()))?;
        Ok(log)
    }

    /// One finished file: `2026-.. \t#3/12 \tSRC -> DST \tfmt=avif enc=libsvtav1 \t4032x3024>1920x1440
    /// \t12.4MB>0.8MB \talpha=kept \t1.2s \tOK`, plus the outcome's note as a last field when it has one.
    /// `index` is written as given (the runner passes its display numbering). Flushed immediately.
    pub fn file_line(&mut self, index: usize, total: usize, src: &Path, outcome: &Outcome, elapsed: Duration) {
        let ts = local_now().0;
        let ext = outcome.dest.extension().map(|e| e.to_string_lossy().to_lowercase()).filter(|e| !e.is_empty()).unwrap_or_else(|| "?".into());
        let enc = clean(outcome.encoder.trim());
        let mut line = format!(
            "{ts}\t#{index}/{total}\t{} -> {}\tfmt={ext} enc={}\t{}x{}>{}x{}\t{}>{}\talpha={}\t{}\tOK",
            clean(&src.display().to_string()),
            clean(&outcome.dest.display().to_string()),
            if enc.is_empty() { "?".into() } else { enc },
            outcome.src_w,
            outcome.src_h,
            outcome.dst_w,
            outcome.dst_h,
            fmt_bytes(outcome.src_bytes),
            fmt_bytes(outcome.dst_bytes),
            alpha_label(outcome.alpha_result),
            fmt_secs(elapsed),
        );
        if !outcome.note.trim().is_empty() {
            line.push('\t');
            line.push_str(&clean(outcome.note.trim()));
        }
        let _ = writeln!(self.w, "{line}");
        let _ = self.w.flush();
    }

    /// One failed file: `2026-.. \t#4/12 \tSRC \tFAIL \t<reason>`. Flushed immediately.
    pub fn file_error(&mut self, index: usize, total: usize, src: &Path, err: &str) {
        let ts = local_now().0;
        let _ = writeln!(self.w, "{ts}\t#{index}/{total}\t{}\tFAIL\t{}", clean(&src.display().to_string()), clean(err.trim()));
        let _ = self.w.flush();
    }

    /// One skipped file (P5: its exact destination already existed, nothing was written):
    /// `2026-.. \t#5/12 \tSRC \tSKIP \tDST already exists`. Flushed immediately.
    pub fn file_skip(&mut self, index: usize, total: usize, src: &Path, dest: &Path) {
        let ts = local_now().0;
        let _ = writeln!(self.w, "{ts}\t#{index}/{total}\t{}\tSKIP\t{} already exists", clean(&src.display().to_string()), clean(&dest.display().to_string()));
        let _ = self.w.flush();
    }

    /// A power event (scheduled / cancelled / run now): `2026-.. \t<text>`. Flushed immediately.
    pub fn power_line(&mut self, text: &str) {
        let ts = local_now().0;
        let _ = writeln!(self.w, "{ts}\t{}", clean(text.trim()));
        let _ = self.w.flush();
    }

    /// The closing `# summary:` line with the counts and total time. The writer stays open (a power line may
    /// still follow) and is flushed.
    pub fn finish(&mut self, ok: usize, failed: usize, skipped: usize, total: Duration) {
        let _ = writeln!(self.w, "# summary: ok={ok} failed={failed} skipped={skipped} total={}", fmt_secs(total));
        let _ = self.w.flush();
    }

    /// The log file's path.
    pub fn path(&self) -> &Path {
        &self.path
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    // `NUVIEWER_LOGS_DIR` is process-global: tests that set it take turns through this lock (the
    // `pair::SHOW_LOCK` pattern). Each also gets its own unique temp dir, so runs never collide.
    static ENV_LOCK: Mutex<()> = Mutex::new(());
    static SEQ: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

    fn temp_logs(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!(
            "nv_convert_log_{tag}_{}_{}_{}",
            std::process::id(),
            SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos(),
            SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn set_logs_env(d: &Path) -> Option<std::ffi::OsString> {
        let prev = std::env::var_os("NUVIEWER_LOGS_DIR");
        std::env::set_var("NUVIEWER_LOGS_DIR", d);
        prev
    }

    fn restore_logs_env(prev: Option<std::ffi::OsString>) {
        match prev {
            Some(v) => std::env::set_var("NUVIEWER_LOGS_DIR", v),
            None => std::env::remove_var("NUVIEWER_LOGS_DIR"),
        }
    }

    fn outcome(dest: PathBuf) -> Outcome {
        Outcome {
            dest,
            alpha_result: AlphaResult::Kept,
            src_w: 4032,
            src_h: 3024,
            dst_w: 1920,
            dst_h: 1440,
            src_bytes: 12_400_000,
            dst_bytes: 800_000,
            note: String::new(),
            encoder: "libsvtav1".into(),
            skipped: false,
        }
    }

    #[test]
    fn header_lines_and_summary_are_written_and_flushed() {
        let _turn = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let prev = set_logs_env(&temp_logs("run"));
        let d = logs_dir();
        let mut log = ConvertLog::create("format=avif quality=80 size=longedge:1920 dest=beside", Some(r"C:\ffmpeg\bin\ffmpeg.exe ffmpeg version 9.1-full_build")).unwrap();
        let path = log.path().to_path_buf();
        // convert-YYYYMMDD-HHMMSS.log
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        assert!(name.starts_with("convert-") && name.ends_with(".log"), "{name}");
        let stem = &name["convert-".len()..name.len() - ".log".len()];
        assert_eq!(stem.len(), 15, "{name}");
        assert_eq!(stem.as_bytes()[8], b'-', "{name}");
        assert_eq!(path.parent(), Some(d.as_path()));

        let src = Path::new(r"C:\pics\a.png");
        log.file_line(3, 12, src, &outcome(d.join("a.avif")), Duration::from_millis(1200));
        log.file_error(4, 12, Path::new(r"C:\pics\b.png"), "no decoder\nfor\tthis file");
        log.file_skip(5, 12, Path::new(r"C:\pics\c.png"), &d.join("c.avif"));
        log.power_line("power: shutdown scheduled in 60 s");
        log.finish(1, 1, 1, Duration::from_millis(2500));

        // Flushed per line: the whole log is readable before the writer is dropped.
        let before_drop = std::fs::read_to_string(&path).unwrap();
        assert!(before_drop.contains("\tOK"), "flushed before drop:\n{before_drop}");
        drop(log);
        restore_logs_env(prev);

        let text = std::fs::read_to_string(&path).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 10, "{text}"); // 5 header + ok + fail + skip + power + summary
        assert!(lines[..5].iter().all(|l| l.starts_with("# ")), "{text}");
        assert!(text.contains(&format!("# version: {}", env!("CARGO_PKG_VERSION"))), "{text}");
        assert!(text.contains("# started: "), "{text}");
        assert!(text.contains("# spec: format=avif quality=80 size=longedge:1920 dest=beside"), "{text}");
        assert!(text.contains(r"# ffmpeg: C:\ffmpeg\bin\ffmpeg.exe ffmpeg version 9.1-full_build"), "{text}");

        let ok = lines.iter().find(|l| l.contains("#3/12")).unwrap();
        assert!(ok.contains(r"C:\pics\a.png -> "), "{ok}");
        assert!(ok.contains(&d.join("a.avif").display().to_string()), "{ok}");
        assert!(ok.contains("fmt=avif enc=libsvtav1"), "{ok}");
        assert!(ok.contains("4032x3024>1920x1440"), "{ok}");
        assert!(ok.contains("12.4MB>800.0KB"), "{ok}");
        assert!(ok.contains("alpha=kept"), "{ok}");
        assert!(ok.contains("1.2s"), "{ok}");
        assert!(ok.ends_with("\tOK"), "{ok}");

        let fail = lines.iter().find(|l| l.contains("#4/12")).unwrap();
        assert!(fail.contains("FAIL"), "{fail}");
        // The reason's newline/tab were flattened: one line, no embedded break.
        assert!(fail.contains("no decoder for this file"), "{fail}");

        let skip = lines.iter().find(|l| l.contains("#5/12")).unwrap();
        assert!(skip.contains("SKIP"), "{skip}");
        assert!(skip.contains(&format!("{} already exists", d.join("c.avif").display())), "{skip}");

        assert!(lines.iter().any(|l| l.contains("power: shutdown scheduled in 60 s")), "{text}");
        let summary = lines.iter().find(|l| l.starts_with("# summary:")).unwrap();
        assert!(summary.contains("ok=1 failed=1 skipped=1"), "{summary}");
        assert!(summary.contains("total=2.5s"), "{summary}");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn two_logs_get_different_names_and_missing_ffmpeg_is_said() {
        let _turn = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let prev = set_logs_env(&temp_logs("twice"));
        let d = logs_dir();
        let mut a = ConvertLog::create("spec a", None).unwrap();
        let pa = a.path().to_path_buf();
        let mut b = ConvertLog::create("spec b", None).unwrap();
        let pb = b.path().to_path_buf();
        a.finish(0, 0, 0, Duration::ZERO);
        b.finish(0, 0, 0, Duration::ZERO);
        drop(a);
        drop(b);
        restore_logs_env(prev);
        assert_ne!(pa, pb, "a collision within one second still gets a fresh name");
        assert!(pa.is_file() && pb.is_file());
        assert!(std::fs::read_to_string(&pb).unwrap().contains("# ffmpeg: not available"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn sizes_and_durations_format() {
        assert_eq!(fmt_bytes(0), "0B");
        assert_eq!(fmt_bytes(999), "999B");
        assert_eq!(fmt_bytes(1_000), "1.0KB");
        assert_eq!(fmt_bytes(1_500_000), "1.5MB");
        assert_eq!(fmt_bytes(2_500_000_000), "2.5GB");
        assert_eq!(fmt_secs(Duration::from_millis(1200)), "1.2s");
        assert_eq!(fmt_secs(Duration::ZERO), "0.0s");
    }
}
