//! ffmpeg as the helper for what Windows cannot decode (10-bit 4:2:2 camera video, MXF, odd containers): a picture of the
//! clip for thumbnails and the viewer, and a small playable copy ("proxy") made in the background and kept in a cache.
//! Optional: without ffmpeg these files get a clear message instead.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;

static CONFIGURED: Mutex<String> = Mutex::new(String::new());

/// The path from Settings (may be empty): set at start and whenever the settings change.
pub fn configure(path: &str) {
    *CONFIGURED.lock().unwrap() = path.trim().trim_matches('"').to_string();
}

/// ffmpeg.exe: the configured path, else PATH, the WinGet links folder and the usual install folders.
pub fn find() -> Option<PathBuf> {
    let c = CONFIGURED.lock().unwrap().clone();
    if !c.is_empty() && Path::new(&c).is_file() {
        return Some(PathBuf::from(c));
    }
    let mut places: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).map(|d| d.join("ffmpeg.exe")).collect()).unwrap_or_default();
    // (Not the portable data folder: the real one, where WinGet puts its links.)
    if let Some(l) = std::env::var_os("NUVIEWER_REAL_LOCALAPPDATA").or_else(|| std::env::var_os("LOCALAPPDATA")) {
        places.push(PathBuf::from(l).join("Microsoft").join("WinGet").join("Links").join("ffmpeg.exe"));
    }
    for var in ["ProgramFiles", "ProgramFiles(x86)"] {
        if let Some(p) = std::env::var_os(var) {
            places.push(PathBuf::from(p).join("ffmpeg").join("bin").join("ffmpeg.exe"));
        }
    }
    places.push(PathBuf::from(r"C:\ffmpeg\bin\ffmpeg.exe"));
    places.into_iter().find(|p| p.is_file())
}

/// Raw `.pcm` has no header: say what it is (16-bit little-endian stereo, CD rate is the usual guess).
fn pre_input(src: &Path) -> Vec<&'static str> {
    if src.extension().is_some_and(|e| e.eq_ignore_ascii_case("pcm")) {
        vec!["-f", "s16le", "-ar", "44100", "-ac", "2"]
    } else {
        Vec::new()
    }
}

fn quiet(c: &mut Command) -> &mut Command {
    use std::os::windows::process::CommandExt;
    c.stdin(Stdio::null()).stderr(Stdio::piped()).creation_flags(0x0800_0000)
}

/// One picture of the clip (a second in, or the first frame for a short one), as a JPEG-decoded image.
pub fn poster(src: &Path) -> Result<nv_codecs::Image, String> {
    let ff = find().ok_or("this video needs the ffmpeg add-on (Windows has no decoder for it); the add-on is not installed")?;
    // A clip with an alpha channel keeps it: a PNG, not a JPEG.
    if nv_media::has_alpha(src) == Some(true) {
        for ss in ["1", "0"] {
            let mut c = Command::new(&ff);
            c.args(["-v", "error", "-ss", ss, "-i"]).arg(src).args(["-frames:v", "1", "-vf", "scale='min(1920,iw)':-2,format=rgba", "-f", "image2pipe", "-vcodec", "png", "-compression_level", "1", "-"]).stdout(Stdio::piped());
            let out = quiet(&mut c).output().map_err(|e| e.to_string())?;
            if out.status.success() && out.stdout.len() > 64 {
                let mut dec = png::Decoder::new(std::io::Cursor::new(&out.stdout));
                dec.set_transformations(png::Transformations::EXPAND);
                let mut r = dec.read_info().map_err(|e| e.to_string())?;
                let mut buf = vec![0u8; r.output_buffer_size().ok_or("picture too large")?];
                let info = r.next_frame(&mut buf).map_err(|e| e.to_string())?;
                if info.bit_depth == png::BitDepth::Eight && info.color_type == png::ColorType::Rgba {
                    buf.truncate(info.buffer_size());
                    return Ok(nv_codecs::Image::new(info.width, info.height, buf));
                }
            }
        }
    }
    for ss in ["1", "0"] {
        let mut c = Command::new(&ff);
        c.args(["-v", "error", "-ss", ss, "-i"]).arg(src).args(["-frames:v", "1", "-vf", "scale='min(1920,iw)':-2", "-f", "image2pipe", "-vcodec", "mjpeg", "-q:v", "3", "-"]).stdout(Stdio::piped());
        let out = quiet(&mut c).output().map_err(|e| e.to_string())?;
        if out.status.success() && out.stdout.len() > 200 {
            return nv_codecs::decode_jpeg(&out.stdout);
        }
    }
    Err("ffmpeg could not read a picture from this clip".into())
}

/// Where the playable copy of `src` is kept.
pub fn proxy_path(src: &Path) -> PathBuf {
    let meta = std::fs::metadata(src).ok();
    let (size, mtime) = meta.map(|m| (m.len(), m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0))).unwrap_or((0, 0));
    let mut h: u64 = 0xCBF2_9CE4_8422_2325;
    for b in src.to_string_lossy().to_lowercase().bytes().chain(size.to_le_bytes()).chain(mtime.to_le_bytes()) {
        h = (h ^ b as u64).wrapping_mul(0x0100_0000_01B3);
    }
    nv_codecs::cachedir::dir("proxy").join(format!("{h:016x}.mp4"))
}

/// Make the playable copy: 720p H.264 + AAC (a sound: AAC only), which every Windows can play. HDR (HDR10 / HLG) is
/// tone-mapped to SDR here, other video is converted to BT.709 limited range and tagged, so colours are right in the player.
/// Written to a `.part` file and renamed when whole, so a half-made copy is never taken for a finished one. `keep_going`
/// is polled; false kills ffmpeg.
pub fn make_proxy(src: &Path, dest: &Path, keep_going: &dyn Fn() -> bool) -> Result<(), String> {
    let ff = find().ok_or("ffmpeg is not installed")?;
    if let Some(d) = dest.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    let part = dest.with_extension("part.mp4");
    let info = probe(src).ok();
    let mut c = Command::new(&ff);
    c.args(["-y", "-v", "error"]).args(pre_input(src)).arg("-i").arg(src);
    if info.as_ref().is_some_and(|i| !i.has_video) || (info.is_none() && nv_codecs::media::media_kind_of(src) == Some(nv_codecs::media::MediaKind::Audio)) {
        c.args(["-vn", "-c:a", "aac", "-b:a", "256k", "-ar", "48000", "-ac", "2", "-movflags", "+faststart"]);
    } else {
        c.args(["-vf", &proxy_filter(info.as_ref())]).args(["-c:v", "libx264", "-preset", "veryfast", "-crf", "22", "-pix_fmt", "yuv420p", "-colorspace", "bt709", "-color_primaries", "bt709", "-color_trc", "bt709", "-color_range", "tv"]);
        c.args(["-c:a", "aac", "-b:a", "160k", "-ac", "2", "-movflags", "+faststart"]);
    }
    c.arg(&part).stdout(Stdio::null());
    let mut child = quiet(&mut c).spawn().map_err(|e| e.to_string())?;
    loop {
        match child.try_wait().map_err(|e| e.to_string())? {
            Some(s) if s.success() => break,
            Some(_) => {
                let mut err = String::new();
                if let Some(mut s) = child.stderr.take() {
                    let _ = std::io::Read::read_to_string(&mut s, &mut err);
                }
                let _ = std::fs::remove_file(&part);
                return Err(err.trim().lines().last().unwrap_or("ffmpeg failed").to_string());
            }
            None => {
                if !keep_going() {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = std::fs::remove_file(&part);
                    return Err("cancelled".into());
                }
                std::thread::sleep(std::time::Duration::from_millis(150));
            }
        }
    }
    std::fs::rename(&part, dest).map_err(|e| e.to_string())
}

/// Keep the proxy cache under `max_bytes` (oldest first).
pub fn prune_proxies(max_bytes: u64) {
    let Some(dir) = proxy_path(Path::new("x")).parent().map(Path::to_path_buf) else { return };
    let Ok(rd) = std::fs::read_dir(&dir) else { return };
    let mut files: Vec<(std::time::SystemTime, u64, PathBuf)> = rd.flatten().filter_map(|e| e.metadata().ok().map(|m| (m.modified().unwrap_or(std::time::UNIX_EPOCH), m.len(), e.path()))).collect();
    let mut total: u64 = files.iter().map(|f| f.1).sum();
    files.sort_by_key(|f| f.0);
    for (_, size, p) in files {
        if total <= max_bytes {
            break;
        }
        if std::fs::remove_file(&p).is_ok() {
            total = total.saturating_sub(size);
        }
    }
}

// ---- what a clip is: ffprobe ----

/// What ffprobe says about a clip.
#[derive(Clone, Debug)]
pub struct Probe {
    pub width: u32,
    pub height: u32,
    pub fps: f32,
    pub duration_s: f64,
    /// Where the first video frame is on ffmpeg's timeline (ms): 0 for nearly everything.
    pub start_ms: u64,
    pub has_video: bool,
    pub has_audio: bool,
    pub pix_fmt: String,
    pub colour: crate::videocolour::VideoColour,
}

/// ffprobe.exe beside ffmpeg.exe (or on the PATH).
pub fn ffprobe() -> Option<PathBuf> {
    let ff = find()?;
    let side = ff.with_file_name("ffprobe.exe");
    if side.is_file() {
        return Some(side);
    }
    std::env::var_os("PATH").and_then(|p| std::env::split_paths(&p).map(|d| d.join("ffprobe.exe")).find(|p| p.is_file()))
}

fn parse_fraction(s: &str) -> f32 {
    match s.split_once('/') {
        Some((a, b)) => {
            let (a, b) = (a.parse::<f32>().unwrap_or(0.0), b.parse::<f32>().unwrap_or(1.0));
            if b > 0.0 { a / b } else { 0.0 }
        }
        None => s.parse().unwrap_or(0.0),
    }
}

/// Parse `ffprobe -of default=nw=1` output (`key=value` lines; stream keys for the first video stream, `a_` is added by the caller).
pub fn parse_probe(video: &str, audio_count: usize, duration: &str) -> Probe {
    let get = |k: &str| video.lines().find_map(|l| l.strip_prefix(&format!("{k}="))).unwrap_or("").trim().to_string();
    let (w, h) = (get("width").parse().unwrap_or(0), get("height").parse().unwrap_or(0));
    let pix_fmt = get("pix_fmt");
    let bits = get("bits_per_raw_sample").parse::<u8>().ok().filter(|b| *b > 0).unwrap_or_else(|| {
        if pix_fmt.contains("12") {
            12
        } else if pix_fmt.contains("10") {
            10
        } else {
            8
        }
    });
    let fps = {
        let f = parse_fraction(&get("avg_frame_rate"));
        if f > 0.0 { f } else { parse_fraction(&get("r_frame_rate")) }
    };
    Probe {
        width: w,
        height: h,
        fps,
        duration_s: duration.trim().parse().unwrap_or(0.0),
        start_ms: (get("start_time").parse::<f64>().unwrap_or(0.0).max(0.0) * 1000.0).round() as u64,
        has_video: w > 0 && h > 0,
        has_audio: audio_count > 0,
        colour: crate::videocolour::VideoColour::from_probe(&get("color_space"), &get("color_primaries"), &get("color_transfer"), &get("color_range"), w, h, bits),
        pix_fmt,
    }
}

pub fn probe(src: &Path) -> Result<Probe, String> {
    let pr = ffprobe().ok_or("ffprobe not found")?;
    let run = |args: &[&str]| -> Result<String, String> {
        let mut c = Command::new(&pr);
        c.args(["-v", "error"]).args(args).arg(src).stdout(Stdio::piped());
        let out = quiet(&mut c).output().map_err(|e| e.to_string())?;
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    };
    let video = run(&["-select_streams", "v:0", "-show_entries", "stream=width,height,start_time,pix_fmt,bits_per_raw_sample,color_range,color_space,color_transfer,color_primaries,avg_frame_rate,r_frame_rate", "-of", "default=nw=1"])?;
    let audio = run(&["-select_streams", "a", "-show_entries", "stream=index", "-of", "csv=p=0"])?;
    let dur = run(&["-show_entries", "format=duration", "-of", "default=nw=1:nk=1"])?;
    Ok(parse_probe(&video, audio.lines().filter(|l| !l.trim().is_empty()).count(), &dur))
}

static FILTERS: Mutex<Option<String>> = Mutex::new(None);

/// Does this ffmpeg build have the filter (zscale needs libzimg, which the "full" builds have)?
pub fn has_filter(name: &str) -> bool {
    let mut g = FILTERS.lock().unwrap();
    if g.is_none() {
        let text = find()
            .and_then(|ff| {
                let mut c = Command::new(ff);
                c.args(["-hide_banner", "-filters"]).stdout(Stdio::piped());
                quiet(&mut c).output().ok()
            })
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            .unwrap_or_default();
        *g = Some(text);
    }
    g.as_ref().unwrap().lines().any(|l| l.split_whitespace().nth(1) == Some(name))
}

/// The video filter chain of a playable copy: 720p, colours converted to BT.709 (HDR tone-mapped when ffmpeg can).
pub fn proxy_filter(info: Option<&Probe>) -> String {
    let size = "scale=-2:'min(720,ih)'";
    let Some(i) = info else { return format!("{size}:out_color_matrix=bt709:out_range=tv") };
    if i.colour.is_hdr() && has_filter("zscale") && has_filter("tonemap") {
        return format!("zscale=t=linear:npl=100,format=gbrpf32le,zscale=p=bt709,tonemap=tonemap=hable:desat=0,zscale=t=bt709:m=bt709:r=tv,{size}");
    }
    format!("{size}:{}:out_color_matrix=bt709:out_range=tv", i.colour.scale_args().replace(":out_range=full", "").replace("in_color_matrix", "in_color_matrix"))
}

/// One frame of a clip at `ms` as 16-bit RGB numbers (the YUV to RGB step done with the clip's own matrix and range; the
/// transfer curve and primaries are still the clip's). Full size, upright.
pub fn grab_rgb16(src: &Path, ms: u64, colour: &crate::videocolour::VideoColour) -> Result<(u32, u32, Vec<u16>), String> {
    let ff = find().ok_or("ffmpeg is not installed")?;
    let t = format!("{}.{:03}", ms / 1000, ms % 1000);
    let vf = format!("scale={}:flags=accurate_rnd+full_chroma_int+bicubic,format=rgb48be", colour.scale_args());
    let mut c = Command::new(&ff);
    c.args(["-v", "error", "-ss", &t, "-i"]).arg(src).args(["-frames:v", "1", "-vf", &vf, "-c:v", "png", "-compression_level", "1", "-f", "image2pipe", "-"]).stdout(Stdio::piped());
    let out = quiet(&mut c).output().map_err(|e| e.to_string())?;
    if !out.status.success() || out.stdout.len() < 64 {
        return Err(String::from_utf8_lossy(&out.stderr).lines().last().unwrap_or("ffmpeg returned no picture").to_string());
    }
    let mut dec = png::Decoder::new(std::io::Cursor::new(&out.stdout));
    dec.set_transformations(png::Transformations::EXPAND);
    let mut r = dec.read_info().map_err(|e| e.to_string())?;
    let mut buf = vec![0u8; r.output_buffer_size().ok_or("picture too large")?];
    let info = r.next_frame(&mut buf).map_err(|e| e.to_string())?;
    if info.bit_depth != png::BitDepth::Sixteen || info.color_type != png::ColorType::Rgb {
        return Err("ffmpeg did not return 16-bit RGB".into());
    }
    let px: Vec<u16> = buf[..info.buffer_size()].chunks_exact(2).map(|b| u16::from_be_bytes([b[0], b[1]])).collect();
    Ok((info.width, info.height, px))
}

/// Does a pixel format (as ffprobe names it) carry an alpha channel? (A GIF's palette format may, so it counts.)
pub fn pix_fmt_has_alpha(pix_fmt: &str) -> bool {
    let p = pix_fmt.to_ascii_lowercase();
    ["yuva", "rgba", "bgra", "argb", "abgr", "gbrap", "ya8", "ya16", "pal8"].iter().any(|k| p.contains(k))
}

/// The ffmpeg arguments that write one picture file per frame in `format` ("png", "jpg", "webp", "tiff", "bmp", "qoi", "tga").
pub fn frame_codec_args(format: &str, quality: u8, alpha: bool) -> Vec<String> {
    let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<String>>();
    match format {
        "jpg" => {
            // ffmpeg's -q:v runs 2 (best) to 31 (worst): 100 -> 2, 30 -> 20.
            let q = 2 + ((100 - quality.clamp(30, 100) as u32) * 18 / 70);
            vec!["-c:v".into(), "mjpeg".into(), "-q:v".into(), q.to_string(), "-pix_fmt".into(), "yuvj420p".into()]
        }
        "webp" => s(&["-c:v", "libwebp", "-lossless", "1", "-compression_level", "4", "-pix_fmt", if alpha { "bgra" } else { "bgr24" }]),
        "tiff" => s(&["-c:v", "tiff", "-pix_fmt", "rgb24"]),
        "bmp" => s(&["-c:v", "bmp", "-pix_fmt", "bgr24"]),
        "qoi" => s(&["-c:v", "qoi", "-pix_fmt", if alpha { "rgba" } else { "rgb24" }]),
        "tga" => s(&["-c:v", "targa", "-pix_fmt", if alpha { "bgra" } else { "bgr24" }]),
        _ => s(&["-c:v", "png", "-pix_fmt", if alpha { "rgba" } else { "rgb24" }]),
    }
}

/// Write every `every`-th frame of `src` as `dir/<stem>_00001.<ext>` ... Returns how many were written. `progress(done, total)` follows
/// ffmpeg's own count (total 0 = unknown); a `cancel` that turns true kills ffmpeg (what was written stays).
#[allow(clippy::too_many_arguments)]
pub fn extract_frames(src: &Path, dir: &Path, stem: &str, format: &str, ext: &str, quality: u8, every: u32, alpha: bool, total: usize, cancel: &std::sync::atomic::AtomicBool, progress: &mut dyn FnMut(usize, usize)) -> Result<usize, String> {
    use std::io::{BufRead, BufReader};
    use std::sync::atomic::Ordering;
    let ff = find().ok_or("Extracting the frames of a video needs the ffmpeg add-on, which is not installed")?;
    let pattern = dir.join(format!("{stem}_%05d.{ext}"));
    let mut c = Command::new(&ff);
    c.args(["-v", "error", "-nostats", "-progress", "pipe:1", "-y"]).args(pre_input(src)).arg("-i").arg(src).args(["-an", "-sn", "-dn"]);
    if every > 1 {
        c.arg("-vf").arg(format!("select=not(mod(n\\,{every}))"));
    }
    c.args(["-vsync", "0"]).args(frame_codec_args(format, quality, alpha)).args(["-start_number", "1"]).arg(&pattern).stdout(Stdio::piped());
    let mut child = quiet(&mut c).spawn().map_err(|e| format!("ffmpeg could not start: {e}"))?;
    let mut done = 0usize;
    if let Some(out) = child.stdout.take() {
        for line in BufReader::new(out).lines().map_while(Result::ok) {
            if let Some(n) = line.strip_prefix("frame=").and_then(|v| v.trim().parse::<usize>().ok()) {
                done = n;
                progress(n, total);
            }
            if cancel.load(Ordering::Relaxed) {
                let _ = child.kill();
                break;
            }
        }
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    if !status.success() && !cancel.load(Ordering::Relaxed) {
        let mut err = String::new();
        if let Some(mut e) = child.stderr.take() {
            use std::io::Read;
            let _ = e.read_to_string(&mut err);
        }
        let last = err.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("ffmpeg stopped").to_string();
        return Err(format!("ffmpeg could not write the frames as {}: {last}", format.to_uppercase()));
    }
    // The count ffmpeg reports can lag the files by the last write: count what is there.
    let on_disk = std::fs::read_dir(dir).map(|rd| rd.flatten().filter(|e| e.path().extension().is_some_and(|x| x == ext)).count()).unwrap_or(0);
    Ok(on_disk.max(done))
}

/// The loudness outline of a sound ffmpeg can decode: `cols` (min, max) pairs, one channel.
pub fn audio_peaks(src: &Path, cols: usize) -> Result<Vec<Vec<(f32, f32)>>, String> {
    let ff = find().ok_or("ffmpeg is not installed")?;
    let mut c = Command::new(&ff);
    c.args(["-v", "error"]).args(pre_input(src)).arg("-i").arg(src).args(["-vn", "-ac", "1", "-ar", "8000", "-t", "7200", "-f", "s16le", "-"]).stdout(Stdio::piped());
    let out = quiet(&mut c).output().map_err(|e| e.to_string())?;
    let n = out.stdout.len() / 2;
    if n == 0 || cols == 0 {
        return Err("ffmpeg found no sound in this file".into());
    }
    let sample = |i: usize| i16::from_le_bytes([out.stdout[i * 2], out.stdout[i * 2 + 1]]) as f32 / 32768.0;
    let mut v = Vec::with_capacity(cols);
    for col in 0..cols {
        let (a, b) = (col * n / cols, ((col + 1) * n / cols).max(col * n / cols + 1).min(n));
        let (mut lo, mut hi) = (0.0f32, 0.0f32);
        for i in a..b {
            let s = sample(i);
            lo = lo.min(s);
            hi = hi.max(s);
        }
        v.push((lo, hi));
    }
    Ok(vec![v])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probe_output_parses() {
        let v = "width=3840\nheight=2160\nstart_time=0.040000\npix_fmt=yuv420p10le\nbits_per_raw_sample=10\ncolor_range=tv\ncolor_space=bt2020nc\ncolor_transfer=smpte2084\ncolor_primaries=bt2020\navg_frame_rate=30000/1001\nr_frame_rate=30000/1001\n";
        let p = parse_probe(v, 1, "12.5\n");
        assert_eq!((p.width, p.height, p.has_audio), (3840, 2160, true));
        assert!(p.colour.is_hdr());
        assert_eq!(p.colour.bits, 10);
        assert!((p.fps - 29.97).abs() < 0.01);
        assert!((p.duration_s - 12.5).abs() < 1e-6);
        assert_eq!(p.start_ms, 40);
    }
}

static ENCODERS: Mutex<Option<String>> = Mutex::new(None);

/// Does this ffmpeg build have the encoder (`libvpx-vp9` for WebM with transparency)?
pub fn has_encoder(name: &str) -> bool {
    let mut g = ENCODERS.lock().unwrap();
    if g.is_none() {
        let text = find()
            .and_then(|ff| {
                let mut c = Command::new(ff);
                c.args(["-hide_banner", "-encoders"]).stdout(Stdio::piped());
                quiet(&mut c).output().ok()
            })
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            .unwrap_or_default();
        *g = Some(text);
    }
    g.as_ref().unwrap().lines().any(|l| l.split_whitespace().nth(1) == Some(name))
}

/// Encode `count` straight-RGBA frames of `w` x `h` (both even) into a VP9 WebM that keeps the transparency. `frame(i)` gives frame `i`;
/// `cancel` stops early (the partial file is removed). Needs ffmpeg with libvpx-vp9.
pub fn encode_webm_alpha(out: &Path, w: usize, h: usize, fps: f32, count: usize, cancel: &std::sync::atomic::AtomicBool, mut frame: impl FnMut(usize) -> Vec<u8>) -> Result<(), String> {
    use std::io::Write;
    use std::os::windows::process::CommandExt;
    let ff = find().ok_or("ffmpeg is not installed (Settings > Archives & tools says where to get it)")?;
    if !has_encoder("libvpx-vp9") {
        return Err("this ffmpeg has no libvpx-vp9 encoder, which WebM with transparency needs: use a full ffmpeg build (winget install Gyan.FFmpeg)".into());
    }
    let size = format!("{w}x{h}");
    let mut c = Command::new(ff);
    c.args(["-y", "-hide_banner", "-loglevel", "error", "-f", "rawvideo", "-pix_fmt", "rgba", "-s", &size, "-r", &format!("{fps}"), "-i", "-", "-c:v", "libvpx-vp9", "-pix_fmt", "yuva420p", "-auto-alt-ref", "0", "-b:v", "0", "-crf", "24"]).arg(out);
    c.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped()).creation_flags(0x0800_0000);
    let mut child = c.spawn().map_err(|e| format!("could not start ffmpeg: {e}"))?;
    let mut stdin = child.stdin.take().ok_or("ffmpeg gave no input pipe")?;
    let mut failed = None;
    for i in 0..count {
        if cancel.load(std::sync::atomic::Ordering::Relaxed) {
            break;
        }
        if let Err(e) = stdin.write_all(&frame(i)) {
            failed = Some(e.to_string());
            break;
        }
    }
    drop(stdin);
    let output = child.wait_with_output().map_err(|e| e.to_string())?;
    if cancel.load(std::sync::atomic::Ordering::Relaxed) {
        let _ = std::fs::remove_file(out);
        return Err("cancelled".into());
    }
    if !output.status.success() || failed.is_some() {
        let _ = std::fs::remove_file(out);
        return Err(format!("ffmpeg failed: {}{}", failed.unwrap_or_default(), String::from_utf8_lossy(&output.stderr).lines().last().unwrap_or("")));
    }
    Ok(())
}

// ---- still-image ffmpeg encoders (AVIF / JPEG XL / lossy WebP) ----

/// A still format NuViewer itself cannot encode, so ffmpeg does it (see `encode_still`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum StillFormat {
    /// AVIF: quality 1..=100 (mapped to a CRF in `still_args`).
    Avif { quality: u8 },
    /// JPEG XL: Butteraugli distance; 0.0 is lossless.
    Jxl { distance: f32 },
    /// Lossy WebP: quality 0..=100.
    WebpLossy { quality: u8 },
}

/// AVIF quality (1..=100) to encoder CRF: 100 -> 20, 1 -> 55 (linear).
fn avif_crf(quality: u8) -> u32 {
    let q = quality.clamp(1, 100) as u32;
    55 - (q - 1) * 35 / 99
}

/// AVIF output args with `main_svt` choosing the main-track encoder; the alpha track (when
/// `has_alpha`) is always libaom-av1, the only encoder here that takes a gray alpha track.
fn avif_args(quality: u8, has_alpha: bool, main_svt: bool) -> Vec<String> {
    let crf = avif_crf(quality).to_string();
    let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<String>>();
    if has_alpha {
        // AVIF keeps transparency as a second, gray track: split the frame, encode colour and alpha.
        // No AV1 encoder in the full build accepts yuva420p (ffmpeg would silently drop the alpha),
        // so the single-track shape cannot be used. The alpha branch needs explicit BT.601 tagging
        // or libaom-av1 rejects the gray track (CICP identity must not be subsampled).
        let fc = "[0:v]split=2[m][a];[m]format=yuv420p[v0];[a]alphaextract,setparams=range=jpeg:color_primaries=smpte170m:color_trc=smpte170m:colorspace=smpte170m[v1]";
        let mut v = s(&["-f", "avif", "-filter_complex", fc, "-map", "[v0]", "-map", "[v1]"]);
        if main_svt {
            v.extend(s(&["-c:v:0", "libsvtav1", "-preset:v:0", "6", "-crf:v:0", &crf]));
        } else {
            v.extend(s(&["-c:v:0", "libaom-av1", "-cpu-used:v:0", "4", "-crf:v:0", &crf]));
        }
        v.extend(s(&["-c:v:1", "libaom-av1", "-cpu-used:v:1", "4", "-crf:v:1", &crf, "-still-picture", "1"]));
        v
    } else if main_svt {
        s(&["-f", "avif", "-vf", "format=yuv420p", "-c:v", "libsvtav1", "-preset", "6", "-crf", &crf, "-still-picture", "1"])
    } else {
        s(&["-f", "avif", "-vf", "format=yuv420p", "-c:v", "libaom-av1", "-cpu-used", "4", "-crf", &crf, "-still-picture", "1"])
    }
}

/// Output arguments for one still picture (the input side is built by `encode_still`); pure.
/// AVIF gives the preferred libsvtav1 shape: `encode_still` substitutes libaom-av1 where
/// libsvtav1 is missing. `-f` is explicit so a `.part` destination still gets the right muxer.
pub fn still_args(format: &StillFormat, has_alpha: bool) -> Result<Vec<String>, String> {
    let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<String>>();
    match format {
        StillFormat::Avif { quality } => Ok(avif_args(*quality, has_alpha, true)),
        StillFormat::Jxl { distance } => {
            if distance.is_nan() {
                return Err("JPEG XL distance is not a number".into());
            }
            let d = distance.clamp(0.0, 15.0).to_string();
            Ok(s(&["-f", "image2", "-c:v", "libjxl", "-distance", &d, "-effort", "3"]))
        }
        StillFormat::WebpLossy { quality } => {
            let q = (*quality).clamp(0, 100).to_string();
            Ok(s(&["-f", "webp", "-c:v", "libwebp", "-lossless", "0", "-quality", &q, "-compression_level", "4", "-pix_fmt", if has_alpha { "bgra" } else { "bgr24" }]))
        }
    }
}

/// Encode one RGBA picture (`rgba` is `w*h*4` bytes) to `dest_part` with ffmpeg, following the
/// `encode_webm_alpha` pipe pattern. `dest_part` is the caller's `.part` path: it is written,
/// never renamed here (the caller renames it on success) and removed on every failure.
/// Encoder choice: AVIF tries libsvtav1, then libaom-av1 (an alpha track always needs
/// libaom-av1); JXL needs libjxl and lossy WebP needs libwebp.
pub fn encode_still(dest_part: &Path, w: u32, h: u32, rgba: &[u8], format: &StillFormat, has_alpha: bool, cancel: &std::sync::atomic::AtomicBool) -> Result<(), String> {
    use std::io::Write;
    use std::os::windows::process::CommandExt;
    let fail = |dest_part: &Path, msg: String| -> String {
        let _ = std::fs::remove_file(dest_part);
        msg
    };
    let ff = find().ok_or("ffmpeg is not installed (Settings > Archives & tools says where to get it)")?;
    let args = match format {
        StillFormat::Avif { quality } if has_alpha => {
            if !has_encoder("libaom-av1") {
                return Err(fail(dest_part, "this ffmpeg has no libaom-av1 encoder, which the AVIF transparency track needs: use a full ffmpeg build (winget install Gyan.FFmpeg)".into()));
            }
            avif_args(*quality, true, has_encoder("libsvtav1"))
        }
        StillFormat::Avif { quality } => {
            if has_encoder("libsvtav1") {
                avif_args(*quality, false, true)
            } else if has_encoder("libaom-av1") {
                avif_args(*quality, false, false)
            } else {
                return Err(fail(dest_part, "this ffmpeg has no libsvtav1 or libaom-av1 encoder, which AVIF needs: use a full ffmpeg build (winget install Gyan.FFmpeg)".into()));
            }
        }
        StillFormat::Jxl { .. } => {
            if !has_encoder("libjxl") {
                return Err(fail(dest_part, "this ffmpeg has no libjxl encoder, which JPEG XL needs: use a full ffmpeg build (winget install Gyan.FFmpeg)".into()));
            }
            still_args(format, has_alpha).map_err(|e| fail(dest_part, e))?
        }
        StillFormat::WebpLossy { .. } => {
            if !has_encoder("libwebp") {
                return Err(fail(dest_part, "this ffmpeg has no libwebp encoder, which WebP needs: use a full ffmpeg build (winget install Gyan.FFmpeg)".into()));
            }
            still_args(format, has_alpha).map_err(|e| fail(dest_part, e))?
        }
    };
    if w == 0 || h == 0 || rgba.len() != w as usize * h as usize * 4 {
        return Err(fail(dest_part, "picture data does not match its size".into()));
    }
    if let Some(d) = dest_part.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(d).map_err(|e| fail(dest_part, e.to_string()))?;
    }
    let size = format!("{w}x{h}");
    let mut c = Command::new(ff);
    c.args(["-y", "-hide_banner", "-loglevel", "error", "-f", "rawvideo", "-pix_fmt", "rgba", "-s", &size, "-i", "-"]).args(&args).arg(dest_part);
    c.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped()).creation_flags(0x0800_0000);
    let mut child = c.spawn().map_err(|e| fail(dest_part, format!("could not start ffmpeg: {e}")))?;
    let mut stdin = match child.stdin.take() {
        Some(s) => s,
        None => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(fail(dest_part, "ffmpeg gave no input pipe".into()));
        }
    };
    let mut failed = None;
    for chunk in rgba.chunks(1 << 20) {
        if cancel.load(std::sync::atomic::Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(fail(dest_part, "cancelled".into()));
        }
        if let Err(e) = stdin.write_all(chunk) {
            failed = Some(e.to_string());
            break;
        }
    }
    drop(stdin);
    let output = child.wait_with_output().map_err(|e| fail(dest_part, e.to_string()))?;
    if cancel.load(std::sync::atomic::Ordering::Relaxed) {
        return Err(fail(dest_part, "cancelled".into()));
    }
    if !output.status.success() || failed.is_some() {
        return Err(fail(dest_part, format!("ffmpeg failed: {}{}", failed.unwrap_or_default(), String::from_utf8_lossy(&output.stderr).lines().last().unwrap_or(""))));
    }
    if std::fs::metadata(dest_part).map(|m| m.len()).unwrap_or(0) == 0 {
        return Err(fail(dest_part, "ffmpeg wrote no picture".into()));
    }
    Ok(())
}

#[cfg(test)]
mod still_tests {
    use super::*;
    use std::sync::atomic::AtomicBool;

    fn has_pair(args: &[String], a: &str, b: &str) -> bool {
        args.windows(2).any(|w| w[0] == a && w[1] == b)
    }

    #[test]
    fn avif_opaque_args() {
        let a = still_args(&StillFormat::Avif { quality: 80 }, false).unwrap();
        assert!(has_pair(&a, "-f", "avif"));
        assert!(has_pair(&a, "-vf", "format=yuv420p"));
        assert!(has_pair(&a, "-c:v", "libsvtav1"));
        assert!(has_pair(&a, "-preset", "6"));
        assert!(has_pair(&a, "-crf", "28")); // 80 -> 55 - 79*35/99
        assert!(has_pair(&a, "-still-picture", "1"));
        assert!(!a.iter().any(|x| x == "libaom-av1"));
    }

    #[test]
    fn avif_alpha_args() {
        let a = still_args(&StillFormat::Avif { quality: 80 }, true).unwrap();
        assert!(has_pair(&a, "-f", "avif"));
        assert!(has_pair(&a, "-c:v:0", "libsvtav1"));
        assert!(has_pair(&a, "-preset:v:0", "6"));
        assert!(has_pair(&a, "-crf:v:0", "28"));
        assert!(has_pair(&a, "-c:v:1", "libaom-av1"));
        assert!(has_pair(&a, "-cpu-used:v:1", "4"));
        assert!(has_pair(&a, "-crf:v:1", "28"));
        assert!(has_pair(&a, "-map", "[v0]"));
        assert!(has_pair(&a, "-map", "[v1]"));
        assert!(has_pair(&a, "-still-picture", "1"));
        let fc = a.windows(2).find(|w| w[0] == "-filter_complex").map(|w| w[1].as_str()).unwrap();
        assert!(fc.contains("split=2"));
        assert!(fc.contains("format=yuv420p"));
        assert!(fc.contains("alphaextract"));
        assert!(fc.contains("setparams="));
        assert!(!a.iter().any(|x| x.contains("yuva420p"))); // a yuva420p track would silently lose alpha
    }

    #[test]
    fn avif_crf_endpoints() {
        for (q, crf) in [(100u8, "20"), (1u8, "55")] {
            let a = still_args(&StillFormat::Avif { quality: q }, false).unwrap();
            assert!(has_pair(&a, "-crf", crf), "quality {q}");
        }
    }

    #[test]
    fn jxl_args_both_alpha_states() {
        let want: Vec<String> = ["-f", "image2", "-c:v", "libjxl", "-distance", "2", "-effort", "3"].iter().map(|s| s.to_string()).collect();
        for alpha in [false, true] {
            assert_eq!(still_args(&StillFormat::Jxl { distance: 2.0 }, alpha).unwrap(), want);
        }
        assert!(has_pair(&still_args(&StillFormat::Jxl { distance: 0.0 }, true).unwrap(), "-distance", "0"));
        assert!(still_args(&StillFormat::Jxl { distance: f32::NAN }, false).is_err());
    }

    #[test]
    fn webp_lossy_args() {
        let a = still_args(&StillFormat::WebpLossy { quality: 80 }, true).unwrap();
        assert!(has_pair(&a, "-f", "webp"));
        assert!(has_pair(&a, "-c:v", "libwebp"));
        assert!(has_pair(&a, "-lossless", "0"));
        assert!(has_pair(&a, "-quality", "80"));
        assert!(has_pair(&a, "-compression_level", "4"));
        assert!(has_pair(&a, "-pix_fmt", "bgra"));
        let b = still_args(&StillFormat::WebpLossy { quality: 80 }, false).unwrap();
        assert!(has_pair(&b, "-pix_fmt", "bgr24"));
    }

    #[test]
    fn encode_still_real_ffmpeg() {
        let Some(ff) = find() else { return };
        let (w, h) = (65u32, 49u32);
        let mut rgba = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let i = ((y * w + x) * 4) as usize;
                rgba[i] = (x * 255 / w) as u8;
                rgba[i + 1] = (y * 255 / h) as u8;
                rgba[i + 2] = 128;
                rgba[i + 3] = if x < w / 3 { 255 } else if x < 2 * w / 3 { 128 } else { 0 };
            }
        }
        let dir = std::env::temp_dir().join(format!("nuviewer-still-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let cases: [(StillFormat, &str, bool); 3] = [
            (StillFormat::Avif { quality: 80 }, "avif", true),
            (StillFormat::Jxl { distance: 2.0 }, "jxl", true),
            (StillFormat::WebpLossy { quality: 80 }, "webp", true),
        ];
        for (fmt, tag, alpha) in cases {
            let have = match &fmt {
                StillFormat::Avif { .. } => has_encoder("libaom-av1"),
                StillFormat::Jxl { .. } => has_encoder("libjxl"),
                StillFormat::WebpLossy { .. } => has_encoder("libwebp"),
            };
            if !have {
                continue;
            }
            let part = dir.join(format!("out-{tag}.part"));
            let cancel = AtomicBool::new(false);
            let r = encode_still(&part, w, h, &rgba, &fmt, alpha, &cancel);
            assert!(r.is_ok(), "{tag}: {:?}", r.err());
            let len = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
            eprintln!("still {tag}: {len} bytes");
            assert!(len > 0, "{tag} produced no file");
            // Decode back: the alpha bands (255 / 128 / 0) must have survived.
            let decode = |args: &[&str]| {
                let mut c = Command::new(&ff);
                c.args(["-v", "error", "-i"]).arg(&part).args(args).stdout(Stdio::piped());
                quiet(&mut c).output().unwrap()
            };
            let kept = |s: &[i32]| s[0] > 250 && (96..=160).contains(&s[1]) && s[2] < 32;
            if matches!(fmt, StillFormat::Avif { .. }) {
                // ffmpeg 9 leaves an AVIF's separate alpha track out of `-pix_fmt rgba`: read stream 1
                // (the gray alpha track) itself. No such stream = the alpha is gone, and the rgba
                // check below fails then.
                let gray = decode(&["-map", "0:1", "-f", "rawvideo", "-pix_fmt", "gray", "-"]);
                let samples: Vec<i32> = [5u32, 32, 60].iter().map(|&x| gray.stdout.get((24 * w + x) as usize).copied().unwrap_or(0) as i32).collect();
                if gray.status.success() && gray.stdout.len() == (w * h) as usize && kept(&samples) {
                    continue;
                }
            }
            let out = decode(&["-f", "rawvideo", "-pix_fmt", "rgba", "-"]);
            assert_eq!(out.stdout.len(), (w * h * 4) as usize, "{tag} decode size");
            let at = |x: u32| out.stdout[((24 * w + x) * 4 + 3) as usize] as i32;
            assert!(kept(&[at(5), at(32), at(60)]), "{tag} alpha lost: {} {} {}", at(5), at(32), at(60));
        }
        if has_encoder("libwebp") {
            let part = dir.join("cancelled.part");
            let yes = AtomicBool::new(true);
            assert_eq!(encode_still(&part, w, h, &rgba, &StillFormat::WebpLossy { quality: 80 }, true, &yes), Err("cancelled".into()));
            assert!(!part.exists());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
