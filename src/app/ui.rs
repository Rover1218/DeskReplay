//! Helpers for the controls the window is built from. Their shapes are drawn by `look`; the
//! drop-downs, shortcut boxes and clip list keep their own state in `combo`, `shortcut` and
//! `cliplist`.

use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{ClientToScreen, HFONT};
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR, w};

use super::look::{self, Kind};

/// The slider's "get position" message, as Windows defines it.
const TBM_GETPOS: u32 = WM_USER;
/// The code sent with WM_COMMAND when a drop-down or a hotkey box has a new value.
pub const CHANGED: u32 = 1;
/// The empty part at the end of a slider's track, in 96-dpi units.
const SLIDER_MARGIN: i32 = 8;

pub fn send(hwnd: HWND, message: u32, w: usize, l: isize) -> isize {
    unsafe { SendMessageW(hwnd, message, Some(WPARAM(w)), Some(LPARAM(l))).0 }
}

/// Places controls in logical pixels; they are scaled to the screen's text size.
pub struct Builder {
    pub parent: HWND,
    pub dpi: u32,
    pub font: HFONT,
}

impl Builder {
    pub fn px(&self, v: i32) -> i32 {
        look::scale(v, self.dpi)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn add(
        &self,
        class: PCWSTR,
        text: &str,
        style: u32,
        ex: u32,
        (x, y, w, h): (i32, i32, i32, i32),
        id: i32,
    ) -> HWND {
        let hwnd = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(ex),
                class,
                &HSTRING::from(text),
                WINDOW_STYLE(style) | WS_CHILD | WS_VISIBLE,
                self.px(x),
                self.px(y),
                self.px(w),
                self.px(h),
                Some(self.parent),
                Some(HMENU(id as isize as *mut _)),
                None,
                None,
            )
        }
        .unwrap_or_default();
        send(hwnd, WM_SETFONT, self.font.0 as usize, 1);
        hwnd
    }

    /// A button the window draws itself, with an icon from the icon font if `glyph` is given.
    pub fn owner(
        &self,
        kind: Kind,
        text: &str,
        rect: (i32, i32, i32, i32),
        id: i32,
        glyph: Option<char>,
    ) -> HWND {
        let style = BS_OWNERDRAW as u32 | WS_TABSTOP.0;
        let hwnd = self.add(w!("BUTTON"), text, style, 0, rect, id);
        look::style(hwnd, kind, glyph);
        hwnd
    }

    /// An on/off switch, centred top to bottom on `middle`. The switch itself ends where the
    /// other controls do; its button reaches past it, with room for the focus ring.
    pub fn toggle(&self, (x, middle, w): (i32, i32, i32), id: i32) -> HWND {
        let rect = (x, middle - 16, w + look::SWITCH_MARGIN, 32);
        self.owner(Kind::Toggle, "", rect, id, None)
    }

    /// A drop-down list, centred top to bottom on `middle`.
    pub fn combo(&self, (x, middle, w): (i32, i32, i32), id: i32) -> HWND {
        self.owner(Kind::Combo, "", (x, middle - 16, w, 32), id, None)
    }

    /// A box for choosing a hotkey, centred top to bottom on `middle`.
    pub fn shortcut(&self, (x, middle, w): (i32, i32, i32), id: i32) -> HWND {
        self.owner(Kind::Shortcut, "", (x, middle - 18, w, 36), id, None)
    }

    /// A slider, centred top to bottom on `middle`. Windows keeps room for half the thumb at
    /// each end of the track, so it reaches past the other controls for the track to line up.
    pub fn slider(&self, (x, middle, w): (i32, i32, i32), id: i32, max: u32) -> HWND {
        let rect = (x, middle - 16, w + SLIDER_MARGIN, 32);
        let style = TBS_HORZ | TBS_NOTICKS | TBS_BOTH;
        let hwnd = self.add(TRACKBAR_CLASSW, "", style | WS_TABSTOP.0, 0, rect, id);
        send(hwnd, TBM_SETRANGEMIN, 0, 0);
        send(hwnd, TBM_SETRANGEMAX, 1, max as isize);
        send(hwnd, TBM_SETPAGESIZE, 0, 10);
        hwnd
    }
}

/// Changes a control's text; leaves it alone when it already says that, so nothing flickers.
pub fn set_text(hwnd: HWND, text: &str) {
    if self::text(hwnd) != text {
        let _ = unsafe { SetWindowTextW(hwnd, &HSTRING::from(text)) };
    }
}

pub fn text(hwnd: HWND) -> String {
    let len = unsafe { GetWindowTextLengthW(hwnd) };
    let mut buffer = vec![0u16; len as usize + 1];
    let got = unsafe { GetWindowTextW(hwnd, &mut buffer) };
    String::from_utf16_lossy(&buffer[..got as usize])
}

pub fn enable(hwnd: HWND, on: bool) {
    let _ = unsafe { EnableWindow(hwnd, on) };
}

pub fn show(hwnd: HWND, on: bool) {
    let _ = unsafe { ShowWindow(hwnd, if on { SW_SHOW } else { SW_HIDE }) };
}

/// Moves a control to where `other`, in the same window, is.
pub fn move_over(hwnd: HWND, other: HWND) {
    let mut rect = RECT::default();
    unsafe {
        let Ok(parent) = GetParent(other) else { return };
        let mut corner = POINT::default();
        if GetWindowRect(other, &mut rect).is_err()
            || !ClientToScreen(parent, &mut corner).as_bool()
        {
            return;
        }
        let (x, y) = (rect.left - corner.x, rect.top - corner.y);
        let flags = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE;
        let _ = SetWindowPos(hwnd, None, x, y, 0, 0, flags);
    }
}

pub fn set_slider(hwnd: HWND, value: u32) {
    send(hwnd, TBM_SETPOS, 1, value as isize);
}

pub fn slider(hwnd: HWND) -> u32 {
    send(hwnd, TBM_GETPOS, 0, 0).max(0) as u32
}

/// A chip's name without the marks that only lawyers read: "Intel UHD Graphics".
pub fn plain_name(name: &str) -> String {
    let name = ["(R)", "(TM)", "®", "™"]
        .iter()
        .fold(name.to_string(), |n, mark| n.replace(mark, ""));
    name.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A control of this app tells the window that its value changed, as Windows' own do.
pub fn tell_changed(control: HWND) {
    unsafe {
        let id = GetWindowLongPtrW(control, GWLP_ID) as usize & 0xFFFF;
        let window = GetAncestor(control, GA_ROOT);
        let wparam = WPARAM(id | ((CHANGED as usize) << 16));
        let _ = PostMessageW(Some(window), WM_COMMAND, wparam, LPARAM(control.0 as isize));
    }
}

/// Asks a yes/no question; true for yes.
pub fn ask(owner: HWND, title: &str, text: &str) -> bool {
    let answer = unsafe {
        MessageBoxW(
            Some(owner),
            &HSTRING::from(text),
            &HSTRING::from(title),
            MB_YESNO | MB_ICONQUESTION,
        )
    };
    answer == IDYES
}

pub fn tell(owner: HWND, title: &str, text: &str) {
    unsafe {
        MessageBoxW(
            Some(owner),
            &HSTRING::from(text),
            &HSTRING::from(title),
            MB_OK | MB_ICONWARNING,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::plain_name;

    #[test]
    fn chip_names_lose_their_trademark_signs() {
        assert_eq!(plain_name("Intel(R) UHD Graphics"), "Intel UHD Graphics");
        assert_eq!(plain_name("Intel® Core™ i5"), "Intel Core i5");
        let nvidia = "NVIDIA GeForce RTX 3060 Laptop GPU";
        assert_eq!(plain_name(nvidia), nvidia);
    }
}
