//! What every way of getting pictures has in common.

use std::time::Duration;

use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;
use windows::core::Result;

pub trait Source {
    /// Waits up to `wait` for a new picture. Returns the time of the newest unused one.
    fn poll(&mut self, wait: Duration) -> Result<Option<i64>>;

    /// Hands the newest picture to `with`, then gives it back to Windows.
    fn take(&mut self, with: &mut dyn FnMut(&ID3D11Texture2D) -> Result<()>) -> Result<()>;

    /// True if a picture should only be asked for when one is due.
    fn wants_pacing(&self) -> bool {
        false
    }
}
