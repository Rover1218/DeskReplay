//! The window's colours, as WinUI 3 (the look of Windows 11's own apps) has them: dark or
//! light as Windows is set for apps, with the accent colour chosen in Windows' settings.
//!
//! WinUI lays see-through colours over the surface under them. The window is drawn without
//! see-through parts, so each colour here is worked out over the surface it sits on.

use std::cell::Cell;

use deskreplay::paint::Rgb;
use windows::Win32::Foundation::{COLORREF, HWND};
use windows::Win32::Graphics::Dwm::{
    DWMWA_BORDER_COLOR, DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE,
    DwmSetWindowAttribute,
};
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, RRF_RT_REG_BINARY, RRF_RT_REG_DWORD, RegGetValueW,
};
use windows::core::{BOOL, w};

use super::sample;

const WHITE: Rgb = Rgb(255, 255, 255);
const BLACK: Rgb = Rgb(0, 0, 0);

/// WinUI's see-through colours give their cover as a byte; this is it from 0 to 1.
fn cover(alpha: u8) -> f32 {
    f32::from(alpha) / 255.0
}

/// `colour` at `alpha` (0 to 255) over `under`.
fn lay(colour: Rgb, alpha: u8, under: Rgb) -> Rgb {
    colour.over(under, cover(alpha))
}

/// How well two colours stand apart, as WCAG measures it: from 1 (the same) to 21.
pub fn contrast(a: Rgb, b: Rgb) -> f32 {
    let channel = |v: u8| {
        let v = f32::from(v) / 255.0;
        if v <= 0.03928 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    let light = |c: Rgb| 0.2126 * channel(c.0) + 0.7152 * channel(c.1) + 0.0722 * channel(c.2);
    let (x, y) = (light(a), light(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

/// Text on buttons should stand out at least this much (WCAG's level for normal text).
const READABLE: f32 = 4.5;

/// The first shade that `text` reads well on; the last one if none does.
fn readable_fill(text: Rgb, shades: &[Rgb]) -> Rgb {
    let last = shades[shades.len() - 1];
    shades
        .iter()
        .copied()
        .find(|s| contrast(text, *s) >= READABLE)
        .unwrap_or(last)
}

/// Windows' accent colour and its shades.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Accent {
    pub light3: Rgb,
    pub light2: Rgb,
    pub light1: Rgb,
    pub base: Rgb,
    pub dark1: Rgb,
    pub dark2: Rgb,
    pub dark3: Rgb,
}

impl Accent {
    /// Windows' own blue, for when the accent cannot be read.
    pub const BLUE: Self = Self {
        light3: Rgb::hex(0x99EBFF),
        light2: Rgb::hex(0x60CDFF),
        light1: Rgb::hex(0x0093F9),
        base: Rgb::hex(0x0078D4),
        dark1: Rgb::hex(0x005FB8),
        dark2: Rgb::hex(0x003E92),
        dark3: Rgb::hex(0x001968),
    };

    /// From Windows' `AccentPalette`: colours of four bytes each (red, green, blue, unused),
    /// lightest first.
    pub fn from_palette(bytes: &[u8]) -> Option<Self> {
        let colour = |i: usize| {
            let b = bytes.get(i * 4..i * 4 + 3)?;
            Some(Rgb(b[0], b[1], b[2]))
        };
        Some(Self {
            light3: colour(0)?,
            light2: colour(1)?,
            light1: colour(2)?,
            base: colour(3)?,
            dark1: colour(4)?,
            dark2: colour(5)?,
            dark3: colour(6)?,
        })
    }
}

/// Every colour the window uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Theme {
    pub dark: bool,
    /// The window's background, and the side menu's.
    pub page: Rgb,
    pub card: Rgb,
    pub card_border: Rgb,
    /// Between the rows of a card.
    pub divider: Rgb,
    pub text: Rgb,
    pub text_soft: Rgb,
    pub text_off: Rgb,
    /// Buttons, drop-downs and boxes on a card: at rest, under the mouse, pressed, unusable.
    pub control: Rgb,
    pub control_hover: Rgb,
    pub control_pressed: Rgb,
    pub control_off: Rgb,
    pub control_border: Rgb,
    /// The edge that gives a control its depth: at the top in dark, at the bottom in light.
    pub control_edge: Rgb,
    /// Lines that must stand out: a switch that is off, a slider's track.
    pub strong: Rgb,
    pub switch_off: Rgb,
    pub switch_off_hover: Rgb,
    pub accent: Rgb,
    pub accent_hover: Rgb,
    pub accent_pressed: Rgb,
    pub accent_off: Rgb,
    /// Text and marks on the accent colour.
    pub on_accent: Rgb,
    pub on_accent_off: Rgb,
    /// The accent as text on a card.
    pub accent_text: Rgb,
    /// Plain items (the side menu) under the mouse and pressed, over the page.
    pub subtle_hover: Rgb,
    pub subtle_pressed: Rgb,
    /// The same over a card: list rows.
    pub row_hover: Rgb,
    pub row_pressed: Rgb,
    pub thumb: Rgb,
    /// A drop-down's list.
    pub flyout: Rgb,
    pub flyout_border: Rgb,
    pub flyout_hover: Rgb,
    /// A box being typed in.
    pub input_focus: Rgb,
    pub focus: Rgb,
    /// Recording.
    pub red: Rgb,
    pub red_tint: Rgb,
    pub caution: Rgb,
    pub caution_tint: Rgb,
    pub caution_text: Rgb,
}

impl Theme {
    pub fn new(dark: bool, accent: Accent) -> Self {
        if dark {
            Self::dark(accent)
        } else {
            Self::light(accent)
        }
    }

    fn dark(accent: Accent) -> Self {
        let page = Rgb::hex(0x202020);
        let card = lay(WHITE, 0x0D, page);
        let control = lay(WHITE, 0x0F, card);
        let flyout = Rgb::hex(0x2C2C2C);
        // WinUI's shade, or a lighter one if black text would be hard to read on it.
        let fill = readable_fill(BLACK, &[accent.light2, accent.light3]);
        let accent_off = lay(WHITE, 0x28, card);
        let red = Rgb(235, 64, 52);
        Self {
            dark: true,
            page,
            card,
            card_border: lay(BLACK, 0x19, card),
            divider: page,
            text: WHITE,
            text_soft: lay(WHITE, 0xC5, card),
            text_off: lay(WHITE, 0x5D, card),
            control,
            control_hover: lay(WHITE, 0x15, card),
            control_pressed: lay(WHITE, 0x08, card),
            control_off: lay(WHITE, 0x0B, card),
            control_border: lay(WHITE, 0x12, control),
            control_edge: lay(WHITE, 0x18, control),
            strong: lay(WHITE, 0x8B, card),
            switch_off: lay(BLACK, 0x19, card),
            switch_off_hover: lay(WHITE, 0x0B, card),
            accent: fill,
            accent_hover: lay(fill, 0xE6, card),
            accent_pressed: lay(fill, 0xCC, card),
            accent_off,
            on_accent: BLACK,
            on_accent_off: lay(WHITE, 0x87, accent_off),
            accent_text: accent.light3,
            subtle_hover: lay(WHITE, 0x0F, page),
            subtle_pressed: lay(WHITE, 0x0A, page),
            row_hover: lay(WHITE, 0x0F, card),
            row_pressed: lay(WHITE, 0x0A, card),
            thumb: Rgb::hex(0x454545),
            flyout,
            flyout_border: Rgb::hex(0x3F3F3F),
            flyout_hover: lay(WHITE, 0x0F, flyout),
            input_focus: lay(Rgb::hex(0x1E1E1E), 0xB3, card),
            focus: WHITE,
            red,
            red_tint: lay(red, 0x40, card),
            caution: Rgb::hex(0xFCE100),
            caution_tint: Rgb::hex(0x433519),
            caution_text: Rgb::hex(0xFCE100),
        }
    }

    fn light(accent: Accent) -> Self {
        let page = Rgb::hex(0xF3F3F3);
        let card = lay(WHITE, 0xB3, page);
        let control = lay(WHITE, 0xB3, card);
        let flyout = Rgb::hex(0xF9F9F9);
        // WinUI's shade, or a darker one if white text would be hard to read on it (teal).
        let fill = readable_fill(WHITE, &[accent.dark1, accent.dark2, accent.dark3]);
        let red = Rgb(214, 48, 38);
        Self {
            dark: false,
            page,
            card,
            card_border: lay(BLACK, 0x0F, card),
            divider: lay(BLACK, 0x0F, card),
            text: lay(BLACK, 0xE4, card),
            text_soft: lay(BLACK, 0x9E, card),
            text_off: lay(BLACK, 0x5C, card),
            control,
            control_hover: lay(Rgb::hex(0xF9F9F9), 0x80, card),
            control_pressed: lay(Rgb::hex(0xF9F9F9), 0x4D, card),
            control_off: lay(Rgb::hex(0xF9F9F9), 0x4D, card),
            control_border: lay(BLACK, 0x0F, control),
            control_edge: lay(BLACK, 0x29, control),
            strong: lay(BLACK, 0x72, card),
            switch_off: lay(BLACK, 0x06, card),
            switch_off_hover: lay(BLACK, 0x0F, card),
            accent: fill,
            accent_hover: lay(fill, 0xE6, card),
            accent_pressed: lay(fill, 0xCC, card),
            accent_off: lay(BLACK, 0x37, card),
            on_accent: WHITE,
            on_accent_off: WHITE,
            accent_text: accent.dark2,
            subtle_hover: lay(BLACK, 0x09, page),
            subtle_pressed: lay(BLACK, 0x06, page),
            row_hover: lay(BLACK, 0x09, card),
            row_pressed: lay(BLACK, 0x06, card),
            thumb: WHITE,
            flyout,
            flyout_border: Rgb::hex(0xE0E0E0),
            flyout_hover: lay(BLACK, 0x09, flyout),
            input_focus: WHITE,
            focus: lay(BLACK, 0xE4, page),
            red,
            red_tint: lay(red, 0x2E, card),
            caution: Rgb::hex(0x9D5D00),
            caution_tint: Rgb::hex(0xFFF4CE),
            caution_text: Rgb::hex(0x9D5D00),
        }
    }
}

thread_local! {
    static CURRENT: Cell<Option<Theme>> = const { Cell::new(None) };
}

/// The colours in use now; read from Windows the first time.
pub fn current() -> Theme {
    CURRENT.with(|c| {
        c.get().unwrap_or_else(|| {
            let theme = from_windows();
            c.set(Some(theme));
            theme
        })
    })
}

/// Reads Windows' settings again; returns whether the colours changed.
pub fn reload() -> bool {
    let theme = from_windows();
    CURRENT.with(|c| c.replace(Some(theme)) != Some(theme))
}

/// `DESKREPLAY_THEME` set to `light` or `dark` overrides Windows, for checking both looks.
fn from_windows() -> Theme {
    let forced = std::env::var("DESKREPLAY_THEME").ok();
    let dark = match forced.as_deref() {
        Some("light") => false,
        Some("dark") => true,
        _ => apps_use_dark(),
    };
    let accent = if sample::is_on() {
        None
    } else {
        accent_from_windows()
    };
    Theme::new(dark, accent.unwrap_or(Accent::BLUE))
}

const PERSONALIZE: windows::core::PCWSTR =
    w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
const ACCENT: windows::core::PCWSTR =
    w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Accent");

/// Whether Windows is set to dark for apps; light when it cannot be read, as Windows starts.
fn apps_use_dark() -> bool {
    let mut value = 1u32;
    let mut size = size_of::<u32>() as u32;
    let read = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PERSONALIZE,
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut value).cast()),
            Some(&mut size),
        )
    };
    read.is_ok() && value == 0
}

fn accent_from_windows() -> Option<Accent> {
    let mut bytes = [0u8; 32];
    let mut size = bytes.len() as u32;
    let read = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            ACCENT,
            w!("AccentPalette"),
            RRF_RT_REG_BINARY,
            None,
            Some(bytes.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    if read.is_err() {
        return None;
    }
    Accent::from_palette(&bytes[..(size as usize).min(bytes.len())])
}

/// Gives a window Windows' dark or light title bar, in the page's colour.
pub fn style_window(hwnd: HWND, theme: &Theme) {
    let dark = BOOL::from(theme.dark);
    let caption = COLORREF(theme.page.colorref());
    let text = COLORREF(theme.text.colorref());
    // Older Windows ignores the attributes it does not know, so the results do not matter.
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&raw const dark).cast(),
            size_of::<BOOL>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_CAPTION_COLOR,
            (&raw const caption).cast(),
            size_of::<COLORREF>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_TEXT_COLOR,
            (&raw const text).cast(),
            size_of::<COLORREF>() as u32,
        );
    }
}

/// The thin border Windows draws around a pop-up, in the theme's colour.
pub fn style_popup(hwnd: HWND, theme: &Theme) {
    let border = COLORREF(theme.flyout_border.colorref());
    let _ = unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR,
            (&raw const border).cast(),
            size_of::<COLORREF>() as u32,
        )
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The accent palette this PC's Windows gave: teal.
    const TEAL: [u8; 32] = [
        0x69, 0xFC, 0xFF, 0, 0x29, 0xF7, 0xFF, 0, 0x00, 0xD5, 0xE1, 0, 0x00, 0xB7, 0xC3, 0, 0x00,
        0x9F, 0xAA, 0, 0x00, 0x67, 0x70, 0, 0x00, 0x34, 0x3B, 0, 0x4A, 0x54, 0x59, 0,
    ];

    #[test]
    fn the_accent_palette_reads_lightest_first() {
        let accent = Accent::from_palette(&TEAL).unwrap();
        assert_eq!(accent.light3, Rgb::hex(0x69FCFF));
        assert_eq!(accent.light2, Rgb::hex(0x29F7FF));
        assert_eq!(accent.base, Rgb::hex(0x00B7C3));
        assert_eq!(accent.dark1, Rgb::hex(0x009FAA));
        assert_eq!(accent.dark3, Rgb::hex(0x00343B));
        assert_eq!(Accent::from_palette(&TEAL[..20]), None, "too short");
    }

    #[test]
    fn dark_has_winui_surfaces_and_a_light_accent() {
        let accent = Accent::from_palette(&TEAL).unwrap();
        let t = Theme::new(true, accent);
        assert_eq!(t.page, Rgb::hex(0x202020));
        assert_eq!(t.card, Rgb::hex(0x2B2B2B));
        assert_eq!(t.text, WHITE);
        assert_eq!(t.accent, accent.light2);
        assert_eq!(t.on_accent, BLACK);
    }

    #[test]
    fn light_has_winui_surfaces_and_a_dark_accent() {
        let t = Theme::new(false, Accent::BLUE);
        assert_eq!(t.page, Rgb::hex(0xF3F3F3));
        assert_eq!(t.card, Rgb::hex(0xFBFBFB));
        assert_eq!(t.text, Rgb::hex(0x1B1B1B));
        assert_eq!(t.accent, Accent::BLUE.dark1);
        assert_eq!(t.on_accent, WHITE);
    }

    #[test]
    fn a_pale_accent_falls_back_to_a_darker_shade_in_light() {
        let teal = Accent::from_palette(&TEAL).unwrap();
        let t = Theme::new(false, teal);
        assert_eq!(
            t.accent, teal.dark2,
            "white on teal's dark1 is hard to read"
        );
    }

    #[test]
    fn text_is_easy_to_read_in_both_looks() {
        for accent in [Accent::BLUE, Accent::from_palette(&TEAL).unwrap()] {
            for dark in [true, false] {
                let t = Theme::new(dark, accent);
                for (text, under, least) in [
                    (t.text, t.card, 7.0),
                    (t.text, t.page, 7.0),
                    (t.text_soft, t.card, 4.5),
                    (t.text_soft, t.page, 4.5),
                    (t.on_accent, t.accent, 4.5),
                    (t.text, t.flyout, 7.0),
                    (t.caution_text, t.caution_tint, 4.5),
                ] {
                    let ratio = contrast(text, under);
                    assert!(
                        ratio >= least,
                        "dark {dark}: {text:?} on {under:?} is {ratio}"
                    );
                }
            }
        }
    }

    #[test]
    fn controls_stand_apart_from_the_card_they_sit_on() {
        for dark in [true, false] {
            let t = Theme::new(dark, Accent::BLUE);
            assert_ne!(t.control_hover, t.control, "dark {dark}");
            assert_ne!(t.row_hover, t.card, "dark {dark}");
            assert_ne!(t.subtle_hover, t.page, "dark {dark}");
            assert!(contrast(t.strong, t.card) >= 3.0, "dark {dark}");
        }
    }
}
