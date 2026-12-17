//! Made-up moving pictures, for measuring the encoder without recording the screen.

use std::time::Duration;

use windows::Win32::Graphics::Direct3D11::{D3D11_BIND_RENDER_TARGET, D3D11_BOX, ID3D11Texture2D};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::core::Result;

use super::capture::Source;
use super::gpu::Gpu;
use super::now;

/// The pattern is this much bigger than the screen, so a moving window fits in it.
const MARGIN: u32 = 256;

pub struct Synthetic {
    gpu: Gpu,
    pattern: ID3D11Texture2D,
    picture: ID3D11Texture2D,
    count: u32,
    still: bool,
    newest: Option<i64>,
}

impl Synthetic {
    /// `still` shows one picture and then nothing new, like an idle desktop.
    pub fn start(gpu: &Gpu, still: bool) -> Result<Self> {
        let big = (gpu.size.0 + MARGIN, gpu.size.1 + MARGIN);
        let pattern = gpu.texture(
            big,
            DXGI_FORMAT_B8G8R8A8_UNORM,
            D3D11_BIND_RENDER_TARGET,
            Some(&pixels(big)),
        )?;
        let picture = gpu.texture(
            gpu.size,
            DXGI_FORMAT_B8G8R8A8_UNORM,
            D3D11_BIND_RENDER_TARGET,
            None,
        )?;
        Ok(Self {
            gpu: gpu.clone(),
            pattern,
            picture,
            count: 0,
            still,
            newest: None,
        })
    }
}

/// Coloured tiles with some grain, so the encoder has real work to do.
fn pixels((width, height): (u32, u32)) -> Vec<u8> {
    let mut seed = 1u32;
    let mut pixels = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let grain = (seed >> 28) as u8;
            let tile = ((x / 37 * 53) ^ (y / 29 * 91)) as u8;
            let slope = (x / 9) as u8 / 2;
            pixels.extend_from_slice(&[
                tile / 2 + grain,
                slope + grain,
                200 - tile / 3 + grain,
                255,
            ]);
        }
    }
    pixels
}

impl Source for Synthetic {
    fn poll(&mut self, wait: Duration) -> Result<Option<i64>> {
        if self.newest.is_none() {
            if self.still && self.count > 0 {
                std::thread::sleep(wait);
                return Ok(None);
            }
            self.count += 1;
            self.newest = Some(now());
        }
        Ok(self.newest)
    }

    fn take(&mut self, with: &mut dyn FnMut(&ID3D11Texture2D) -> Result<()>) -> Result<()> {
        self.newest = None;
        let (width, height) = self.gpu.size;
        let (x, y) = (self.count * 3 % MARGIN, self.count * 2 % MARGIN);
        let window = D3D11_BOX {
            left: x,
            top: y,
            front: 0,
            right: x + width,
            bottom: y + height,
            back: 1,
        };
        unsafe {
            self.gpu.context.CopySubresourceRegion(
                &self.picture,
                0,
                0,
                0,
                0,
                &self.pattern,
                0,
                Some(&window),
            );
        }
        with(&self.picture)
    }

    fn wants_pacing(&self) -> bool {
        true
    }
}
