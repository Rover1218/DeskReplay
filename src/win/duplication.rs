//! Desktop Duplication of one monitor. The mouse pointer is not drawn yet.

use std::time::Duration;

use windows::Win32::Foundation::E_FAIL;
use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;
use windows::Win32::Graphics::Dxgi::{
    DXGI_ERROR_WAIT_TIMEOUT, DXGI_OUTDUPL_FRAME_INFO, IDXGIOutput1, IDXGIOutputDuplication,
    IDXGIResource,
};
use windows::core::{Interface, Result};

use super::capture::Source;
use super::from_qpc;
use super::gpu::Gpu;

pub struct Duplication {
    duplication: IDXGIOutputDuplication,
    newest: Option<(ID3D11Texture2D, i64)>,
}

impl Duplication {
    pub fn start(gpu: &Gpu) -> Result<Self> {
        let output: IDXGIOutput1 = gpu.output.as_ref().ok_or(E_FAIL)?.cast()?;
        Ok(Self {
            duplication: unsafe { output.DuplicateOutput(&gpu.device)? },
            newest: None,
        })
    }
}

impl Source for Duplication {
    fn poll(&mut self, wait: Duration) -> Result<Option<i64>> {
        if self.newest.is_none() {
            let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
            let mut resource: Option<IDXGIResource> = None;
            let wait = wait.as_millis() as u32;
            match unsafe {
                self.duplication
                    .AcquireNextFrame(wait, &mut info, &mut resource)
            } {
                Ok(()) if info.LastPresentTime != 0 => {
                    self.newest = Some((
                        resource.ok_or(E_FAIL)?.cast()?,
                        from_qpc(info.LastPresentTime),
                    ));
                }
                // Only the pointer moved.
                Ok(()) => unsafe { self.duplication.ReleaseFrame()? },
                Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => {}
                Err(e) => return Err(e),
            }
        }
        Ok(self.newest.as_ref().map(|(_, time)| *time))
    }

    fn take(&mut self, with: &mut dyn FnMut(&ID3D11Texture2D) -> Result<()>) -> Result<()> {
        let (texture, _) = self.newest.take().ok_or(E_FAIL)?;
        let result = with(&texture);
        drop(texture);
        unsafe { self.duplication.ReleaseFrame()? };
        result
    }

    fn wants_pacing(&self) -> bool {
        true
    }
}
