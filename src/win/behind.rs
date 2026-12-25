//! Pictures of the game's own window while another program is in front of it.
//!
//! Windows hands them over as it does those of a whole screen, from outside the game. A
//! minimised window has no pictures; then recording waits, and goes on where it stopped.

use std::sync::Arc;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetWindowThreadProcessId, IsIconic,
};
use windows::core::Result;

use super::capture::Source;
use super::gpu::{Converter, Gpu};
use super::now;
use super::wgc::{Rate, Wgc};
use crate::focus::{Focus, Presence, Target};
use crate::packet::TICKS_PER_SECOND;

/// How often it tries again to see the window.
const TRY_EVERY: Duration = Duration::from_millis(500);
/// Without a new picture for this long, the game stands still behind the others.
const STILL_AFTER: i64 = TICKS_PER_SECOND;

struct Window {
    target: Target,
    source: Wgc,
    converter: Converter,
    /// When its last picture was taken, or it was opened.
    seen: i64,
}

/// Watches whether the game is in front, and gets its pictures while it is not.
pub struct Behind {
    gpu: Gpu,
    size: (u32, u32),
    rate: Rate,
    focus: Arc<Focus>,
    /// Tells `focus` which recording this is.
    driver: u64,
    presence: Presence,
    away: bool,
    window: Option<Window>,
    tried: Option<Instant>,
    /// It was noted that this window can't be recorded.
    noted: Option<Target>,
}

impl Behind {
    pub fn new(gpu: Gpu, size: (u32, u32), rate: Rate, focus: Arc<Focus>, driver: u64) -> Self {
        Self {
            gpu,
            size,
            rate,
            focus,
            driver,
            presence: Presence::default(),
            away: false,
            window: None,
            tried: None,
            noted: None,
        }
    }

    /// Whether another program is in front of the game now, or was until a moment ago. From
    /// the moment it is, recording waits for a picture of the game alone, and back in the game
    /// for one of the screen.
    pub fn is_away(&mut self) -> bool {
        let target = self.focus.target();
        let minimised = target.is_some_and(is_minimised);
        let before = self.away;
        self.away = self
            .presence
            .is_away(target, program_in_front(), minimised, now());
        if self.away != before {
            self.focus.wait(self.driver, self.away, now());
            self.window = None;
            self.tried = None;
        }
        self.away
    }

    /// Waits up to `wait` for a new picture of the game; the time of the newest one.
    pub fn poll(&mut self, wait: Duration) -> Option<i64> {
        self.keep_window();
        let Some(window) = &mut self.window else {
            std::thread::sleep(wait);
            return None;
        };
        if is_minimised(window.target) {
            self.focus.wait(self.driver, true, now());
        }
        let newest = window.source.poll(wait);
        if newest.is_err() || window.source.has_other_size() {
            // Looked for again in a moment.
            self.window = None;
            return None;
        }
        if newest.as_ref().is_ok_and(Option::is_none) && now() - window.seen > STILL_AFTER {
            self.focus.wait(self.driver, true, now());
        }
        newest.ok().flatten()
    }

    /// Puts the newest picture in `to`.
    pub fn take(&mut self, to: &ID3D11Texture2D) -> Result<()> {
        let Some(window) = &mut self.window else {
            return Ok(());
        };
        window.seen = now();
        let converter = &window.converter;
        window
            .source
            .take(&mut |picture| converter.convert(picture, to))
    }

    /// Opens the window of the game, or tries to again.
    fn keep_window(&mut self) {
        let target = self.focus.target();
        if self.window.as_ref().map(|w| w.target) == target
            || self.tried.is_some_and(|at| at.elapsed() < TRY_EVERY)
        {
            return;
        }
        self.tried = Some(Instant::now());
        self.focus.wait(self.driver, true, now());
        self.window = target.and_then(|target| match self.open(target) {
            Ok(window) => window,
            Err(e) => {
                // Then recording waits, and the app says so.
                if self.noted.replace(target) != Some(target) {
                    self.focus.note_trouble(e.message());
                }
                None
            }
        });
    }

    fn open(&self, target: Target) -> Result<Option<Window>> {
        if is_minimised(target) {
            return Ok(None);
        }
        let window = HWND(target.window as *mut _);
        // The pointer is in another program now.
        let source = Wgc::of_window(&self.gpu, window, self.rate, false)?;
        let converter = Converter::fitted(&self.gpu, source.size(), self.size)?;
        Ok(Some(Window {
            target,
            source,
            converter,
            seen: now(),
        }))
    }
}

fn is_minimised(target: Target) -> bool {
    // SAFETY: only asks, and says no for a window that is gone.
    unsafe { IsIconic(HWND(target.window as *mut _)) }.as_bool()
}

fn program_in_front() -> Option<u32> {
    let mut process = 0;
    // SAFETY: both only ask, and there may be no such window.
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut process)) };
    (process != 0).then_some(process)
}
