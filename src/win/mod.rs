//! Everything that talks to Windows.

pub mod aac;
pub mod audio;
mod behind;
pub mod capture;
pub mod detect;
pub mod duplication;
pub mod encoder;
pub mod gpu;
pub mod metrics;
pub mod net;
pub mod recorder;
pub mod signature;
pub mod synthetic;
pub mod verify;
pub mod wgc;

use windows::Win32::Media::MediaFoundation::{MF_VERSION, MFSTARTUP_LITE, MFShutdown, MFStartup};
use windows::Win32::Media::{TIMERR_NOERROR, timeBeginPeriod, timeEndPeriod};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::core::Result;

/// Lets this program use the NVIDIA chip on a laptop with two graphics chips. Without it the
/// NVIDIA driver refuses to start its encoder here. Exported by `build.rs`.
#[used]
#[unsafe(no_mangle)]
pub static NvOptimusEnablement: u32 = 1;

/// Moves a COM object to another thread. Only for objects Windows documents as usable
/// from any thread: D3D11 (with multithread protection), Media Foundation and WASAPI.
pub struct AnyThread<T>(pub T);
unsafe impl<T> Send for AnyThread<T> {}
unsafe impl<T> Sync for AnyThread<T> {}

impl<T> AnyThread<T> {
    pub fn into_inner(self) -> T {
        self.0
    }
}

/// Keeps Media Foundation running while it lives.
pub struct MediaFoundation(());

impl MediaFoundation {
    pub fn start() -> Result<Self> {
        unsafe { MFStartup(MF_VERSION, MFSTARTUP_LITE)? };
        Ok(Self(()))
    }
}

impl Drop for MediaFoundation {
    fn drop(&mut self) {
        let _ = unsafe { MFShutdown() };
    }
}

/// Real pixels instead of pixels scaled for 125% text size. Call before any window or screen
/// call; later calls do nothing.
pub fn use_real_pixels() {
    use windows::Win32::UI::HiDpi::{
        DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
    };
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
}

/// Runs `make` so that the windows it makes follow the scale of the main screen only. The
/// main window is drawn for that one scale; on a screen with another scale Windows then
/// stretches the whole window, instead of resizing only its Windows-made parts and leaving
/// the drawn ones out of line with them.
pub fn with_main_screen_scale<R>(make: impl FnOnce() -> R) -> R {
    use windows::Win32::UI::HiDpi::{
        DPI_AWARENESS_CONTEXT_SYSTEM_AWARE, SetThreadDpiAwarenessContext,
    };
    let before = unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_SYSTEM_AWARE) };
    let made = make();
    if !before.0.is_null() {
        unsafe { SetThreadDpiAwarenessContext(before) };
    }
    made
}

/// Asks Windows not to slow this program down to save power, which Windows 11 may do to a
/// program with no visible window. A precaution: one background test once got about one
/// picture a second, but that could not be repeated, and side-by-side runs with and without
/// this call measured the same (about 53 pictures a second).
pub fn keep_full_speed() -> Result<()> {
    use windows::Win32::System::Threading::{
        GetCurrentProcess, PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        PROCESS_POWER_THROTTLING_EXECUTION_SPEED, PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION,
        PROCESS_POWER_THROTTLING_STATE, ProcessPowerThrottling, SetProcessInformation,
    };
    // A flag in the control mask with its state bit cleared means "never throttle this".
    let state = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED
            | PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION,
        StateMask: 0,
    };
    unsafe {
        SetProcessInformation(
            GetCurrentProcess(),
            ProcessPowerThrottling,
            (&raw const state).cast(),
            size_of_val(&state) as u32,
        )
    }
}

/// Windows' clock ticks every 1 ms instead of every 15.6 ms while this exists.
///
/// Intel's encoder waits on that clock: with the usual ticks each picture took it about
/// 31 ms, so 60 FPS became 32. Letting it queue pictures also cured that, but held 12 MB
/// more in RAM.
pub struct FastClock(());

impl FastClock {
    /// `None` when the usual clock is enough (up to 30 FPS) or Windows refuses.
    pub fn for_fps(fps: u32) -> Option<Self> {
        // SAFETY: takes no pointers; `drop` gives back what was asked for here.
        let granted = || unsafe { timeBeginPeriod(CLOCK_MS) } == TIMERR_NOERROR;
        (fps > USUAL_CLOCK_FPS && granted()).then_some(Self(()))
    }
}

impl Drop for FastClock {
    fn drop(&mut self) {
        // SAFETY: pairs with the successful `timeBeginPeriod` in `for_fps`.
        unsafe { timeEndPeriod(CLOCK_MS) };
    }
}

const CLOCK_MS: u32 = 1;
const USUAL_CLOCK_FPS: u32 = 30;

pub fn use_com() {
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
}

/// Raw performance counter ticks as 100 ns units.
pub fn from_qpc(raw: i64) -> i64 {
    let mut frequency = 0;
    let _ = unsafe { QueryPerformanceFrequency(&mut frequency) };
    (i128::from(raw) * 10_000_000 / i128::from(frequency.max(1))) as i64
}

/// The time now, on the clock used for pictures and sound.
pub fn now() -> i64 {
    let mut raw = 0;
    let _ = unsafe { QueryPerformanceCounter(&mut raw) };
    from_qpc(raw)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fast_clock_runs_only_above_30_fps() {
        assert!(FastClock::for_fps(30).is_none());
        assert!(FastClock::for_fps(60).is_some());
    }
}
