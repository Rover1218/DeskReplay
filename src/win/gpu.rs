//! The graphics chip that drives the chosen monitor, and colour conversion on it.

use std::mem::ManuallyDrop;

use windows::Win32::Foundation::{E_FAIL, HMODULE, POINT, RECT};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
use windows::Win32::Graphics::Direct3D10::ID3D10Multithread;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_NV12, DXGI_RATIONAL, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE, IDXGIAdapter1, IDXGIFactory1,
    IDXGIFactory6, IDXGIOutput,
};
use windows::Win32::Graphics::Gdi::{HMONITOR, MONITOR_DEFAULTTOPRIMARY, MonitorFromPoint};
use windows::core::{Interface, Result};

pub fn primary_monitor() -> HMONITOR {
    unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) }
}

#[derive(Clone)]
pub struct Gpu {
    pub adapter: IDXGIAdapter1,
    /// The screen this chip drives, if it is the one chosen.
    pub output: Option<IDXGIOutput>,
    pub device: ID3D11Device,
    pub context: ID3D11DeviceContext,
    pub name: String,
    /// Size of the monitor in real pixels.
    pub size: (u32, u32),
}

impl Gpu {
    /// Opens the chip that drives `monitor`. Capturing and encoding there avoids copying
    /// every picture through main memory.
    pub fn for_monitor(monitor: HMONITOR) -> Result<Self> {
        let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1()? };
        let adapters = (0..).map_while(|i| unsafe { factory.EnumAdapters1(i) }.ok());
        for adapter in adapters {
            let outputs = (0..).map_while(|i| unsafe { adapter.EnumOutputs(i) }.ok());
            for output in outputs {
                let desc = unsafe { output.GetDesc()? };
                if desc.Monitor == monitor {
                    let r = desc.DesktopCoordinates;
                    let size = ((r.right - r.left) as u32, (r.bottom - r.top) as u32);
                    return Self::open(adapter.clone(), Some(output), size);
                }
            }
        }
        Err(E_FAIL.into())
    }

    /// Opens `adapter` for recording `monitor`. The screen's output is only found when this
    /// chip drives it, which Desktop Duplication needs.
    pub fn for_chip(adapter: IDXGIAdapter1, monitor: HMONITOR, size: (u32, u32)) -> Result<Self> {
        let output = (0..)
            .map_while(|i| unsafe { adapter.EnumOutputs(i) }.ok())
            .find(|o| unsafe { o.GetDesc() }.is_ok_and(|d| d.Monitor == monitor));
        Self::open(adapter, output, size)
    }

    /// The chip Windows picks for games: the fast one on a laptop with two.
    pub fn game_adapter() -> Result<IDXGIAdapter1> {
        let factory: IDXGIFactory6 = unsafe { CreateDXGIFactory1()? };
        unsafe { factory.EnumAdapterByGpuPreference(0, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE) }
    }

    /// Opens another chip, such as the one games run on, for pictures of `size`.
    pub fn for_adapter(adapter: IDXGIAdapter1, size: (u32, u32)) -> Result<Self> {
        Self::open(adapter, None, size)
    }

    fn open(adapter: IDXGIAdapter1, output: Option<IDXGIOutput>, size: (u32, u32)) -> Result<Self> {
        let (mut device, mut context) = (None, None);
        unsafe {
            D3D11CreateDevice(
                &adapter,
                D3D_DRIVER_TYPE_UNKNOWN,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
        }
        let device: ID3D11Device = device.ok_or(E_FAIL)?;
        let context: ID3D11DeviceContext = context.ok_or(E_FAIL)?;
        let desc = unsafe {
            let _ = context
                .cast::<ID3D10Multithread>()?
                .SetMultithreadProtected(true);
            adapter.GetDesc1()?
        };
        let name = String::from_utf16_lossy(&desc.Description)
            .trim_end_matches('\0')
            .to_owned();
        Ok(Self {
            adapter,
            output,
            device,
            context,
            name,
            size,
        })
    }

    /// `data`, if given, holds four bytes per pixel.
    pub fn texture(
        &self,
        (width, height): (u32, u32),
        format: DXGI_FORMAT,
        bind: D3D11_BIND_FLAG,
        data: Option<&[u8]>,
    ) -> Result<ID3D11Texture2D> {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: bind.0 as u32,
            ..Default::default()
        };
        if data.is_some_and(|d| d.len() < width as usize * height as usize * 4) {
            return Err(E_FAIL.into());
        }
        let initial = data.map(|d| D3D11_SUBRESOURCE_DATA {
            pSysMem: d.as_ptr().cast(),
            SysMemPitch: width * 4,
            SysMemSlicePitch: 0,
        });
        let mut texture = None;
        unsafe {
            self.device.CreateTexture2D(
                &desc,
                initial.as_ref().map(std::ptr::from_ref),
                Some(&mut texture),
            )?;
        }
        texture.ok_or_else(|| E_FAIL.into())
    }

    /// A picture in the form the encoder takes.
    pub fn nv12(&self, size: (u32, u32)) -> Result<ID3D11Texture2D> {
        self.texture(
            size,
            DXGI_FORMAT_NV12,
            D3D11_BIND_RENDER_TARGET | D3D11_BIND_VIDEO_ENCODER,
            None,
        )
        .or_else(|_| self.texture(size, DXGI_FORMAT_NV12, D3D11_BIND_RENDER_TARGET, None))
    }
}

const BLACK: D3D11_VIDEO_COLOR = D3D11_VIDEO_COLOR {
    Anonymous: D3D11_VIDEO_COLOR_0 {
        RGBA: D3D11_VIDEO_COLOR_RGBA {
            R: 0.0,
            G: 0.0,
            B: 0.0,
            A: 1.0,
        },
    },
};

/// Turns screen pictures (BGRA) into encoder pictures (NV12), resizing if needed.
/// Based on SlimFrames' `Processor` (MIT, Copyright (c) 2026 AgentNoobff).
pub struct Converter {
    device: ID3D11VideoDevice,
    context: ID3D11VideoContext,
    enumerator: ID3D11VideoProcessorEnumerator,
    processor: ID3D11VideoProcessor,
}

/// The biggest area with the shape of `input` in the middle of `output`. A shape that is
/// nearly the same fills it: a few lines more or less are not worth a black edge.
fn fit(input: (u32, u32), output: (u32, u32)) -> RECT {
    /// In percent.
    const NEARLY: u64 = 2;
    let (iw, ih) = (u64::from(input.0.max(1)), u64::from(input.1.max(1)));
    let (ow, oh) = (u64::from(output.0), u64::from(output.1));
    let (across, down) = (iw * oh, ow * ih);
    if across.abs_diff(down) * 100 <= down * NEARLY {
        return whole(output);
    }
    // Whole pairs, since two pixels share their colour.
    let even = |v: u64| (v / 2 * 2) as i32;
    let (w, h) = if across > down {
        (even(ow), even(ow * ih / iw))
    } else {
        (even(oh * iw / ih), even(oh))
    };
    let (left, top) = (even((ow - w as u64) / 2), even((oh - h as u64) / 2));
    RECT {
        left,
        top,
        right: left + w,
        bottom: top + h,
    }
}

fn whole((w, h): (u32, u32)) -> RECT {
    RECT {
        left: 0,
        top: 0,
        right: w as i32,
        bottom: h as i32,
    }
}

impl Converter {
    /// Fills the output, whatever its shape.
    pub fn new(gpu: &Gpu, input: (u32, u32), output: (u32, u32)) -> Result<Self> {
        Self::with_place(gpu, input, output, whole(output))
    }

    /// Keeps the shape of the input, with black around it.
    pub fn fitted(gpu: &Gpu, input: (u32, u32), output: (u32, u32)) -> Result<Self> {
        Self::with_place(gpu, input, output, fit(input, output))
    }

    fn with_place(gpu: &Gpu, input: (u32, u32), output: (u32, u32), place: RECT) -> Result<Self> {
        let device: ID3D11VideoDevice = gpu.device.cast()?;
        let context: ID3D11VideoContext = gpu.context.cast()?;
        let rate = DXGI_RATIONAL {
            Numerator: 60,
            Denominator: 1,
        };
        let content = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
            InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            InputFrameRate: rate,
            InputWidth: input.0,
            InputHeight: input.1,
            OutputFrameRate: rate,
            OutputWidth: output.0,
            OutputHeight: output.1,
            Usage: D3D11_VIDEO_USAGE_OPTIMAL_SPEED,
        };
        // Screen colours in (full range), BT.709 video colours out (16-235).
        let full_rgb = D3D11_VIDEO_PROCESSOR_COLOR_SPACE { _bitfield: 0 };
        let bt709_limited = D3D11_VIDEO_PROCESSOR_COLOR_SPACE {
            _bitfield: (1 << 2) | (1 << 4),
        };
        unsafe {
            let enumerator = device.CreateVideoProcessorEnumerator(&content)?;
            let processor = device.CreateVideoProcessor(&enumerator, 0)?;
            context.VideoProcessorSetStreamAutoProcessingMode(&processor, 0, false);
            context.VideoProcessorSetStreamSourceRect(&processor, 0, true, Some(&whole(input)));
            context.VideoProcessorSetStreamDestRect(&processor, 0, true, Some(&place));
            context.VideoProcessorSetStreamColorSpace(&processor, 0, &full_rgb);
            context.VideoProcessorSetOutputColorSpace(&processor, &bt709_limited);
            context.VideoProcessorSetOutputBackgroundColor(&processor, false, &BLACK);
            Ok(Self {
                device,
                context,
                enumerator,
                processor,
            })
        }
    }

    pub fn convert(&self, from: &ID3D11Texture2D, to: &ID3D11Texture2D) -> Result<()> {
        let from_desc = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
            FourCC: 0,
            ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
            Anonymous: D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0 {
                Texture2D: D3D11_TEX2D_VPIV {
                    MipSlice: 0,
                    ArraySlice: 0,
                },
            },
        };
        let to_desc = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
            ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
            Anonymous: D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0 {
                Texture2D: D3D11_TEX2D_VPOV { MipSlice: 0 },
            },
        };
        unsafe {
            let (mut input, mut output) = (None, None);
            self.device.CreateVideoProcessorInputView(
                from,
                &self.enumerator,
                &from_desc,
                Some(&mut input),
            )?;
            self.device.CreateVideoProcessorOutputView(
                to,
                &self.enumerator,
                &to_desc,
                Some(&mut output),
            )?;
            let output: ID3D11VideoProcessorOutputView = output.ok_or(E_FAIL)?;
            let mut stream = D3D11_VIDEO_PROCESSOR_STREAM {
                Enable: true.into(),
                pInputSurface: ManuallyDrop::new(input),
                ..Default::default()
            };
            let result = self.context.VideoProcessorBlt(
                &self.processor,
                &output,
                0,
                std::slice::from_ref(&stream),
            );
            ManuallyDrop::drop(&mut stream.pInputSurface);
            result
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edges(input: (u32, u32), output: (u32, u32)) -> (i32, i32, i32, i32) {
        let r = fit(input, output);
        (r.left, r.top, r.right, r.bottom)
    }

    #[test]
    fn a_window_keeps_its_shape() {
        let full_hd = (1920, 1080);
        assert_eq!(edges((3840, 2160), full_hd), (0, 0, 1920, 1080));
        assert_eq!(edges((1920, 1088), full_hd), (0, 0, 1920, 1080), "nearly");
        assert_eq!(edges((1280, 960), full_hd), (240, 0, 1680, 1080), "4:3");
        assert_eq!(edges((2560, 1080), full_hd), (0, 134, 1920, 944), "21:9");
    }
}
