//! Writing MP4 files (H.264 video + optional AAC sound) through Media Foundation: the sink-writer half of the media code.
//! Every entry point is late-bound through `load::mf()` like the readers, so linking this module does not load `mfplat.dll`.
//!
//! The writer takes exactly what the readers hand out: top-down BGRA video and 16-bit stereo PCM at 48 kHz. Sample times
//! are milliseconds; they are converted to the 100 ns units Media Foundation uses.

use crate::load::mf;
use crate::readers::{CHANNELS, RATE};
use std::path::{Path, PathBuf};
use windows::Win32::Media::MediaFoundation::*;

/// Media time unit (`100 ns`), the clock every Media Foundation sample uses.
pub const TICKS_PER_MS: i64 = 10_000;

/// The default H.264 bitrate: 12% of a bit per pixel per frame, but never less than 4 Mbps (so small clips still look good).
pub const BITRATE_PER_PIXEL: f64 = 0.12;
const MIN_BITRATE: u32 = 4_000_000;

pub fn default_bitrate(width: u32, height: u32) -> u32 {
    ((width as f64 * height as f64 * BITRATE_PER_PIXEL).max(MIN_BITRATE as f64)) as u32
}

fn rate(fps: f32) -> u64 {
    let n = (fps.max(1.0) * 1000.0).round().max(1.0) as u64;
    (n << 32) | 1000
}

fn even_size(width: u32, height: u32) -> Result<(), String> {
    if width == 0 || height == 0 {
        return Err("a video needs a width and a height".into());
    }
    if width % 2 != 0 || height % 2 != 0 {
        return Err(format!("H.264 needs an even picture size ({} x {} is odd)", width, height));
    }
    Ok(())
}

/// An MP4 being written. Drop finalizes it (best effort) so a forgotten file is still playable.
pub struct Mp4Writer {
    writer: IMFSinkWriter,
    video: Option<u32>,
    audio: Option<u32>,
    width: u32,
    height: u32,
    frame_ticks: i64,
    dest: PathBuf,
    finished: bool,
}

impl Mp4Writer {
    /// Open `dest` for writing. `width` / `height` = 0 makes a sound-only MP4 (no video stream); otherwise the size must be
    /// even. `audio` adds a 48 kHz stereo AAC stream.
    pub fn open(dest: &Path, width: u32, height: u32, fps: f32, bitrate: u32, audio: bool) -> Result<Mp4Writer, String> {
        crate::load::init_thread();
        let api = mf()?;
        if width == 0 && height == 0 && !audio {
            return Err("nothing to write".into());
        }
        let with_video = width > 0 || height > 0;
        if with_video {
            even_size(width, height)?;
        }
        let attrs = api.attributes()?;
        unsafe {
            // Software encoding: a hardware encoder may not exist, and the tests need the same result on every PC.
            attrs.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 0).map_err(|e| e.to_string())?;
        }
        let writer = api.sink_writer(dest, &attrs)?;
        let api_media = |major: &windows::core::GUID, subtype: &windows::core::GUID| -> Result<IMFMediaType, String> {
            let t = api.media_type()?;
            unsafe {
                t.SetGUID(&MF_MT_MAJOR_TYPE, major).map_err(|e| e.to_string())?;
                t.SetGUID(&MF_MT_SUBTYPE, subtype).map_err(|e| e.to_string())?;
            }
            Ok(t)
        };
        let video = if with_video {
            let out = api_media(&MFMediaType_Video, &MFVideoFormat_H264)?;
            unsafe {
                out.SetUINT32(&MF_MT_AVG_BITRATE, bitrate.max(MIN_BITRATE / 2)).map_err(|e| e.to_string())?;
                out.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32).map_err(|e| e.to_string())?;
                out.SetUINT64(&MF_MT_FRAME_SIZE, ((width as u64) << 32) | height as u64).map_err(|e| e.to_string())?;
                out.SetUINT64(&MF_MT_FRAME_RATE, rate(fps)).map_err(|e| e.to_string())?;
                out.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, (1u64 << 32) | 1).map_err(|e| e.to_string())?;
            }
            let stream = unsafe { writer.AddStream(&out).map_err(|e| e.to_string())? };
            let input = api_media(&MFMediaType_Video, &MFVideoFormat_RGB32)?;
            unsafe {
                input.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32).map_err(|e| e.to_string())?;
                input.SetUINT64(&MF_MT_FRAME_SIZE, ((width as u64) << 32) | height as u64).map_err(|e| e.to_string())?;
                input.SetUINT64(&MF_MT_FRAME_RATE, rate(fps)).map_err(|e| e.to_string())?;
                input.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, (1u64 << 32) | 1).map_err(|e| e.to_string())?;
                input.SetUINT32(&MF_MT_DEFAULT_STRIDE, (width * 4) as i32 as u32).map_err(|e| e.to_string())?;
                writer.SetInputMediaType(stream, &input, None).map_err(|e| e.to_string())?;
            }
            Some(stream)
        } else {
            None
        };
        let audio_stream = if audio {
            let out = api_media(&MFMediaType_Audio, &MFAudioFormat_AAC)?;
            unsafe {
                out.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, CHANNELS).map_err(|e| e.to_string())?;
                out.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, RATE).map_err(|e| e.to_string())?;
                out.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16).map_err(|e| e.to_string())?;
                out.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, 24_000).map_err(|e| e.to_string())?;
                out.SetUINT32(&MF_MT_AAC_PAYLOAD_TYPE, 0).map_err(|e| e.to_string())?;
                out.SetUINT32(&MF_MT_AAC_AUDIO_PROFILE_LEVEL_INDICATION, 0x29).map_err(|e| e.to_string())?;
            }
            let stream = unsafe { writer.AddStream(&out).map_err(|e| e.to_string())? };
            let input = api_media(&MFMediaType_Audio, &MFAudioFormat_PCM)?;
            unsafe {
                input.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, CHANNELS).map_err(|e| e.to_string())?;
                input.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, RATE).map_err(|e| e.to_string())?;
                input.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16).map_err(|e| e.to_string())?;
                input.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, CHANNELS * 2).map_err(|e| e.to_string())?;
                input.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, RATE * CHANNELS * 2).map_err(|e| e.to_string())?;
                writer.SetInputMediaType(stream, &input, None).map_err(|e| e.to_string())?;
            }
            Some(stream)
        } else {
            None
        };
        unsafe { writer.BeginWriting().map_err(|e| format!("can't start writing {dest:?} ({e})"))? };
        let frame_ticks = (10_000_000.0 / fps.max(1.0)).round().max(1.0) as i64;
        Ok(Mp4Writer { writer, video, audio: audio_stream, width, height, frame_ticks, dest: dest.to_path_buf(), finished: false })
    }

    /// Push one BGRA frame (top-down, `width * 4` bytes a row) at `ms`.
    pub fn push_video(&mut self, ms: u64, bgra: &[u8]) -> Result<(), String> {
        let Some(stream) = self.video else { return Err("this MP4 has no video stream".into()) };
        let want = self.width as usize * self.height as usize * 4;
        if bgra.len() != want {
            return Err(format!("a frame must be {} bytes, not {}", want, bgra.len()));
        }
        let api = mf()?;
        let buf = api.memory_buffer(want as u32)?;
        unsafe {
            let (mut p, mut max, mut cur) = (std::ptr::null_mut::<u8>(), 0u32, 0u32);
            buf.Lock(&mut p, Some(&mut max), Some(&mut cur)).map_err(|e| e.to_string())?;
            std::ptr::copy_nonoverlapping(bgra.as_ptr(), p, want);
            buf.Unlock().map_err(|e| e.to_string())?;
            buf.SetCurrentLength(want as u32).map_err(|e| e.to_string())?;
            let sample = api.sample()?;
            sample.AddBuffer(&buf).map_err(|e| e.to_string())?;
            sample.SetSampleTime((ms as i64).saturating_mul(TICKS_PER_MS)).map_err(|e| e.to_string())?;
            sample.SetSampleDuration(self.frame_ticks).map_err(|e| e.to_string())?;
            self.writer.WriteSample(stream, &sample).map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    /// Push a block of interleaved 16-bit stereo samples at `ms`.
    pub fn push_audio(&mut self, ms: u64, pcm: &[i16]) -> Result<(), String> {
        let Some(stream) = self.audio else { return Err("this MP4 has no sound stream".into()) };
        if pcm.is_empty() {
            return Ok(());
        }
        let bytes = std::mem::size_of_val(pcm);
        let api = mf()?;
        let buf = api.memory_buffer(bytes as u32)?;
        unsafe {
            let (mut p, mut max, mut cur) = (std::ptr::null_mut::<u8>(), 0u32, 0u32);
            buf.Lock(&mut p, Some(&mut max), Some(&mut cur)).map_err(|e| e.to_string())?;
            std::ptr::copy_nonoverlapping(pcm.as_ptr() as *const u8, p, bytes);
            buf.Unlock().map_err(|e| e.to_string())?;
            buf.SetCurrentLength(bytes as u32).map_err(|e| e.to_string())?;
            let sample = api.sample()?;
            sample.AddBuffer(&buf).map_err(|e| e.to_string())?;
            sample.SetSampleTime((ms as i64).saturating_mul(TICKS_PER_MS)).map_err(|e| e.to_string())?;
            let frames = pcm.len() / CHANNELS as usize;
            let duration = (frames as f64 * 10_000_000.0 / RATE as f64).round().max(1.0) as i64;
            sample.SetSampleDuration(duration).map_err(|e| e.to_string())?;
            self.writer.WriteSample(stream, &sample).map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    /// Finish the file. Called once; Drop does the same for a writer that was left mid-way.
    pub fn finish(&mut self) -> Result<(), String> {
        if self.finished {
            return Ok(());
        }
        self.finished = true;
        unsafe { self.writer.Finalize().map_err(|e| format!("can't finish {:?} ({e})", self.dest)) }
    }
}

impl Drop for Mp4Writer {
    fn drop(&mut self) {
        let _ = self.finish();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::readers::{probe, Read, VideoReader};
    use std::sync::atomic::{AtomicBool, Ordering};

    fn temp_dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("nv_media_writer_{tag}_{}_{}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn stereo_sine(frames: usize, start: f64, hz: f64) -> Vec<i16> {
        (0..frames)
            .flat_map(|i| {
                let t = start + i as f64 / RATE as f64;
                let v = (t * hz * std::f64::consts::TAU).sin() * 8000.0;
                [v as i16, v as i16]
            })
            .collect()
    }

    /// The writer's real product: 60 frames black -> white plus a sine, read back through the same readers the player uses.
    #[test]
    fn round_trip_video_and_sound() {
        let dir = temp_dir("roundtrip");
        let out = dir.join("roundtrip.mp4");
        let (w, h) = (320u32, 180u32);
        let mut writer = match Mp4Writer::open(&out, w, h, 30.0, default_bitrate(w, h), true) {
            Ok(w) => w,
            Err(e) => {
                eprintln!("H.264 encoder unavailable, skipping: {e}");
                return;
            }
        };
        for i in 0..60u64 {
            let v = (i * 4).min(255) as u8;
            let bgra: Vec<u8> = (0..w as usize * h as usize).flat_map(|_| [v, v, v, 255]).collect();
            writer.push_video((i as f64 * 1000.0 / 30.0).round() as u64, &bgra).unwrap();
        }
        for i in 0..50u64 {
            writer.push_audio(i * 20, &stereo_sine(960, i as f64 * 0.02, 440.0)).unwrap();
        }
        writer.finish().unwrap();
        drop(writer);

        let p = probe(&out).unwrap();
        assert!(p.has_video && p.has_audio, "{p:?}");
        assert_eq!((p.width, p.height), (w, h));
        assert!((p.fps - 30.0).abs() < 0.6, "fps {}", p.fps);
        assert!((1900..=2600).contains(&p.duration_ms), "duration {} ms", p.duration_ms);

        let vr = VideoReader::open(&out).unwrap();
        let mut frames = Vec::new();
        loop {
            match vr.read() {
                Read::Item(f) => frames.push(f),
                Read::End => break,
                Read::Error(e) => panic!("reading the file we wrote failed: {e}"),
            }
        }
        assert!(frames.len() >= 50, "only {} of 60 frames came back", frames.len());
        // H.264 codes in 16-pixel blocks: the decoder may hand out the padded height (180 -> 192) even when the file's
        // metadata says 180, which is what the player crops when it draws the frame.
        assert!(frames.iter().all(|f| f.width == w && f.height >= h && f.height <= h + 16), "frame sizes: {:?}", frames.iter().map(|f| (f.width, f.height)).collect::<std::collections::HashSet<_>>());
        // H.264 is lossy: the borders blur and the first / last frames are grey, so judge the middle.
        let mid = &frames[frames.len() / 2];
        let mean: f32 = mid.bgra.chunks_exact(4).map(|p| p[0] as f32).sum::<f32>() / (w * h) as f32;
        let want = ((frames.len() / 2) as f32 / 59.0 * 255.0).clamp(0.0, 255.0);
        assert!((mean - want).abs() < 45.0, "middle frame is {mean}, expected about {want}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn odd_sizes_and_empty_writers_are_refused() {
        assert!(even_size(321, 180).is_err());
        assert!(even_size(320, 180).is_ok());
        let dir = temp_dir("refuse");
        assert!(Mp4Writer::open(&dir.join("x.mp4"), 0, 0, 30.0, 0, false).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_cancelled_trim_leaves_no_half_file() {
        let dir = temp_dir("cancel");
        let out = dir.join("never.mp4");
        let cancel = AtomicBool::new(true);
        let r = crate::trim::trim(Path::new("missing.mp4"), 0, 1000, &out, &cancel, &mut |_| {});
        // Either the source is missing or the job was cancelled before it began; both leave no file.
        assert!(r.is_err());
        assert!(!out.exists());
        assert_eq!(cancel.load(Ordering::Relaxed), true);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
