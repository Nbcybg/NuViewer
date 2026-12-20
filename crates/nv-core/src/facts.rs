//! What a file is besides its name, size and date: the size of a picture, the length, frames, frame rate and codec of a
//! video, sound or animation, and its keywords. Header reads only (no picture is decoded), so it is cheap enough to run
//! for every file of a folder; anything that cannot be found out stays `None` instead of a guess.

use std::collections::HashSet;
use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::Path;

/// What a file is besides its name, size and date. `None` / empty = not known (or it has none): never guessed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Facts {
    pub width: Option<u32>,
    pub height: Option<u32>,
    /// Length of a video, a sound or an animation.
    pub duration_ms: Option<u64>,
    pub fps: Option<f32>,
    pub frames: Option<u32>,
    /// Short name people know: "H.264", "HEVC", "AV1", "VP9", "MP3", for a picture None.
    pub codec: Option<String>,
    pub tags: Vec<String>,
}

/// At most this much of a file is read to count an animation's frames: an enormous or broken one gives up (None) after that.
const ANIM_LIMIT: u64 = 64 << 20;
/// At most this much of a picture is searched for its XMP packet (the same kind of limit xmp.rs uses when it reads a rating).
const XMP_LIMIT: u64 = 96 * 1024;

/// Is this a video or sound extension? `read` probes these with Media Foundation (the program's own lists decide).
pub fn is_media_ext(ext: &str) -> bool {
    nv_codecs::media::media_kind(ext).is_some()
}

/// "0:05", "1:02:03": minutes and seconds, or hours, minutes and seconds, to the nearest second. Under a second the
/// clock would read "0:00" for every short clip, so it shows "0.3 s" instead (one decimal, at least 0.1 s).
pub fn fmt_duration(ms: u64) -> String {
    if ms < 1000 {
        let tenths = ((ms + 50) / 100).max(1);
        return format!("{}.{} s", tenths / 10, tenths % 10);
    }
    let s = (ms + 500) / 1000;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

/// "25", "23.976", "29.97", "12.5": up to three decimals with the trailing zeros dropped; "" when the rate is not known.
pub fn fmt_fps(fps: f32) -> String {
    if !fps.is_finite() || fps <= 0.0 {
        return String::new();
    }
    let t = format!("{fps:.3}");
    t.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// Read what `path` is. `shell_tags` gives the Windows "Tags" of the file (nv-core cannot ask for them itself: that is
/// nv-win), and is only called for the types Windows can tag, because opening a property store is slow.
pub fn read(path: &Path, shell_tags: &dyn Fn(&Path) -> Vec<String>) -> Facts {
    let mut f = Facts::default();
    let ext = path.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).unwrap_or_default();
    if is_media_ext(&ext) {
        media(path, &mut f);
    } else {
        picture(path, &ext, &mut f);
    }
    f.tags = tags(path, &ext, shell_tags);
    f
}

// ---- pictures and animations ------------------------------------------------------------------------------------------

/// The size of a picture (header only) and, for an animation, its frames, length and rate (from the container's blocks).
fn picture(path: &Path, ext: &str, f: &mut Facts) {
    if let Some((w, h)) = nv_codecs::peek_size(path) {
        // peek_size gives the stored size; a JPEG turned by its EXIF orientation is shown the other way round.
        let turned = matches!(ext, "jpg" | "jpeg" | "jpe" | "jfif") && jpeg_orientation(path).is_some_and(|o| (5..=8).contains(&o));
        f.width = Some(if turned { h } else { w });
        f.height = Some(if turned { w } else { h });
    }
    let anim = match ext {
        "gif" => gif_anim(path),
        "png" => apng_anim(path),
        "webp" => webp_anim(path),
        _ => None,
    };
    // A still picture (or an animation of one frame) has no frame count: the column stays empty, not 1.
    if let Some(a) = anim.filter(|a| a.frames > 1) {
        f.frames = Some(a.frames);
        if a.ms > 0 {
            f.duration_ms = Some(a.ms);
            // One decimal: the delays are stored in 1/100 s, so more digits would be made up.
            f.fps = Some(((a.frames as f32 * 1000.0 / a.ms as f32) * 10.0).round() / 10.0);
        }
    }
}

/// An animation as its container describes it: how many frames, and how long they show in all.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Anim {
    frames: u32,
    ms: u64,
}

/// A file read in order with a hard ceiling (`ANIM_LIMIT`). `gave_up` says a read was refused at the ceiling, so a caller
/// can tell a partial answer from a complete one.
struct Scan {
    f: BufReader<File>,
    pos: u64,
    gave_up: bool,
}

impl Scan {
    fn open(path: &Path) -> Option<Scan> {
        Some(Scan { f: BufReader::new(File::open(path).ok()?), pos: 0, gave_up: false })
    }

    fn read(&mut self, n: usize) -> Option<Vec<u8>> {
        if self.pos.saturating_add(n as u64) > ANIM_LIMIT {
            self.gave_up = true;
            return None;
        }
        let mut b = vec![0u8; n];
        self.f.read_exact(&mut b).ok()?;
        self.pos += n as u64;
        Some(b)
    }

    fn skip(&mut self, n: u64) -> Option<()> {
        if self.pos.saturating_add(n) > ANIM_LIMIT {
            self.gave_up = true;
            return None;
        }
        self.f.seek(SeekFrom::Current(n as i64)).ok()?;
        self.pos += n;
        Some(())
    }

    fn u8(&mut self) -> Option<u8> {
        Some(self.read(1)?[0])
    }
}

/// Skip a chain of GIF sub-blocks (length-prefixed, ended by a zero length).
fn skip_sub_blocks(s: &mut Scan) -> Option<()> {
    loop {
        let n = s.u8()?;
        if n == 0 {
            return Some(());
        }
        s.skip(n as u64)?;
    }
}

/// A GIF's animation: one frame per image descriptor, each shown for its graphic control delay. A delay of 0 or 10 ms
/// counts as 100 ms, the way browsers and the viewer's decoder treat it.
fn gif_anim(path: &Path) -> Option<Anim> {
    let mut s = Scan::open(path)?;
    let head = s.read(13)?; // signature, version, logical screen descriptor
    if &head[..6] != b"GIF87a" && &head[..6] != b"GIF89a" {
        return None;
    }
    if head[10] & 0x80 != 0 {
        s.skip(3 << ((head[10] & 7) as u64 + 1))?; // global colour table
    }
    let (mut frames, mut ms) = (0u32, 0u64);
    let mut pending = 0u64;
    loop {
        match s.u8()? {
            0x21 => {
                let label = s.u8()?;
                if label == 0xF9 {
                    let size = s.u8()? as usize;
                    let block = s.read(size)?;
                    if block.len() >= 3 {
                        pending = u16::from_le_bytes([block[1], block[2]]) as u64 * 10;
                    }
                }
                skip_sub_blocks(&mut s)?;
            }
            0x2C => {
                let d = s.read(9)?; // left, top, width, height, packed
                if d[8] & 0x80 != 0 {
                    s.skip(3 << ((d[8] & 7) as u64 + 1))?; // local colour table
                }
                s.u8()?; // LZW minimum code size
                skip_sub_blocks(&mut s)?;
                frames = frames.saturating_add(1);
                ms = ms.saturating_add(if pending <= 10 { 100 } else { pending });
                pending = 0;
            }
            0x3B => break, // trailer
            _ => return None,
        }
    }
    Some(Anim { frames, ms })
}

/// An APNG's animation: acTL says how many frames, each fcTL how long one shows. A delay of 0 or 10 ms counts as 100 ms,
/// like everywhere else.
fn apng_anim(path: &Path) -> Option<Anim> {
    let mut s = Scan::open(path)?;
    if s.read(8)? != b"\x89PNG\r\n\x1a\n".to_vec() {
        return None;
    }
    let (mut declared, mut frames, mut ms) = (0u32, 0u32, 0u64);
    loop {
        let h = s.read(8)?; // length, type
        let len = u32::from_be_bytes([h[0], h[1], h[2], h[3]]) as u64;
        match &h[4..8] {
            b"acTL" => {
                let d = s.read(len.min(8) as usize)?;
                if d.len() >= 4 {
                    declared = u32::from_be_bytes([d[0], d[1], d[2], d[3]]);
                }
                s.skip(len - d.len() as u64)?;
            }
            b"fcTL" => {
                let d = s.read(len.min(26) as usize)?;
                if d.len() >= 24 {
                    let num = u16::from_be_bytes([d[20], d[21]]) as u64;
                    let den = u16::from_be_bytes([d[22], d[23]]) as u64;
                    let mut m = num * 1000 / if den == 0 { 100 } else { den };
                    if m <= 10 {
                        m = 100;
                    }
                    ms = ms.saturating_add(m);
                    frames = frames.saturating_add(1);
                }
                s.skip(len - d.len() as u64)?;
            }
            b"IEND" => break,
            _ => s.skip(len)?,
        }
        s.skip(4)?; // CRC
    }
    Some(Anim { frames: if frames > 0 { frames } else { declared }, ms })
}

/// An animated WebP: one ANMF chunk per frame, each with its duration in milliseconds (a duration of 0 or 10 ms counts as
/// 100 ms, as the decoder treats it).
fn webp_anim(path: &Path) -> Option<Anim> {
    let mut s = Scan::open(path)?;
    let head = s.read(12)?;
    if &head[0..4] != b"RIFF" || &head[8..12] != b"WEBP" {
        return None;
    }
    let end = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as u64 + 8; // the RIFF size counts from "WEBP"
    let (mut frames, mut ms) = (0u32, 0u64);
    while s.pos + 8 <= end {
        let Some(h) = s.read(8) else { break }; // FOURCC, then the length
        let len = u32::from_le_bytes([h[4], h[5], h[6], h[7]]) as u64;
        if &h[0..4] == b"ANMF" {
            let d = s.read(len.min(16) as usize)?;
            if d.len() >= 15 {
                let mut m = (d[12] as u64) | (d[13] as u64) << 8 | (d[14] as u64) << 16;
                if m <= 10 {
                    m = 100;
                }
                ms = ms.saturating_add(m);
                frames = frames.saturating_add(1);
            }
            s.skip(len - d.len() as u64)?;
        } else {
            s.skip(len)?;
        }
        if len % 2 == 1 {
            s.skip(1)?; // chunks are padded to an even length
        }
    }
    if s.gave_up {
        return None;
    }
    Some(Anim { frames, ms })
}

/// A JPEG's EXIF orientation (1..=8), read from its APP1 block without decoding the picture.
fn jpeg_orientation(path: &Path) -> Option<u32> {
    let mut f = BufReader::new(File::open(path).ok()?);
    let mut m = [0u8; 2];
    f.read_exact(&mut m).ok()?;
    if m != [0xFF, 0xD8] {
        return None;
    }
    loop {
        f.read_exact(&mut m).ok()?;
        if m[0] != 0xFF {
            return None;
        }
        let mut marker = m[1];
        while marker == 0xFF {
            f.read_exact(&mut m).ok()?;
            marker = m[1];
        }
        match marker {
            0x01 | 0xD0..=0xD8 => continue, // markers without a length
            0xD9 | 0xDA => return None,    // end of image / start of scan: no EXIF came first
            _ => {}
        }
        let mut len = [0u8; 2];
        f.read_exact(&mut len).ok()?;
        let len = u16::from_be_bytes(len) as u64;
        if len < 2 {
            return None;
        }
        let body = len - 2;
        if marker == 0xE1 {
            let take = body.min(64 * 1024) as usize;
            let mut seg = vec![0u8; take];
            f.read_exact(&mut seg).ok()?;
            if seg.starts_with(b"Exif\0\0") {
                return exif_orientation(seg.get(6..)?);
            }
            f.seek(SeekFrom::Current((body - take as u64) as i64)).ok()?;
        } else {
            f.seek(SeekFrom::Current(body as i64)).ok()?;
        }
    }
}

/// The orientation tag (0x0112) of IFD0 in the TIFF structure of an EXIF block (after "Exif\0\0").
fn exif_orientation(t: &[u8]) -> Option<u32> {
    let le = match t.get(0..2)? {
        b"II" => true,
        b"MM" => false,
        _ => return None,
    };
    let u16_at = |i: usize| -> Option<u32> {
        let b = [*t.get(i)?, *t.get(i + 1)?];
        Some(if le { u16::from_le_bytes(b) } else { u16::from_be_bytes(b) } as u32)
    };
    let u32_at = |i: usize| -> Option<u32> {
        let b = [*t.get(i)?, *t.get(i + 1)?, *t.get(i + 2)?, *t.get(i + 3)?];
        Some(if le { u32::from_le_bytes(b) } else { u32::from_be_bytes(b) })
    };
    let ifd = u32_at(4)? as usize;
    let count = u16_at(ifd)? as usize;
    for i in 0..count.min(512) {
        let e = ifd + 2 + i * 12;
        if u16_at(e)? == 0x0112 {
            return match u16_at(e + 2)? {
                4 => u32_at(e + 8),
                _ => u16_at(e + 8),
            };
        }
    }
    None
}

// ---- tags -------------------------------------------------------------------------------------------------------------

/// Types whose property store Windows can open to read "Tags" (a PNG has none): only these are shown to the closure.
fn can_tag(ext: &str) -> bool {
    matches!(ext, "jpg" | "jpeg" | "tif" | "tiff" | "heic" | "mp4" | "mov" | "m4v" | "mp3" | "wma" | "wmv" | "docx" | "xlsx" | "pptx")
}

/// The keywords of a file: those of its XMP sidecar, of the XMP packet inside it and Windows' "Tags". Trimmed, without
/// duplicates (ignoring case), in that order.
fn tags(path: &Path, ext: &str, shell_tags: &dyn Fn(&Path) -> Vec<String>) -> Vec<String> {
    let mut all = Vec::new();
    // The sidecar's own packet first: that is the one another program wrote last (xmp.rs finds the same files).
    for c in crate::xmp::candidates(path) {
        if let Ok(b) = read_head(&c, 1 << 20) {
            all.extend(subject_keywords(&String::from_utf8_lossy(&b)));
        }
    }
    if let Some(p) = embedded_xmp(path) {
        all.extend(subject_keywords(&p));
    }
    if can_tag(ext) {
        all.extend(shell_tags(path));
    }
    unique(all)
}

fn read_head(path: &Path, limit: u64) -> std::io::Result<Vec<u8>> {
    let mut b = Vec::new();
    File::open(path)?.take(limit).read_to_end(&mut b)?;
    Ok(b)
}

/// The XMP packet inside a picture, when it lies within `XMP_LIMIT` (xmp.rs looks for it the same way, but its reader is
/// private and a whole 100 MB picture must not be read).
fn embedded_xmp(picture: &Path) -> Option<String> {
    let buf = read_head(picture, XMP_LIMIT).ok()?;
    let start = buf.windows(11).position(|w| w == b"<x:xmpmeta ").or_else(|| buf.windows(10).position(|w| w == b"<x:xmpmeta"))?;
    let end = buf[start..].windows(12).position(|w| w == b"</x:xmpmeta>").map(|e| start + e + 12)?;
    Some(String::from_utf8_lossy(&buf[start..end]).into_owned())
}

/// The dc:subject keywords of XMP text: the rdf:li items of the element, or a `dc:subject="a; b"` attribute.
fn subject_keywords(xml: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(rel) = xml[from..].find("dc:subject") {
        let p = from + rel;
        let after = p + "dc:subject".len();
        from = after;
        if p > 0 && (xml.as_bytes()[p - 1].is_ascii_alphanumeric() || xml.as_bytes()[p - 1] == b':') {
            continue; // another name that merely ends in dc:subject
        }
        let rest = &xml[after..];
        let trimmed = rest.trim_start();
        if let Some(v) = trimmed.strip_prefix('=') {
            let q = v.trim_start();
            let Some(quote) = q.chars().next().filter(|c| *c == '"' || *c == '\'') else { continue };
            if let Some(end) = q[1..].find(quote) {
                out.extend(q[1..1 + end].split(';').map(str::to_string));
            }
        } else if p > 0 && xml.as_bytes()[p - 1] == b'<' && trimmed.starts_with('>') {
            let Some(close) = rest.find("</dc:subject>") else { continue };
            let inner = &rest[..close];
            let mut i = 0;
            while let Some(a) = inner[i..].find("<rdf:li") {
                let a = i + a;
                let Some(gt) = inner[a..].find('>') else { break };
                let text_at = a + gt + 1;
                let Some(end) = inner[text_at..].find("</rdf:li>") else { break };
                out.push(inner[text_at..text_at + end].to_string());
                i = text_at + end + "</rdf:li>".len();
            }
        }
    }
    out.into_iter().map(|s| unescape(&s)).collect()
}

/// XML entities back to text (&amp; &lt; &gt; &quot; &apos;, &#NN; and &#xNN;).
fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        let tail = &rest[i..];
        let Some(end) = tail.find(';').filter(|e| *e <= 10) else {
            out.push('&');
            rest = &tail[1..];
            continue;
        };
        let ch = match &tail[1..end] {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            n => n.strip_prefix('#').and_then(|n| if let Some(h) = n.strip_prefix('x') { u32::from_str_radix(h, 16).ok() } else { n.parse().ok() }).and_then(char::from_u32),
        };
        match ch {
            Some(c) => {
                out.push(c);
                rest = &tail[end + 1..];
            }
            None => {
                out.push('&');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// The keywords without empties and duplicates (the same keyword in another case is the same keyword); the first one wins.
fn unique(list: Vec<String>) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for t in list {
        let t = t.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}').to_string();
        if t.is_empty() {
            continue;
        }
        if seen.insert(t.to_lowercase()) {
            out.push(t);
        }
    }
    out
}

// ---- containers -------------------------------------------------------------------------------------------------------
//
// Media Foundation's frame rate is simply wrong for some containers (measured: half for Matroska, a default 30 for
// ASF), and a wrong number is worse than an empty cell. For those two the container's own header is read instead.

/// The container a file really is, from its first bytes (an extension can lie about it).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Container {
    Matroska,
    Asf,
    Other,
}

fn container(path: &Path) -> Container {
    let mut head = [0u8; 16];
    let n = File::open(path).and_then(|mut f| f.read(&mut head)).unwrap_or(0);
    let h = &head[..n];
    if h.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]) {
        Container::Matroska // EBML
    } else if h.starts_with(&[0x30, 0x26, 0xB2, 0x75, 0x8E, 0x66, 0xCF, 0x11, 0xA6, 0xD9, 0x00, 0xAA, 0x00, 0x62, 0xCE, 0x6C]) {
        Container::Asf
    } else {
        Container::Other
    }
}

/// A rate from the length of one frame in nanoseconds, snapped to a whole number or to n x 1000/1001 when it is that
/// close (within 0.02 %): a 33366666 ns frame is 29.97 (30000/1001), not 29.970004. None for nonsense.
fn fps_from_ns(ns: u64) -> Option<f32> {
    if ns == 0 {
        return None;
    }
    let raw = 1e9 / ns as f64;
    if !(0.1..=1000.0).contains(&raw) {
        return None;
    }
    let close = |v: f64| (v - raw).abs() / raw <= 0.0002;
    let whole = raw.round();
    if whole >= 1.0 && close(whole) {
        return Some(whole as f32);
    }
    let ntsc = (raw * 1001.0 / 1000.0).round() * 1000.0 / 1001.0;
    if close(ntsc) {
        return Some(ntsc as f32);
    }
    Some(raw as f32)
}

// Matroska / WebM: EBML elements, id included (the way the specification writes them).

const EBML_SEGMENT: u64 = 0x1853_8067;
const EBML_TRACKS: u64 = 0x1654_AE6B;
const EBML_TRACK_ENTRY: u64 = 0xAE;
const EBML_TRACK_TYPE: u64 = 0x83;
const EBML_DEFAULT_DURATION: u64 = 0x23E3_83;
const EBML_CLUSTER: u64 = 0x1F43_B675;

/// At most this much of a Matroska file is read to find the track's frame length (the Tracks are in the first KBs; a
/// broken file must not make this read gigabytes).
const MKV_LIMIT: u64 = 4 << 20;
/// At most this many elements are walked (a malicious file could be a million tiny ones).
const MKV_ELEMENTS: u32 = 1000;

/// A file of EBML elements, read in order, with a byte and an element budget.
struct Ebml {
    f: BufReader<File>,
    pos: u64,
    budget: u64,
    elements: u32,
}

impl Ebml {
    fn open(path: &Path) -> Option<Ebml> {
        Some(Ebml { f: BufReader::new(File::open(path).ok()?), pos: 0, budget: MKV_LIMIT, elements: MKV_ELEMENTS })
    }

    fn bytes(&mut self, n: usize) -> Option<Vec<u8>> {
        if n as u64 > self.budget {
            return None;
        }
        let mut b = vec![0u8; n];
        self.f.read_exact(&mut b).ok()?;
        self.budget -= n as u64;
        self.pos += n as u64;
        Some(b)
    }

    fn byte(&mut self) -> Option<u8> {
        Some(self.bytes(1)?[0])
    }

    /// A variable-length number with its marker bits stripped, and whether it is the "unknown size" value.
    fn vint(&mut self) -> Option<(u64, bool)> {
        let first = self.byte()?;
        let len = (1..=8u32).find(|n| first & (0x80u8 >> (n - 1)) != 0)?;
        // In u16: an 8-byte size (what ffmpeg writes for a Segment) shifts all 8 bits out, which a u8 cannot do.
        let mut v = (first as u16 & (0xFFu16 >> len)) as u64;
        for _ in 1..len {
            v = (v << 8) | self.byte()? as u64;
        }
        Some((v, v == (1u64 << (7 * len)) - 1))
    }

    /// An element id: the same length rule, the marker bits kept.
    fn id(&mut self) -> Option<u64> {
        let first = self.byte()?;
        let len = (1..=4u32).find(|n| first & (0x80u8 >> (n - 1)) != 0)?;
        let mut v = first as u64;
        for _ in 1..len {
            v = (v << 8) | self.byte()? as u64;
        }
        Some(v)
    }

    /// The next element: id, body size, and whether the size is "unknown" (normal for a Segment).
    fn element(&mut self) -> Option<(u64, u64, bool)> {
        if self.elements == 0 {
            return None;
        }
        self.elements -= 1;
        let id = self.id()?;
        let (size, unknown) = self.vint()?;
        Some((id, size, unknown))
    }

    /// Skip to `end` (an absolute position); an element of unknown size cannot be skipped.
    fn skip_to(&mut self, end: Option<u64>) -> Option<()> {
        let end = end?;
        if end < self.pos {
            return None;
        }
        let n = end - self.pos;
        if n > self.budget {
            return None;
        }
        self.f.seek(SeekFrom::Current(n as i64)).ok()?;
        self.budget -= n;
        self.pos = end;
        Some(())
    }

    /// An unsigned integer of `size` bytes, big endian (Matroska's way); more than 8 is nonsense and skipped.
    fn uint(&mut self, size: u64) -> Option<u64> {
        if size > 8 {
            let _ = self.skip_to(self.pos.checked_add(size));
            return None;
        }
        let b = self.bytes(size as usize)?;
        Some(b.iter().fold(0u64, |v, x| (v << 8) | *x as u64))
    }
}

/// The fields of one TrackEntry that matter.
#[derive(Default)]
struct MkvTrack {
    kind: Option<u64>,
    ns: Option<u64>,
}

struct Mkv {
    e: Ebml,
    /// The frame length (ns) of the first video track, once found.
    video_ns: Option<u64>,
    /// A Cluster came: everything wanted is before it.
    stop: bool,
}

/// Walk the children of one element, to its end (or to the parent's end when its size is unknown).
fn mkv_children(m: &mut Mkv, end: Option<u64>, depth: u8, track: &mut MkvTrack) -> Option<()> {
    while !m.stop && end.map_or(true, |end| m.e.pos < end) {
        let (id, size, unknown) = m.e.element()?;
        if id == EBML_CLUSTER {
            m.stop = true;
            return Some(());
        }
        let child_end = if unknown { None } else { Some(m.e.pos.checked_add(size)?) };
        match id {
            EBML_SEGMENT | EBML_TRACKS | EBML_TRACK_ENTRY if depth < 8 => {
                let mut inner = MkvTrack::default();
                let r = mkv_children(m, child_end, depth + 1, if id == EBML_TRACK_ENTRY { &mut inner } else { track });
                if id == EBML_TRACK_ENTRY && inner.kind == Some(1) && m.video_ns.is_none() {
                    m.video_ns = inner.ns;
                }
                r?;
            }
            EBML_TRACK_TYPE => track.kind = m.e.uint(size),
            EBML_DEFAULT_DURATION => track.ns = m.e.uint(size),
            _ => m.e.skip_to(child_end)?,
        }
    }
    Some(())
}

/// The frame rate of the first video track from Matroska's own header: DefaultDuration is nanoseconds per frame.
fn mkv_fps(path: &Path) -> Option<f32> {
    let mut m = Mkv { e: Ebml::open(path)?, video_ns: None, stop: false };
    let _ = mkv_children(&mut m, None, 0, &mut MkvTrack::default());
    m.video_ns.and_then(fps_from_ns)
}

// ASF (WMV / WMA), on-disk GUIDs (the first three fields little endian, as the specification lays them out).

/// Header Object 3026B275-8E66-11CF-A6D9-00AA0062CE6C.
const ASF_HEADER: [u8; 16] = [0x30, 0x26, 0xB2, 0x75, 0x8E, 0x66, 0xCF, 0x11, 0xA6, 0xD9, 0x00, 0xAA, 0x00, 0x62, 0xCE, 0x6C];
/// Header Extension Object 5FBF03B5-A92E-11CF-8EE3-00C00C205365.
const ASF_HEADER_EXT: [u8; 16] = [0xB5, 0x03, 0xBF, 0x5F, 0x2E, 0xA9, 0xCF, 0x11, 0x8E, 0xE3, 0x00, 0xC0, 0x0C, 0x20, 0x53, 0x65];
/// Extended Stream Properties Object 14E6A5CB-C672-4332-8399-A96952065B5A.
const ASF_EXT_STREAM: [u8; 16] = [0xCB, 0xA5, 0xE6, 0x14, 0x72, 0xC6, 0x32, 0x43, 0x83, 0x99, 0xA9, 0x69, 0x52, 0x06, 0x5B, 0x5A];
/// Video Media BC19EFC0-5B4D-11CF-A8FD-00805F5C442B (the stream type of a video stream).
const ASF_VIDEO: [u8; 16] = [0xC0, 0xEF, 0x19, 0xBC, 0x4D, 0x5B, 0xCF, 0x11, 0xA8, 0xFD, 0x00, 0x80, 0x5F, 0x5C, 0x44, 0x2B];

/// At most this much of an ASF file is read (the header is a few KB; its objects say their own sizes).
const ASF_LIMIT: u64 = 1 << 20;

fn le_u16(b: &[u8], i: usize) -> Option<u16> {
    Some(u16::from_le_bytes([*b.get(i)?, *b.get(i + 1)?]))
}

fn le_u32(b: &[u8], i: usize) -> Option<u32> {
    Some(u32::from_le_bytes([*b.get(i)?, *b.get(i + 1)?, *b.get(i + 2)?, *b.get(i + 3)?]))
}

fn le_u64(b: &[u8], i: usize) -> Option<u64> {
    Some(u64::from_le_bytes([*b.get(i)?, *b.get(i + 1)?, *b.get(i + 2)?, *b.get(i + 3)?, *b.get(i + 4)?, *b.get(i + 5)?, *b.get(i + 6)?, *b.get(i + 7)?]))
}

/// The frame rate of a video stream in an ASF file: the "Average Time Per Frame" (100 ns units) of its Extended
/// Stream Properties Object, inside the Header Extension Object.
fn asf_fps(path: &Path) -> Option<f32> {
    let b = read_head(path, ASF_LIMIT).ok()?;
    asf_parse(&b)
}

fn asf_parse(b: &[u8]) -> Option<f32> {
    if b.len() < 30 || b[0..16] != ASF_HEADER {
        return None;
    }
    let end = (le_u64(b, 16)? as usize).min(b.len());
    let mut pos = 30usize; // the header's own fields
    let mut video: Vec<u16> = Vec::new();
    let mut times: Vec<(u16, u64)> = Vec::new();
    while pos.saturating_add(24) <= end {
        let guid = &b[pos..pos + 16];
        let size = le_u64(b, pos + 16)? as usize;
        if size < 24 {
            break; // no room for the header: a broken object, and zero progress would loop
        }
        let body = pos + 24;
        let body_len = size.saturating_sub(24).min(end.saturating_sub(body));
        let data = &b[body..body + body_len];
        if guid == ASF_HEADER_EXT {
            asf_extension(data, &mut times);
        } else if data.len() >= 50 && data[0..16] == ASF_VIDEO {
            video.push(le_u16(data, 48)? & 0x7F);
        }
        pos = pos.saturating_add(size); // size counts the object's own header
    }
    let t = times.into_iter().find(|(n, t)| *t > 0 && video.contains(n)).map(|(_, t)| t)?;
    fps_from_ns(t.saturating_mul(100))
}

/// The objects of a Header Extension Object: the Extended Stream Properties ones give a stream's time per frame.
fn asf_extension(d: &[u8], times: &mut Vec<(u16, u64)>) {
    let size = le_u32(d, 18).unwrap_or(0) as usize;
    let ext = d.get(22..22 + size).unwrap_or(&[]);
    let mut pos = 0usize;
    while pos.saturating_add(24) <= ext.len() {
        let guid = &ext[pos..pos + 16];
        let Some(size) = le_u64(ext, pos + 16).map(|s| s as usize) else { break };
        if size < 24 {
            break;
        }
        let body = pos + 24;
        let body_len = size.saturating_sub(24).min(ext.len().saturating_sub(body));
        let data = &ext[body..body + body_len];
        if guid == ASF_EXT_STREAM && data.len() >= 60 {
            if let (Some(n), Some(t)) = (le_u16(data, 48), le_u64(data, 52)) {
                times.push((n, t));
            }
        }
        pos = pos.saturating_add(size);
    }
}

// ---- video and sound --------------------------------------------------------------------------------------------------

/// What a video or sound is: Media Foundation first, the container's own header for a frame rate it gets wrong,
/// ffprobe (one call) when neither knows.
fn media(path: &Path, f: &mut Facts) {
    let container = container(path);
    let probe = nv_media::probe(path).ok();
    if let Some(i) = &probe {
        if i.width > 0 && i.height > 0 {
            f.width = Some(i.width);
            f.height = Some(i.height);
        }
        if i.duration_ms > 0 {
            f.duration_ms = Some(i.duration_ms);
        }
        f.codec = i.codec.clone();
    }
    // A rate outside this range is nonsense (0 = "not known"): the cell stays empty.
    let mf_fps = probe.as_ref().map(|i| i.fps).filter(|r| (0.1..=1000.0).contains(r));
    let own_fps = match container {
        Container::Matroska => mkv_fps(path),
        Container::Asf => asf_fps(path),
        Container::Other => mf_fps,
    };
    // ffprobe is asked when Media Foundation could not read the file, or when it has no rate to trust and the
    // container's header did not give one either.
    let ff = if probe.is_none() || (container != Container::Other && own_fps.is_none()) { ffprobe_facts(path) } else { None };
    f.fps = own_fps.or_else(|| ff.as_ref().and_then(|p| p.fps));
    if f.duration_ms.is_none() {
        f.duration_ms = ff.as_ref().and_then(|p| p.duration_ms);
    }
    if let Some(p) = &ff {
        if f.width.is_none() {
            f.width = p.width;
            f.height = p.height;
        }
        if f.codec.is_none() {
            f.codec = p.codec.clone();
        }
        f.frames = p.frames;
    }
    // Media Foundation says nothing about the frame count: the length times the rate is the best it can be, and is
    // approximate for a variable rate.
    if f.frames.is_none() {
        if let (Some(ms), Some(fps)) = (f.duration_ms, f.fps) {
            let n = (ms as f64 * fps as f64 / 1000.0).round();
            if (1.0..=u32::MAX as f64).contains(&n) {
                f.frames = Some(n as u32);
            }
        }
    }
}

/// What one ffprobe call says, in the shape `read` uses.
fn ffprobe_facts(path: &Path) -> Option<Facts> {
    let exe = crate::ffmpeg::ffprobe()?;
    let text = run_ffprobe(&exe, path)?;
    Some(parse_ffprobe(&text))
}

/// One ffprobe call (not the three of `ffmpeg::probe`): a hidden window, killed after five seconds, so a broken file
/// cannot hold the background thread that reads a folder for long.
fn run_ffprobe(exe: &Path, path: &Path) -> Option<String> {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    let mut c = Command::new(exe);
    c.args(["-v", "error", "-show_entries", "stream=codec_type,codec_name,width,height,avg_frame_rate,r_frame_rate,nb_frames,duration:stream_side_data=rotation:format=duration", "-of", "default"]).arg(path);
    c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).creation_flags(0x0800_0000);
    let mut child = c.spawn().ok()?;
    let mut out = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = out.read_to_string(&mut s);
        s
    });
    let start = std::time::Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if start.elapsed() < std::time::Duration::from_secs(5) => std::thread::sleep(std::time::Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = reader.join();
                return None;
            }
        }
    }
    reader.join().ok()
}

/// Parse ffprobe's default output: `[STREAM]` sections of key=value lines (the lines of a `[SIDE_DATA]` section belong to
/// the stream around it) and the `[FORMAT]` section. A clip whose display rotation is 90 or 270 is reported upright.
fn parse_ffprobe(text: &str) -> Facts {
    let mut streams: Vec<Vec<(String, String)>> = Vec::new();
    let mut format: Vec<(String, String)> = Vec::new();
    let mut cur: Option<(bool, Vec<(String, String)>)> = None; // true = the format section
    for line in text.lines() {
        match line.trim() {
            "[STREAM]" => cur = Some((false, Vec::new())),
            "[FORMAT]" => cur = Some((true, Vec::new())),
            "[/STREAM]" => {
                if let Some((_, v)) = cur.take() {
                    streams.push(v);
                }
            }
            "[/FORMAT]" => {
                if let Some((_, v)) = cur.take() {
                    format = v;
                }
            }
            "[SIDE_DATA]" | "[/SIDE_DATA]" => {}
            l => {
                if let Some((k, v)) = l.split_once('=') {
                    if let Some((_, list)) = cur.as_mut() {
                        list.push((k.to_string(), v.to_string()));
                    }
                }
            }
        }
    }
    let get = |s: &[(String, String)], k: &str| s.iter().find(|(a, _)| a == k).map(|(_, v)| v.trim().to_string()).filter(|v| !v.is_empty() && v != "N/A");
    let video = streams.iter().find(|s| get(s, "codec_type").as_deref() == Some("video"));
    let audio = streams.iter().find(|s| get(s, "codec_type").as_deref() == Some("audio"));
    let Some(main) = video.or(audio) else { return Facts::default() };
    let mut f = Facts::default();
    if let Some(v) = video {
        let (mut w, mut h) = (get(v, "width").and_then(|x| x.parse::<u32>().ok()), get(v, "height").and_then(|x| x.parse::<u32>().ok()));
        if get(v, "rotation").and_then(|x| x.parse::<i32>().ok()).unwrap_or(0).rem_euclid(180) == 90 {
            std::mem::swap(&mut w, &mut h);
        }
        f.width = w.filter(|x| *x > 0);
        f.height = h.filter(|x| *x > 0);
        f.fps = get(v, "avg_frame_rate").and_then(|x| fraction(&x)).or_else(|| get(v, "r_frame_rate").and_then(|x| fraction(&x)));
        f.frames = get(v, "nb_frames").and_then(|x| x.parse::<u32>().ok()).filter(|x| *x > 0);
        f.duration_ms = get(v, "duration").and_then(|x| x.parse::<f64>().ok()).filter(|s| *s > 0.0).map(|s| (s * 1000.0).round() as u64);
    }
    if f.duration_ms.is_none() {
        f.duration_ms = get(&format, "duration").and_then(|x| x.parse::<f64>().ok()).filter(|s| *s > 0.0).map(|s| (s * 1000.0).round() as u64);
    }
    f.codec = get(main, "codec_name").map(|c| codec_from_name(&c));
    f
}

/// "30000/1001", "25/1" or "25" as a number; None for 0/0 or nonsense.
fn fraction(s: &str) -> Option<f32> {
    let (a, b) = s.split_once('/').unwrap_or((s, "1"));
    let a = a.trim().parse::<f64>().ok()?;
    let b = b.trim().parse::<f64>().ok()?;
    (a > 0.0 && b > 0.0).then(|| (a / b) as f32)
}

/// The same short names as nv-media's FOURCC table, from ffprobe's codec_name. An unknown code keeps ffprobe's own name.
fn codec_from_name(name: &str) -> String {
    let n = name.to_ascii_lowercase();
    let known = match n.as_str() {
        "h264" => "H.264",
        "hevc" | "h265" => "HEVC",
        "av1" => "AV1",
        "vp8" => "VP8",
        "vp9" => "VP9",
        "mpeg4" => "MPEG-4",
        "mpeg2video" => "MPEG-2",
        "mpeg1video" => "MPEG-1",
        "wmv1" | "wmv2" | "wmv3" => "WMV",
        "vc1" => "VC-1",
        "mjpeg" | "mjpegb" => "MJPEG",
        "prores" => "ProRes",
        "dvvideo" => "DV",
        "aac" => "AAC",
        "mp3" | "mp3float" => "MP3",
        "flac" => "FLAC",
        "opus" => "Opus",
        "vorbis" => "Vorbis",
        "ac3" => "AC-3",
        "wmav1" | "wmav2" | "wmavoice" => "WMA",
        _ if n.starts_with("pcm_") => "PCM",
        _ => return name.to_string(),
    };
    known.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn temp_dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("nv_facts_{tag}_{}_{}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|t| t.as_nanos()).unwrap_or(0)));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn none(_: &Path) -> Vec<String> {
        Vec::new()
    }

    // ---- byte builders for the containers ----

    /// A 4x4 GIF89a with a two-colour table; one image per delay (in 1/100 s). The LZW data is not real: only the
    /// blocks are read.
    fn gif(delays: &[u16]) -> Vec<u8> {
        let mut g = b"GIF89a".to_vec();
        g.extend([4, 0, 4, 0, 0x80, 0, 0]);
        g.extend([0, 0, 0, 255, 255, 255]);
        for d in delays {
            g.extend([0x21, 0xF9, 4, 0, (*d & 0xFF) as u8, (*d >> 8) as u8, 0, 0]);
            g.extend([0x2C, 0, 0, 0, 0, 4, 0, 4, 0, 0]);
            g.push(2);
            g.extend([2, 0x44, 0x01, 0]);
        }
        g.push(0x3B);
        g
    }

    fn chunk(out: &mut Vec<u8>, ty: &[u8; 4], data: &[u8]) {
        out.extend((data.len() as u32).to_be_bytes());
        out.extend(ty);
        out.extend(data);
        out.extend([0, 0, 0, 0]); // CRC: the scanner does not check it
    }

    /// A 4x4 APNG, one fcTL per (delay numerator, denominator), with some IDAT to skip.
    fn apng(delays: &[(u16, u16)]) -> Vec<u8> {
        let mut p = b"\x89PNG\r\n\x1a\n".to_vec();
        let mut ihdr = Vec::new();
        ihdr.extend(4u32.to_be_bytes());
        ihdr.extend(4u32.to_be_bytes());
        ihdr.extend([8, 6, 0, 0, 0]);
        chunk(&mut p, b"IHDR", &ihdr);
        let mut actl = Vec::new();
        actl.extend((delays.len() as u32).to_be_bytes());
        actl.extend(0u32.to_be_bytes());
        chunk(&mut p, b"acTL", &actl);
        for (num, den) in delays {
            let mut f = Vec::new();
            f.extend(0u32.to_be_bytes());
            f.extend(4u32.to_be_bytes());
            f.extend(4u32.to_be_bytes());
            f.extend(0u32.to_be_bytes());
            f.extend(0u32.to_be_bytes());
            f.extend(num.to_be_bytes());
            f.extend(den.to_be_bytes());
            f.extend([0, 0]);
            chunk(&mut p, b"fcTL", &f);
            chunk(&mut p, b"IDAT", &[1, 2, 3]);
        }
        chunk(&mut p, b"IEND", &[]);
        p
    }

    /// A 4x4 animated WebP: VP8X (animation flag), ANIM, one ANMF per duration (ms).
    fn webp(durations: &[u32]) -> Vec<u8> {
        let mut c = b"VP8X".to_vec();
        let mut vp8x = vec![0u8; 10];
        vp8x[0] = 0x02;
        vp8x[4..7].copy_from_slice(&[3, 0, 0]);
        vp8x[7..10].copy_from_slice(&[3, 0, 0]);
        c.extend(10u32.to_le_bytes());
        c.extend(&vp8x);
        c.extend(b"ANIM");
        c.extend(6u32.to_le_bytes());
        c.extend([0, 0, 0, 0, 0, 0]);
        for d in durations {
            c.extend(b"ANMF");
            let mut f = vec![0u8; 16];
            f[12] = (*d & 0xFF) as u8;
            f[13] = ((*d >> 8) & 0xFF) as u8;
            f[14] = ((*d >> 16) & 0xFF) as u8;
            c.extend(16u32.to_le_bytes());
            c.extend(&f);
        }
        let mut out = b"RIFF".to_vec();
        out.extend(((c.len() + 4) as u32).to_le_bytes());
        out.extend(b"WEBP");
        out.extend(c);
        out
    }

    /// A JPEG of `w` x `h` with an optional little-endian EXIF orientation.
    fn jpeg(w: u16, h: u16, orientation: Option<u16>) -> Vec<u8> {
        let mut j = vec![0xFF, 0xD8];
        if let Some(o) = orientation {
            let mut tiff = b"II*\0".to_vec();
            tiff.extend(8u32.to_le_bytes());
            tiff.extend(1u16.to_le_bytes());
            tiff.extend(0x0112u16.to_le_bytes());
            tiff.extend(3u16.to_le_bytes());
            tiff.extend(1u32.to_le_bytes());
            tiff.extend(o.to_le_bytes());
            tiff.extend([0, 0]);
            tiff.extend(0u32.to_le_bytes());
            let mut app1 = b"Exif\0\0".to_vec();
            app1.extend(&tiff);
            j.extend([0xFF, 0xE1]);
            j.extend(((app1.len() + 2) as u16).to_be_bytes());
            j.extend(app1);
        }
        j.extend([0xFF, 0xC0, 0x00, 0x11, 8]);
        j.extend(h.to_be_bytes());
        j.extend(w.to_be_bytes());
        j.extend([3, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        j
    }

    // ---- the checks ----

    #[test]
    fn durations_and_rates_read_the_way_people_say_them() {
        // Under a second: tenths of a second, never "0:00" and never "0.0 s".
        assert_eq!(fmt_duration(0), "0.1 s");
        assert_eq!(fmt_duration(40), "0.1 s");
        assert_eq!(fmt_duration(300), "0.3 s");
        assert_eq!(fmt_duration(940), "0.9 s");
        assert_eq!(fmt_duration(999), "1.0 s", "the nearest tenth");
        assert_eq!(fmt_duration(1_000), "0:01");
        assert_eq!(fmt_duration(5_000), "0:05");
        assert_eq!(fmt_duration(65_400), "1:05");
        assert_eq!(fmt_duration(3_723_000), "1:02:03");
        assert_eq!(fmt_duration(59_600), "1:00", "the nearest second");
        assert_eq!(fmt_fps(25.0), "25");
        assert_eq!(fmt_fps(23.976_025), "23.976");
        assert_eq!(fmt_fps(29.970_03), "29.97");
        assert_eq!(fmt_fps(12.5), "12.5");
        assert_eq!(fmt_fps(0.0), "");
        assert_eq!(fmt_fps(f32::NAN), "");
    }

    #[test]
    fn animation_frames_and_lengths_come_from_the_containers() {
        let d = temp_dir("anim");
        let p = d.join("a.gif");
        std::fs::write(&p, gif(&[5, 20, 0])).unwrap();
        let f = read(&p, &none);
        assert_eq!((f.width, f.height), (Some(4), Some(4)));
        assert_eq!((f.frames, f.duration_ms, f.fps), (Some(3), Some(350), Some(8.6)), "0 counts as 100 ms");
        let p = d.join("a.png");
        std::fs::write(&p, apng(&[(5, 100), (10, 100), (20, 100)])).unwrap();
        let f = read(&p, &none);
        assert_eq!((f.width, f.height, f.frames, f.duration_ms), (Some(4), Some(4), Some(3), Some(350)));
        let p = d.join("a.webp");
        std::fs::write(&p, webp(&[40, 60, 100])).unwrap();
        let f = read(&p, &none);
        assert_eq!((f.width, f.height, f.frames, f.duration_ms, f.fps), (Some(4), Some(4), Some(3), Some(200), Some(15.0)));
        // A still picture has no frame count at all, not 1.
        let p = d.join("still.png");
        std::fs::write(&p, apng(&[(5, 100)])).unwrap();
        let f = read(&p, &none);
        assert_eq!((f.frames, f.duration_ms), (None, None));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_turned_jpeg_reports_the_size_as_shown() {
        let d = temp_dir("ori");
        let p = d.join("t.jpg");
        std::fs::write(&p, jpeg(100, 50, Some(6))).unwrap();
        let f = read(&p, &none);
        assert_eq!((f.width, f.height), (Some(50), Some(100)), "orientation 6 turns it");
        std::fs::write(&p, jpeg(100, 50, Some(3))).unwrap();
        let f = read(&p, &none);
        assert_eq!((f.width, f.height), (Some(100), Some(50)), "orientation 3 is only a flip");
        std::fs::write(&p, jpeg(100, 50, None)).unwrap();
        let f = read(&p, &none);
        assert_eq!((f.width, f.height), (Some(100), Some(50)));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn exif_orientation_reads_both_byte_orders() {
        // Big endian: "MM", 42, IFD0 at 8, one entry, orientation (SHORT) 6.
        let t = [b'M', b'M', 0, 42, 0, 0, 0, 8, 0, 1, 0x01, 0x12, 0, 3, 0, 0, 0, 1, 0, 6, 0, 0, 0, 0, 0, 0];
        assert_eq!(exif_orientation(&t), Some(6));
        assert_eq!(exif_orientation(b"nonsense"), None);
    }

    #[test]
    fn tags_come_from_the_sidecar_the_packet_and_windows() {
        let d = temp_dir("tags");
        let p = d.join("t.jpg");
        let xmp = "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF><rdf:Description dc:subject=\"one; Two\"><dc:subject><rdf:Bag><rdf:li>two</rdf:li><rdf:li> three &amp; more </rdf:li></rdf:Bag></dc:subject></rdf:Description></rdf:RDF></x:xmpmeta>";
        let mut j = jpeg(4, 4, None);
        j.extend(xmp.as_bytes());
        std::fs::write(&p, &j).unwrap();
        std::fs::write(d.join("t.jpg.xmp"), "<rdf:Description><dc:subject><rdf:Bag><rdf:li>Side</rdf:li><rdf:li>ONE</rdf:li></rdf:Bag></dc:subject></rdf:Description>").unwrap();
        let win = |_: &Path| vec!["Windows".to_string(), " side ".to_string()];
        assert_eq!(read(&p, &win).tags, vec!["Side", "ONE", "Two", "three & more", "Windows"]);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn windows_tags_are_only_asked_for_types_it_can_tag() {
        let d = temp_dir("shtags");
        let called = std::cell::Cell::new(0);
        let ask = |_: &Path| {
            called.set(called.get() + 1);
            Vec::new()
        };
        let p = d.join("a.png");
        std::fs::write(&p, apng(&[(5, 100)])).unwrap();
        read(&p, &ask);
        assert_eq!(called.get(), 0, "a PNG has no property handler to open");
        let j = d.join("a.jpg");
        std::fs::write(&j, jpeg(4, 4, None)).unwrap();
        read(&j, &ask);
        assert_eq!(called.get(), 1);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn codec_names_match_the_media_crate() {
        for (n, want) in [
            ("h264", "H.264"),
            ("hevc", "HEVC"),
            ("av1", "AV1"),
            ("vp8", "VP8"),
            ("vp9", "VP9"),
            ("mpeg4", "MPEG-4"),
            ("mpeg2video", "MPEG-2"),
            ("mpeg1video", "MPEG-1"),
            ("wmv3", "WMV"),
            ("vc1", "VC-1"),
            ("mjpeg", "MJPEG"),
            ("prores", "ProRes"),
            ("dvvideo", "DV"),
            ("aac", "AAC"),
            ("mp3", "MP3"),
            ("flac", "FLAC"),
            ("opus", "Opus"),
            ("vorbis", "Vorbis"),
            ("ac3", "AC-3"),
            ("wmav2", "WMA"),
            ("pcm_s16le", "PCM"),
        ] {
            assert_eq!(codec_from_name(n), want, "{n}");
        }
        assert_eq!(codec_from_name("weird"), "weird", "an unknown code keeps its own name");
    }

    #[test]
    fn ffprobe_output_gives_stream_and_container_facts() {
        let t = "[STREAM]\ncodec_name=h264\ncodec_type=video\nwidth=1920\nheight=1080\navg_frame_rate=30000/1001\nr_frame_rate=30/1\nnb_frames=300\n[SIDE_DATA]\nside_data_type=Display Matrix\nrotation=-90\n[/SIDE_DATA]\n[/STREAM]\n[STREAM]\ncodec_name=aac\ncodec_type=audio\n[/STREAM]\n[FORMAT]\nduration=10.010000\n[/FORMAT]\n";
        let f = parse_ffprobe(t);
        assert_eq!((f.width, f.height), (Some(1080), Some(1920)), "turned upright");
        assert_eq!(f.codec.as_deref(), Some("H.264"));
        assert_eq!(f.frames, Some(300));
        assert!((f.fps.unwrap() - 29.97).abs() < 0.01);
        assert_eq!(f.duration_ms, Some(10_010));
        // A sound alone: its codec, and the container's length when the stream has none.
        let t = "[STREAM]\ncodec_name=flac\ncodec_type=audio\n[/STREAM]\n[FORMAT]\nduration=2.5\n[/FORMAT]\n";
        let f = parse_ffprobe(t);
        assert_eq!((f.codec.as_deref(), f.duration_ms), (Some("FLAC"), Some(2500)));
        assert_eq!(parse_ffprobe("nothing at all"), Facts::default());
    }

    #[test]
    fn nonsense_files_give_empty_facts_instead_of_a_panic() {
        let d = temp_dir("junk");
        for (name, bytes) in [
            ("x.gif", b"GIF89a".to_vec()),
            ("x.png", b"\x89PNG\r\n\x1a\n".to_vec()),
            ("x.webp", b"RIFF\0\0\0\0WEBP".to_vec()),
            ("x.jpg", vec![0xFF, 0xD8, 0xFF, 0xE1]),
            ("x.mp4", vec![0u8; 8]),
        ] {
            let p = d.join(name);
            std::fs::write(&p, &bytes).unwrap();
            assert_eq!(read(&p, &none).codec, None, "{name}");
        }
        assert_eq!(read(Path::new("Z:/definitely/not/here.jpg"), &none), Facts::default());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_written_mp4_gives_size_length_codec_and_frames() {
        let d = temp_dir("mp4");
        let out = d.join("v.mp4");
        let (w, h, fps) = (64u32, 48u32, 10.0f32);
        let mut wr = match nv_media::Mp4Writer::open(&out, w, h, fps, nv_media::default_bitrate(w, h), false) {
            Ok(wr) => wr,
            Err(e) => {
                eprintln!("no H.264 encoder here, skipping: {e}");
                return;
            }
        };
        for i in 0..10u64 {
            wr.push_video(i * 100, &vec![128u8; (w * h * 4) as usize]).unwrap();
        }
        wr.finish().unwrap();
        drop(wr);
        let f = read(&out, &none);
        assert_eq!((f.width, f.height), (Some(w), Some(h)));
        assert_eq!(f.codec.as_deref(), Some("H.264"));
        let ms = f.duration_ms.unwrap_or(0);
        assert!((900..=1200).contains(&ms), "length {ms}");
        assert!(f.frames.is_some_and(|n| n >= 8), "frames {:?}", f.frames);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn ffprobe_is_asked_when_media_foundation_cannot_read_the_file() {
        if crate::ffmpeg::ffprobe().is_none() {
            return; // no ffprobe here: the fallback cannot be shown
        }
        let d = temp_dir("ffprobe");
        // A JPEG named like a video: Media Foundation refuses it, ffprobe reads it by its content.
        let p = d.join("not-really.mp4");
        std::fs::write(&p, jpeg(320, 240, None)).unwrap();
        if nv_media::probe(&p).is_ok() {
            return; // this Windows read it after all: nothing to fall back from
        }
        assert_eq!(read(&p, &none).codec.as_deref(), Some("MJPEG"), "ffprobe named the codec");
        let _ = std::fs::remove_dir_all(&d);
    }

    // ---- Matroska and ASF headers ----

    fn vint(n: u64) -> Vec<u8> {
        // One-byte sizes are enough for these small test bodies.
        assert!(n < 0x7F);
        vec![0x80 | n as u8]
    }

    fn ebml(id: &[u8], body: &[u8]) -> Vec<u8> {
        let mut v = id.to_vec();
        v.extend(vint(body.len() as u64));
        v.extend(body);
        v
    }

    fn uint_bytes(n: u64) -> Vec<u8> {
        let b = n.to_be_bytes();
        let first = b.iter().position(|x| *x != 0).unwrap_or(7);
        b[first..].to_vec()
    }

    /// One TrackEntry of `kind` (1 = video) with an optional DefaultDuration (ns).
    fn mkv_entry(kind: u8, ns: Option<u64>) -> Vec<u8> {
        let mut e = ebml(&[0x83], &[kind]);
        if let Some(ns) = ns {
            e.extend(ebml(&[0x23, 0xE3, 0x83], &uint_bytes(ns)));
        }
        ebml(&[0xAE], &e)
    }

    fn mkv_file(entries: &[Vec<u8>], unknown_segment: bool) -> Vec<u8> {
        let tracks = ebml(&[0x16, 0x54, 0xAE, 0x6B], &entries.concat());
        let mut segment = vec![0x18, 0x53, 0x80, 0x67];
        if unknown_segment {
            segment.push(0xFF); // all data bits one: "unknown size", normal for a Segment
        } else {
            segment.extend(vint(tracks.len() as u64));
        }
        segment.extend(tracks);
        let mut out = ebml(&[0x1A, 0x45, 0xDF, 0xA3], &[]);
        out.extend(segment);
        out
    }

    #[test]
    fn frame_lengths_snap_to_the_rates_people_use() {
        assert_eq!(fps_from_ns(41_666_666), Some(24.0));
        assert!((fps_from_ns(33_366_666).unwrap() - 29.97).abs() < 0.001, "{:?}", fps_from_ns(33_366_666));
        assert_eq!(fps_from_ns(16_666_666), Some(60.0));
        assert_eq!(fps_from_ns(0), None);
        assert_eq!(fps_from_ns(u64::MAX), None);
    }

    #[test]
    fn a_matroska_track_gives_its_rate_from_default_duration() {
        let d = temp_dir("mkv");
        let p = d.join("a.mkv");
        for (ns, want) in [(41_666_666u64, 24.0f32), (33_366_666, 29.97), (16_666_666, 60.0)] {
            std::fs::write(&p, mkv_file(&[mkv_entry(1, Some(ns))], false)).unwrap();
            let got = mkv_fps(&p).unwrap();
            assert!((got - want).abs() < 0.01, "{ns} ns -> {got}, wanted {want}");
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn matroska_oddities_are_survived() {
        let d = temp_dir("mkvodd");
        let p = d.join("a.mkv");
        // An audio track first: the video one after it still counts.
        std::fs::write(&p, mkv_file(&[mkv_entry(2, Some(40_000_000)), mkv_entry(1, Some(41_666_666))], false)).unwrap();
        assert_eq!(mkv_fps(&p), Some(24.0));
        // No DefaultDuration: nothing is known (and nothing is doubled).
        std::fs::write(&p, mkv_file(&[mkv_entry(1, None)], false)).unwrap();
        assert_eq!(mkv_fps(&p), None);
        // A Segment of unknown size is normal.
        std::fs::write(&p, mkv_file(&[mkv_entry(1, Some(41_666_666))], true)).unwrap();
        assert_eq!(mkv_fps(&p), Some(24.0));
        // Sizes far beyond the end of the file: no panic, just nothing.
        let mut f = ebml(&[0x1A, 0x45, 0xDF, 0xA3], &[]);
        f.extend([0x18, 0x53, 0x80, 0x67, 0xFF]); // Segment, unknown size
        f.extend([0x16, 0x54, 0xAE, 0x6B, 0x84]); // Tracks claiming 4 bytes...
        f.extend([0xAE, 0xFE]); // ...a TrackEntry claiming 126 that are not there
        std::fs::write(&p, &f).unwrap();
        assert_eq!(mkv_fps(&p), None);
        // Sizes written in 8 bytes, known and unknown: the way real programs write a Segment and its Tracks.
        for segment in [vec![0x01, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF], vec![0x01, 0, 0, 0, 0, 0, 0, 0x40]] {
            let entry = mkv_entry(1, Some(41_666_666));
            let mut w = ebml(&[0x1A, 0x45, 0xDF, 0xA3], &[]);
            w.extend([0x18, 0x53, 0x80, 0x67]);
            w.extend(&segment);
            w.extend([0x16, 0x54, 0xAE, 0x6B, 0x01, 0, 0, 0, 0, 0, 0, entry.len() as u8]);
            w.extend(&entry);
            std::fs::write(&p, &w).unwrap();
            assert_eq!(mkv_fps(&p), Some(24.0));
        }
        // An element of size 0 still advances.
        let mut z = ebml(&[0x1A, 0x45, 0xDF, 0xA3], &[]);
        z.extend([0x18, 0x53, 0x80, 0x67, 0xFF]);
        z.extend([0xEC, 0x80]); // Void, empty
        z.extend(ebml(&[0x16, 0x54, 0xAE, 0x6B], &mkv_entry(1, Some(16_666_666))));
        std::fs::write(&p, &z).unwrap();
        assert_eq!(mkv_fps(&p), Some(60.0));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn every_truncation_of_a_matroska_header_is_survived() {
        let d = temp_dir("mkvcut");
        let p = d.join("a.mkv");
        let full = mkv_file(&[mkv_entry(1, Some(41_666_666)), mkv_entry(2, Some(40_000_000))], true);
        for n in 0..=full.len() {
            std::fs::write(&p, &full[..n]).unwrap();
            let _ = mkv_fps(&p); // any answer is fine: it must not panic or loop
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    /// The on-disk bytes of a GUID from its canonical (text) form: the first three fields little endian.
    fn asf_guid(v: u128) -> [u8; 16] {
        let b = v.to_be_bytes();
        let mut out = [0u8; 16];
        out[0..4].copy_from_slice(&[b[3], b[2], b[1], b[0]]);
        out[4..6].copy_from_slice(&[b[5], b[4]]);
        out[6..8].copy_from_slice(&[b[7], b[6]]);
        out[8..16].copy_from_slice(&b[8..16]);
        out
    }

    /// An ASF header with one video stream (stream 1) and, when `time_per_frame` is given, an Extended Stream
    /// Properties Object for stream `ext_stream` with that "Average Time Per Frame" (100 ns units).
    fn asf_file(time_per_frame: Option<u64>, ext_stream: u16) -> Vec<u8> {
        let stream = {
            let mut d = Vec::new();
            d.extend(asf_guid(0xBC19EFC0_5B4D_11CF_A8FD_00805F5C442B)); // video media
            d.extend([0u8; 16]); // error correction type
            d.extend([0u8; 8]); // time offset
            d.extend([0u8; 4]); // type-specific data length
            d.extend([0u8; 4]); // error correction data length
            d.extend(1u16.to_le_bytes()); // flags: stream number 1
            d.extend([0u8; 4]); // reserved
            let mut o = asf_guid(0xB7DC0791_A9B7_11CF_8EE6_00C00C205365).to_vec(); // Stream Properties Object
            o.extend(((24 + d.len()) as u64).to_le_bytes());
            o.extend(d);
            o
        };
        let ext = match time_per_frame {
            Some(t) => {
                let mut d = vec![0u8; 64];
                d[48..50].copy_from_slice(&ext_stream.to_le_bytes());
                d[52..60].copy_from_slice(&t.to_le_bytes());
                let mut o = ASF_EXT_STREAM.to_vec();
                o.extend(((24 + d.len()) as u64).to_le_bytes());
                o.extend(d);
                let mut h = vec![0u8; 18];
                h.extend((o.len() as u32).to_le_bytes());
                h.extend(o);
                let mut o = ASF_HEADER_EXT.to_vec();
                o.extend(((24 + h.len()) as u64).to_le_bytes());
                o.extend(h);
                o
            }
            None => Vec::new(),
        };
        let mut out = ASF_HEADER.to_vec();
        out.extend(((30 + stream.len() + ext.len()) as u64).to_le_bytes());
        out.extend(1u32.to_le_bytes()); // number of header objects
        out.extend([0x01, 0x02]); // reserved
        out.extend(stream);
        out.extend(ext);
        out
    }

    #[test]
    fn an_asf_video_stream_gives_its_rate_from_the_header_extension() {
        // The GUIDs written by hand are the canonical ones (the header's on-disk bytes are the ones in the task).
        assert_eq!(ASF_HEADER, asf_guid(0x75B22630_668E_11CF_A6D9_00AA0062CE6C));
        assert_eq!(ASF_HEADER_EXT, asf_guid(0x5FBF03B5_A92E_11CF_8EE3_00C00C205365));
        assert_eq!(ASF_EXT_STREAM, asf_guid(0x14E6A5CB_C672_4332_8399_A96952065B5A));
        assert_eq!(ASF_VIDEO, asf_guid(0xBC19EFC0_5B4D_11CF_A8FD_00805F5C442B));
        assert_eq!(ASF_HEADER, [0x30, 0x26, 0xB2, 0x75, 0x8E, 0x66, 0xCF, 0x11, 0xA6, 0xD9, 0x00, 0xAA, 0x00, 0x62, 0xCE, 0x6C]);
        assert_eq!(asf_parse(&asf_file(Some(400_000), 1)), Some(25.0)); // 100 ns units: 40 ms a frame
        let ntsc = asf_parse(&asf_file(Some(333_666), 1)).unwrap();
        assert!((ntsc - 29.97).abs() < 0.001, "{ntsc}");
        assert_eq!(asf_parse(&asf_file(None, 1)), None, "no object: not known");
        assert_eq!(asf_parse(&asf_file(Some(0), 1)), None, "a zero time is not a rate");
        assert_eq!(asf_parse(&asf_file(Some(400_000), 2)), None, "stream 2 is not the video stream");
        // Truncated at every byte: never a panic.
        let full = asf_file(Some(400_000), 1);
        for n in 0..=full.len() {
            let _ = asf_parse(&full[..n]);
        }
    }

    #[test]
    fn the_container_is_recognised_by_its_signature() {
        let d = temp_dir("cont");
        let p = d.join("a.mp4");
        std::fs::write(&p, mkv_file(&[], false)).unwrap(); // an MKV named .mp4
        assert_eq!(container(&p), Container::Matroska);
        std::fs::write(&p, asf_file(None, 1)).unwrap();
        assert_eq!(container(&p), Container::Asf);
        std::fs::write(&p, jpeg(4, 4, None)).unwrap();
        assert_eq!(container(&p), Container::Other);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A measurement, not a check: `cargo test -p nv-core facts -- --ignored --nocapture` prints the time.
    #[test]
    #[ignore = "measurement"]
    fn timing_200_small_jpegs() {
        let d = temp_dir("timing");
        let src = jpeg(320, 240, Some(1));
        let files: Vec<PathBuf> = (0..200)
            .map(|i| {
                let p = d.join(format!("{i}.jpg"));
                std::fs::write(&p, &src).unwrap();
                p
            })
            .collect();
        let t = std::time::Instant::now();
        for p in &files {
            let _ = read(p, &|_| vec!["a".into(), "b".into()]);
        }
        let total = t.elapsed().as_secs_f64() * 1000.0;
        eprintln!("timing: 200 small JPEGs in {total:.1} ms, {:.3} ms each", total / 200.0);
        let _ = std::fs::remove_dir_all(&d);
    }
}

