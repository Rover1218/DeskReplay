//! Windows Graphics Capture of one monitor, or of one window.

use std::sync::mpsc::{Receiver, sync_channel};
use std::time::Duration;

use windows::Foundation::{TimeSpan, TypedEventHandler};
use windows::Graphics::Capture::{
    Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureAccess,
    GraphicsCaptureAccessKind, GraphicsCaptureItem, GraphicsCaptureSession,
};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::SizeInt32;
use windows::Security::Authorization::AppCapabilityAccess::{
    AppCapability, AppCapabilityAccessStatus as Access,
};
use windows::Win32::Foundation::{E_FAIL, HWND};
use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::Graphics::Gdi::HMONITOR;
use windows::Win32::System::WinRT::Direct3D11::{
    CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::core::{HSTRING, Interface, Result, factory};

use super::capture::Source;
use super::gpu::Gpu;

/// One picture may wait here while the next one arrives.
const PICTURES_IN_POOL: i32 = 2;

pub struct Wgc {
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    arrived: Receiver<()>,
    newest: Option<Direct3D11CaptureFrame>,
    size: SizeInt32,
    /// What Windows said about hiding the yellow border.
    pub border: String,
}

/// How many pictures are wanted, and how many the screen shows.
#[derive(Clone, Copy, Debug)]
pub struct Rate {
    pub fps: u32,
    pub refresh: u32,
}

impl Wgc {
    pub fn of_monitor(gpu: &Gpu, monitor: HMONITOR, rate: Rate, cursor: bool) -> Result<Self> {
        let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
        // SAFETY: fails for a monitor that is gone.
        let item = unsafe { interop.CreateForMonitor(monitor)? };
        Self::start(gpu, &item, rate, cursor)
    }

    /// Also shows the window while others cover it, but not while it is minimised.
    pub fn of_window(gpu: &Gpu, window: HWND, rate: Rate, cursor: bool) -> Result<Self> {
        let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
        // SAFETY: fails for a window that is gone.
        let item = unsafe { interop.CreateForWindow(window)? };
        Self::start(gpu, &item, rate, cursor)
    }

    fn start(gpu: &Gpu, item: &GraphicsCaptureItem, rate: Rate, cursor: bool) -> Result<Self> {
        let size = item.Size()?;
        let dxgi: IDXGIDevice = gpu.device.cast()?;
        let device: IDirect3DDevice =
            unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi)? }.cast()?;
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
            &device,
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            PICTURES_IN_POOL,
            size,
        )?;
        let (tell, arrived) = sync_channel(1);
        pool.FrameArrived(&TypedEventHandler::new(move |_, _| {
            let _ = tell.try_send(());
            Ok(())
        }))?;
        let session = pool.CreateCaptureSession(item)?;
        let border = hide_border(&session);
        // Windows before 2004 always shows the pointer.
        let _ = session.SetIsCursorCaptureEnabled(cursor);
        // Older Windows versions cannot limit the rate; the pacer still does.
        let _ = session.SetMinUpdateInterval(interval(rate));
        session.StartCapture()?;
        Ok(Self {
            pool,
            session,
            arrived,
            newest: None,
            size,
            border,
        })
    }

    /// The size of its pictures.
    pub fn size(&self) -> (u32, u32) {
        (self.size.Width as u32, self.size.Height as u32)
    }

    /// Whether what is shown has another size by now, so its pictures are cut off or have an
    /// empty edge.
    pub fn has_other_size(&self) -> bool {
        self.newest
            .as_ref()
            .is_some_and(|frame| frame.ContentSize().is_ok_and(|size| size != self.size))
    }
}

/// Asks for whole screen refreshes only: at 144 Hz, 60 FPS needs every second one.
/// A little less than that, so a picture that is slightly early still counts.
fn interval(rate: Rate) -> TimeSpan {
    let refresh = rate.refresh.max(1);
    let every = (refresh / rate.fps.max(1)).max(1);
    TimeSpan::from_micros(i64::from(every) * 900_000 / i64::from(refresh))
}

/// Whether Windows lets this copy of the app record without drawing a yellow border around
/// the screen. An installed copy always may; the Store's copy needs the person's yes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Border {
    CanGo,
    MustAsk,
    Stays,
}

pub fn border() -> Border {
    let name = HSTRING::from("graphicsCaptureWithoutBorder");
    border_for(AppCapability::Create(&name).and_then(|c| c.CheckAccess()))
}

fn border_for(access: Result<Access>) -> Border {
    match access {
        Ok(Access::UserPromptRequired) => Border::MustAsk,
        Ok(Access::DeniedByUser | Access::DeniedBySystem | Access::NotDeclaredByApp) => {
            Border::Stays
        }
        // Allowed, or a Windows that does not know the question.
        _ => Border::CanGo,
    }
}

/// Lets Windows ask whether the border may go, and waits for the answer, however long that
/// takes: never call it where recording or a window would wait.
pub fn ask_to_hide_border() -> bool {
    GraphicsCaptureAccess::RequestAccessAsync(GraphicsCaptureAccessKind::Borderless)
        .and_then(|answer| answer.join())
        .is_ok_and(|answer| answer == Access::Allowed)
}

fn hide_border(session: &GraphicsCaptureSession) -> String {
    let access = border();
    if access != Border::CanGo {
        return format!("permission {access:?}, so it is shown");
    }
    // Answered at once, since the permission is there.
    let granted = ask_to_hide_border();
    let asked = session.SetIsBorderRequired(false);
    format!(
        "permission {granted}, hiding it {asked:?}, border still required {:?}",
        session.IsBorderRequired()
    )
}

impl Source for Wgc {
    fn poll(&mut self, wait: Duration) -> Result<Option<i64>> {
        let _ = self.arrived.recv_timeout(wait);
        while let Ok(frame) = self.pool.TryGetNextFrame() {
            if let Some(old) = self.newest.replace(frame) {
                let _ = old.Close();
            }
        }
        let Some(frame) = &self.newest else {
            return Ok(None);
        };
        Ok(Some(frame.SystemRelativeTime()?.ticks()))
    }

    fn take(&mut self, with: &mut dyn FnMut(&ID3D11Texture2D) -> Result<()>) -> Result<()> {
        let frame = self.newest.take().ok_or(E_FAIL)?;
        let access: IDirect3DDxgiInterfaceAccess = frame.Surface()?.cast()?;
        let result = with(&unsafe { access.GetInterface()? });
        let _ = frame.Close();
        result
    }
}

impl Drop for Wgc {
    fn drop(&mut self) {
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_question_still_open_is_asked() {
        assert_eq!(border_for(Ok(Access::UserPromptRequired)), Border::MustAsk);
        assert_eq!(border_for(Ok(Access::Allowed)), Border::CanGo);
        assert_eq!(border_for(Ok(Access::DeniedByUser)), Border::Stays);
        assert_eq!(
            border_for(Err(E_FAIL.into())),
            Border::CanGo,
            "older Windows"
        );
    }
}
