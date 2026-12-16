//! A text file as bytes <-> text: which encoding it is in, which line ends it uses, so saving writes back what was read. No windows
//! or files here; the only thing asked of Windows is its code page tables.

use windows::core::{BOOL, PCSTR};
use windows::Win32::Globalization::{GetACP, MultiByteToWideChar, WideCharToMultiByte, MULTI_BYTE_TO_WIDE_CHAR_FLAGS, WC_NO_BEST_FIT_CHARS};

/// The encoding of a file on disk.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Encoding {
    Utf8,
    Utf8Bom,
    Utf16Le,
    Utf16Be,
    /// Anything that is not valid UTF-8 and has no byte order mark: this PC's ANSI code page (874 on Thai Windows, 1252 on
    /// Western European ones ...).
    Ansi,
    /// Windows-1252, for a file that this PC's code page could not give back byte for byte: every byte is a character here.
    Western,
}

impl Encoding {
    pub fn label(self) -> &'static str {
        match self {
            Encoding::Utf8 => "UTF-8",
            Encoding::Utf8Bom => "UTF-8 with BOM",
            Encoding::Utf16Le => "UTF-16 LE",
            Encoding::Utf16Be => "UTF-16 BE",
            Encoding::Ansi => "ANSI",
            Encoding::Western => "ANSI (Western, 1252)",
        }
    }
}

/// The line ends of a file.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LineEnd {
    Crlf,
    Lf,
    Cr,
}

impl LineEnd {
    pub fn label(self) -> &'static str {
        match self {
            LineEnd::Crlf => "Windows (CRLF)",
            LineEnd::Lf => "Unix (LF)",
            LineEnd::Cr => "Mac (CR)",
        }
    }

    fn text(self) -> &'static str {
        match self {
            LineEnd::Crlf => "\r\n",
            LineEnd::Lf => "\n",
            LineEnd::Cr => "\r",
        }
    }
}

/// What was read: the text with every line end as a single `\n`, and how to write it back.
#[derive(Clone, Debug, PartialEq)]
pub struct Loaded {
    pub text: String,
    pub encoding: Encoding,
    pub line_end: LineEnd,
}

/// Decode `bytes`. A byte order mark decides; else valid UTF-8 is UTF-8; else the ANSI code page. A NUL byte in what would be UTF-8 means
/// the file is not text: `Err`.
pub fn decode(bytes: &[u8]) -> Result<Loaded, String> {
    decode_with(bytes, ansi_code_page())
}

fn decode_with(bytes: &[u8], code_page: u32) -> Result<Loaded, String> {
    let (text, encoding) = if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        (String::from_utf8_lossy(rest).into_owned(), Encoding::Utf8Bom)
    } else if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        (utf16(rest, true), Encoding::Utf16Le)
    } else if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        (utf16(rest, false), Encoding::Utf16Be)
    } else {
        // A file of UTF-16 without a mark: every other byte is NUL.
        if bytes.len() >= 4 && bytes.iter().skip(1).step_by(2).take(64).all(|&b| b == 0) && bytes.iter().step_by(2).take(64).any(|&b| b != 0) {
            (utf16(bytes, true), Encoding::Utf16Le)
        } else {
            match std::str::from_utf8(bytes) {
                Ok(s) => (s.to_string(), Encoding::Utf8),
                // Only a reading that gives the same bytes back is used: saving must not change what was not edited.
                Err(_) => match from_code_page(bytes, code_page).filter(|t| to_code_page(t, code_page).as_deref() == Some(bytes)) {
                    Some(text) => (text, Encoding::Ansi),
                    None => (bytes.iter().map(|&b| western_char(b)).collect(), Encoding::Western),
                },
            }
        }
    };
    if text.chars().take(8000).any(|c| c == '\0') {
        return Err("this does not look like a text file (it has NUL bytes)".into());
    }
    let (crlf, lf, cr) = count_ends(&text);
    let line_end = if crlf >= lf && crlf >= cr && crlf > 0 {
        LineEnd::Crlf
    } else if lf >= cr && lf > 0 {
        LineEnd::Lf
    } else if cr > 0 {
        LineEnd::Cr
    } else {
        LineEnd::Crlf // a file without line ends: the Windows way for the lines typed in
    };
    Ok(Loaded { text: normalise(&text), encoding, line_end })
}

fn utf16(bytes: &[u8], little: bool) -> String {
    let units: Vec<u16> = bytes.chunks_exact(2).map(|c| if little { u16::from_le_bytes([c[0], c[1]]) } else { u16::from_be_bytes([c[0], c[1]]) }).collect();
    String::from_utf16_lossy(&units)
}

/// The code page "ANSI" means on this PC. When Windows is set to use UTF-8 for it, the old files this is about are not
/// UTF-8 (that was tried first), so 1252 stands in.
fn ansi_code_page() -> u32 {
    match unsafe { GetACP() } {
        65001 => 1252,
        other => other,
    }
}

/// `bytes` read in a Windows code page. None when Windows can't.
fn from_code_page(bytes: &[u8], code_page: u32) -> Option<String> {
    if bytes.is_empty() {
        return Some(String::new());
    }
    let flags = MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0);
    let n = unsafe { MultiByteToWideChar(code_page, flags, bytes, None) };
    let mut wide = vec![0u16; usize::try_from(n).ok().filter(|n| *n > 0)?];
    let got = unsafe { MultiByteToWideChar(code_page, flags, bytes, Some(&mut wide)) };
    (got == n).then(|| String::from_utf16(&wide).ok()).flatten()
}

/// `text` in a Windows code page. None when a character is not in it (nothing is swapped for a look-alike or a "?").
fn to_code_page(text: &str, code_page: u32) -> Option<Vec<u8>> {
    if text.is_empty() {
        return Some(Vec::new());
    }
    let wide: Vec<u16> = text.encode_utf16().collect();
    let n = unsafe { WideCharToMultiByte(code_page, WC_NO_BEST_FIT_CHARS, &wide, None, PCSTR::null(), None) };
    let mut out = vec![0u8; usize::try_from(n).ok().filter(|n| *n > 0)?];
    let mut swapped = BOOL(0);
    let got = unsafe { WideCharToMultiByte(code_page, WC_NO_BEST_FIT_CHARS, &wide, Some(&mut out), PCSTR::null(), Some(&mut swapped)) };
    (got == n && !swapped.as_bool()).then_some(out)
}

/// A byte of Windows-1252 as a character (0x80..0x9F are the punctuation of that code page, not control characters).
fn western_char(b: u8) -> char {
    const HIGH: [char; 32] = [
        '\u{20AC}', '\u{81}', '\u{201A}', '\u{0192}', '\u{201E}', '\u{2026}', '\u{2020}', '\u{2021}', '\u{02C6}', '\u{2030}', '\u{0160}', '\u{2039}', '\u{0152}', '\u{8D}', '\u{017D}', '\u{8F}', '\u{90}', '\u{2018}', '\u{2019}', '\u{201C}', '\u{201D}', '\u{2022}', '\u{2013}', '\u{2014}', '\u{02DC}',
        '\u{2122}', '\u{0161}', '\u{203A}', '\u{0153}', '\u{9D}', '\u{017E}', '\u{0178}',
    ];
    match b {
        0x80..=0x9F => HIGH[(b - 0x80) as usize],
        _ => b as char,
    }
}

fn western_byte(c: char) -> Option<u8> {
    match c as u32 {
        0..=0x7F | 0xA0..=0xFF => Some(c as u8),
        _ => (0x80u8..=0x9F).find(|&b| western_char(b) == c),
    }
}

fn count_ends(text: &str) -> (usize, usize, usize) {
    let b = text.as_bytes();
    let (mut crlf, mut lf, mut cr) = (0, 0, 0);
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'\r' if b.get(i + 1) == Some(&b'\n') => {
                crlf += 1;
                i += 1;
            }
            b'\r' => cr += 1,
            b'\n' => lf += 1,
            _ => {}
        }
        i += 1;
    }
    (crlf, lf, cr)
}

/// Every line end as a single `\n`.
pub fn normalise(text: &str) -> String {
    if !text.contains('\r') {
        return text.to_string();
    }
    text.replace("\r\n", "\n").replace('\r', "\n")
}

/// The bytes to write for `text` (line ends as `\n`) in the given encoding and with the given line ends. `Err` when the text has a
/// character the ANSI code page cannot hold (the caller offers UTF-8 instead).
pub fn encode(text: &str, encoding: Encoding, line_end: LineEnd) -> Result<Vec<u8>, String> {
    encode_with(text, encoding, line_end, ansi_code_page())
}

fn encode_with(text: &str, encoding: Encoding, line_end: LineEnd, code_page: u32) -> Result<Vec<u8>, String> {
    let cannot = |c: char, name: String| format!("the character '{c}' cannot be written in {name}");
    let body = if line_end == LineEnd::Lf { text.to_string() } else { text.replace('\n', line_end.text()) };
    Ok(match encoding {
        Encoding::Utf8 => body.into_bytes(),
        Encoding::Utf8Bom => [&[0xEF, 0xBB, 0xBF][..], body.as_bytes()].concat(),
        Encoding::Utf16Le => [&[0xFF, 0xFE][..], &body.encode_utf16().flat_map(|u| u.to_le_bytes()).collect::<Vec<u8>>()].concat(),
        Encoding::Utf16Be => [&[0xFE, 0xFF][..], &body.encode_utf16().flat_map(|u| u.to_be_bytes()).collect::<Vec<u8>>()].concat(),
        Encoding::Ansi => match to_code_page(&body, code_page) {
            Some(out) => out,
            None => {
                let c = body.chars().find(|c| to_code_page(c.encode_utf8(&mut [0; 4]), code_page).is_none()).unwrap_or('?');
                return Err(cannot(c, format!("the ANSI code page of this PC ({code_page})")));
            }
        },
        Encoding::Western => {
            let mut out = Vec::with_capacity(body.len());
            for c in body.chars() {
                out.push(western_byte(c).ok_or_else(|| cannot(c, "the Western (1252) code page".into()))?);
            }
            out
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodings_are_recognised_and_written_back_the_same() {
        let sample = "héllo\r\nวันนี้ 日本\r\nend";
        for enc in [Encoding::Utf8, Encoding::Utf8Bom, Encoding::Utf16Le, Encoding::Utf16Be] {
            let bytes = encode(&normalise(sample), enc, LineEnd::Crlf).unwrap();
            let back = decode(&bytes).unwrap();
            assert_eq!(back.encoding, if enc == Encoding::Utf8 { Encoding::Utf8 } else { enc }, "{enc:?}");
            assert_eq!(back.text, "héllo\nวันนี้ 日本\nend");
            assert_eq!(back.line_end, LineEnd::Crlf);
            assert_eq!(encode(&back.text, back.encoding, back.line_end).unwrap(), bytes, "round trip of {enc:?}");
        }
    }

    #[test]
    fn ansi_files_and_their_limits() {
        let bytes = b"caf\xE9 \x93quoted\x94";
        let l = decode_with(bytes, 1252).unwrap();
        assert_eq!(l.encoding, Encoding::Ansi);
        assert_eq!(l.text, "café \u{201C}quoted\u{201D}");
        assert_eq!(encode_with(&l.text, Encoding::Ansi, LineEnd::Lf, 1252).unwrap(), bytes);
        assert!(encode_with("日本", Encoding::Ansi, LineEnd::Lf, 1252).unwrap_err().contains('日'));
        // No look-alike is put in the place of a character the code page doesn't have.
        assert!(encode_with("ａ", Encoding::Ansi, LineEnd::Lf, 1252).is_err());
    }

    #[test]
    fn ansi_means_the_code_page_of_the_pc() {
        // "ไทย" as Thai Windows' older programs write it.
        let bytes = [0xE4, 0xB7, 0xC2];
        let l = decode_with(&bytes, 874).unwrap();
        assert_eq!((l.encoding, l.text.as_str()), (Encoding::Ansi, "ไทย"));
        assert_eq!(encode_with(&l.text, l.encoding, l.line_end, 874).unwrap(), bytes);
        // Thai typed into it still fits.
        assert_eq!(encode_with("ไทย ใหม่", Encoding::Ansi, LineEnd::Lf, 874).unwrap(), [0xE4, 0xB7, 0xC2, 0x20, 0xE3, 0xCB, 0xC1, 0xE8]);
        assert!(encode_with("ไทย é", Encoding::Ansi, LineEnd::Lf, 874).unwrap_err().contains('é'));
    }

    #[test]
    fn saving_what_was_read_never_changes_a_byte() {
        // Every byte but NUL and the line ends, also the ones a code page has no character for.
        let all: Vec<u8> = (1..=255u8).filter(|b| !matches!(b, b'\r' | b'\n')).collect();
        for code_page in [874, 932, 949, 950, 936, 1250, 1251, 1252, 1256] {
            for bytes in [all.clone(), vec![b'a', 0x81], vec![0xFF, b'a', 0x80], vec![0xE4, 0xB7, 0xC2, 0xDB]] {
                if bytes.starts_with(&[0xFF, 0xFE]) {
                    continue;
                }
                let l = decode_with(&bytes, code_page).unwrap();
                assert_eq!(encode_with(&l.text, l.encoding, l.line_end, code_page).unwrap(), bytes, "code page {code_page}, {:?}", l.encoding);
            }
        }
        // A page that can't read a file at all leaves it to 1252.
        let l = decode_with(b"caf\xE9", 99_999).unwrap();
        assert_eq!((l.encoding, l.text.as_str()), (Encoding::Western, "café"));
    }

    #[test]
    fn line_ends_are_counted_and_kept() {
        assert_eq!(decode(b"a\nb\nc").unwrap().line_end, LineEnd::Lf);
        assert_eq!(decode(b"a\r\nb\r\n").unwrap().line_end, LineEnd::Crlf);
        assert_eq!(decode(b"a\rb\rc").unwrap().line_end, LineEnd::Cr);
        // A mix: the majority wins; what is written afterwards is uniform.
        let l = decode(b"a\nb\nc\r\nd").unwrap();
        assert_eq!(l.line_end, LineEnd::Lf);
        assert_eq!(l.text, "a\nb\nc\nd");
        assert_eq!(decode(b"no line ends").unwrap().line_end, LineEnd::Crlf);
        assert_eq!(encode("x\ny", Encoding::Utf8, LineEnd::Cr).unwrap(), b"x\ry");
    }

    #[test]
    fn utf16_without_a_mark_and_binary_files() {
        let mut b = Vec::new();
        for u in "plain text here".encode_utf16() {
            b.extend(u.to_le_bytes());
        }
        let l = decode(&b).unwrap();
        assert_eq!((l.encoding, l.text.as_str()), (Encoding::Utf16Le, "plain text here"));
        assert!(decode(b"MZ\x90\x00\x03\x00\x00\x00binary").is_err());
        assert_eq!(decode(b"").unwrap().text, "");
    }
}
