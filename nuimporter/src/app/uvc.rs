//! UVC (Media Foundation) webcam live view, MP4 recording and their tests.

use super::*;
use super::types::*;
use super::camera::{focus_relative, FocusShared, RecShared};

impl App {
    /// Enumerate Media Foundation video capture devices on a thread (once; the result is kept).
    /// A machine without a capture device simply gets an empty list back.
    pub(super) fn ensure_uvc(&mut self) {
        if self.uvc_enumerated || self.uvc_loading {
            return;
        }
        self.uvc_loading = true;
        let (tx, wake) = (self.tx.clone(), self.wake.clone());
        std::thread::spawn(move || {
            let names = uvc_enumerate_names();
            let _ = tx.send(Msg::UvcDevices(names));
            wake();
        });
    }

    /// Start streaming the first UVC device on its capture thread (already running: nothing).
    /// Frames arrive as `Msg::UvcFrame` (throttled in the thread); the thread also keeps the
    /// latest full frame here for the shutter.
    pub(super) fn start_uvc_stream(&mut self) {
        if self.uvc_active || !self.uvc_enabled || self.uvc_devices.is_empty() {
            return;
        }
        self.uvc_index = self.uvc_index.min(self.uvc_devices.len() - 1);
        let index = self.uvc_index;
        self.uvc_active = true;
        self.uvc_ready = false;
        self.uvc_device = self.uvc_devices.get(index).cloned();
        self.uvc_latest = Arc::new(std::sync::Mutex::new(None));
        self.uvc_focus = Arc::new(std::sync::Mutex::new(FocusShared::default()));
        self.uvc_rec = Arc::new(std::sync::Mutex::new(RecShared::default()));
        let stop = Arc::new(AtomicBool::new(false));
        self.uvc_stop = Some(stop.clone());
        let latest = self.uvc_latest.clone();
        let focus = self.uvc_focus.clone();
        let rec = self.uvc_rec.clone();
        let (tx, wake) = (self.tx.clone(), self.wake.clone());
        std::thread::spawn(move || {
            uvc_capture_loop(tx.clone(), wake.clone(), latest, stop, index, focus, rec);
            let _ = tx.send(Msg::UvcStopped);
            wake();
        });
    }

    /// Ask the capture thread to stop (it is never joined: a blocked read must not hang closing).
    pub(super) fn stop_uvc_stream(&mut self) {
        if let Some(stop) = self.uvc_stop.take() {
            stop.store(true, Ordering::Relaxed);
        }
        self.uvc_active = false;
        self.uvc_ready = false;
        self.live_hist = None;
    }

    /// The preview is showing the UVC stream (Camera tab, not pinned on a still, frame uploaded).
    pub(super) fn is_uvc_live(&self) -> bool {
        self.active_tab == SrcTab::Camera && self.preview_pin.is_none() && self.uvc_active && self.uvc_ready
    }

    /// Only the watched folder feeds the preview: a watch is running, the finished WIA enumeration
    /// found no camera to shoot with, and no UVC stream is up, so the shutter lives on the camera.
    pub(super) fn folder_only(&self) -> bool {
        self.watch.is_some() && self.cam_loaded && self.cam_names.is_empty() && !self.uvc_active
    }
}

pub(super) fn uvc_enumerate_names() -> Vec<String> {
    use windows::Win32::Media::MediaFoundation::*;
    let mut names = Vec::new();
    unsafe {
        if MFStartup(0x0002_0070, 0).is_err() {
            return names;
        }
        if let Ok(attr) = uvc_vidcap_attributes() {
            let mut devices: *mut Option<IMFActivate> = std::ptr::null_mut();
            let mut count: u32 = 0;
            if MFEnumDeviceSources(Some(&attr), &mut devices, &mut count).is_ok() && !devices.is_null() {
                for i in 0..count as usize {
                    let opt = std::ptr::read(devices.add(i));
                    if let Some(act) = opt {
                        let mut pw = windows::core::PWSTR::null();
                        let mut len: u32 = 0;
                        if act.GetAllocatedString(&MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME, &mut pw, &mut len).is_ok() {
                            let name = pw.to_string().unwrap_or_default();
                            if !name.is_empty() {
                                names.push(name);
                            }
                        }
                    }
                }
                windows::Win32::System::Com::CoTaskMemFree(Some(devices as *const _));
            }
        }
        let _ = MFShutdown();
    }
    names
}

pub(super) fn uvc_vidcap_attributes() -> Result<windows::Win32::Media::MediaFoundation::IMFAttributes, String> {
    use windows::Win32::Media::MediaFoundation::*;
    unsafe {
        let mut attr: Option<IMFAttributes> = None;
        MFCreateAttributes(&mut attr, 1).map_err(|e| e.to_string())?;
        let attr = attr.ok_or_else(|| "no attributes".to_string())?;
        attr.SetGUID(&MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_CATEGORY, &CLSID_VideoInputDeviceCategory)
            .map_err(|e| e.to_string())?;
        Ok(attr)
    }
}

pub(super) fn uvc_activate_at(index: usize) -> Option<windows::Win32::Media::MediaFoundation::IMFActivate> {
    use windows::Win32::Media::MediaFoundation::*;
    unsafe {
        let attr = uvc_vidcap_attributes().ok()?;
        let mut devices: *mut Option<IMFActivate> = std::ptr::null_mut();
        let mut count: u32 = 0;
        if MFEnumDeviceSources(Some(&attr), &mut devices, &mut count).is_err() || devices.is_null() || count == 0 {
            return None;
        }
        let mut picked = None;
        for i in 0..count as usize {
            let opt = std::ptr::read(devices.add(i));
            if i == index {
                picked = opt;
            }
        }
        windows::Win32::System::Com::CoTaskMemFree(Some(devices as *const _));
        picked
    }
}

/// One RGB32 frame (top-down rows by `stride`, negative = bottom-up) to an upright RGBA `Image`.
pub(super) fn uvc_convert_rgb32(ptr: *const u8, len: usize, w: u32, h: u32, stride: i32) -> Option<nv_codecs::Image> {
    if w == 0 || h == 0 || w > 8192 || h > 8192 {
        return None;
    }
    let (w, h) = (w as usize, h as usize);
    let ast = stride.unsigned_abs() as usize;
    if ast < w * 4 {
        return None;
    }
    let buf = unsafe { std::slice::from_raw_parts(ptr, len) };
    let mut rgba = vec![255u8; w * h * 4];
    for row in 0..h {
        let srow = if stride < 0 { h - 1 - row } else { row };
        let start = srow * ast;
        let src = buf.get(start..start + w * 4)?;
        let dst = &mut rgba[row * w * 4..(row + 1) * w * 4];
        for (d, s) in dst.chunks_exact_mut(4).zip(src.chunks_exact(4)) {
            d[0] = s[2];
            d[1] = s[1];
            d[2] = s[0];
            d[3] = 255;
        }
    }
    Some(nv_codecs::Image::new(w as u32, h as u32, rgba))
}

/// A frame shrunk to at most `max_edge` with both sides even (what H.264 encoders accept).
pub(super) fn rec_even_frame(img: &nv_codecs::Image, max_edge: u32) -> nv_codecs::Image {
    let mut out = nv_codecs::downscale(img, max_edge);
    while (out.width % 2 == 1 || out.height % 2 == 1) && out.width.max(out.height) > 2 {
        let e = out.width.max(out.height) - 1;
        out = nv_codecs::downscale(img, e);
    }
    out
}

/// Open an MP4 sink writer for `path` at this frame's (even) size: H.264 out, RGB32 in.
pub(super) fn rec_start_writer(path: &str, rec_img: &nv_codecs::Image) -> Result<(windows::Win32::Media::MediaFoundation::IMFSinkWriter, u32), String> {
    use windows::Win32::Media::MediaFoundation::*;
    unsafe {
        let (w, h) = (rec_img.width, rec_img.height);
        let packed = ((w as u64) << 32) | h as u64;
        let rate: u64 = (30u64 << 32) | 1;
        let out = MFCreateMediaType().map_err(|e| e.to_string())?;
        out.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video).map_err(|e| e.to_string())?;
        out.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264).map_err(|e| e.to_string())?;
        out.SetUINT64(&MF_MT_FRAME_SIZE, packed).map_err(|e| e.to_string())?;
        out.SetUINT64(&MF_MT_FRAME_RATE, rate).map_err(|e| e.to_string())?;
        out.SetUINT32(&MF_MT_AVG_BITRATE, 6_000_000).map_err(|e| e.to_string())?;
        out.SetUINT32(&MF_MT_INTERLACE_MODE, 2).map_err(|e| e.to_string())?;
        let url = windows::core::HSTRING::from(path);
        let writer = MFCreateSinkWriterFromURL(&url, None::<&IMFByteStream>, None::<&IMFAttributes>).map_err(|e| e.to_string())?;
        let stream = writer.AddStream(&out).map_err(|e| e.to_string())?;
        let in_type = MFCreateMediaType().map_err(|e| e.to_string())?;
        in_type.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video).map_err(|e| e.to_string())?;
        in_type.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32).map_err(|e| e.to_string())?;
        in_type.SetUINT64(&MF_MT_FRAME_SIZE, packed).map_err(|e| e.to_string())?;
        in_type.SetUINT64(&MF_MT_FRAME_RATE, rate).map_err(|e| e.to_string())?;
        in_type.SetUINT32(&MF_MT_DEFAULT_STRIDE, w.saturating_mul(4)).map_err(|e| e.to_string())?;
        in_type.SetUINT32(&MF_MT_INTERLACE_MODE, 2).map_err(|e| e.to_string())?;
        writer.SetInputMediaType(stream, &in_type, None::<&IMFAttributes>).map_err(|e| e.to_string())?;
        // Without BeginWriting every WriteSample fails with MF_E_INVALIDREQUEST (0xC00D36B2) —
        // the missing step that kept every recording empty.
        writer.BeginWriting().map_err(|e| e.to_string())?;
        Ok((writer, stream))
    }
}

/// One recording sample: the frame as BGRA (the RGB32 the encoder was told to expect).
pub(super) fn rec_write_frame(writer: &windows::Win32::Media::MediaFoundation::IMFSinkWriter, stream: u32, img: &nv_codecs::Image, pts: i64, dur: i64) -> Result<(), String> {
    use windows::Win32::Media::MediaFoundation::*;
    unsafe {
        let len = (img.width as usize * img.height as usize * 4) as u32;
        let sample = MFCreateSample().map_err(|e| e.to_string())?;
        let buf = MFCreateMemoryBuffer(len).map_err(|e| e.to_string())?;
        let mut ptr: *mut u8 = std::ptr::null_mut();
        let mut maxlen: u32 = 0;
        let mut curlen: u32 = 0;
        buf.Lock(&mut ptr, Some(&mut maxlen), Some(&mut curlen)).map_err(|e| e.to_string())?;
        if !ptr.is_null() && (maxlen as usize) >= img.rgba.len() {
            let dst = std::slice::from_raw_parts_mut(ptr, img.rgba.len());
            for (d, s) in dst.chunks_exact_mut(4).zip(img.rgba.chunks_exact(4)) {
                d[0] = s[2];
                d[1] = s[1];
                d[2] = s[0];
                d[3] = 255;
            }
        }
        let _ = buf.Unlock();
        buf.SetCurrentLength(len).map_err(|e| e.to_string())?;
        sample.AddBuffer(&buf).map_err(|e| e.to_string())?;
        sample.SetSampleTime(pts).map_err(|e| e.to_string())?;
        sample.SetSampleDuration(dur).map_err(|e| e.to_string())?;
        writer.WriteSample(stream, &sample).map_err(|e| e.to_string())
    }
}

/// The capture thread: open the first video capture device, ask its source reader for RGB32,
/// keep the latest frame for the shutter in `latest`, and post shrunk frames at about 15 fps.
pub(super) fn uvc_capture_loop(tx: mpsc::Sender<Msg>, wake: Arc<dyn Fn() + Send + Sync>, latest: Arc<std::sync::Mutex<Option<Shot>>>, stop: Arc<AtomicBool>, index: usize, focus: Arc<std::sync::Mutex<FocusShared>>, rec: Arc<std::sync::Mutex<RecShared>>) {
    use windows::Win32::Media::MediaFoundation::*;
    unsafe {
        if MFStartup(0x0002_0070, 0).is_err() {
            return;
        }
        let _ = uvc_capture_inner(&tx, &wake, &latest, &stop, index, &focus, &rec);
        let _ = MFShutdown();
    }
}

pub(super) fn uvc_capture_inner(tx: &mpsc::Sender<Msg>, wake: &Arc<dyn Fn() + Send + Sync>, latest: &Arc<std::sync::Mutex<Option<Shot>>>, stop: &Arc<AtomicBool>, index: usize, focus: &Arc<std::sync::Mutex<FocusShared>>, rec: &Arc<std::sync::Mutex<RecShared>>) -> Result<(), String> {
    use windows::Win32::Media::MediaFoundation::*;
    unsafe {
        let activate = uvc_activate_at(index).ok_or_else(|| "no capture device".to_string())?;
        let source: IMFMediaSource = activate.ActivateObject().map_err(|e| e.to_string())?;
        // Manual focus, when the device exposes it (IAMCameraControl on the source object);
        // anything less than a reported manual range leaves the Focus card's buttons dimmed.
        const FOCUS_PROP: i32 = 6; // CameraControl_Focus
        const FLAG_MANUAL: i32 = 2;
        let focus_cc: Option<windows::Win32::Media::DirectShow::IAMCameraControl> = {
            use windows::core::Interface;
            source.cast::<windows::Win32::Media::DirectShow::IAMCameraControl>().ok()
        };
        if let Some(cc) = &focus_cc {
            let (mut mn, mut mx, mut st, mut def, mut caps) = (0i32, 0i32, 0i32, 0i32, 0i32);
            if cc.GetRange(FOCUS_PROP, &mut mn, &mut mx, &mut st, &mut def, &mut caps).is_ok() && caps & FLAG_MANUAL != 0 && mx > mn {
                if let Ok(mut g) = focus.lock() {
                    g.supported = true;
                    g.min = mn;
                    g.max = mx;
                    g.step = if st == 0 { 1 } else { st };
                }
            }
        }
        let mut rattr: Option<IMFAttributes> = None;
        MFCreateAttributes(&mut rattr, 0).map_err(|e| e.to_string())?;
        let reader = MFCreateSourceReaderFromMediaSource(&source, rattr.as_ref()).map_err(|e| e.to_string())?;
        // Native format's frame size, then ask the reader to deliver RGB32 of that size.
        let native = reader.GetNativeMediaType(0, 0).map_err(|e| e.to_string())?;
        let packed = native.GetUINT64(&MF_MT_FRAME_SIZE).map_err(|e| e.to_string())?;
        let (w, h) = ((packed >> 32) as u32, (packed & 0xFFFF_FFFF) as u32);
        if w == 0 || h == 0 {
            return Err("device reported no frame size".to_string());
        }
        let out = MFCreateMediaType().map_err(|e| e.to_string())?;
        out.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video).map_err(|e| e.to_string())?;
        out.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32).map_err(|e| e.to_string())?;
        out.SetUINT64(&MF_MT_FRAME_SIZE, packed).map_err(|e| e.to_string())?;
        if let Ok(rate) = native.GetUINT64(&MF_MT_FRAME_RATE) {
            let _ = out.SetUINT64(&MF_MT_FRAME_RATE, rate);
        }
        let _ = out.SetUINT32(&MF_MT_INTERLACE_MODE, 2);
        reader.SetStreamSelection(0, true).map_err(|e| e.to_string())?;
        reader.SetCurrentMediaType(0, None, &out).map_err(|e| e.to_string())?;
        let cur = reader.GetCurrentMediaType(0).map_err(|e| e.to_string())?;
        let packed2 = cur.GetUINT64(&MF_MT_FRAME_SIZE).unwrap_or(packed);
        let (w, h) = ((packed2 >> 32) as u32, (packed2 & 0xFFFF_FFFF) as u32);
        if w == 0 || h == 0 {
            return Err("no usable frame size".to_string());
        }
        let stride = cur.GetUINT32(&MF_MT_DEFAULT_STRIDE).map(|v| v as i32).unwrap_or((w as i32).saturating_mul(4));
        let stride = if stride == 0 { (w as i32).saturating_mul(4) } else { stride };
        let mut last_sent = std::time::Instant::now() - std::time::Duration::from_millis(100);
        // Recording state owned by this thread (the sink writer is not shared).
        let mut rec_writer: Option<(IMFSinkWriter, u32)> = None;
        let mut rec_path: Option<String> = None;
        let mut rec_dims: (u32, u32) = (0, 0);
        let mut rec_first_ts: Option<i64> = None;
        let mut rec_frame_no: i64 = 0;
        let mut rec_failed = false;
        while !stop.load(Ordering::Relaxed) {
            let mut sample: Option<IMFSample> = None;
            let mut stream_idx: u32 = 0;
            let mut flags: u32 = 0;
            let mut ts: i64 = 0;
            match reader.ReadSample(0, 0, Some(&mut stream_idx), Some(&mut flags), Some(&mut ts), Some(&mut sample)) {
                Ok(()) => {}
                Err(_) => {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                    continue;
                }
            }
            let Some(sample) = sample else {
                std::thread::sleep(std::time::Duration::from_millis(2));
                continue;
            };
            // A focus nudge from the Focus card buttons, applied between frames.
            {
                let (delta, mn, mx, st) = focus.lock().map(|g| (g.delta, g.min, g.max, g.step)).unwrap_or((0, 0, 0, 1));
                if delta != 0 {
                    if let Some(cc) = &focus_cc {
                        let (mut val, mut fl) = (0i32, 0i32);
                        if cc.Get(FOCUS_PROP, &mut val, &mut fl).is_ok() {
                            let new = focus_relative(val, delta, st, mn, mx);
                            let _ = cc.Set(FOCUS_PROP, new, FLAG_MANUAL);
                        }
                    }
                    if let Ok(mut g) = focus.lock() {
                        g.delta = 0;
                    }
                }
            }
            let Ok(buf) = sample.ConvertToContiguousBuffer() else { continue };
            let mut ptr: *mut u8 = std::ptr::null_mut();
            let mut maxlen: u32 = 0;
            let mut curlen: u32 = 0;
            if buf.Lock(&mut ptr, Some(&mut maxlen), Some(&mut curlen)).is_err() || ptr.is_null() {
                continue;
            }
            let img = uvc_convert_rgb32(ptr, curlen as usize, w, h, stride);
            let _ = buf.Unlock();
            let Some(img) = img else { continue };
            {
                let store = nv_codecs::downscale(&img, 1920);
                if let Ok(mut g) = latest.lock() {
                    *g = Some(Shot { width: store.width, height: store.height, rgba: store.rgba });
                }
            }
            // Recording: start when asked, write every frame, finalise when asked to stop.
            {
                let (want, want_path) = rec.lock().map(|g| (g.wanted, g.path.clone())).unwrap_or((false, None));
                if want && rec_writer.is_none() && !rec_failed {
                    if let Some(path) = want_path {
                        let rec_img = rec_even_frame(&img, 1280);
                        match rec_start_writer(&path, &rec_img) {
                            Ok((wtr, stream)) => {
                                rec_dims = (rec_img.width, rec_img.height);
                                rec_writer = Some((wtr, stream));
                                rec_path = Some(path);
                                rec_first_ts = None;
                                rec_frame_no = 0;
                            }
                            Err(e) => {
                                rec_failed = true;
                                if let Ok(mut g) = rec.lock() {
                                    g.wanted = false;
                                }
                                let _ = tx.send(Msg::RecordingFailed(e));
                                wake();
                            }
                        }
                    }
                }
                if !want && rec_writer.is_some() {
                    if let Some((wtr, _)) = rec_writer.take() {
                        let _ = wtr.Finalize();
                    }
                    if let Some(p) = rec_path.take() {
                        let _ = tx.send(Msg::RecordingDone(PathBuf::from(p), rec_dims.0, rec_dims.1));
                        wake();
                    }
                    rec_failed = false;
                }
                if let Some((wtr, stream)) = &rec_writer {
                    let rec_img = rec_even_frame(&img, 1280);
                    let first = *rec_first_ts.get_or_insert(ts);
                    let pts = if ts > 0 { (ts - first).max(0) } else { rec_frame_no * 333_333 };
                    rec_frame_no += 1;
                    if let Err(e) = rec_write_frame(wtr, *stream, &rec_img, pts, 333_333) {
                        rec_failed = true;
                        if let Ok(mut g) = rec.lock() {
                            g.wanted = false;
                        }
                        let _ = tx.send(Msg::RecordingFailed(e));
                        wake();
                        if let Some((w, _)) = rec_writer.take() {
                            let _ = w.Finalize();
                        }
                        rec_path = None;
                    }
                }
            }
            if last_sent.elapsed() >= std::time::Duration::from_millis(66) {
                last_sent = std::time::Instant::now();
                let small = nv_codecs::downscale(&img, 1280);
                if tx.send(Msg::UvcFrame(small)).is_err() {
                    break;
                }
                wake();
            }
        }
        // Stream ending while recording: finalise the file so it is not left corrupt.
        if let Some((wtr, _)) = rec_writer.take() {
            let _ = wtr.Finalize();
            if let Some(p) = rec_path.take() {
                let _ = tx.send(Msg::RecordingDone(PathBuf::from(p), rec_dims.0, rec_dims.1));
                wake();
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod uvc_tests {
    use super::super::camera::focus_relative;
    use super::super::camera_tools::{canon_af_xy, displayed_to_camera, drain_jpegs, nikon_af_xy, parse_cam_props};
    use super::super::types::{guide_segments, Guide};
    use super::{rec_start_writer, rec_write_frame, uvc_convert_rgb32};

    #[test]
    fn rgb32_top_down_swaps_to_rgba_with_opaque_alpha() {
        // 2x2 BGRA rows, stride 8: [blue, green] / [red, white] in BGRA byte order.
        let buf: [u8; 16] = [255, 0, 0, 0, 0, 255, 0, 128, 0, 0, 255, 0, 255, 255, 255, 9];
        let img = uvc_convert_rgb32(buf.as_ptr(), buf.len(), 2, 2, 8).expect("frame");
        assert_eq!((img.width, img.height), (2, 2));
        assert_eq!(&img.rgba[0..4], &[0, 0, 255, 255]); // BGRA blue -> RGBA blue
        assert_eq!(&img.rgba[4..8], &[0, 255, 0, 255]); // green
        assert_eq!(&img.rgba[8..12], &[255, 0, 0, 255]); // red
        assert_eq!(&img.rgba[12..16], &[255, 255, 255, 255]); // white, alpha forced opaque
    }

    #[test]
    fn rgb32_bottom_up_with_stride_padding_flips_rows() {
        // Negative stride: buffer rows are bottom-up with 2 padding bytes per row.
        let buf: [u8; 20] = [
            0, 0, 255, 0, 255, 255, 255, 0, 77, 77, // bottom row in memory: red, white
            255, 0, 0, 0, 0, 255, 0, 0, 88, 88, // top row in memory: blue, green
        ];
        let img = uvc_convert_rgb32(buf.as_ptr(), buf.len(), 2, 2, -10).expect("frame");
        assert_eq!(&img.rgba[0..4], &[0, 0, 255, 255]); // top row first: blue
        assert_eq!(&img.rgba[8..12], &[255, 0, 0, 255]); // then red
    }

    #[test]
    fn cam_props_map_by_name_device_first() {
        let out = "ISO Speed|400\nExposure Time|1/125\nF-Number|3.2\nWhite Balance|Auto\nCapture Mode|M\nExposure Compensation|+0.3\nCurrent Intent|1\nitem:Format|{B96B3CA9-0728-11D3-9D7B-0000F81EF32E}\nitem:ISO Speed|800\nDocument Handling Select|1\n";
        let v = parse_cam_props(out);
        assert_eq!(v.iso.as_deref(), Some("400")); // device value wins over the item's
        assert_eq!(v.shutter.as_deref(), Some("1/125"));
        assert_eq!(v.aperture.as_deref(), Some("3.2"));
        assert_eq!(v.wb.as_deref(), Some("Auto"));
        assert_eq!(v.mode.as_deref(), Some("M"));
        assert_eq!(v.ev.as_deref(), Some("+0.3"));
        assert_eq!(v.format, None); // no readable format property present (a GUID does not count)
        assert_eq!(parse_cam_props("Format|JPEG\n").format.as_deref(), Some("JPEG"));
    }

    #[test]
    fn cam_props_empty_and_junk_give_nothing() {
        assert!(!parse_cam_props("").any());
        assert!(!parse_cam_props("no separator here\n|=\n").any());
    }

    #[test]
    fn focus_nudge_clamps_to_range() {
        assert_eq!(focus_relative(50, 1, 10, 0, 100), 60);
        assert_eq!(focus_relative(50, -4, 10, 0, 100), 10);
        assert_eq!(focus_relative(95, 4, 10, 0, 100), 100);
        assert_eq!(focus_relative(5, -4, 10, 0, 100), 0);
        assert_eq!(focus_relative(50, 1, 0, 0, 100), 51); // a zero step reported by the device counts as 1
    }

    #[test]
    fn rgb32_short_buffer_is_none() {
        let buf: [u8; 8] = [0; 8];
        assert!(uvc_convert_rgb32(buf.as_ptr(), buf.len(), 2, 2, 8).is_none());
        assert!(uvc_convert_rgb32(buf.as_ptr(), buf.len(), 0, 2, 8).is_none());
    }

    #[test]
    fn af_point_coordinates_scale_and_clamp() {
        assert_eq!(nikon_af_xy(0.0, 0.0, 640, 424), (0, 0));
        assert_eq!(nikon_af_xy(0.5, 0.5, 640, 424), (320, 212));
        assert_eq!(nikon_af_xy(1.0, 1.0, 640, 424), (640, 424));
        assert_eq!(nikon_af_xy(2.0, -1.0, 640, 424), (640, 0)); // clamped into the frame
        assert_eq!(canon_af_xy(0.0, 0.0), (1, 1));
        assert_eq!(canon_af_xy(1.0, 1.0), (3900, 2500));
        let (cx, cy) = canon_af_xy(0.5, 0.5);
        assert!((cx as i32 - 1950).abs() <= 1 && (cy as i32 - 1250).abs() <= 1, "centre maps to the middle of the FlexiZone range: {cx},{cy}");
        assert_eq!(canon_af_xy(3.0, -2.0), (3900, 1));
    }

    #[test]
    fn displayed_fraction_inverts_the_live_view_transforms() {
        let near = |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).abs() < 1e-6 && (a.1 - b.1).abs() < 1e-6;
        // No transform: identity.
        assert!(near(displayed_to_camera(0.25, 0.75, false, false, 0, 1.0, (0.0, 0.0)), (0.25, 0.75)));
        // Flips invert themselves.
        assert!(near(displayed_to_camera(0.25, 0.75, true, false, 0, 1.0, (0.0, 0.0)), (0.75, 0.75)));
        assert!(near(displayed_to_camera(0.25, 0.75, false, true, 0, 1.0, (0.0, 0.0)), (0.25, 0.25)));
        // One quarter turn (rotate_quarter q=1: out(u,v) = src(1-v, u), so back: src = (v, 1-u)).
        assert!(near(displayed_to_camera(0.25, 0.75, false, false, 1, 1.0, (0.0, 0.0)), (0.75, 0.75)));
        assert!(near(displayed_to_camera(0.25, 0.75, false, false, 2, 1.0, (0.0, 0.0)), (0.75, 0.25)));
        assert!(near(displayed_to_camera(0.25, 0.75, false, false, 3, 1.0, (0.0, 0.0)), (0.25, 0.25)));
        assert!(near(displayed_to_camera(0.25, 0.75, false, false, -1, 1.0, (0.0, 0.0)), (0.25, 0.25))); // -1 == 3 turns
        // Digital zoom 2x centred: the middle of the displayed picture is the frame centre,
        // its corners are the crop window's (0.25..0.75).
        assert!(near(displayed_to_camera(0.5, 0.5, false, false, 0, 2.0, (0.0, 0.0)), (0.5, 0.5)));
        assert!(near(displayed_to_camera(0.0, 1.0, false, false, 0, 2.0, (0.0, 0.0)), (0.25, 0.75)));
        // Zoomed and panned fully right: the window hugs the right edge.
        assert!(near(displayed_to_camera(1.0, 0.5, false, false, 0, 2.0, (0.45, 0.0)), (1.0, 0.5)));
    }

    #[test]
    fn mp4_sink_writer_produces_a_file() {
        // The recording path's encoder setup, exercised directly (the UVC and gphoto2 movie
        // recordings both write through it): three frames in, a finalised MP4 out.
        use windows::Win32::Media::MediaFoundation::{MFShutdown, MFStartup};
        let path = std::env::temp_dir().join(format!("nuimporter-writertest-{}.mp4", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let img = nv_codecs::Image::new(64, 48, vec![190u8; 64 * 48 * 4]);
        unsafe {
            assert!(MFStartup(0x0002_0070, 0).is_ok(), "MFStartup");
            let (writer, stream) = rec_start_writer(&path.display().to_string(), &img).expect("sink writer starts");
            for i in 0..3 {
                rec_write_frame(&writer, stream, &img, i * 333_333, 333_333).expect("frame writes");
            }
            let _ = writer.Finalize();
            let _ = MFShutdown();
        }
        let bytes = std::fs::read(&path).expect("mp4 exists");
        assert!(bytes.len() > 100, "mp4 has content ({} bytes)", bytes.len());
        assert_eq!(&bytes[4..8], b"ftyp");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn guides_have_the_lines_they_name_and_flip() {
        let has = |segs: &[(f32, f32, f32, f32)], want: (f32, f32, f32, f32)| {
            segs.iter().any(|s| (s.0 - want.0).abs() < 1e-4 && (s.1 - want.1).abs() < 1e-4 && (s.2 - want.2).abs() < 1e-4 && (s.3 - want.3).abs() < 1e-4)
        };
        // Thirds: four lines at 1/3 and 2/3.
        let t = guide_segments(Guide::Thirds, false, false);
        assert_eq!(t.len(), 4);
        assert!(has(&t, (1.0 / 3.0, 0.0, 1.0 / 3.0, 1.0)) && has(&t, (0.0, 2.0 / 3.0, 1.0, 2.0 / 3.0)));
        // Golden section: lines at the golden ratio positions.
        let g = guide_segments(Guide::Golden, false, false);
        assert!(has(&g, (0.618_034, 0.0, 0.618_034, 1.0)));
        // Center: crosshair through the middle.
        let c = guide_segments(Guide::Center, false, false);
        assert!(has(&c, (0.0, 0.5, 1.0, 0.5)) && has(&c, (0.5, 0.0, 0.5, 1.0)));
        // Diagonal flips its slope with a horizontal flip.
        let d = guide_segments(Guide::Diagonal, false, false);
        assert_eq!(d, vec![(0.0, 0.0, 1.0, 1.0)]);
        let df = guide_segments(Guide::Diagonal, true, false);
        assert_eq!(df, vec![(1.0, 0.0, 0.0, 1.0)]);
        let dfv = guide_segments(Guide::Diagonal, false, true);
        assert_eq!(dfv, vec![(0.0, 1.0, 1.0, 0.0)]);
        // Every guide stays inside the unit square, curves included.
        for guide in Guide::CYCLE {
            for s in guide_segments(guide, false, false) {
                assert!([s.0, s.1, s.2, s.3].iter().all(|v| (-0.001..=1.001).contains(v)), "{guide:?} segment {s:?} escapes");
            }
        }
        // Circle closes on itself; radial has eight spokes; bow has the X plus the midline.
        assert!(guide_segments(Guide::Circle, false, false).len() >= 48);
        assert_eq!(guide_segments(Guide::Radial, false, false).len(), 8);
        assert_eq!(guide_segments(Guide::Bow, false, false).len(), 3);
        assert!(guide_segments(Guide::SShape, false, false).len() >= 40);
        assert!(guide_segments(Guide::GoldenSpiral, false, false).len() > guide_segments(Guide::SpiralSection, false, false).len());
        assert!(guide_segments(Guide::GoldenTriangles, false, false).len() >= 4);
        assert!(guide_segments(Guide::Harmonious, false, false).len() >= 5);
        // The cycle walks every guide and returns to off.
        let mut cur = Guide::Off;
        for _ in 0..Guide::CYCLE.len() {
            cur = cur.next();
        }
        assert_eq!(cur, Guide::Off);
    }

    #[test]
    fn jpeg_stream_splitting_handles_garbage_and_splits() {
        let jpg = |body: &[u8]| {
            let mut v = vec![0xFF, 0xD8];
            v.extend_from_slice(body);
            v.extend_from_slice(&[0xFF, 0xD9]);
            v
        };
        // Garbage before the first frame is dropped; two frames come out whole.
        let mut buf: Vec<u8> = b"Capturing..\n".to_vec();
        buf.extend(jpg(b"frame-one"));
        buf.extend(jpg(b"frame-two"));
        let mut out: Vec<Vec<u8>> = Vec::new();
        drain_jpegs(&mut buf, &mut out);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0], jpg(b"frame-one"));
        assert_eq!(out[1], jpg(b"frame-two"));
        assert!(buf.is_empty());
        // A frame split across reads completes only when its EOI arrives.
        let whole = jpg(b"split-me");
        let mut buf: Vec<u8> = whole[..5].to_vec();
        let mut out: Vec<Vec<u8>> = Vec::new();
        drain_jpegs(&mut buf, &mut out);
        assert!(out.is_empty());
        buf.extend_from_slice(&whole[5..]);
        drain_jpegs(&mut buf, &mut out);
        assert_eq!(out, vec![whole]);
        // A marker split across reads (lone trailing 0xFF) survives the garbage sweep.
        let mut buf: Vec<u8> = vec![0x12, 0xFF];
        let mut out: Vec<Vec<u8>> = Vec::new();
        drain_jpegs(&mut buf, &mut out);
        assert_eq!(buf, vec![0xFF]);
        buf.extend_from_slice(&[0xD8, 0xAA, 0xFF, 0xD9]);
        drain_jpegs(&mut buf, &mut out);
        assert_eq!(out.len(), 1);
        // No frame at all: nothing comes out and the buffer is swept.
        let mut buf: Vec<u8> = b"no jpegs here".to_vec();
        drain_jpegs(&mut buf, &mut out);
        assert_eq!(out.len(), 1);
        assert!(buf.is_empty());
    }
}
