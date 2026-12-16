//! Saving a marked range of a video (or a sound) as a new MP4. The range is re-encoded, never stream-copied: Media Foundation
//! has no remuxer, so the frames are decoded and written again through [`crate::writer::Mp4Writer`]. When Windows has no
//! H.264 encoder, ffmpeg is asked instead (the program is optional; the path comes from the same setting the player uses).

use crate::readers::{probe, AudioReader, Read, VideoReader, CHANNELS, RATE};
use crate::writer::{default_bitrate, Mp4Writer};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Debug)]
pub struct TrimInfo {
    pub duration_ms: u64,
    pub width: u32,
    pub height: u32,
    pub has_video: bool,
    pub has_audio: bool,
}

/// Save `start_ms..end_ms` of `path` as `dest`, re-encoded. `cancel` is polled between frames; `progress` gets 0..=1.
/// On cancellation or an error the half-made file is removed.
pub fn trim(path: &Path, start_ms: u64, end_ms: u64, dest: &Path, cancel: &AtomicBool, progress: &mut dyn FnMut(f64)) -> Result<TrimInfo, String> {
    let info = probe(path)?;
    if end_ms <= start_ms {
        return Err("The end of the range must come after its start".into());
    }
    if info.duration_ms > 0 && start_ms >= info.duration_ms {
        return Err("The marked start is past the end of the file".into());
    }
    let end_ms = if info.duration_ms > 0 { end_ms.min(info.duration_ms) } else { end_ms };
    if end_ms <= start_ms {
        return Err("The marked range is empty".into());
    }
    match trim_with_mf(path, start_ms, end_ms, dest, cancel, progress) {
        Ok(t) => Ok(t),
        Err(e) if e == "cancelled" => Err(e),
        Err(e) => {
            let _ = std::fs::remove_file(dest);
            if let Some(ff) = crate::ffreader::ffmpeg() {
                trim_with_ffmpeg(&ff, path, start_ms, end_ms, dest, cancel, progress).map_err(|e2| format!("{e}; ffmpeg: {e2}"))
            } else {
                Err(e)
            }
        }
    }
}

fn trim_with_mf(path: &Path, start_ms: u64, end_ms: u64, dest: &Path, cancel: &AtomicBool, progress: &mut dyn FnMut(f64)) -> Result<TrimInfo, String> {
    crate::load::init_thread();
    let p = probe(path)?;
    let video = if p.has_video { Some(VideoReader::open(path)?) } else { None };
    let audio = if p.has_audio { AudioReader::open(path).ok() } else { None };
    let mut writer = if p.has_video {
        Mp4Writer::open(dest, p.width, p.height, p.fps, default_bitrate(p.width, p.height), audio.is_some())?
    } else {
        Mp4Writer::open(dest, 0, 0, 0.0, 0, audio.is_some())?
    };
    let total = (end_ms - start_ms).max(1) as f64;
    let result = (|| -> Result<TrimInfo, String> {
        if let Some(v) = &video {
            v.seek(start_ms);
        }
        if let Some(a) = &audio {
            a.seek(start_ms);
        }
        let mut vnext = next_video(video.as_ref(), start_ms, end_ms)?;
        let mut anext = next_audio(audio.as_ref())?;
        let mut audio_ms = start_ms as f64;
        let (mut video_done, mut audio_done) = (video.is_none(), audio.is_none());
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err("cancelled".into());
            }
            if vnext.is_none() && !video_done {
                vnext = next_video(video.as_ref(), start_ms, end_ms)?;
                video_done = vnext.is_none();
            }
            if anext.is_none() && !audio_done {
                anext = next_audio(audio.as_ref())?;
                audio_done = anext.is_none();
            }
            if vnext.is_none() && anext.is_none() {
                break;
            }
            let take_video = match (&vnext, &anext) {
                (Some(v), Some(_)) => v.ms as f64 <= audio_ms,
                (Some(_), None) => true,
                _ => false,
            };
            if take_video {
                if let Some(f) = vnext.take() {
                    let bgra = fit_frame(&f, p.width, p.height);
                    writer.push_video(f.ms.saturating_sub(start_ms), &bgra)?;
                    progress(((f.ms.saturating_sub(start_ms)) as f64 / total).clamp(0.0, 1.0));
                }
            } else if let Some(block) = anext.take() {
                let remain = end_ms as f64 - audio_ms;
                if remain <= 0.0 {
                    audio_done = true;
                    continue;
                }
                let frames = block.len() / CHANNELS as usize;
                let keep = frames.min((remain * RATE as f64 / 1000.0).ceil() as usize);
                if keep == 0 {
                    audio_done = true;
                    continue;
                }
                writer.push_audio((audio_ms - start_ms as f64).max(0.0) as u64, &block[..keep * CHANNELS as usize])?;
                audio_ms += keep as f64 * 1000.0 / RATE as f64;
                if keep < frames {
                    audio_done = true;
                }
                progress(((audio_ms - start_ms as f64) / total).clamp(0.0, 1.0));
            }
        }
        writer.finish()?;
        let made = probe(dest)?;
        Ok(TrimInfo { duration_ms: made.duration_ms, width: made.width, height: made.height, has_video: made.has_video, has_audio: made.has_audio })
    })();
    if result.is_err() {
        drop(writer);
        let _ = std::fs::remove_file(dest);
    }
    result
}

/// The decoder can hand out a frame padded to a 16-pixel block (a 320 x 180 clip comes back as 320 x 192): copy the
/// visible part into the size the MP4 should have, and fill anything missing with black.
fn fit_frame(f: &crate::readers::Frame, width: u32, height: u32) -> Vec<u8> {
    let mut out = vec![0u8; width as usize * height as usize * 4];
    for px in out.chunks_exact_mut(4) {
        px[3] = 255;
    }
    let rows = height.min(f.height) as usize;
    let cols = width.min(f.width) as usize;
    for y in 0..rows {
        let src = (y * f.width as usize) * 4;
        let dst = (y * width as usize) * 4;
        out[dst..dst + cols * 4].copy_from_slice(&f.bgra[src..src + cols * 4]);
    }
    out
}

fn next_video(video: Option<&VideoReader>, start_ms: u64, end_ms: u64) -> Result<Option<crate::readers::Frame>, String> {
    let Some(v) = video else { return Ok(None) };
    loop {
        match v.read() {
            Read::Item(f) if f.ms + 1 < start_ms => continue,
            Read::Item(f) if f.ms >= end_ms => return Ok(None),
            Read::Item(f) => return Ok(Some(f)),
            Read::End => return Ok(None),
            Read::Error(e) => return Err(e),
        }
    }
}

fn next_audio(audio: Option<&AudioReader>) -> Result<Option<Vec<i16>>, String> {
    let Some(a) = audio else { return Ok(None) };
    match a.read() {
        Read::Item(b) => Ok(Some(b)),
        Read::End => Ok(None),
        Read::Error(e) => Err(e),
    }
}

/// The ffmpeg arguments that re-encode a range: `-ss` before the input (fast seek) and `-t` for how much to write.
pub fn ffmpeg_trim_args(src: &Path, dest: &Path, start_ms: u64, end_ms: u64) -> Vec<String> {
    let secs = |ms: u64| format!("{}.{:03}", ms / 1000, ms % 1000);
    vec![
        "-y".into(),
        "-v".into(),
        "error".into(),
        "-ss".into(),
        secs(start_ms),
        "-i".into(),
        src.to_string_lossy().into_owned(),
        "-t".into(),
        secs(end_ms.saturating_sub(start_ms)),
        "-c:v".into(),
        "libx264".into(),
        "-preset".into(),
        "veryfast".into(),
        "-crf".into(),
        "20".into(),
        "-pix_fmt".into(),
        "yuv420p".into(),
        "-c:a".into(),
        "aac".into(),
        "-b:a".into(),
        "192k".into(),
        "-movflags".into(),
        "+faststart".into(),
        dest.to_string_lossy().into_owned(),
    ]
}

fn trim_with_ffmpeg(ff: &Path, src: &Path, start_ms: u64, end_ms: u64, dest: &Path, cancel: &AtomicBool, progress: &mut dyn FnMut(f64)) -> Result<TrimInfo, String> {
    use std::os::windows::process::CommandExt;
    if let Some(dir) = dest.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let mut c = Command::new(ff);
    c.args(ffmpeg_trim_args(src, dest, start_ms, end_ms)).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).creation_flags(0x0800_0000);
    let mut child = c.spawn().map_err(|e| format!("could not start ffmpeg: {e}"))?;
    loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            let _ = std::fs::remove_file(dest);
            return Err("cancelled".into());
        }
        match child.try_wait().map_err(|e| e.to_string())? {
            Some(s) if s.success() => break,
            Some(_) => {
                let mut err = String::new();
                if let Some(mut e) = child.stderr.take() {
                    let _ = std::io::Read::read_to_string(&mut e, &mut err);
                }
                let _ = std::fs::remove_file(dest);
                return Err(err.trim().lines().last().unwrap_or("ffmpeg failed").to_string());
            }
            None => {
                let done = std::fs::metadata(dest).map(|m| m.len()).unwrap_or(0);
                // ffmpeg writes as it goes; the fraction is a rough size hint (the bitrate is not known up front).
                progress((done as f64 / 4_000_000.0).clamp(0.0, 0.99));
                std::thread::sleep(std::time::Duration::from_millis(150));
            }
        }
    }
    progress(1.0);
    let p = probe(dest)?;
    Ok(TrimInfo { duration_ms: p.duration_ms, width: p.width, height: p.height, has_video: p.has_video, has_audio: p.has_audio })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::readers::{Read, VideoReader};
    use crate::writer::{default_bitrate, Mp4Writer};
    use std::path::PathBuf;

    fn temp_dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("nv_media_trim_{tag}_{}_{}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn make_clip(path: &Path) -> bool {
        let (w, h) = (320u32, 180u32);
        let mut writer = match Mp4Writer::open(path, w, h, 10.0, default_bitrate(w, h), false) {
            Ok(w) => w,
            Err(e) => {
                eprintln!("H.264 encoder unavailable, skipping: {e}");
                return false;
            }
        };
        for i in 0..100u64 {
            let v = i as u8;
            let bgra: Vec<u8> = (0..w as usize * h as usize).flat_map(|_| [v, v, v, 255]).collect();
            writer.push_video(i * 100, &bgra).unwrap();
        }
        writer.finish().unwrap();
        true
    }

    #[test]
    fn a_three_second_range_comes_out_as_three_seconds() {
        let dir = temp_dir("range");
        let src = dir.join("ten.mp4");
        if !make_clip(&src) {
            return;
        }
        let dest = dir.join("trim.mp4");
        let cancel = AtomicBool::new(false);
        let mut seen = Vec::new();
        let info = trim(&src, 2000, 5000, &dest, &cancel, &mut |f| seen.push(f)).unwrap();
        assert!((2800..=3200).contains(&info.duration_ms), "duration {} ms", info.duration_ms);
        assert!(info.has_video);
        assert_eq!((info.width, info.height), (320, 180));
        assert!(seen.iter().any(|f| *f > 0.5), "progress never reached the middle: {seen:?}");

        // The first frame is the colour at about two seconds (value ~20 out of 0..99).
        let vr = VideoReader::open(&dest).unwrap();
        let first = match vr.read() {
            Read::Item(f) => f,
            other => panic!("no first frame: {}", match other { Read::End => "end".into(), Read::Error(e) => e, _ => String::new() }),
        };
        let mean: f32 = first.bgra.chunks_exact(4).map(|p| p[0] as f32).sum::<f32>() / (first.width * first.height) as f32;
        assert!((mean - 20.0).abs() < 45.0, "first frame is {mean}, expected about 20");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_bad_range_is_refused_without_writing() {
        let dir = temp_dir("bad");
        let src = dir.join("ten.mp4");
        if !make_clip(&src) {
            return;
        }
        let dest = dir.join("no.mp4");
        let cancel = AtomicBool::new(false);
        let e = trim(&src, 5000, 5000, &dest, &cancel, &mut |_| {}).unwrap_err();
        assert!(e.to_lowercase().contains("after"), "{e}");
        assert!(!dest.exists());
        let e = trim(&src, 6000, 5000, &dest, &cancel, &mut |_| {}).unwrap_err();
        assert!(e.to_lowercase().contains("after"), "{e}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cancelling_removes_the_part_made_file() {
        let dir = temp_dir("cancel");
        let src = dir.join("ten.mp4");
        if !make_clip(&src) {
            return;
        }
        let dest = dir.join("part.mp4");
        let cancel = AtomicBool::new(true);
        let e = trim(&src, 1000, 5000, &dest, &cancel, &mut |_| {}).unwrap_err();
        assert_eq!(e, "cancelled");
        assert!(!dest.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ffmpeg_arguments_seek_before_the_input_and_write_the_range() {
        let args = ffmpeg_trim_args(Path::new("in.mp4"), Path::new("out.mp4"), 2000, 5000);
        let at = |s: &str| args.iter().position(|a| a == s).unwrap();
        assert!(at("-ss") < at("-i"), "the seek must come before the input: {args:?}");
        assert_eq!(args[at("-ss") + 1], "2.000");
        assert_eq!(args[at("-t") + 1], "3.000");
        assert_eq!(args.last().unwrap(), "out.mp4");
        assert!(args.windows(2).any(|w| w == ["-c:v", "libx264"]));
    }
}
