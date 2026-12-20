//! How the frame reaches the screen. As a rule: an 8-bit buffer, written through an sRGB view. On a screen in HDR (when
//! asked for with `Renderer::set_hdr`): a 16-bit floating-point buffer in scRGB (linear light, sRGB primaries, values
//! above 1.0 allowed).
//!
//! Everything is drawn the same way into either: in linear light with standard white at 1.0. In HDR, standard white has to
//! reach the screen brighter than scRGB's 1.0 (80 nits), so the frame is drawn into a picture of its own first and copied
//! to the buffer multiplied by that factor.

use crate::display::{self, Display};
use crate::{err, Renderer};
use windows::core::Interface;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;

/// What the user chose.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum HdrChoice {
    /// HDR output when the screen is in HDR.
    #[default]
    Auto,
    /// Never: the 8-bit output, also on an HDR screen.
    Off,
    /// The floating-point buffer also on a screen that is not in HDR (highlights are still tone mapped there). For
    /// finding out whether the kind of buffer changes how the screen shows the picture.
    Float,
}

/// How frames are made right now.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct OutputState {
    /// The buffer is floating point (scRGB).
    pub float: bool,
    /// The screen is in HDR and gets light above white as it is.
    pub hdr: bool,
    pub screen: Display,
}

/// The picture a frame is drawn into before it is copied, scaled, to the buffer.
pub(crate) struct Layer {
    pub rtv: ID3D11RenderTargetView,
    pub srv: ID3D11ShaderResourceView,
}

/// (floating-point buffer, HDR on the screen) for a choice on a screen.
pub fn wanted(choice: HdrChoice, screen: &Display) -> (bool, bool) {
    match choice {
        HdrChoice::Off => (false, false),
        HdrChoice::Auto => (screen.hdr, screen.hdr),
        HdrChoice::Float => (true, screen.hdr),
    }
}

impl Renderer {
    /// Let this renderer put HDR on the screen. Until this is called (gallery and editor never do) the output is 8-bit.
    /// True when the way frames are made has changed.
    pub fn set_hdr(&mut self, hwnd: HWND, choice: HdrChoice) -> Result<bool, String> {
        self.hdr_choice = Some(choice);
        self.refresh_output(hwnd)
    }

    /// Look at the screen the window is on now (it may have been moved, or HDR switched on or off) and change the output
    /// if that asks for it.
    pub fn refresh_output(&mut self, hwnd: HWND) -> Result<bool, String> {
        let Some(choice) = self.hdr_choice else { return Ok(false) };
        let screen = display::query(hwnd);
        let (float, hdr) = wanted(choice, &screen);
        let new = OutputState { float, hdr, screen };
        if new == self.output {
            return Ok(false);
        }
        let old = self.output;
        let rebuild = new.float != old.float || scale_of(&new) != scale_of(&old);
        self.output = new;
        if rebuild {
            if let Err(e) = self.rebuild_buffers(new.float != old.float) {
                // Fall back to the output that always works.
                self.output = OutputState { float: false, hdr: false, screen };
                self.rebuild_buffers(true)?;
                return Err(format!("HDR output is not available: {e}"));
            }
        }
        Ok(true)
    }

    pub fn output(&self) -> OutputState {
        self.output
    }

    /// Let go of every view of the buffer (it can't be resized while one is held).
    pub(crate) fn release_targets(&mut self) {
        unsafe {
            self.ctx.OMSetRenderTargets(None, None);
            self.ctx.PSSetShaderResources(0, Some(&[None]));
        }
        self.rtv = None;
        self.back_rtv = None;
        self.layer = None;
    }

    fn rebuild_buffers(&mut self, new_format: bool) -> Result<(), String> {
        self.release_targets();
        if new_format {
            if self.is_lost() {
                return Err("the graphics device was lost".into());
            }
            let Some(swapchain) = self.swapchain.clone() else { return Err("no swap chain".into()) };
            let (format, space) = if self.output.float { (DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_COLOR_SPACE_RGB_FULL_G10_NONE_P709) } else { (DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709) };
            unsafe {
                self.ctx.Flush();
                let r = swapchain.ResizeBuffers(0, self.size.0, self.size.1, format, DXGI_SWAP_CHAIN_FLAG(0));
                if let Err(e) = r {
                    return Err(self.fail(e, "ResizeBuffers"));
                }
                let chain: IDXGISwapChain3 = swapchain.cast().map_err(err("IDXGISwapChain3"))?;
                chain.SetColorSpace1(space).map_err(err("SetColorSpace1"))?;
            }
        }
        self.create_rtv()
    }

    /// The views of the buffer, and the layer in between when standard white has to be scaled.
    pub(crate) fn create_rtv(&mut self) -> Result<(), String> {
        let Some(swapchain) = self.swapchain.clone() else { return Err("no swap chain".into()) };
        unsafe {
            let back: ID3D11Texture2D = match swapchain.GetBuffer(0) {
                Ok(b) => b,
                Err(e) => return Err(self.fail(e, "GetBuffer")),
            };
            let mut rtv = None;
            if self.output.float {
                self.device.CreateRenderTargetView(&back, None, Some(&mut rtv)).map_err(err("CreateRenderTargetView"))?;
            } else {
                // sRGB view over a UNORM flip-model buffer => output is gamma-correct.
                let rd = D3D11_RENDER_TARGET_VIEW_DESC { Format: DXGI_FORMAT_B8G8R8A8_UNORM_SRGB, ViewDimension: D3D11_RTV_DIMENSION_TEXTURE2D, ..Default::default() };
                self.device.CreateRenderTargetView(&back, Some(&rd), Some(&mut rtv)).map_err(err("CreateRenderTargetView"))?;
            }
            if scale_of(&self.output) == 1.0 {
                self.rtv = rtv;
                self.back_rtv = None;
                self.layer = None;
                return Ok(());
            }
            let td = D3D11_TEXTURE2D_DESC {
                Width: self.size.0,
                Height: self.size.1,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_R16G16B16A16_FLOAT,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0) as u32,
                ..Default::default()
            };
            let mut tex = None;
            self.device.CreateTexture2D(&td, None, Some(&mut tex)).map_err(err("CreateTexture2D"))?;
            let tex: ID3D11Texture2D = tex.ok_or("layer")?;
            let (mut layer_rtv, mut srv) = (None, None);
            self.device.CreateRenderTargetView(&tex, None, Some(&mut layer_rtv)).map_err(err("CreateRenderTargetView"))?;
            self.device.CreateShaderResourceView(&tex, None, Some(&mut srv)).map_err(err("CreateSRV"))?;
            let layer = Layer { rtv: layer_rtv.ok_or("layer view")?, srv: srv.ok_or("layer srv")? };
            self.rtv = Some(layer.rtv.clone());
            self.back_rtv = rtv;
            self.layer = Some(layer);
        }
        Ok(())
    }

    /// Copy the layer to the buffer with standard white at the screen's brightness. Nothing to do without a layer.
    pub(crate) fn compose(&mut self) -> Result<(), String> {
        let (Some(srv), Some(back)) = (self.layer.as_ref().map(|l| l.srv.clone()), self.back_rtv.clone()) else { return Ok(()) };
        let s = scale_of(&self.output);
        let (w, h) = (self.size.0 as f32, self.size.1 as f32);
        unsafe {
            self.ctx.OMSetRenderTargets(Some(&[Some(back)]), None);
        }
        self.bind_quad_pipeline();
        unsafe {
            self.ctx.OMSetBlendState(None, None, 0xFFFF_FFFF); // a copy, alpha and all
        }
        self.set_clip(None);
        self.draw_quad(&srv, [0.0, 0.0, w, h], [w, h, 0.0, 1.0], [s, s, s, 1.0], [1.0, 1.0, 1.0, 2.0])?;
        unsafe {
            self.ctx.PSSetShaderResources(0, Some(&[None]));
        }
        Ok(())
    }

    /// The pixels of the frame as it is about to be shown (call between the drawing and `end`): row by row, for a
    /// floating-point buffer the linear scRGB numbers, for the 8-bit one the sRGB bytes / 255. For tests.
    pub fn frame_pixels(&mut self) -> Result<Vec<[f32; 4]>, String> {
        self.compose()?;
        let Some(swapchain) = self.swapchain.clone() else { return Err("no swap chain".into()) };
        unsafe {
            let back: ID3D11Texture2D = swapchain.GetBuffer(0).map_err(err("GetBuffer"))?;
            let mut td = D3D11_TEXTURE2D_DESC::default();
            back.GetDesc(&mut td);
            td.Usage = D3D11_USAGE_STAGING;
            td.BindFlags = 0;
            td.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
            td.MiscFlags = 0;
            let mut copy = None;
            self.device.CreateTexture2D(&td, None, Some(&mut copy)).map_err(err("CreateTexture2D"))?;
            let copy: ID3D11Texture2D = copy.ok_or("copy")?;
            self.ctx.CopyResource(&copy, &back);
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            self.ctx.Map(&copy, 0, D3D11_MAP_READ, 0, Some(&mut m)).map_err(err("Map"))?;
            let mut out = Vec::with_capacity((td.Width * td.Height) as usize);
            for y in 0..td.Height as usize {
                let row = (m.pData as *const u8).add(y * m.RowPitch as usize);
                for x in 0..td.Width as usize {
                    if td.Format == DXGI_FORMAT_R16G16B16A16_FLOAT {
                        let p = (row as *const u16).add(x * 4);
                        out.push(std::array::from_fn(|c| nv_codecs::hdr::from_f16(*p.add(c))));
                    } else {
                        let p = row.add(x * 4);
                        out.push([*p.add(2) as f32 / 255.0, *p.add(1) as f32 / 255.0, *p as f32 / 255.0, *p.add(3) as f32 / 255.0]);
                    }
                }
            }
            self.ctx.Unmap(&copy, 0);
            Ok(out)
        }
    }
}

/// What the frame is multiplied by on its way to the buffer.
fn scale_of(o: &OutputState) -> f32 {
    if o.float && o.hdr {
        o.screen.white_scale()
    } else {
        1.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hdr_output_only_where_it_is_asked_for() {
        let sdr = Display::default();
        let hdr = Display { hdr: true, white_nits: 200.0, max_nits: 600.0 };
        assert_eq!(wanted(HdrChoice::Auto, &sdr), (false, false), "a standard screen keeps the output it had");
        assert_eq!(wanted(HdrChoice::Auto, &hdr), (true, true));
        assert_eq!(wanted(HdrChoice::Off, &hdr), (false, false));
        assert_eq!(wanted(HdrChoice::Float, &sdr), (true, false), "the other buffer, but still tone mapped");
        assert_eq!(wanted(HdrChoice::Float, &hdr), (true, true));
    }
}
