//! Dev tool: write a small H.264 MP4 to try the facts reader and the details columns with a real video.
//!   cargo run -p nv-media --example mkclip -- <out.mp4>
//! 320x240, 25 fps, 2 s (50 frames), a light block walking across a dark picture.
use std::path::Path;

const W: u32 = 320;
const H: u32 = 240;
const FPS: f32 = 25.0;
const SECONDS: u64 = 2;

fn main() {
    let Some(out) = std::env::args_os().nth(1).map(std::path::PathBuf::from) else {
        eprintln!("usage: mkclip <out.mp4>");
        std::process::exit(2);
    };
    match make(&out) {
        Ok(()) => println!("wrote {} ({}x{}, {FPS} fps, {SECONDS} s)", out.display(), W, H),
        Err(e) => {
            eprintln!("mkclip: {e}");
            std::process::exit(1);
        }
    }
}

fn make(out: &Path) -> Result<(), String> {
    let mut wr = nv_media::Mp4Writer::open(out, W, H, FPS, nv_media::default_bitrate(W, H), false)?;
    let frames = (SECONDS as f32 * FPS) as u64;
    for i in 0..frames {
        let mut px = vec![24u8; (W * H * 4) as usize];
        let (x0, y0) = ((i as u32 * 5) % (W - 40), H / 2 - 20);
        for y in y0..y0 + 40 {
            for x in x0..x0 + 40 {
                let k = ((y * W + x) * 4) as usize;
                px[k..k + 4].copy_from_slice(&[210, 210, 210, 255]);
            }
        }
        wr.push_video(i * (1000 / FPS as u64), &px)?;
    }
    wr.finish()
}
