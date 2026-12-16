//! How much room there is. NuViewer sets no size ceiling of its own on a user's file: a file is refused only when this PC
//! can't hold it, and the message says how much it needs and how much is free.
//!
//! The check comes **before** the memory is asked for: Rust ends the program at once when an ordinary allocation fails, so
//! there would be nobody left to show a message. A header that claims an absurd size (a damaged file, a "zip bomb") is
//! stopped by the same check.
//!
//! It is an estimate, not a guarantee: other threads and programs take memory too.

use std::cell::Cell;
use std::io::Read;
use std::path::Path;

/// Left alone for the rest of the program (and the graphics driver).
const MEMORY_RESERVE: u64 = 256 << 20;
/// Left alone on a disk that is being filled.
const DISK_RESERVE: u64 = 200 << 20;
/// Requests this small are not worth asking Windows about.
const SMALL: u64 = 16 << 20;
/// How far a growing buffer goes between two checks.
const STEP: u64 = 64 << 20;

thread_local! {
    static PRETEND_FREE: Cell<Option<u64>> = const { Cell::new(None) };
}

/// For tests: let this thread see `free` bytes of memory (None = ask Windows again).
#[doc(hidden)]
pub fn pretend_free_memory(free: Option<u64>) {
    PRETEND_FREE.with(|p| p.set(free));
}

/// Bytes that can still be asked for: what Windows can still promise (RAM plus page file), less a reserve.
pub fn free_memory() -> u64 {
    if let Some(v) = PRETEND_FREE.with(Cell::get) {
        return v;
    }
    #[cfg(windows)]
    {
        use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
        let mut m = MEMORYSTATUSEX { dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
        if unsafe { GlobalMemoryStatusEx(&mut m) }.is_ok() {
            return m.ullAvailPageFile.min(m.ullAvailVirtual).saturating_sub(MEMORY_RESERVE);
        }
    }
    u64::MAX
}

/// "1.5 GB", "320 MB".
pub fn amount(bytes: u64) -> String {
    if bytes >= 1 << 30 {
        format!("{:.1} GB", bytes as f64 / (1u64 << 30) as f64)
    } else {
        format!("{} MB", bytes.div_ceil(1 << 20))
    }
}

fn out_of_memory(needed: u64, free: u64) -> String {
    format!("not enough memory: this needs about {}, only {} is free", amount(needed), amount(free))
}

/// Fails when `bytes` more can't be had.
pub fn need_memory(bytes: u64) -> Result<(), String> {
    if bytes <= SMALL && PRETEND_FREE.with(Cell::get).is_none() {
        return Ok(());
    }
    let free = free_memory();
    if bytes > free {
        return Err(out_of_memory(bytes, free));
    }
    Ok(())
}

/// An empty buffer with room for `capacity` bytes, or the reason there is none.
pub fn buffer(capacity: u64) -> Result<Vec<u8>, String> {
    need_memory(capacity)?;
    let n = usize::try_from(capacity).map_err(|_| out_of_memory(capacity, free_memory()))?;
    let mut v = Vec::new();
    v.try_reserve_exact(n).map_err(|_| out_of_memory(capacity, free_memory()))?;
    Ok(v)
}

/// `len` zero bytes, or the reason there is no room for them.
pub fn zeroed(len: u64) -> Result<Vec<u8>, String> {
    let mut v = buffer(len)?;
    v.resize(len as usize, 0);
    Ok(v)
}

/// Append everything `reader` gives to `out`, watching the memory on the way (the end is not known in advance: compressed
/// data can unpack to any size). `what` starts the message of a read error.
pub fn read_into(reader: impl Read, out: &mut Vec<u8>, what: &str) -> Result<(), String> {
    let mut reader = reader;
    loop {
        if crate::progress::is_cancelled() {
            return Err(crate::progress::CANCELLED.into());
        }
        if out.capacity() - out.len() < 64 * 1024 {
            // The buffer is about to grow: the new one is made while the old one is still there.
            let more = (out.len() as u64).clamp(1 << 20, STEP);
            let size = out.len() as u64 + more;
            need_memory(size)?;
            out.try_reserve(more as usize).map_err(|_| out_of_memory(size, free_memory()))?;
        }
        let room = (out.capacity() - out.len()) as u64;
        let n = (&mut reader).take(room.min(2 << 20)).read_to_end(out).map_err(|e| format!("{what}: {e}"))?;
        if n == 0 {
            return Ok(());
        }
    }
}

/// Everything `reader` gives (see `read_into`).
pub fn read_all(reader: impl Read, what: &str) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    read_into(reader, &mut out, what)?;
    Ok(out)
}

/// The whole file at `path`, if there is memory for it.
pub fn read_whole(path: &Path) -> Result<Vec<u8>, String> {
    let mut f = std::fs::File::open(path).map_err(|e| format!("read: {e}"))?;
    let len = f.metadata().map_err(|e| format!("read: {e}"))?.len();
    let mut out = buffer(len.saturating_add(1))?;
    f.read_to_end(&mut out).map_err(|e| format!("read: {e}"))?;
    Ok(out)
}

/// Free bytes (for this user) on the disk that holds `dir`, which need not exist yet.
pub fn free_disk(dir: &Path) -> Option<u64> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
        let there = dir.ancestors().find(|p| p.is_dir())?;
        let wide: Vec<u16> = there.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
        let mut free = 0u64;
        unsafe { GetDiskFreeSpaceExW(windows::core::PCWSTR(wide.as_ptr()), Some(&mut free), None, None) }.ok()?;
        Some(free)
    }
    #[cfg(not(windows))]
    {
        let _ = dir;
        None
    }
}

/// Fails when `bytes` don't fit on the disk of `dir`. A disk whose free space can't be asked is tried.
pub fn need_disk(dir: &Path, bytes: u64) -> Result<(), String> {
    match free_disk(dir) {
        Some(free) if bytes.saturating_add(DISK_RESERVE) > free => Err(disk_full(dir, bytes, free)),
        _ => Ok(()),
    }
}

/// The text of "the disk is too full".
pub fn disk_full(dir: &Path, needed: u64, free: u64) -> String {
    let drive = dir.components().next().map(|c| c.as_os_str().to_string_lossy().into_owned()).unwrap_or_default();
    format!("not enough disk space on {drive}: this needs {} (and {} to spare), only {} is free", amount(needed), amount(DISK_RESERVE), amount(free))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_that_is_not_there_is_refused_with_both_numbers() {
        pretend_free_memory(Some(100 << 20));
        assert!(need_memory(50 << 20).is_ok());
        let e = need_memory(3 << 30).unwrap_err();
        assert_eq!(e, "not enough memory: this needs about 3.0 GB, only 100 MB is free");
        assert_eq!(crate::errors::classify(&e, "png"), 4002);
        assert!(buffer(u64::MAX).is_err());
        assert!(zeroed(200 << 20).is_err());
        pretend_free_memory(None);
        assert_eq!(zeroed(1000).unwrap(), vec![0u8; 1000]);
    }

    #[test]
    fn a_stream_that_outgrows_memory_stops() {
        pretend_free_memory(Some(8 << 20));
        let e = read_all(std::io::repeat(1).take(64 << 20), "x").unwrap_err();
        assert!(e.starts_with("not enough memory"), "{e}");
        pretend_free_memory(None);
        let all = read_all(std::io::repeat(7).take((5 << 20) + 3), "x").unwrap();
        assert_eq!(all.len(), (5 << 20) + 3);
        assert!(all.iter().all(|&b| b == 7));
    }

    #[cfg(windows)]
    #[test]
    fn a_full_disk_is_told_apart() {
        let dir = std::env::temp_dir().join("nv_not_there_yet").join("deeper");
        assert!(free_disk(&dir).is_some());
        assert!(need_disk(&dir, 0).is_ok() || free_disk(&dir).unwrap() < DISK_RESERVE);
        let e = need_disk(&dir, u64::MAX - DISK_RESERVE).unwrap_err();
        assert!(e.starts_with("not enough disk space on "), "{e}");
        assert_eq!(crate::errors::classify(&e, "zip"), 4004);
    }
}
