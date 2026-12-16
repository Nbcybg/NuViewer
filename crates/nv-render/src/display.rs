//! What the screen a window is on can do: HDR or not, and how bright Windows makes standard white on it.

use windows::core::Interface;
use windows::Win32::Devices::Display::{
    DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes, QueryDisplayConfig, DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL, DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, DISPLAYCONFIG_DEVICE_INFO_HEADER,
    DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO, DISPLAYCONFIG_SDR_WHITE_LEVEL, DISPLAYCONFIG_SOURCE_DEVICE_NAME, QDC_ONLY_ACTIVE_PATHS,
};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Dxgi::Common::DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020;
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1, IDXGIOutput6};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, HMONITOR, MONITORINFO, MONITORINFOEXW, MONITOR_DEFAULTTONEAREST};

/// The brightness of standard white that scRGB counts as 1.0, in nits.
pub const SCRGB_WHITE_NITS: f32 = 80.0;

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Display {
    /// Windows drives the screen in HDR right now (HDR switched on for it).
    pub hdr: bool,
    /// How bright standard white is on it in HDR (the "SDR content brightness" setting), in nits.
    pub white_nits: f32,
    /// The brightest the screen says it can be, in nits (0 = it does not say).
    pub max_nits: f32,
}

impl Default for Display {
    fn default() -> Display {
        Display { hdr: false, white_nits: SCRGB_WHITE_NITS, max_nits: 0.0 }
    }
}

impl Display {
    /// What every value of a standard picture is multiplied by in an scRGB frame on this screen. In HDR, 1.0 means 80
    /// nits and standard white is brighter than that; otherwise 1.0 already is the screen's white.
    pub fn white_scale(&self) -> f32 {
        if self.hdr {
            (self.white_nits / SCRGB_WHITE_NITS).max(0.1)
        } else {
            1.0
        }
    }

    /// `NV_HDR_ASSUME=203` (nits of standard white): act as if the screen were in HDR. For tests on a screen that is not:
    /// what then reaches it is not right to look at, only the numbers in the frame are.
    pub fn assumed(text: &str) -> Option<Display> {
        let nits: f32 = text.trim().parse().ok().filter(|v: &f32| v.is_finite() && (80.0..=1000.0).contains(v))?;
        Some(Display { hdr: true, white_nits: nits, max_nits: 1000.0 })
    }
}

/// The screen the window is (mostly) on.
pub fn query(hwnd: HWND) -> Display {
    if let Some(d) = std::env::var("NV_HDR_ASSUME").ok().and_then(|v| Display::assumed(&v)) {
        return d;
    }
    unsafe {
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let Some((hdr, max_nits)) = output_of(monitor) else { return Display::default() };
        let white_nits = if hdr { sdr_white_nits(monitor).unwrap_or(SCRGB_WHITE_NITS) } else { SCRGB_WHITE_NITS };
        Display { hdr, white_nits, max_nits }
    }
}

/// (in HDR, peak nits) of the output that drives `monitor`.
unsafe fn output_of(monitor: HMONITOR) -> Option<(bool, f32)> {
    // A new factory each time: an old one keeps reporting how things were when it was made.
    let factory: IDXGIFactory1 = CreateDXGIFactory1().ok()?;
    for a in 0.. {
        let Ok(adapter) = factory.EnumAdapters1(a) else { break };
        for o in 0.. {
            let Ok(output) = adapter.EnumOutputs(o) else { break };
            let Ok(output6) = output.cast::<IDXGIOutput6>() else { continue };
            let Ok(desc) = output6.GetDesc1() else { continue };
            if desc.Monitor == monitor {
                return Some((desc.ColorSpace == DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020, desc.MaxLuminance.max(0.0)));
            }
        }
    }
    None
}

unsafe fn sdr_white_nits(monitor: HMONITOR) -> Option<f32> {
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
    if !GetMonitorInfoW(monitor, &mut info as *mut MONITORINFOEXW as *mut MONITORINFO).as_bool() {
        return None;
    }
    let (mut n_paths, mut n_modes) = (0u32, 0u32);
    GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut n_paths, &mut n_modes).ok().ok()?;
    let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); n_paths as usize];
    let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); n_modes as usize];
    QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS, &mut n_paths, paths.as_mut_ptr(), &mut n_modes, modes.as_mut_ptr(), None).ok().ok()?;
    for path in paths.iter().take(n_paths as usize) {
        let mut source = DISPLAYCONFIG_SOURCE_DEVICE_NAME {
            header: DISPLAYCONFIG_DEVICE_INFO_HEADER { r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, size: std::mem::size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32, adapterId: path.sourceInfo.adapterId, id: path.sourceInfo.id },
            ..Default::default()
        };
        if DisplayConfigGetDeviceInfo(&mut source.header) != 0 || source.viewGdiDeviceName != info.szDevice {
            continue;
        }
        let mut level = DISPLAYCONFIG_SDR_WHITE_LEVEL {
            header: DISPLAYCONFIG_DEVICE_INFO_HEADER { r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL, size: std::mem::size_of::<DISPLAYCONFIG_SDR_WHITE_LEVEL>() as u32, adapterId: path.targetInfo.adapterId, id: path.targetInfo.id },
            ..Default::default()
        };
        // 1000 means 80 nits.
        return (DisplayConfigGetDeviceInfo(&mut level.header) == 0 && level.SDRWhiteLevel > 0).then(|| level.SDRWhiteLevel as f32 / 1000.0 * SCRGB_WHITE_NITS);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standard_white_is_scaled_only_in_hdr() {
        assert_eq!(Display::default().white_scale(), 1.0);
        assert_eq!(Display { hdr: false, white_nits: 300.0, max_nits: 400.0 }.white_scale(), 1.0);
        assert_eq!(Display { hdr: true, white_nits: 200.0, max_nits: 600.0 }.white_scale(), 2.5);
        assert_eq!(Display::assumed(" 240 "), Some(Display { hdr: true, white_nits: 240.0, max_nits: 1000.0 }));
        for bad in ["", "yes", "0", "79", "5000", "nan"] {
            assert_eq!(Display::assumed(bad), None, "{bad}");
        }
    }
}
