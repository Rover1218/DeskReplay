//! The icon next to the clock: its colour shows the state, its menu saves clips.

use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateBitmap, CreateDIBSection, DIB_RGB_COLORS,
    DeleteObject, GetDC, HBITMAP, ReleaseDC,
};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIIF_INFO, NIIF_NOSOUND, NIIF_WARNING,
    NIM_ADD, NIM_DELETE, NIM_MODIFY, NIM_SETVERSION, NOTIFYICON_VERSION_4, NOTIFYICONDATAW,
    Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconIndirect, CreatePopupMenu, DestroyIcon, DestroyMenu, GetCursorPos,
    HICON, ICONINFO, MF_CHECKED, MF_DISABLED, MF_GRAYED, MF_SEPARATOR, MF_STRING, PostMessageW,
    SetForegroundWindow, TPM_BOTTOMALIGN, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu, WM_NULL,
};
use windows::core::{HSTRING, PCWSTR};

/// Sent by the tray icon to the app's window.
pub const WM_TRAY: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 1;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Light {
    Recording,
    Paused,
    Problem,
}

impl Light {
    fn colour(self) -> (u8, u8, u8) {
        match self {
            Self::Recording => (232, 46, 46),
            Self::Paused => (140, 140, 140),
            Self::Problem => (240, 165, 0),
        }
    }
}

/// A round icon of `size` pixels, smooth at the edge.
pub fn dot(light: Light, size: i32) -> Option<HICON> {
    let (r, g, b) = light.colour();
    let header = BITMAPINFOHEADER {
        biSize: size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: size,
        biHeight: -size,
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB.0,
        ..Default::default()
    };
    let info = BITMAPINFO {
        bmiHeader: header,
        ..Default::default()
    };
    unsafe {
        let screen = GetDC(None);
        let mut bits = std::ptr::null_mut();
        let colour = CreateDIBSection(Some(screen), &info, DIB_RGB_COLORS, &mut bits, None, 0);
        ReleaseDC(None, screen);
        let colour: HBITMAP = colour.ok()?;
        let pixels = std::slice::from_raw_parts_mut(bits.cast::<u32>(), (size * size) as usize);
        let centre = size as f32 / 2.0;
        let radius = size as f32 * 0.40;
        let ring = size as f32 * 0.47;
        for y in 0..size {
            for x in 0..size {
                let d =
                    ((x as f32 + 0.5 - centre).powi(2) + (y as f32 + 0.5 - centre).powi(2)).sqrt();
                // A light ring keeps the dot visible on a dark taskbar.
                let (alpha, (pr, pg, pb)) = if d <= radius + 0.5 {
                    ((radius + 0.5 - d).clamp(0.0, 1.0), (r, g, b))
                } else {
                    ((ring + 0.5 - d).clamp(0.0, 1.0) * 0.9, (255, 255, 255))
                };
                let a = (alpha * 255.0) as u32;
                let premultiply = |c: u8| u32::from(c) * a / 255;
                pixels[(y * size + x) as usize] =
                    (a << 24) | (premultiply(pr) << 16) | (premultiply(pg) << 8) | premultiply(pb);
            }
        }
        let mask = CreateBitmap(size, size, 1, 1, None);
        let icon = CreateIconIndirect(&ICONINFO {
            fIcon: true.into(),
            hbmMask: mask,
            hbmColor: colour,
            ..Default::default()
        });
        let _ = DeleteObject(colour.into());
        let _ = DeleteObject(mask.into());
        icon.ok()
    }
}

fn copy_text(to: &mut [u16], text: &str) {
    let wide: Vec<u16> = text.encode_utf16().take(to.len() - 1).collect();
    to[..wide.len()].copy_from_slice(&wide);
    to[wide.len()] = 0;
}

pub struct Tray {
    window: HWND,
    icons: [Option<HICON>; 3],
    shown: Option<Light>,
}

impl Tray {
    pub fn new(window: HWND, size: i32) -> Self {
        let icons = [Light::Recording, Light::Paused, Light::Problem].map(|l| dot(l, size));
        Self {
            window,
            icons,
            shown: None,
        }
    }

    fn data(&self) -> NOTIFYICONDATAW {
        NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.window,
            uID: 1,
            uCallbackMessage: WM_TRAY,
            ..Default::default()
        }
    }

    fn icon(&self, light: Light) -> HICON {
        let index = match light {
            Light::Recording => 0,
            Light::Paused => 1,
            Light::Problem => 2,
        };
        self.icons[index].unwrap_or_default()
    }

    /// Adds the icon; again after Explorer restarts.
    pub fn add(&mut self, light: Light, tip: &str) {
        let mut data = self.data();
        data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP;
        data.hIcon = self.icon(light);
        copy_text(&mut data.szTip, tip);
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &data);
            let _ = Shell_NotifyIconW(NIM_ADD, &data);
            data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
            let _ = Shell_NotifyIconW(NIM_SETVERSION, &data);
        }
        self.shown = Some(light);
    }

    pub fn update(&mut self, light: Light, tip: &str) {
        let mut data = self.data();
        data.uFlags = NIF_ICON | NIF_TIP | NIF_SHOWTIP;
        data.hIcon = self.icon(light);
        copy_text(&mut data.szTip, tip);
        let _ = unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) };
        self.shown = Some(light);
    }

    /// A notification next to the clock.
    pub fn balloon(&self, title: &str, text: &str, warning: bool) {
        let mut data = self.data();
        data.uFlags = NIF_INFO;
        copy_text(&mut data.szInfoTitle, title);
        copy_text(&mut data.szInfo, text);
        data.dwInfoFlags = if warning {
            NIIF_WARNING
        } else {
            NIIF_INFO | NIIF_NOSOUND
        };
        let _ = unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) };
    }

    pub fn remove(&mut self) {
        let _ = unsafe { Shell_NotifyIconW(NIM_DELETE, &self.data()) };
        self.shown = None;
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        self.remove();
        for icon in self.icons.iter().flatten() {
            let _ = unsafe { DestroyIcon(*icon) };
        }
    }
}

/// One line of the tray menu.
pub enum Item {
    Command {
        id: u32,
        text: String,
        checked: bool,
        enabled: bool,
    },
    Separator,
}

/// Shows the menu at the mouse and returns the chosen command, if any.
pub fn menu(window: HWND, items: &[Item]) -> Option<u32> {
    unsafe {
        let menu = CreatePopupMenu().ok()?;
        for item in items {
            match item {
                Item::Separator => {
                    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
                }
                Item::Command {
                    id,
                    text,
                    checked,
                    enabled,
                } => {
                    let mut flags = MF_STRING;
                    if *checked {
                        flags |= MF_CHECKED;
                    }
                    if !*enabled {
                        flags |= MF_GRAYED | MF_DISABLED;
                    }
                    let _ = AppendMenuW(menu, flags, *id as usize, &HSTRING::from(text.as_str()));
                }
            }
        }
        let mut at = POINT::default();
        let _ = GetCursorPos(&mut at);
        // Without this the menu does not close when clicking elsewhere.
        let _ = SetForegroundWindow(window);
        let chosen = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN,
            at.x,
            at.y,
            None,
            window,
            None,
        );
        // Windows asks for this after a tray menu, so the next one opens and closes properly.
        let _ = PostMessageW(Some(window), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);
        (chosen.0 != 0).then_some(chosen.0 as u32)
    }
}
