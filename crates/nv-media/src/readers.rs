//! Source readers: one that hands out video frames as BGRA, one that hands out PCM sound.

use crate::load::{mf, Mf};
use std::cell::Cell;
use std::path::Path;
use windows::core::{Interface, GUID};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;

const VIDEO: u32 = 0xFFFF_FFFC; // MF_SOURCE_READER_FIRST_VIDEO_STREAM
const AUDIO: u32 = 0xFFFF_FFFD; // MF_SOURCE_READER_FIRST_AUDIO_STREAM
const ALL: u32 = 0xFFFF_FFFE; // MF_SOURCE_READER_ALL_STREAMS
const MEDIA_SOURCE: u32 = 0xFFFF_FFFF;
const TICKS_PER_MS: i64 = 10_000;
/// Output sound format: what the sound card gets.
pub const RATE: u32 = 48_000;
pub const CHANNELS: u32 = 2;

#[derive(Clone)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    /// Top-down, 4 bytes a pixel (B, G, R, 255), `width * 4` bytes a row.
    pub bgra: Vec<u8>,
    pub ms: u64,
}

pub enum Read<T> {
    Item(T),
    End,
    Error(String),
}

fn unpack(v: u64) -> (u32, u32) {
    ((v >> 32) as u32, v as u32)
}

#[derive(Clone, Debug)]
pub struct Probed {
    pub duration_ms: u64,
    pub width: u32,
    pub height: u32,
    pub fps: f32,
    pub has_video: bool,
    pub has_audio: bool,
    /// Short name of the codec ("H.264", "AAC", ...): the video stream's, or the audio one's when there is no video.
    pub codec: Option<String>,
}

/// What is in the file, without decoding any of it.
pub fn probe(path: &Path) -> Result<Probed, String> {
    crate::load::init_thread();
    let api = mf()?;
    let r = api.reader(path)?;
    unsafe {
        let duration_ms = r
            .GetPresentationAttribute(MEDIA_SOURCE, &MF_PD_DURATION)
            .ok()
            .and_then(|v: PROPVARIANT| u64::try_from(&v).ok())
            .map(|t| t / TICKS_PER_MS as u64)
            .unwrap_or(0);
        let v = r.GetNativeMediaType(VIDEO, 0).ok();
        let a = r.GetNativeMediaType(AUDIO, 0).ok();
        let has_audio = a.is_some();
        let (width, height) = v.as_ref().and_then(|t| t.GetUINT64(&MF_MT_FRAME_SIZE).ok()).map(unpack).unwrap_or((0, 0));
        // A phone video turned on its side carries the rotation in its header: its size as shown is the other way round.
        let turned = v.as_ref().and_then(|t| t.GetUINT32(&MF_MT_VIDEO_ROTATION).ok()).is_some_and(|d| d % 180 == 90);
        let (width, height) = if turned { (height, width) } else { (width, height) };
        let fps = v.as_ref().and_then(|t| t.GetUINT64(&MF_MT_FRAME_RATE).ok()).map(unpack).filter(|(_, d)| *d > 0).map(|(n, d)| n as f32 / d as f32).unwrap_or(0.0);
        let codec = v.as_ref().and_then(|t| t.GetGUID(&MF_MT_SUBTYPE).ok()).or_else(|| a.as_ref().and_then(|t| t.GetGUID(&MF_MT_SUBTYPE).ok())).and_then(|g| codec_name(&g));
        Ok(Probed { duration_ms, width, height, fps, has_video: v.is_some() && width > 0, has_audio, codec })
    }
}

/// The short name people know for a media subtype: "H.264", "HEVC", "AAC", "MP3", ... A subtype that is not in the table
/// keeps its FOURCC letters ("XYZ0") when they are printable, else has no name.
pub fn codec_name(subtype: &GUID) -> Option<String> {
    let f = subtype.data1.to_le_bytes();
    let known = match &f {
        b"H264" => "H.264",
        b"HEVC" | b"H265" => "HEVC",
        b"AV01" => "AV1",
        b"VP80" => "VP8",
        b"VP90" => "VP9",
        b"MP4V" => "MPEG-4",
        b"MPG1" | b"mpg1" => "MPEG-1",
        b"WMV1" | b"WMV2" | b"WMV3" => "WMV",
        b"WVC1" => "VC-1",
        b"MJPG" => "MJPEG",
        b"apch" | b"apcn" | b"apcs" | b"apco" | b"ap4h" | b"ap4x" => "ProRes",
        b"dvsd" | b"DVSD" | b"dv25" | b"dv50" | b"dvc " => "DV",
        _ => {
            if *subtype == MFVideoFormat_MPEG2 {
                "MPEG-2"
            } else if *subtype == MFAudioFormat_AAC {
                "AAC"
            } else if *subtype == MFAudioFormat_MP3 {
                "MP3"
            } else if *subtype == MFAudioFormat_FLAC {
                "FLAC"
            } else if *subtype == MFAudioFormat_Opus {
                "Opus"
            } else if *subtype == MFAudioFormat_Vorbis {
                "Vorbis"
            } else if *subtype == MFAudioFormat_Dolby_AC3 {
                "AC-3"
            } else if *subtype == MFAudioFormat_WMAudioV8 || *subtype == MFAudioFormat_WMAudioV9 {
                "WMA"
            } else if *subtype == MFAudioFormat_PCM {
                "PCM"
            } else if *subtype == MFAudioFormat_DTS {
                "DTS"
            } else if *subtype == MFAudioFormat_ALAC {
                "ALAC"
            } else if *subtype == MFVideoFormat_H264_ES {
                "H.264" // H.264 in a transport stream: its own subtype, no FOURCC to read
            } else if *subtype == MFVideoFormat_HEVC_ES {
                "HEVC"
            } else {
                return f.iter().all(|b| b.is_ascii_graphic()).then(|| String::from_utf8_lossy(&f).into_owned());
            }
        }
    };
    Some(known.to_string())
}

fn select_only(r: &IMFSourceReader, stream: u32) -> Result<(), String> {
    unsafe {
        r.SetStreamSelection(ALL, false).map_err(|e| e.to_string())?;
        r.SetStreamSelection(stream, true).map_err(|e| e.to_string())
    }
}

fn set_type(api: &Mf, r: &IMFSourceReader, stream: u32, build: impl Fn(&IMFMediaType) -> windows::core::Result<()>) -> Result<(), String> {
    let t = api.media_type()?;
    unsafe {
        build(&t).map_err(|e| e.to_string())?;
        r.SetCurrentMediaType(stream, None, &t).map_err(|e| {
            if e.code().0 as u32 == 0xC00D_5212 {
                "Windows has no decoder for this video's format (10-bit 4:2:2 or HEVC camera files need ffmpeg or the HEVC Video Extensions)".to_string()
            } else {
                format!("no decoder for this stream ({e})")
            }
        })
    }
}

/// (width, height, stride) of the video the reader hands out now; a negative stride means the rows are stored bottom-up.
fn current_layout(r: &IMFSourceReader) -> Result<(u32, u32, i32), String> {
    unsafe {
        let cur = r.GetCurrentMediaType(VIDEO).map_err(|e| e.to_string())?;
        let (width, height) = cur.GetUINT64(&MF_MT_FRAME_SIZE).map(unpack).map_err(|e| e.to_string())?;
        let stride = cur.GetUINT32(&MF_MT_DEFAULT_STRIDE).map(|s| s as i32).unwrap_or(width as i32 * 4);
        Ok((width, height, stride))
    }
}

fn seek_reader(r: &IMFSourceReader, ms: u64) {
    unsafe {
        let _ = r.Flush(ALL);
        let pos = PROPVARIANT::from((ms as i64).saturating_mul(TICKS_PER_MS));
        let none = GUID::zeroed();
        let _ = r.SetCurrentPosition(&none, &pos);
    }
}

pub struct VideoReader {
    r: IMFSourceReader,
    /// The size and row stride the reader delivers now (a stream can change them after a seek: see `refresh_type`).
    width: Cell<u32>,
    height: Cell<u32>,
    stride: Cell<i32>,
    /// The frame read to find out that the graphics decoder works: handed out by the next `read` (a seek drops it).
    first: std::sync::Mutex<Option<Frame>>,
}

/// The size to ask Media Foundation for: the picture shrunk so its long side is at most `max_edge` (0 = as it is), even numbers.
fn fit_edge(w: u32, h: u32, max_edge: u32) -> Option<(u32, u32)> {
    let long = w.max(h);
    if max_edge == 0 || long <= max_edge || w == 0 || h == 0 {
        return None;
    }
    let k = max_edge as f64 / long as f64;
    Some((((w as f64 * k) as u32 & !1).max(2), ((h as f64 * k) as u32 & !1).max(2)))
}

impl VideoReader {
    /// Full size, decoded in software (stills and the seek-bar pictures: one frame each, no need for the graphics card).
    pub fn open(path: &Path) -> Result<VideoReader, String> {
        Self::open_with(path, false, 0)
    }

    /// For playing: the graphics card decodes and scales (a 4K clip at 60 frames a second is out of reach of the CPU
    /// decoder), the CPU path is the fallback. `max_edge` is the longest side wanted (0 = the clip's own size).
    pub fn open_for_playback(path: &Path, max_edge: u32) -> Result<VideoReader, String> {
        match Self::open_with(path, true, max_edge) {
            Ok(v) => {
                // The graphics path can open and then fail on the first frame (a codec its decoder lacks): find out now.
                match v.read() {
                    Read::Item(f) => {
                        *v.first.lock().unwrap() = Some(f);
                        return Ok(v);
                    }
                    Read::End => return Ok(v),
                    Read::Error(_) => {}
                }
            }
            Err(_) => {}
        }
        Self::open_with(path, false, 0)
    }

    fn open_with(path: &Path, gpu: bool, max_edge: u32) -> Result<VideoReader, String> {
        let api = mf()?;
        let r = api.reader_with(path, gpu)?;
        select_only(&r, VIDEO)?;
        let native = unsafe { r.GetNativeMediaType(VIDEO, 0).ok().and_then(|t| t.GetUINT64(&MF_MT_FRAME_SIZE).ok()).map(unpack).unwrap_or((0, 0)) };
        // Only the graphics path can shrink while converting; the CPU one refuses a size that differs from the clip's.
        let size = if gpu { fit_edge(native.0, native.1, max_edge) } else { None };
        let build = |size: Option<(u32, u32)>| {
            move |t: &IMFMediaType| -> windows::core::Result<()> {
                unsafe {
                    t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
                    t.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
                    if let Some((w, h)) = size {
                        t.SetUINT64(&MF_MT_FRAME_SIZE, ((w as u64) << 32) | h as u64)?;
                    }
                }
                Ok(())
            }
        };
        if size.is_none() || set_type(api, &r, VIDEO, build(size)).is_err() {
            set_type(api, &r, VIDEO, build(None))?;
        }
        let (width, height, stride) = current_layout(&r)?;
        Ok(VideoReader { r, width: Cell::new(width), height: Cell::new(height), stride: Cell::new(stride), first: std::sync::Mutex::new(None) })
    }

    /// The decoder may announce a new output type after a seek (another stride, another size): read it again, or the rows of
    /// the next frames are cut in the wrong place and the picture comes out as coloured stripes.
    fn refresh_type(&self) {
        if let Ok((w, h, s)) = current_layout(&self.r) {
            self.width.set(w);
            self.height.set(h);
            self.stride.set(s);
        }
    }

    pub fn seek(&self, ms: u64) {
        *self.first.lock().unwrap() = None;
        seek_reader(&self.r, ms);
    }

    /// The next frame. Stream-tick gaps and format changes are skipped over.
    pub fn read(&self) -> Read<Frame> {
        if let Some(f) = self.first.lock().unwrap().take() {
            return Read::Item(f);
        }
        loop {
            let (mut flags, mut ts, mut sample) = (0u32, 0i64, None);
            if let Err(e) = unsafe { self.r.ReadSample(VIDEO, 0, None, Some(&mut flags), Some(&mut ts), Some(&mut sample)) } {
                return Read::Error(e.to_string());
            }
            if flags & MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0 as u32 != 0 {
                self.refresh_type();
            }
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                return Read::End;
            }
            let Some(sample) = sample else { continue };
            return match self.copy(&sample, (ts.max(0) / TICKS_PER_MS) as u64) {
                Ok(f) => Read::Item(f),
                Err(e) => Read::Error(e),
            };
        }
    }

    fn copy(&self, sample: &IMFSample, ms: u64) -> Result<Frame, String> {
        unsafe {
            let buf = sample.ConvertToContiguousBuffer().map_err(|e| e.to_string())?;
            let (w, h) = (self.width.get() as usize, self.height.get() as usize);
            let mut out: Vec<u8> = Vec::with_capacity(w * h * 4);
            // A buffer that knows its own pitch says exactly where each row starts (the pitch can be wider than the picture,
            // and negative when the rows are stored bottom-up): the only way that never guesses.
            let mut done = false;
            if let Ok(b2) = buf.cast::<IMF2DBuffer>() {
                let (mut scan0, mut pitch) = (std::ptr::null_mut::<u8>(), 0i32);
                if b2.Lock2D(&mut scan0, &mut pitch).is_ok() {
                    if !scan0.is_null() && pitch.unsigned_abs() as usize >= w * 4 {
                        for y in 0..h {
                            out.extend_from_slice(std::slice::from_raw_parts(scan0.offset(y as isize * pitch as isize), w * 4));
                        }
                        done = true;
                    }
                    let _ = b2.Unlock2D();
                }
            }
            if !done {
                out.clear();
                let (mut p, mut max, mut cur) = (std::ptr::null_mut::<u8>(), 0u32, 0u32);
                buf.Lock(&mut p, Some(&mut max), Some(&mut cur)).map_err(|e| e.to_string())?;
                let cur = cur as usize;
                let declared = self.stride.get();
                let mut stride = declared.unsigned_abs().max(w as u32 * 4) as usize;
                // The declared stride does not fit this buffer: if the length is a whole number of rows, that is the real one.
                if cur < stride * h - (stride - w * 4) && h > 0 && cur % h == 0 && cur / h >= w * 4 {
                    stride = cur / h;
                }
                if cur >= stride * h - (stride - w * 4) {
                    for y in 0..h {
                        let src_row = if declared < 0 { h - 1 - y } else { y };
                        out.extend_from_slice(std::slice::from_raw_parts(p.add(src_row * stride), w * 4));
                    }
                } else {
                    out.resize(w * h * 4, 0);
                }
                let _ = buf.Unlock();
            }
            for px in out.chunks_exact_mut(4) {
                px[3] = 255;
            }
            Ok(Frame { width: w as u32, height: h as u32, bgra: out, ms })
        }
    }
}

pub struct AudioReader {
    r: IMFSourceReader,
}

impl AudioReader {
    pub fn open(path: &Path) -> Result<AudioReader, String> {
        let api = mf()?;
        let r = api.reader(path)?;
        select_only(&r, AUDIO)?;
        set_type(api, &r, AUDIO, |t| unsafe {
            t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
            t.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM)?;
            t.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, CHANNELS)?;
            t.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, RATE)?;
            t.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
            t.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, CHANNELS * 2)?;
            t.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, RATE * CHANNELS * 2)
        })?;
        Ok(AudioReader { r })
    }

    pub fn seek(&self, ms: u64) {
        seek_reader(&self.r, ms);
    }

    /// The next block of 16-bit stereo samples.
    pub fn read(&self) -> Read<Vec<i16>> {
        loop {
            let (mut flags, mut sample) = (0u32, None);
            if let Err(e) = unsafe { self.r.ReadSample(AUDIO, 0, None, Some(&mut flags), None, Some(&mut sample)) } {
                return Read::Error(e.to_string());
            }
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                return Read::End;
            }
            let Some(sample) = sample else { continue };
            unsafe {
                let Ok(buf) = sample.ConvertToContiguousBuffer() else { continue };
                let (mut p, mut cur) = (std::ptr::null_mut::<u8>(), 0u32);
                if buf.Lock(&mut p, None, Some(&mut cur)).is_err() {
                    continue;
                }
                let n = cur as usize / 2;
                let mut out = vec![0i16; n];
                std::ptr::copy_nonoverlapping(p as *const i16, out.as_mut_ptr(), n);
                let _ = buf.Unlock();
                return Read::Item(out);
            }
        }
    }
}

/// A still picture of a video: a frame a little way in (the very first one is often black). Straight from a seek, so it costs
/// one key frame of decoding.
pub fn poster_frame(path: &Path) -> Result<Frame, String> {
    crate::load::init_thread();
    let p = probe(path)?;
    if !p.has_video {
        return Err("no picture in this file".into());
    }
    let vr = VideoReader::open(path)?;
    let at = (p.duration_ms / 10).min(3000);
    if at > 0 {
        vr.seek(at);
    }
    for _ in 0..4 {
        match vr.read() {
            Read::Item(f) => return Ok(f),
            Read::End => break,
            Read::Error(e) => return Err(e),
        }
    }
    vr.seek(0);
    match vr.read() {
        Read::Item(f) => Ok(f),
        _ => Err("could not decode a picture from this video".into()),
    }
}

/// Lowest / highest sample per channel in `cols` columns across a whole sound file: `peaks[channel][col] = (min, max)`.
/// Up to 15 minutes are decoded through; longer files are sampled in short windows so a long recording still draws in
/// a few seconds.
pub fn audio_peaks(path: &Path, cols: usize) -> Result<Vec<Vec<(f32, f32)>>, String> {
    crate::load::init_thread();
    let p = probe(path)?;
    if !p.has_audio {
        return Err("no sound in this file".into());
    }
    let ar = AudioReader::open(path)?;
    let ch = CHANNELS as usize;
    let mut out = vec![vec![(0.0f32, 0.0f32); cols]; ch];
    let dur = p.duration_ms.max(1);
    let mut feed = |col: usize, block: &[i16]| {
        for fr in block.chunks_exact(ch) {
            for c in 0..ch {
                let v = fr[c] as f32 / 32768.0;
                let o = &mut out[c][col.min(cols - 1)];
                o.0 = o.0.min(v);
                o.1 = o.1.max(v);
            }
        }
    };
    if dur <= 15 * 60 * 1000 {
        let mut pos_frames = 0u64;
        let total = dur * RATE as u64 / 1000;
        loop {
            match ar.read() {
                Read::Item(b) => {
                    // Blocks are short (about 20 ms): each goes to the column its first frame falls in.
                    let col = (pos_frames as u128 * cols as u128 / total.max(1) as u128) as usize;
                    feed(col, &b);
                    pos_frames += (b.len() / ch) as u64;
                }
                _ => break,
            }
        }
    } else {
        for col in 0..cols {
            ar.seek(dur * col as u64 / cols as u64);
            for _ in 0..3 {
                if let Read::Item(b) = ar.read() {
                    feed(col, &b);
                }
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fourcc(s: &[u8; 4]) -> GUID {
        GUID { data1: u32::from_le_bytes(*s), data2: 0, data3: 0x0010, data4: [0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71] }
    }

    #[test]
    fn codec_names_are_the_ones_people_know() {
        for (f, want) in [(b"H264", "H.264"), (b"HEVC", "HEVC"), (b"H265", "HEVC"), (b"AV01", "AV1"), (b"VP80", "VP8"), (b"VP90", "VP9"), (b"MP4V", "MPEG-4"), (b"WMV3", "WMV"), (b"WVC1", "VC-1"), (b"MJPG", "MJPEG"), (b"apcn", "ProRes"), (b"dvsd", "DV")] {
            assert_eq!(codec_name(&fourcc(f)).as_deref(), Some(want), "{f:?}");
        }
        assert_eq!(codec_name(&MFVideoFormat_MPEG2).as_deref(), Some("MPEG-2"));
        assert_eq!(codec_name(&MFVideoFormat_H264_ES).as_deref(), Some("H.264"), "a transport stream's H.264");
        assert_eq!(codec_name(&MFVideoFormat_HEVC_ES).as_deref(), Some("HEVC"), "not its FOURCC letters HEVS");
        for (g, want) in [(MFAudioFormat_AAC, "AAC"), (MFAudioFormat_MP3, "MP3"), (MFAudioFormat_FLAC, "FLAC"), (MFAudioFormat_Opus, "Opus"), (MFAudioFormat_Vorbis, "Vorbis"), (MFAudioFormat_Dolby_AC3, "AC-3"), (MFAudioFormat_WMAudioV9, "WMA"), (MFAudioFormat_PCM, "PCM")] {
            assert_eq!(codec_name(&g).as_deref(), Some(want));
        }
        assert_eq!(codec_name(&fourcc(b"XYZ0")).as_deref(), Some("XYZ0"), "an unknown FOURCC keeps its letters");
        assert_eq!(codec_name(&GUID::from_u128(0x1234)), None, "a number with nothing to say has no name");
    }
}
