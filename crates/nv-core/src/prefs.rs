//! The newer settings, grouped so `settings.rs` does not keep growing: screen (dim, canvas picture / blur), playback,
//! archive and PDF tools. `Settings.more` holds them; the settings file stays one flat `key = value` list.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CanvasMode {
    /// A plain colour (`Settings.canvas`).
    Solid,
    /// The picture itself, stretched over the window and blurred.
    Blur,
    /// A picture file the user chose, stretched to cover the window.
    Image,
}

impl CanvasMode {
    pub fn id(self) -> &'static str {
        match self {
            CanvasMode::Solid => "solid",
            CanvasMode::Blur => "blur",
            CanvasMode::Image => "image",
        }
    }
    pub fn from_id(v: &str) -> Option<CanvasMode> {
        Some(match v.trim().to_ascii_lowercase().as_str() {
            "solid" | "colour" | "color" => CanvasMode::Solid,
            "blur" => CanvasMode::Blur,
            "image" | "picture" => CanvasMode::Image,
            _ => return None,
        })
    }
}

/// Colour presets for the canvas (0xRRGGBB): name, value.
pub const CANVAS_PRESETS: [(&str, u32); 8] = [
    ("Black", 0x000000),
    ("Charcoal", 0x1A1A1A),
    ("Dark grey", 0x333333),
    ("Mid grey", 0x808080),
    ("Light grey", 0xD0D0D0),
    ("White", 0xFFFFFF),
    ("Slate blue", 0x1B2433),
    ("Warm paper", 0xEFE6D2),
];

/// How a made PDF sizes its pages.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PdfPage {
    /// Each page is as big as its picture.
    Fit,
    A4,
    Letter,
}

impl PdfPage {
    pub fn id(self) -> &'static str {
        match self {
            PdfPage::Fit => "fit",
            PdfPage::A4 => "a4",
            PdfPage::Letter => "letter",
        }
    }
    pub fn from_id(v: &str) -> Option<PdfPage> {
        Some(match v.trim().to_ascii_lowercase().as_str() {
            "fit" | "picture" => PdfPage::Fit,
            "a4" => PdfPage::A4,
            "letter" => PdfPage::Letter,
            _ => return None,
        })
    }
}

/// How much memory the viewer may use for pictures kept ready around the one on screen (Settings > Viewer).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MemoryUse {
    /// Only the next picture in the travel direction is kept ready.
    Low,
    /// Two pictures ahead and one back (the default).
    Balanced,
    /// Up to eight neighbours and recently shown pictures, as before.
    Fast,
    /// Balanced, with the user's own cache size in MB (`gpu_limit_mb`; 0 there = automatic).
    Custom,
}

impl Default for MemoryUse {
    fn default() -> Self {
        MemoryUse::Balanced
    }
}

impl MemoryUse {
    pub fn id(self) -> &'static str {
        match self {
            MemoryUse::Low => "low",
            MemoryUse::Balanced => "balanced",
            MemoryUse::Fast => "fast",
            MemoryUse::Custom => "custom",
        }
    }
    /// Unknown text is Balanced: a line edited by hand must not become a surprise.
    pub fn from_id(v: &str) -> MemoryUse {
        match v.trim().to_ascii_lowercase().as_str() {
            "low" => MemoryUse::Low,
            "fast" => MemoryUse::Fast,
            "custom" => MemoryUse::Custom,
            _ => MemoryUse::Balanced,
        }
    }
}

/// File indices to keep decoded around `cur` in a folder of `n` pictures, most important first, for the
/// travel direction `dir` (+1 forward, -1 back): the picture on screen, then what the memory choice keeps
/// ready around it. Out-of-range indices are left out.
pub fn neighbours(mode: MemoryUse, n: usize, cur: usize, dir: isize) -> Vec<usize> {
    // Steps from the current picture, in the order they are worth decoding: the next one, the previous
    // one, then further ahead.
    let steps: &[isize] = match mode {
        MemoryUse::Low => &[1],
        MemoryUse::Balanced | MemoryUse::Custom => &[1, -1, 2],
        MemoryUse::Fast => &[1, -1, 2, 3, -2, 4, -3, 5],
    };
    let mut out = Vec::new();
    let push = |i: isize, out: &mut Vec<usize>| {
        if i >= 0 && (i as usize) < n && !out.contains(&(i as usize)) {
            out.push(i as usize);
        }
    };
    push(cur as isize, &mut out);
    for s in steps {
        push(cur as isize + s * dir, &mut out);
    }
    out
}

use crate::videocolour::{SdrAssume, ToneMap};

#[derive(Clone, PartialEq, Debug)]
pub struct Prefs {
    /// How much the Dim toggle darkens the screen, percent of black laid over everything.
    pub dim_pct: u8,
    pub canvas_mode: CanvasMode,
    /// The picture file for `CanvasMode::Image`.
    pub canvas_image: String,
    /// How much the blurred / chosen background is darkened so the picture stands out, percent.
    pub canvas_shade: u8,
    /// Playback: loop animations / videos / slideshow, volume 0..=100, muted, the speed the bar starts at.
    pub play_loop: bool,
    /// Animations and sequences play forward, then backward, then forward again (instead of jumping back to the start).
    pub play_pingpong: bool,
    /// A video or sound starts playing when it comes up.
    pub autoplay: bool,
    pub volume: u8,
    pub muted: bool,
    /// Pictures that appear over the seek bar while the pointer is on it.
    pub scrub_preview: bool,
    /// Where the caches go (thumbnails, unpacked archives, video proxies ...); empty = %LOCALAPPDATA%\NuViewer. See
    /// `nv_codecs::cachedir`.
    pub cache_dir: String,
    /// 7-Zip (or a compatible `7z.exe`); empty = look in the usual places, then use what Windows has.
    pub seven_zip: String,
    /// ffmpeg.exe, for video Windows can't decode (empty = look in the usual places).
    pub ffmpeg: String,
    /// Live2DCubismCore.dll, an add-on the user downloads from Live2D (empty = the usual places).
    pub cubism_core: String,
    /// Format a new archive gets: "zip", "7z" or "tar.gz" (anything but zip needs 7-Zip or Windows' tar).
    pub archive_format: String,
    /// 1 (fast) ..= 9 (small).
    pub archive_level: u8,
    pub pdf_page: PdfPage,
    /// JPEG quality of pictures that have to be re-encoded for a PDF (JPEG files go in untouched).
    pub pdf_quality: u8,
    /// Language of the text on screen: "auto" (Windows' own) or a code with a `lang/<code>.txt` file ("th", "ja" ...).
    pub language: String,
    /// Video snapshot: file format ("png", "png16", "jpg", "webp", "bmp", "tiff"), JPEG / WebP quality, folder (empty = next to
    /// the video), and the name pattern ({name} {time} {n}).
    pub snapshot_format: String,
    pub snapshot_quality: u8,
    pub snapshot_dir: String,
    pub snapshot_name: String,
    /// How SDR video numbers become light, how HDR is brought into SDR, the HDR master's peak, or keep HDR as 16-bit PQ.
    pub snapshot_sdr: SdrAssume,
    pub snapshot_tonemap: ToneMap,
    pub snapshot_peak: u32,
    pub snapshot_keep_hdr: bool,
    /// Extract frames (every program): every n-th frame of a video / animation is saved (1 = all), and how many pictures a 3D model's
    /// turntable makes (1 = just the view on screen). The file format, quality and folder are the video snapshot's.
    pub frames_every: u32,
    pub frames_model: u32,
    /// NuImporter: what happens to a fresh import ("save", "confirm", "clipboard"), where it goes (empty = Pictures\NuViewer),
    /// the format and quality it is saved in, and the name pattern ({source} {date} {time} {n}).
    pub import_after: String,
    pub import_dir: String,
    pub import_format: String,
    pub import_quality: u8,
    pub import_name: String,
    /// Open NuEditor on every import.
    pub import_edit: bool,
    /// Pictures in a folder the camera writes to are imported as they appear (tether by folder).
    pub tether_dir: String,
    /// NuQuick listens for Ctrl+Print Screen (a region) and Ctrl+Alt+Print Screen (the whole screen) and starts NuImporter.
    pub screenshot_keys: bool,
    /// The sentence a font file is shown with (up to 100 characters; empty = "The quick brown fox jumps over the lazy dog").
    pub font_sample: String,
    /// How a picked colour is written to the clipboard (`colours::ColourFormat::id`), and how many colours a palette has.
    pub pick_format: String,
    pub palette_size: u8,
    /// GPU cache budget in MB (0 = automatic: 40% of the card's memory, 768 MB .. 2.5 GB).
    pub gpu_limit_mb: u32,
    /// Hard ceiling compare may reach in MB (0 = automatic: 80% of the card's memory).
    pub compare_gpu_limit_mb: u32,
    /// How much memory the viewer may use for pictures kept ready: Low, Balanced (the default), Fast, or
    /// Custom (Balanced with `gpu_limit_mb` as the cache size).
    pub memory_use: MemoryUse,
    /// NuGallery watches the folder it shows and reads it again when files change outside it (ReadDirectoryChangesW,
    /// no polling). Off: the list only changes with F5. A folder that can't be watched is turned off quietly.
    pub watch_folder: bool,
}

impl Default for Prefs {
    fn default() -> Self {
        Prefs {
            dim_pct: 45,
            canvas_mode: CanvasMode::Solid,
            canvas_image: String::new(),
            canvas_shade: 35,
            play_loop: true,
            play_pingpong: false,
            autoplay: true,
            volume: 80,
            muted: false,
            scrub_preview: true,
            cache_dir: String::new(),
            seven_zip: String::new(),
            ffmpeg: String::new(),
            cubism_core: String::new(),
            archive_format: "zip".into(),
            archive_level: 5,
            pdf_page: PdfPage::Fit,
            pdf_quality: 88,
            language: "auto".into(),
            snapshot_format: "png".into(),
            snapshot_quality: 98,
            snapshot_dir: String::new(),
            snapshot_name: "{name} {time}".into(),
            snapshot_sdr: SdrAssume::AsShown,
            snapshot_tonemap: ToneMap::Reinhard,
            snapshot_peak: 1000,
            snapshot_keep_hdr: false,
            frames_every: 1,
            frames_model: 36,
            import_after: "confirm".into(),
            import_dir: String::new(),
            import_format: "png".into(),
            import_quality: 95,
            import_name: "{source} {date} {time}".into(),
            import_edit: false,
            tether_dir: String::new(),
            screenshot_keys: true,
            font_sample: nv_codecs::fontview::DEFAULT_SAMPLE.to_string(),
            pick_format: "hex".into(),
            palette_size: 8,
            gpu_limit_mb: 0,
            compare_gpu_limit_mb: 0,
            memory_use: MemoryUse::Balanced,
            watch_folder: true,
        }
    }
}

fn parse_bool(v: &str) -> Option<bool> {
    match v.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Some(true),
        "0" | "false" | "no" | "off" => Some(false),
        _ => None,
    }
}

impl Prefs {
    /// One `key = value` line of the settings file; false if the key is not one of ours.
    pub fn apply(&mut self, k: &str, v: &str) -> bool {
        let pct = |v: &str, lo: u8, hi: u8, cur: u8| v.parse::<u8>().ok().filter(|p| (lo..=hi).contains(p)).unwrap_or(cur);
        match k {
            "dim_pct" => self.dim_pct = pct(v, 5, 95, self.dim_pct),
            "canvas_mode" => self.canvas_mode = CanvasMode::from_id(v).unwrap_or(self.canvas_mode),
            "canvas_image" => self.canvas_image = v.to_string(),
            "canvas_shade" => self.canvas_shade = pct(v, 0, 90, self.canvas_shade),
            "play_loop" => self.play_loop = parse_bool(v).unwrap_or(self.play_loop),
            "play_pingpong" => self.play_pingpong = parse_bool(v).unwrap_or(self.play_pingpong),
            "autoplay" => self.autoplay = parse_bool(v).unwrap_or(self.autoplay),
            "volume" => self.volume = pct(v, 0, 100, self.volume),
            "muted" => self.muted = parse_bool(v).unwrap_or(self.muted),
            "scrub_preview" => self.scrub_preview = parse_bool(v).unwrap_or(self.scrub_preview),
            "cache_dir" => self.cache_dir = v.to_string(),
            "seven_zip" => self.seven_zip = v.to_string(),
            "ffmpeg" => self.ffmpeg = v.to_string(),
            "cubism_core" => self.cubism_core = v.to_string(),
            "archive_format" => {
                if matches!(v.to_ascii_lowercase().as_str(), "zip" | "7z" | "tar.gz") {
                    self.archive_format = v.to_ascii_lowercase();
                }
            }
            "archive_level" => self.archive_level = pct(v, 1, 9, self.archive_level),
            "pdf_page" => self.pdf_page = PdfPage::from_id(v).unwrap_or(self.pdf_page),
            "pdf_quality" => self.pdf_quality = pct(v, 30, 100, self.pdf_quality),
            "language" => self.language = v.trim().to_string(),
            "snapshot_format" => {
                if matches!(v.to_ascii_lowercase().as_str(), "png" | "png16" | "jpg" | "webp" | "bmp" | "tiff") {
                    self.snapshot_format = v.to_ascii_lowercase();
                }
            }
            "snapshot_quality" => self.snapshot_quality = pct(v, 30, 100, self.snapshot_quality),
            "snapshot_dir" => self.snapshot_dir = v.to_string(),
            "snapshot_name" => {
                if !v.trim().is_empty() {
                    self.snapshot_name = v.trim().to_string();
                }
            }
            "snapshot_sdr" => self.snapshot_sdr = SdrAssume::from_id(v).unwrap_or(self.snapshot_sdr),
            "snapshot_tonemap" => self.snapshot_tonemap = ToneMap::from_id(v).unwrap_or(self.snapshot_tonemap),
            "snapshot_peak" => self.snapshot_peak = v.parse::<u32>().ok().filter(|p| (100..=10000).contains(p)).unwrap_or(self.snapshot_peak),
            "snapshot_keep_hdr" => self.snapshot_keep_hdr = parse_bool(v).unwrap_or(self.snapshot_keep_hdr),
            "import_after" => {
                if matches!(v.to_ascii_lowercase().as_str(), "save" | "confirm" | "clipboard") {
                    self.import_after = v.to_ascii_lowercase();
                }
            }
            "import_dir" => self.import_dir = v.to_string(),
            "import_format" => {
                // "same" ("As it was" in the importer window) must survive a restart like the others.
                if matches!(v.to_ascii_lowercase().as_str(), "png" | "jpg" | "webp" | "bmp" | "tiff" | "qoi" | "tga" | "same") {
                    self.import_format = v.to_ascii_lowercase();
                }
            }
            "import_quality" => self.import_quality = pct(v, 30, 100, self.import_quality),
            "import_name" => {
                if !v.trim().is_empty() {
                    self.import_name = v.trim().to_string();
                }
            }
            "import_edit" => self.import_edit = parse_bool(v).unwrap_or(self.import_edit),
            "tether_dir" => self.tether_dir = v.to_string(),
            "screenshot_keys" => self.screenshot_keys = parse_bool(v).unwrap_or(self.screenshot_keys),
            "font_sample" => self.font_sample = nv_codecs::fontview::clean_sample(v),
            "pick_format" => {
                if crate::colours::ColourFormat::from_id(v).is_some() {
                    self.pick_format = v.trim().to_ascii_lowercase();
                }
            }
            "palette_size" => self.palette_size = pct(v, 2, 16, self.palette_size),
            "gpu_limit_mb" => {
                self.gpu_limit_mb = v.trim().parse::<u32>().map(|n| n.min(1_000_000)).unwrap_or(self.gpu_limit_mb);
                // A file from before `memory_use` existed: a cache size in it was the user's own choice, so it
                // reads as Custom. `serialize` writes this line before `memory_use`, so a saved choice still wins.
                if self.gpu_limit_mb != 0 && self.memory_use == MemoryUse::Balanced {
                    self.memory_use = MemoryUse::Custom;
                }
            }
            "compare_gpu_limit_mb" => self.compare_gpu_limit_mb = v.trim().parse::<u32>().map(|n| n.min(1_000_000)).unwrap_or(self.compare_gpu_limit_mb),
            "memory_use" => self.memory_use = MemoryUse::from_id(v),
            "watch_folder" => self.watch_folder = parse_bool(v).unwrap_or(self.watch_folder),
            "frames_every" => self.frames_every = v.trim().parse::<u32>().map(|n| n.clamp(1, 1000)).unwrap_or(self.frames_every),
            "frames_model" => self.frames_model = v.trim().parse::<u32>().map(|n| n.clamp(1, 720)).unwrap_or(self.frames_model),
            _ => return false,
        }
        true
    }

    pub fn serialize(&self) -> String {
        let b = |v: bool| if v { "true" } else { "false" };
        format!(
            "dim_pct = {}\ncanvas_mode = {}\ncanvas_image = {}\ncanvas_shade = {}\nplay_loop = {}\nplay_pingpong = {}\nautoplay = {}\nvolume = {}\nmuted = {}\nscrub_preview = {}\nseven_zip = {}\nffmpeg = {}\ncubism_core = {}\narchive_format = {}\narchive_level = {}\npdf_page = {}\npdf_quality = {}\nlanguage = {}\nsnapshot_format = {}\nsnapshot_quality = {}\nsnapshot_dir = {}\nsnapshot_name = {}\nsnapshot_sdr = {}\nsnapshot_tonemap = {}\nsnapshot_peak = {}\nsnapshot_keep_hdr = {}\nimport_after = {}\nimport_dir = {}\nimport_format = {}\nimport_quality = {}\nimport_name = {}\nimport_edit = {}\ntether_dir = {}\nscreenshot_keys = {}\nfont_sample = {}\npick_format = {}\npalette_size = {}\ngpu_limit_mb = {}\ncompare_gpu_limit_mb = {}\nmemory_use = {}\nwatch_folder = {}\nframes_every = {}\nframes_model = {}\ncache_dir = {}\n",
            self.dim_pct,
            self.canvas_mode.id(),
            self.canvas_image,
            self.canvas_shade,
            b(self.play_loop),
            b(self.play_pingpong),
            b(self.autoplay),
            self.volume,
            b(self.muted),
            b(self.scrub_preview),
            self.seven_zip,
            self.ffmpeg,
            self.cubism_core,
            self.archive_format,
            self.archive_level,
            self.pdf_page.id(),
            self.pdf_quality,
            self.language,
            self.snapshot_format,
            self.snapshot_quality,
            self.snapshot_dir,
            self.snapshot_name,
            self.snapshot_sdr.id(),
            self.snapshot_tonemap.id(),
            self.snapshot_peak,
            b(self.snapshot_keep_hdr),
            self.import_after,
            self.import_dir,
            self.import_format,
            self.import_quality,
            self.import_name,
            b(self.import_edit),
            self.tether_dir,
            b(self.screenshot_keys),
            self.font_sample,
            self.pick_format,
            self.palette_size,
            self.gpu_limit_mb,
            self.compare_gpu_limit_mb,
            self.memory_use.id(),
            b(self.watch_folder),
            self.frames_every,
            self.frames_model,
            self.cache_dir
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_bad_values() {
        let mut p = Prefs::default();
        assert!(p.apply("dim_pct", "60"));
        assert!(p.apply("cache_dir", "D:\\Cache = mine"));
        assert!(p.apply("canvas_mode", "blur"));
        assert!(p.apply("archive_format", "7Z"));
        assert!(p.apply("import_format", "same")); // "As it was" must round-trip, not reset to png
        assert!(p.apply("memory_use", "fast"));
        assert!(p.apply("volume", "999")); // refused, key still ours
        assert!(!p.apply("nonsense", "1"));
        assert_eq!((p.dim_pct, p.canvas_mode, p.archive_format.as_str(), p.volume, p.memory_use), (60, CanvasMode::Blur, "7z", 80, MemoryUse::Fast));
        let mut q = Prefs::default();
        for line in p.serialize().lines() {
            let (k, v) = line.split_once('=').unwrap();
            q.apply(k.trim(), v.trim());
        }
        assert_eq!(p, q);
    }

    #[test]
    fn an_old_file_with_a_cache_size_reads_as_custom() {
        // A file from before the setting has only the cache size: a size meant the user's own choice.
        let mut p = Prefs::default();
        p.apply("gpu_limit_mb", "1234");
        assert_eq!(p.memory_use, MemoryUse::Custom);
        // No size: automatic, which is Balanced.
        let mut p = Prefs::default();
        p.apply("gpu_limit_mb", "0");
        assert_eq!(p.memory_use, MemoryUse::Balanced);
        // A saved choice survives the size line (serialize writes the size first).
        let mut p = Prefs::default();
        p.memory_use = MemoryUse::Fast;
        p.gpu_limit_mb = 1234;
        let mut q = Prefs::default();
        for line in p.serialize().lines() {
            let (k, v) = line.split_once('=').unwrap();
            q.apply(k.trim(), v.trim());
        }
        assert_eq!(q.memory_use, MemoryUse::Fast);
        assert_eq!(p, q);
        // Unknown text falls back to Balanced instead of dropping the line.
        let mut p = Prefs::default();
        p.apply("memory_use", "turbo");
        assert_eq!(p.memory_use, MemoryUse::Balanced);
    }

    fn unique(v: &[usize]) -> bool {
        v.iter().enumerate().all(|(i, x)| !v[..i].contains(x))
    }

    #[test]
    fn neighbours_follow_the_memory_choice() {
        // Middle of a folder of 10, both directions: the current picture first, then what each mode keeps.
        assert_eq!(neighbours(MemoryUse::Low, 10, 5, 1), vec![5, 6]);
        assert_eq!(neighbours(MemoryUse::Low, 10, 5, -1), vec![5, 4]);
        assert_eq!(neighbours(MemoryUse::Balanced, 10, 5, 1), vec![5, 6, 4, 7]);
        assert_eq!(neighbours(MemoryUse::Balanced, 10, 5, -1), vec![5, 4, 6, 3]);
        assert_eq!(neighbours(MemoryUse::Custom, 10, 5, 1), neighbours(MemoryUse::Balanced, 10, 5, 1));
        // Fast is the old list: next, previous, then further ahead.
        assert_eq!(neighbours(MemoryUse::Fast, 10, 5, 1), vec![5, 6, 4, 7, 8, 3, 9, 2]);
        assert_eq!(neighbours(MemoryUse::Fast, 10, 5, -1), vec![5, 4, 6, 3, 2, 7, 1, 8, 0]);
        // The ends: nothing out of the folder, no duplicates, the current picture always first.
        assert_eq!(neighbours(MemoryUse::Balanced, 10, 0, 1), vec![0, 1, 2]);
        assert_eq!(neighbours(MemoryUse::Balanced, 10, 0, -1), vec![0, 1]);
        assert_eq!(neighbours(MemoryUse::Fast, 10, 9, 1), vec![9, 8, 7, 6]); // only the steps back (-1, -2, -3) are in the folder
        assert_eq!(neighbours(MemoryUse::Fast, 10, 0, -1), vec![0, 1, 2, 3]);
        for mode in [MemoryUse::Low, MemoryUse::Balanced, MemoryUse::Fast, MemoryUse::Custom] {
            for (n, cur) in [(1, 0), (2, 0), (2, 1), (10, 0), (10, 5), (10, 9)] {
                for dir in [1, -1] {
                    let v = neighbours(mode, n, cur, dir);
                    assert_eq!(v.first(), Some(&cur), "{mode:?} {n} {cur} {dir}");
                    assert!(unique(&v), "{mode:?} {n} {cur} {dir}: {v:?}");
                    assert!(v.iter().all(|&i| i < n), "{mode:?} {n} {cur} {dir}: {v:?}");
                }
            }
        }
    }
}
