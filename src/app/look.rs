//! The window's look, in the style of Windows 11's Settings: its colours and fonts, and the
//! buttons, switches and side-menu items it draws itself (Windows' own have square, jagged
//! edges). Shapes come from `deskreplay::paint`; text is drawn with Windows on top.

use std::cell::Cell;

use deskreplay::paint::{Area, Canvas, Rgb};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS,
    CreateCompatibleDC, CreateDIBSection, CreateFontW, CreateSolidBrush, DEFAULT_CHARSET,
    DIB_RGB_COLORS, DRAW_TEXT_FORMAT, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX,
    DT_PATH_ELLIPSIS, DT_RIGHT, DT_SINGLELINE, DT_VCENTER, DT_WORDBREAK, DeleteDC, DeleteObject,
    DrawTextW, FF_DONTCARE, FW_NORMAL, FW_SEMIBOLD, GetDC, GetTextFaceW, HBRUSH, HDC, HFONT,
    InvalidateRect, OUT_DEFAULT_PRECIS, ReleaseDC, SRCCOPY, SelectObject, SetBkColor, SetBkMode,
    SetTextColor, SetViewportOrgEx, TRANSPARENT,
};
use windows::Win32::UI::Controls::{
    CDDS_ITEMPREPAINT, CDDS_PREPAINT, CDRF_DODEFAULT, CDRF_NOTIFYITEMDRAW, CDRF_SKIPDEFAULT,
    DRAWITEMSTRUCT, NMCUSTOMDRAW, ODS_DISABLED, ODS_FOCUS, ODS_NOFOCUSRECT, ODS_SELECTED,
    ODT_BUTTON, TBCD_CHANNEL, TBM_GETTHUMBRECT, WM_MOUSELEAVE,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetCapture, IsWindowEnabled, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    GWLP_USERDATA, GetClientRect, GetWindowLongPtrW, GetWindowTextLengthW, GetWindowTextW,
    SendMessageW, SetWindowLongPtrW, WM_ERASEBKGND, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_MOUSEMOVE,
    WM_NCDESTROY,
};
use windows::core::HSTRING;

pub const PAGE: Rgb = Rgb::hex(0xF3F3F3);
pub const CARD: Rgb = Rgb::hex(0xFFFFFF);
pub const CARD_BORDER: Rgb = Rgb::hex(0xE5E5E5);
pub const DIVIDER: Rgb = Rgb::hex(0xEDEDED);
pub const TEXT: Rgb = Rgb::hex(0x1B1B1B);
pub const TEXT_SOFT: Rgb = Rgb::hex(0x5C5C5C);
pub const TEXT_OFF: Rgb = Rgb::hex(0xA0A0A0);
/// Recording, and the one action that matters most: saving.
pub const RED: Rgb = Rgb::hex(0xC42B1C);
pub const RED_TINT: Rgb = Rgb::hex(0xFBE3E0);
pub const AMBER: Rgb = Rgb::hex(0xF0A30A);
pub const AMBER_TINT: Rgb = Rgb::hex(0xFDF0D5);
pub const AMBER_TEXT: Rgb = Rgb::hex(0x8F5400);
pub const GREY: Rgb = Rgb::hex(0x8B9099);
pub const GREY_TINT: Rgb = Rgb::hex(0xECECEE);
pub const TRACK: Rgb = Rgb::hex(0xE4E4E4);
pub const FIELD_BORDER: Rgb = Rgb::hex(0xE0E0E0);
pub const FIELD_LINE: Rgb = Rgb::hex(0x8A8A8A);

const RED_HOVER: Rgb = Rgb::hex(0xCB3F31);
const RED_PRESSED: Rgb = Rgb::hex(0xD35B4F);
/// Switches that are on: the dark of the app's icon, so red stays for recording.
const INK: Rgb = Rgb::hex(0x2B2F3A);
const INK_HOVER: Rgb = Rgb::hex(0x3D4250);
const BUTTON: Rgb = Rgb::hex(0xFBFBFB);
const BUTTON_HOVER: Rgb = Rgb::hex(0xF4F4F4);
const BUTTON_PRESSED: Rgb = Rgb::hex(0xEFEFEF);
const BUTTON_BORDER: Rgb = Rgb::hex(0xD6D6D6);
const NAV_HOVER: Rgb = Rgb::hex(0xEAEAEA);
const NAV_ON: Rgb = Rgb::hex(0xE6E6E6);
const DISABLED_FILL: Rgb = Rgb::hex(0xE6E6E6);

/// Text placements.
pub const LEFT: DRAW_TEXT_FORMAT =
    DRAW_TEXT_FORMAT(DT_LEFT.0 | DT_SINGLELINE.0 | DT_VCENTER.0 | DT_END_ELLIPSIS.0);
pub const RIGHT: DRAW_TEXT_FORMAT =
    DRAW_TEXT_FORMAT(DT_RIGHT.0 | DT_SINGLELINE.0 | DT_VCENTER.0 | DT_END_ELLIPSIS.0);
pub const CENTRE: DRAW_TEXT_FORMAT =
    DRAW_TEXT_FORMAT(DT_CENTER.0 | DT_SINGLELINE.0 | DT_VCENTER.0 | DT_END_ELLIPSIS.0);
pub const WRAP: DRAW_TEXT_FORMAT = DRAW_TEXT_FORMAT(DT_LEFT.0 | DT_WORDBREAK.0);
pub const PATH: DRAW_TEXT_FORMAT =
    DRAW_TEXT_FORMAT(DT_LEFT.0 | DT_SINGLELINE.0 | DT_VCENTER.0 | DT_PATH_ELLIPSIS.0);

/// Pixels for a size in 96-dpi units.
pub fn scale(value: i32, dpi: u32) -> i32 {
    value * dpi as i32 / 96
}

/// The fonts of the window; deleted with it.
pub struct Fonts {
    pub title: HFONT,
    pub hero: HFONT,
    pub strong: HFONT,
    pub body: HFONT,
    pub small: HFONT,
    pub icons: HFONT,
}

impl Fonts {
    pub fn new(dpi: u32) -> Self {
        // Windows 11's fonts, or Windows 10's where they are missing.
        let display = face(&["Segoe UI Variable Display", "Segoe UI"]);
        let text = face(&["Segoe UI Variable Text", "Segoe UI"]);
        let small = face(&["Segoe UI Variable Small", "Segoe UI"]);
        let icons = face(&["Segoe Fluent Icons", "Segoe MDL2 Assets"]);
        let px = |v: i32| scale(v, dpi);
        Self {
            title: font(px(28), true, display),
            hero: font(px(24), true, display),
            strong: font(px(14), true, text),
            body: font(px(14), false, text),
            small: font(px(12), false, small),
            icons: font(px(16), false, icons),
        }
    }
}

impl Drop for Fonts {
    fn drop(&mut self) {
        for font in [
            self.title,
            self.hero,
            self.strong,
            self.body,
            self.small,
            self.icons,
        ] {
            let _ = unsafe { DeleteObject(font.into()) };
        }
    }
}

fn font(pixels: i32, bold: bool, face: &str) -> HFONT {
    let weight = if bold { FW_SEMIBOLD } else { FW_NORMAL };
    unsafe {
        CreateFontW(
            -pixels,
            0,
            0,
            0,
            weight.0 as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            FF_DONTCARE.0 as u32,
            &HSTRING::from(face),
        )
    }
}

/// The first of `faces` this PC has; Windows quietly swaps in another font for a missing one.
fn face<'a>(faces: &[&'a str]) -> &'a str {
    let installed = |face: &str| unsafe {
        let probe = font(12, false, face);
        let screen = GetDC(None);
        let old = SelectObject(screen, probe.into());
        let mut name = [0u16; 64];
        let length = GetTextFaceW(screen, Some(&mut name)).max(1) as usize - 1;
        SelectObject(screen, old);
        ReleaseDC(None, screen);
        let _ = DeleteObject(probe.into());
        String::from_utf16_lossy(&name[..length.min(name.len())]).eq_ignore_ascii_case(face)
    };
    faces
        .iter()
        .copied()
        .find(|f| installed(f))
        .unwrap_or(faces[faces.len() - 1])
}

/// Text in `colour`, placed in `rect` as `format` says.
pub fn text(dc: HDC, font: HFONT, colour: Rgb, rect: RECT, text: &str, format: DRAW_TEXT_FORMAT) {
    if text.is_empty() {
        return;
    }
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    let mut rect = rect;
    unsafe {
        let old = SelectObject(dc, font.into());
        SetBkMode(dc, TRANSPARENT);
        SetTextColor(dc, COLORREF(colour.colorref()));
        DrawTextW(dc, &mut wide, &mut rect, format | DT_NOPREFIX);
        SelectObject(dc, old);
    }
}

/// Draws `area` of a window off screen, so nothing flickers: first the shapes, then the
/// text, both placed in window pixels; then copies it to `dc`.
pub fn off_screen(dc: HDC, area: RECT, shapes: impl FnOnce(&mut Canvas), texts: impl FnOnce(HDC)) {
    let (width, height) = (area.right - area.left, area.bottom - area.top);
    if width <= 0 || height <= 0 {
        return;
    }
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    unsafe {
        let memory = CreateCompatibleDC(Some(dc));
        let mut bits = std::ptr::null_mut();
        let made = CreateDIBSection(Some(memory), &info, DIB_RGB_COLORS, &mut bits, None, 0);
        let bitmap = match made {
            Ok(bitmap) if !bits.is_null() => bitmap,
            Ok(bitmap) => {
                let _ = DeleteObject(bitmap.into());
                let _ = DeleteDC(memory);
                return;
            }
            Err(_) => {
                let _ = DeleteDC(memory);
                return;
            }
        };
        let old = SelectObject(memory, bitmap.into());
        {
            // SAFETY: `bits` is not null (checked above) and points at width × height 32-bit
            // pixels, rows from the top with no gaps, until DeleteObject below; Windows draws
            // nothing into it while this slice lives.
            let pixels =
                std::slice::from_raw_parts_mut(bits.cast::<u32>(), (width * height) as usize);
            shapes(&mut Canvas::new(
                pixels,
                width,
                height,
                (area.left, area.top),
            ));
        }
        let _ = SetViewportOrgEx(memory, -area.left, -area.top, None);
        texts(memory);
        let _ = SetViewportOrgEx(memory, 0, 0, None);
        let _ = BitBlt(
            dc,
            area.left,
            area.top,
            width,
            height,
            Some(memory),
            0,
            0,
            SRCCOPY,
        );
        SelectObject(memory, old);
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(memory);
    }
}

thread_local! {
    static CARD_BRUSH: Cell<Option<HBRUSH>> = const { Cell::new(None) };
    static HOVER: Cell<HWND> = const { Cell::new(HWND(std::ptr::null_mut())) };
}

/// For controls that ask their parent for colours (sliders, read-only text): they all sit on
/// white cards.
pub fn on_card(dc: HDC) -> LRESULT {
    // One brush for the life of the app.
    let brush = CARD_BRUSH.with(|b| {
        let brush = b
            .get()
            .unwrap_or_else(|| unsafe { CreateSolidBrush(COLORREF(CARD.colorref())) });
        b.set(Some(brush));
        brush
    });
    unsafe {
        SetBkColor(dc, COLORREF(CARD.colorref()));
        SetTextColor(dc, COLORREF(TEXT.colorref()));
    }
    LRESULT(brush.0 as isize)
}

/// The kinds of button the window draws itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Red and filled: the main action.
    Primary = 1,
    /// White with a border.
    Standard = 2,
    /// An item in the side menu, with an icon.
    Nav = 3,
    /// An on/off switch.
    Toggle = 4,
    /// Plain until the mouse is over it, with an icon.
    Subtle = 5,
}

/// A switch that is on, or the side-menu item of the page shown.
const ON: isize = 1 << 8;
const GLYPH_SHIFT: u32 = 16;

fn bits(hwnd: HWND) -> isize {
    unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) }
}

/// Makes a button one of `kind`, with an icon from the icon font if `glyph` is given.
pub fn style(hwnd: HWND, kind: Kind, glyph: Option<char>) {
    let glyph = glyph.map_or(0, |g| (g as isize) << GLYPH_SHIFT);
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, kind as isize | glyph);
        let _ = SetWindowSubclass(hwnd, Some(button_proc), 1, 0);
    }
}

pub fn kind(hwnd: HWND) -> Option<Kind> {
    match bits(hwnd) & 0xFF {
        1 => Some(Kind::Primary),
        2 => Some(Kind::Standard),
        3 => Some(Kind::Nav),
        4 => Some(Kind::Toggle),
        5 => Some(Kind::Subtle),
        _ => None,
    }
}

pub fn is_on(hwnd: HWND) -> bool {
    bits(hwnd) & ON != 0
}

pub fn set_on(hwnd: HWND, on: bool) {
    let old = bits(hwnd);
    let new = if on { old | ON } else { old & !ON };
    if new != old {
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, new);
            let _ = InvalidateRect(Some(hwnd), None, false);
        }
    }
}

/// Turns a switch over when it is clicked.
pub fn flip(hwnd: HWND) {
    if kind(hwnd) == Some(Kind::Toggle) {
        set_on(hwnd, !is_on(hwnd));
    }
}

/// Follows the mouse over the buttons, so the one under it can light up.
unsafe extern "system" fn button_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    match message {
        WM_MOUSEMOVE if HOVER.get() != hwnd => {
            let old = HOVER.replace(hwnd);
            unsafe {
                if !old.is_invalid() {
                    let _ = InvalidateRect(Some(old), None, false);
                }
                let _ = InvalidateRect(Some(hwnd), None, false);
                let mut track = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut track);
            }
        }
        WM_MOUSELEAVE if HOVER.get() == hwnd => {
            HOVER.set(HWND(std::ptr::null_mut()));
            let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
        }
        // Everything is drawn in WM_DRAWITEM; erasing first would flicker.
        WM_ERASEBKGND => return LRESULT(1),
        // A quick second click counts as a click, so a switch can be flipped twice quickly.
        WM_LBUTTONDBLCLK => {
            return unsafe { DefSubclassProc(hwnd, WM_LBUTTONDOWN, wparam, lparam) };
        }
        WM_NCDESTROY => {
            if HOVER.get() == hwnd {
                HOVER.set(HWND(std::ptr::null_mut()));
            }
            let _ = unsafe { RemoveWindowSubclass(hwnd, Some(button_proc), 1) };
        }
        _ => {}
    }
    unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
}

/// What a button looks like right now.
#[derive(Clone, Copy)]
struct State {
    hover: bool,
    pressed: bool,
    focus: bool,
    disabled: bool,
    on: bool,
}

fn window_text(hwnd: HWND) -> String {
    let length = unsafe { GetWindowTextLengthW(hwnd) };
    let mut buffer = vec![0u16; length as usize + 1];
    let got = unsafe { GetWindowTextW(hwnd, &mut buffer) };
    String::from_utf16_lossy(&buffer[..got.max(0) as usize])
}

/// Draws a button of ours, for WM_DRAWITEM.
pub fn draw_button(item: &DRAWITEMSTRUCT, fonts: &Fonts, dpi: u32) {
    let hwnd = item.hwndItem;
    let Some(kind) = kind(hwnd).filter(|_| item.CtlType == ODT_BUTTON) else {
        return;
    };
    let flags = item.itemState;
    let state = State {
        hover: HOVER.get() == hwnd,
        pressed: flags.0 & ODS_SELECTED.0 != 0,
        focus: flags.0 & ODS_FOCUS.0 != 0 && flags.0 & ODS_NOFOCUSRECT.0 == 0,
        disabled: flags.0 & ODS_DISABLED.0 != 0,
        on: is_on(hwnd),
    };
    let label = window_text(hwnd);
    let glyph = char::from_u32((bits(hwnd) >> GLYPH_SHIFT) as u32 & 0xFFFF).filter(|c| *c != '\0');
    let rect = item.rcItem;
    let s = |v: f32| v * dpi as f32 / 96.0;
    let area = Area::new(
        rect.left as f32,
        rect.top as f32,
        (rect.right - rect.left) as f32,
        (rect.bottom - rect.top) as f32,
    );
    off_screen(
        item.hDC,
        rect,
        |c| button_shapes(c, kind, state, area, &s),
        |dc| button_texts(dc, fonts, kind, state, rect, &label, glyph, &s),
    );
}

/// Where a switch sits in its button: at the right, centred top to bottom.
fn switch_area(area: Area, s: &impl Fn(f32) -> f32) -> Area {
    let (w, h) = (s(40.0), s(20.0));
    Area::new(
        area.x + area.w - w - s(2.0),
        (area.y + (area.h - h) / 2.0).round(),
        w,
        h,
    )
}

fn button_shapes(c: &mut Canvas, kind: Kind, st: State, area: Area, s: &impl Fn(f32) -> f32) {
    let corner = s(4.0);
    match kind {
        Kind::Primary => {
            c.fill(CARD);
            let fill = match st {
                State { disabled: true, .. } => DISABLED_FILL,
                State { pressed: true, .. } => RED_PRESSED,
                State { hover: true, .. } => RED_HOVER,
                _ => RED,
            };
            c.rounded(area, corner, fill);
        }
        Kind::Standard => {
            c.fill(CARD);
            let fill = match st {
                State { disabled: true, .. } => BUTTON,
                State { pressed: true, .. } => BUTTON_PRESSED,
                State { hover: true, .. } => BUTTON_HOVER,
                _ => BUTTON,
            };
            let border = if st.disabled {
                CARD_BORDER
            } else {
                BUTTON_BORDER
            };
            c.framed(area, corner, fill, border);
        }
        Kind::Nav | Kind::Subtle => {
            c.fill(PAGE);
            let fill = if st.pressed || (st.hover && !st.on) {
                Some(NAV_HOVER)
            } else if st.on && kind == Kind::Nav {
                Some(NAV_ON)
            } else {
                None
            };
            if let Some(fill) = fill {
                c.rounded(area, corner, fill);
            }
            if st.on && kind == Kind::Nav {
                let pill = Area::new(area.x, area.y + area.h / 2.0 - s(8.0), s(3.0), s(16.0));
                c.rounded(pill, s(1.5), RED);
            }
        }
        Kind::Toggle => {
            c.fill(CARD);
            toggle_shapes(c, st, switch_area(area, s), s);
        }
    }
    if st.focus {
        let ring = if kind == Kind::Toggle {
            let switch = switch_area(area, s);
            Area::new(
                switch.x - s(3.0),
                switch.y - s(3.0),
                switch.w + s(6.0),
                switch.h + s(6.0),
            )
        } else {
            area
        };
        c.outline(ring, s(6.0), s(2.0).round(), TEXT);
    }
}

fn toggle_shapes(c: &mut Canvas, st: State, switch: Area, s: &impl Fn(f32) -> f32) {
    let radius = switch.h / 2.0;
    let knob = if st.hover && !st.disabled {
        s(7.0)
    } else {
        s(6.0)
    };
    let cy = switch.y + radius;
    if st.on {
        let track = match st {
            State { disabled: true, .. } => TEXT_OFF,
            State { hover: true, .. } => INK_HOVER,
            _ => INK,
        };
        c.rounded(switch, radius, track);
        c.circle(switch.x + switch.w - radius, cy, knob, CARD);
    } else {
        let colour = if st.disabled { TEXT_OFF } else { TEXT_SOFT };
        if st.hover && !st.disabled {
            c.rounded(switch, radius, BUTTON_HOVER);
        }
        c.outline(switch, radius, s(1.0).max(1.0), colour);
        c.circle(switch.x + radius, cy, knob, colour);
    }
}

#[allow(clippy::too_many_arguments)]
fn button_texts(
    dc: HDC,
    fonts: &Fonts,
    kind: Kind,
    st: State,
    rect: RECT,
    label: &str,
    glyph: Option<char>,
    s: &impl Fn(f32) -> f32,
) {
    let px = |v: f32| s(v).round() as i32;
    let colour = match (kind, st) {
        (_, State { disabled: true, .. }) => TEXT_OFF,
        (Kind::Primary, _) => CARD,
        (Kind::Standard, State { pressed: true, .. }) => TEXT_SOFT,
        _ => TEXT,
    };
    match kind {
        Kind::Primary => text(dc, fonts.strong, colour, rect, label, CENTRE),
        Kind::Standard => text(dc, fonts.body, colour, rect, label, CENTRE),
        Kind::Nav | Kind::Subtle => {
            let mut left = rect.left + px(14.0);
            if let Some(glyph) = glyph {
                let icon = RECT {
                    left,
                    right: left + px(20.0),
                    ..rect
                };
                text(dc, fonts.icons, colour, icon, &glyph.to_string(), CENTRE);
                left += px(32.0);
            }
            let words = RECT { left, ..rect };
            text(dc, fonts.body, colour, words, label, LEFT);
        }
        Kind::Toggle => {
            let words = RECT {
                right: rect.right - px(54.0),
                ..rect
            };
            let state = if st.on { "On" } else { "Off" };
            text(dc, fonts.body, colour, words, state, RIGHT);
        }
    }
}

/// Draws a slider the Windows 11 way, for its NM_CUSTOMDRAW: a thin track, filled up to a
/// round thumb. All of it is drawn with the track; Windows draws none of its own parts.
pub fn draw_slider(draw: &NMCUSTOMDRAW, dpi: u32) -> LRESULT {
    if draw.dwDrawStage == CDDS_PREPAINT {
        return LRESULT(CDRF_NOTIFYITEMDRAW as isize);
    }
    if draw.dwDrawStage != CDDS_ITEMPREPAINT {
        return LRESULT(CDRF_DODEFAULT as isize);
    }
    if draw.dwItemSpec == TBCD_CHANNEL as usize {
        let slider = draw.hdr.hwndFrom;
        let (mut thumb, mut client) = (RECT::default(), RECT::default());
        unsafe {
            SendMessageW(
                slider,
                TBM_GETTHUMBRECT,
                None,
                Some(LPARAM(&raw mut thumb as isize)),
            );
            let _ = GetClientRect(slider, &mut client);
        }
        let on = unsafe { IsWindowEnabled(slider) }.as_bool();
        let held = unsafe { GetCapture() } == slider;
        let track = draw.rc;
        off_screen(
            draw.hdc,
            client,
            |c| slider_shapes(c, track, thumb, on, held, dpi),
            |_| {},
        );
    }
    LRESULT(CDRF_SKIPDEFAULT as isize)
}

fn slider_shapes(c: &mut Canvas, track: RECT, thumb: RECT, on: bool, held: bool, dpi: u32) {
    let s = |v: f32| v * dpi as f32 / 96.0;
    c.fill(CARD);
    let cx = (thumb.left + thumb.right) as f32 / 2.0;
    let cy = ((thumb.top + thumb.bottom) as f32 / 2.0).round();
    let height = s(4.0).round();
    let line = Area::new(
        track.left as f32,
        cy - height / 2.0,
        (track.right - track.left) as f32,
        height,
    );
    let (fill, rest) = if on {
        (INK, FIELD_LINE)
    } else {
        (TEXT_OFF, TRACK)
    };
    c.rounded(line, height / 2.0, rest);
    let filled = Area {
        w: (cx - line.x).max(height),
        ..line
    };
    c.rounded(filled, height / 2.0, fill);
    c.circle(cx, cy, s(10.0), FIELD_BORDER);
    c.circle(cx, cy, s(10.0) - 1.0, CARD);
    let inner = if held { s(5.0) } else { s(6.5) };
    c.circle(cx, cy, inner, fill);
}
