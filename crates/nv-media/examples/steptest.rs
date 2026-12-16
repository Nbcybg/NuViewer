//! `steptest`: makes small H.264 clips with the Windows encoder (one with even frames, one with a few frames seconds apart, like a
//! recording of slides) and checks that `Player::step_frame` goes exactly one frame forward / back, from the first frame, after
//! a seek, and back and forth. Prints PASS / FAIL for every step.
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::core::*;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::*;

static BLACK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static SIZE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new((640 << 32) | 360);
fn wh() -> (u32, u32) {
    let v = SIZE.load(std::sync::atomic::Ordering::Relaxed);
    ((v >> 32) as u32, v as u32)
}

/// Write an MP4 whose frames sit at `times` (units of 100 ns).
fn make(path: &str, times: &[i64], fps: (u64, u64), dur: i64) -> Result<()> {
    let (W, H) = wh();
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        MFStartup(MF_VERSION, MFSTARTUP_FULL)?;
        let mut attrs: Option<IMFAttributes> = None;
        MFCreateAttributes(&mut attrs, 1)?;
        let attrs = attrs.unwrap();
        attrs.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 0)?;
        let wpath: Vec<u16> = path.encode_utf16().chain(Some(0)).collect();
        let writer = MFCreateSinkWriterFromURL(PCWSTR(wpath.as_ptr()), None, &attrs)?;
        let size = ((W as u64) << 32) | H as u64;
        let out = MFCreateMediaType()?;
        out.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        out.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264)?;
        out.SetUINT32(&MF_MT_AVG_BITRATE, 2_000_000)?;
        out.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        out.SetUINT64(&MF_MT_FRAME_SIZE, size)?;
        out.SetUINT64(&MF_MT_FRAME_RATE, (fps.0 << 32) | fps.1)?;
        out.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, (1u64 << 32) | 1)?;
        let stream = writer.AddStream(&out)?;
        let inp = MFCreateMediaType()?;
        inp.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        inp.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
        inp.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        inp.SetUINT64(&MF_MT_FRAME_SIZE, size)?;
        inp.SetUINT64(&MF_MT_FRAME_RATE, (fps.0 << 32) | fps.1)?;
        inp.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, (1u64 << 32) | 1)?;
        inp.SetUINT32(&MF_MT_DEFAULT_STRIDE, (W * 4) as i32 as u32)?;
        writer.SetInputMediaType(stream, &inp, None)?;
        writer.BeginWriting()?;
        let len = W * H * 4;
        for (i, t) in times.iter().enumerate() {
            let buf = MFCreateMemoryBuffer(len)?;
            let (mut p, mut max, mut cur) = (std::ptr::null_mut::<u8>(), 0u32, 0u32);
            buf.Lock(&mut p, Some(&mut max), Some(&mut cur))?;
            for (n, px) in std::slice::from_raw_parts_mut(p, len as usize).chunks_exact_mut(4).enumerate() {
                let (x, y) = ((n as u32 % W) as usize, (n as u32 / W) as usize);
                // Left half red, right half blue, a white stripe across the middle row band: any shift of rows is visible.
                let band = (y as u32) > H / 2 - H / 16 && (y as u32) < H / 2 + H / 16;
                let v = if BLACK.load(std::sync::atomic::Ordering::Relaxed) && i < 6 { [0, 0, 0] } else if band { [235, 235, 235] } else if (x as u32) < W / 2 { [30 + (i % 5) as u8 * 4, 30, 200] } else { [200, 30, 30 + (i % 5) as u8 * 4] };
                px.copy_from_slice(&[v[0], v[1], v[2], 255]);
            }
            buf.Unlock()?;
            buf.SetCurrentLength(len)?;
            let sample = MFCreateSample()?;
            sample.AddBuffer(&buf)?;
            sample.SetSampleTime(*t)?;
            sample.SetSampleDuration(dur)?;
            writer.WriteSample(stream, &sample)?;
        }
        writer.Finalize()?;
    }
    Ok(())
}

fn next_frame(p: &nv_media::Player, wait: Duration) -> Option<u64> {
    let t0 = Instant::now();
    while t0.elapsed() < wait {
        if let Some(f) = p.take_frame() {
            return Some(f.ms);
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    None
}

/// Run `steps` (true = forward, false = back) one at a time; each must land on the frame `expect` says.
fn run(name: &str, interval_ms: f64, frames: usize, fps: (u64, u64), seek_to: Option<u64>, steps: &[bool], start_idx: usize) -> bool {
    let path = std::env::temp_dir().join(format!("nv_steptest_{name}.mp4"));
    let t100: Vec<i64> = (0..frames).map(|i| (i as f64 * interval_ms * 10_000.0).round() as i64).collect();
    let times_ms: Vec<u64> = t100.iter().map(|t| (*t / 10_000) as u64).collect();
    let times_ms = &times_ms[..];
    if let Err(e) = make(&path.to_string_lossy(), &t100, fps, (interval_ms * 10_000.0).round() as i64) {
        println!("[{name}] could not make the clip: {e}");
        return false;
    }
    let p = match nv_media::Player::open(&path, Arc::new(|| {})) {
        Ok(p) => p,
        Err(e) => {
            println!("[{name}] open failed: {e}");
            return false;
        }
    };
    let first = next_frame(&p, Duration::from_secs(5));
    println!("[{name}] opened, first frame at {first:?} ms (frames {times_ms:?})");
    let mut idx = 0usize;
    if let Some(ms) = seek_to {
        p.seek(ms);
        let got = next_frame(&p, Duration::from_secs(5));
        idx = times_ms.iter().rposition(|t| Some(*t) <= got).unwrap_or(0);
        println!("[{name}] seek {ms} -> frame at {got:?} (index {idx})");
    }
    let _ = start_idx;
    let mut ok = true;
    for (n, fwd) in steps.iter().enumerate() {
        let want_idx = if *fwd { (idx + 1).min(times_ms.len() - 1) } else { idx.saturating_sub(1) };
        p.step_frame(*fwd);
        let got = next_frame(&p, Duration::from_secs(4));
        let want = times_ms[want_idx];
        // The reader gives times in whole ms of the 100 ns stamp; allow 1 ms.
        let pass = match got {
            Some(g) => g.abs_diff(want) <= 1,
            None => want_idx == idx, // no new frame is right when already at an end
        };
        println!("  step {n:>2} {}  expected frame {want_idx} ({want} ms)  got {got:?}  {}", if *fwd { "fwd " } else { "back" }, if pass { "PASS" } else { "FAIL" });
        ok &= pass;
        idx = want_idx;
    }
    ok
}

/// Playing, then paused by a step; and a key held down (a step every 30 ms) from a spot where nothing is kept yet.
fn run_live() -> bool {
    let path = std::env::temp_dir().join("nv_steptest_live.mp4");
    let t100: Vec<i64> = (0..150).map(|i| (i as f64 * 1000.0 / 30.0 * 10_000.0).round() as i64).collect();
    if let Err(e) = make(&path.to_string_lossy(), &t100, (30, 1), 333_333) {
        println!("[live] could not make the clip: {e}");
        return false;
    }
    let p = match nv_media::Player::open(&path, Arc::new(|| {})) {
        Ok(p) => p,
        Err(e) => return println!("[live] open failed: {e}") == (),
    };
    next_frame(&p, Duration::from_secs(5));
    p.play();
    std::thread::sleep(Duration::from_millis(1200));
    while p.take_frame().is_some() {}
    // Step back out of playback.
    let before = p.frame_ms();
    p.step_frame(false);
    let a = next_frame(&p, Duration::from_secs(4));
    std::thread::sleep(Duration::from_millis(300));
    let mut extra = Vec::new();
    while let Some(f) = p.take_frame() {
        extra.push(f.ms);
    }
    let at = p.frame_ms();
    println!("[live] was playing at {before} ms, one step back -> frame at {a:?} ms (later pictures {extra:?}; player says {at} ms, playing {})", p.is_playing());
    let mut ok = a.is_some() && !p.is_playing() && extra.is_empty();
    // Forward once, back once: must return to the same frame.
    p.step_frame(true);
    let b = next_frame(&p, Duration::from_secs(4));
    p.step_frame(false);
    let c = next_frame(&p, Duration::from_secs(4));
    println!("[live] forward -> {b:?}, back -> {c:?} (should be {a:?} again)");
    ok &= c == a && b > a;
    // A key held down: a step back every 30 ms, ten of them, without waiting for the pictures.
    p.seek(3000);
    next_frame(&p, Duration::from_secs(4));
    let start = p.frame_ms();
    let mut seen = Vec::new();
    for _ in 0..10 {
        p.step_frame(false);
        std::thread::sleep(Duration::from_millis(30));
        while let Some(f) = p.take_frame() {
            seen.push(f.ms);
        }
    }
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_secs(2) {
        while let Some(f) = p.take_frame() {
            seen.push(f.ms);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let end = p.frame_ms();
    println!("[live] key held: started at {start} ms, pictures shown {seen:?}, ended at {end} ms");
    // Ten presses: all ten steps back are made (not one, as when each press started over from the picture still on screen).
    ok &= end + 9 * 33 <= start && !seen.is_empty();
    println!("[live] {}", if ok { "PASS" } else { "FAIL" });
    ok
}

/// How far a picture of the test clips is from the truth: (how many px the red / blue edge is off in the worst row, share of wrong pixels).
fn judge(f: &nv_media::Frame) -> (usize, f32) {
    let (fw, fh) = (f.width as usize, f.height as usize);
    let px = |x: usize, y: usize| &f.bgra[(y * fw + x) * 4..(y * fw + x) * 4 + 4];
    let (mut worst_edge, mut wrong, mut total) = (0usize, 0usize, 0usize);
    // The rows away from the white band, and not the very first / last (an encoder blurs those).
    for y in (0..fh).filter(|y| ((*y as f32) < fh as f32 * 0.35 || (*y as f32) > fh as f32 * 0.65) && *y > 1 && *y + 2 < fh) {
        let edge = (0..fw).find(|&x| px(x, y)[0] as i32 > px(x, y)[2] as i32).unwrap_or(fw); // blue (B) overtakes red (R)
        worst_edge = worst_edge.max(edge.abs_diff(fw / 2));
        for x in 0..fw {
            if x.abs_diff(fw / 2) <= 3 {
                continue;
            }
            total += 1;
            let p = px(x, y);
            let left = p[2] as i32 > p[0] as i32 + 60;
            let right = p[0] as i32 > p[2] as i32 + 60;
            if (x < fw / 2 && !left) || (x >= fw / 2 && !right) {
                wrong += 1;
            }
        }
    }
    (worst_edge, wrong as f32 / total.max(1) as f32)
}

/// The seek-bar preview of a spot must be the clip's picture, whole (not stripes or a sheared copy), for every size: in the test clips
/// the left half is red, the right half blue, with a white band across the middle; the player's own picture is judged the same way.
fn run_preview() -> bool {
    let mut ok = true;
    for (w, h) in [(640u64, 360u64), (854, 480), (1366, 768), (1000, 562), (1920, 1080), (1280, 720), (1920, 1088)] {
        SIZE.store((w << 32) | h, std::sync::atomic::Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("nv_steptest_preview_{w}x{h}.mp4"));
        let t100: Vec<i64> = (0..120).map(|i| (i as f64 * 1000.0 / 30.0 * 10_000.0).round() as i64).collect();
        if let Err(e) = make(&path.to_string_lossy(), &t100, (30, 1), 333_333) {
            println!("[preview {w}x{h}] could not make the clip: {e}");
            ok = false;
            continue;
        }
        let player = nv_media::Player::open(&path, Arc::new(|| {})).ok();
        let first = player.as_ref().and_then(|p| {
            let t0 = Instant::now();
            while t0.elapsed() < Duration::from_secs(5) {
                if let Some(f) = p.take_frame() {
                    return Some(f);
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            None
        });
        if let Some(f) = &first {
            let (e, bad) = judge(f);
            println!("[player  {w}x{h}] frame {}x{}: edge off by {e} px, {:.1}% wrong  {}", f.width, f.height, bad * 100.0, if e <= 3 && bad < 0.03 { "ok" } else { "BAD" });
        }
        let s = nv_media::Scrubber::open(&path, Arc::new(|| {}));
        for ms in [3000u64, 500] {
            s.request(ms);
            let t0 = Instant::now();
            let mut got = None;
            while t0.elapsed() < Duration::from_secs(5) && got.is_none() {
                got = s.take();
                std::thread::sleep(Duration::from_millis(5));
            }
            let Some((_, f)) = got else {
                println!("[preview {w}x{h}] {ms} ms: no picture  FAIL");
                ok = false;
                continue;
            };
            let (e, bad) = judge(&f);
            let pass = e <= 3 && bad < 0.03;
            println!("[preview {w}x{h}] {ms:>4} ms: {}x{} at {} ms: edge off by {e} px, {:.1}% wrong  {}", f.width, f.height, f.ms, bad * 100.0, if pass { "PASS" } else { "FAIL" });
            ok &= pass;
        }
    }
    ok
}
/// `steptest --clip <file>`: a 4 s clip whose first frames are black and the rest bright (like many real videos), for looking at how
/// the viewer opens a video.
fn make_black_start(path: &str) {
    let t100: Vec<i64> = (0..120).map(|i| (i as f64 * 1000.0 / 30.0 * 10_000.0).round() as i64).collect();
    SIZE.store((1280 << 32) | 720, std::sync::atomic::Ordering::Relaxed);
    BLACK.store(true, std::sync::atomic::Ordering::Relaxed);
    match make(path, &t100, (30, 1), 333_333) {
        Ok(()) => println!("wrote {path}"),
        Err(e) => println!("failed: {e}"),
    }
}

fn main() {
    if let (Some(a), Some(p)) = (std::env::args().nth(1), std::env::args().nth(2)) {
        if a == "--clip" {
            return make_black_start(&p);
        }
    }
    let mut all = run_live();
    all &= run_preview();
    let ms30 = 1000.0 / 30.0;
    // From the first frame: forward, then back and forth.
    all &= run("even", ms30, 90, (30, 1), None, &[true, true, true, false, false, true, false, false, false, true, true, true, true], 0);
    // After a seek (nothing kept yet): back needs decoding from a key frame; then forward again past where it started.
    all &= run("even_seek", ms30, 90, (30, 1), Some(1500), &[false, false, false, true, true, false, false, false, false, false, false, true, true, true, true, true, true, true], 0);
    // A long hold (hold the key down): many back steps in a row from a seek.
    all &= run("even_seek2", ms30, 90, (30, 1), Some(2500), &[false; 20], 0);
    // Frames five seconds apart (a recording of slides): every step must still move to the neighbour.
    all &= run("sparse", 5000.0, 8, (1, 5), Some(35000), &[false, false, false, false, false, false, false, false, true, true, true, true, true, true, true, true], 0);
    println!("{}", if all { "ALL PASS" } else { "SOME FAILED" });
}







