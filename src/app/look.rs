//! The window's look, in WinUI 3's style: its fonts, and the buttons, switches, drop-downs,
//! shortcut boxes and side-menu items it draws itself. Windows' own controls have square,
//! jagged edges and cannot all take the dark look. Colours come from `theme`, shapes from
//! `deskreplay::paint`; text is drawn with Windows on top.

use std::cell::Cell;

use deskreplay::paint::{Area, Canvas, Rgb};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    ANTIALIASED_QUALITY, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CLEARTYPE_QUALITY,
    CLIP_DEFAULT_PRECIS, CreateCompatibleDC, CreateDIBSection, CreateFontW, CreateSolidBrush,
    DEFAULT_CHARSET, DIB_RGB_COLORS, DRAW_TEXT_FORMAT, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT,
    DT_NOPREFIX, DT_PATH_ELLIPSIS, DT_RIGHT, DT_SINGLELINE, DT_VCENTER, DT_WORDBREAK, DeleteDC,
    DeleteObject, DrawTextW, FF_DONTCARE, FONT_QUALITY, FONT_WEIGHT, FW_NORMAL, FW_SEMIBOLD, GetDC,
    GetTextExtentPoint32W, GetTextFaceW, HBRUSH, HDC, HFONT, InvalidateRect, OUT_DEFAULT_PRECIS,
    ReleaseDC, SRCCOPY, SelectObject, SetBkColor, SetBkMode, SetTextColor, SetViewportOrgEx,
    TRANSPARENT,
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
    DLGC_WANTALLKEYS, DLGC_WANTARROWS, GWLP_USERDATA, GetClientRect, GetWindowLongPtrW,
    GetWindowTextLengthW, GetWindowTextW, SendMessageW, SetWindowLongPtrW, WM_ERASEBKGND,
    WM_GETDLGCODE, WM_KEYDOWN, WM_KILLFOCUS, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_MOUSEMOVE,
    WM_MOUSEWHEEL, WM_NCDESTROY, WM_SYSKEYDOWN,
};
use windows::core::HSTRING;

use super::theme::{self, Theme};
use super::{combo, shortcut};

/// Text placements.
pub const LEFT: DRAW_TEXT_FORMAT =
    DRAW_TEXT_FORMAT(DT_LEFT.0 | DT_SINGLELINE.0 | DT_VCENTER.0 | DT_END_ELLIPSIS.0);
pub const RIGHT: DRAW_TEXT_FORMAT =
    DRAW_TEXT_FORMAT(DT_RIGHT.0 | DT_SINGLELINE.0 | DT_VCENTER.0 | DT_END_ELLIPSIS.0);
pub const CENTRE: DRAW_TEXT_FORMAT =
    DRAW_TEXT_FORMAT(DT_CENTER.0 | DT_SINGLELINE.0 | DT_VCENTER.0 | DT_END_ELLIPSIS.0);
pub const WRAP: DRAW_TEXT_FORMAT = DRAW_TEXT_FORMAT(DT_LEFT.0 | DT_WORDBREAK.0);
/// How far a switch sits from the right of its button, in 96-dpi units.
pub const SWITCH_MARGIN: i32 = 4;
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
    /// The arrow of a drop-down and other small marks.
    pub icons_small: HFONT,
    /// Key caps.
    pub small_strong: HFONT,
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
            icons: icon_font(px(16), icons),
            icons_small: icon_font(px(12), icons),
            small_strong: font(px(12), true, small),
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
            self.icons_small,
            self.small_strong,
        ] {
            let _ = unsafe { DeleteObject(font.into()) };
        }
    }
}

fn font(pixels: i32, bold: bool, face: &str) -> HFONT {
    let weight = if bold { FW_SEMIBOLD } else { FW_NORMAL };
    font_drawn(pixels, weight, face, CLEARTYPE_QUALITY)
}

/// Icons are smoothed in grey: ClearType, made for letters, gives their thin lines coloured
/// edges.
fn icon_font(pixels: i32, face: &str) -> HFONT {
    font_drawn(pixels, FW_NORMAL, face, ANTIALIASED_QUALITY)
}

fn font_drawn(pixels: i32, weight: FONT_WEIGHT, face: &str, quality: FONT_QUALITY) -> HFONT {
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
            quality,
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

/// How wide `text` is in `font`, in pixels.
pub fn text_width(font: HFONT, text: &str) -> i32 {
    let wide: Vec<u16> = text.encode_utf16().collect();
    let mut size = windows::Win32::Foundation::SIZE::default();
    unsafe {
        let screen = GetDC(None);
        let old = SelectObject(screen, font.into());
        let _ = GetTextExtentPoint32W(screen, &wide, &mut size);
        SelectObject(screen, old);
        ReleaseDC(None, screen);
    }
    size.cx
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
    static CARD_BRUSH: Cell<Option<(Rgb, HBRUSH)>> = const { Cell::new(None) };
    static HOVER: Cell<HWND> = const { Cell::new(HWND(std::ptr::null_mut())) };
}

/// For controls that ask their parent for colours (sliders): they all sit on cards.
pub fn on_card(dc: HDC) -> LRESULT {
    let t = theme::current();
    // One brush, made again only when the colours change.
    let brush = CARD_BRUSH.with(|b| {
        if let Some((colour, brush)) = b.get() {
            if colour == t.card {
                return brush;
            }
            let _ = unsafe { DeleteObject(brush.into()) };
        }
        let brush = unsafe { CreateSolidBrush(COLORREF(t.card.colorref())) };
        b.set(Some((t.card, brush)));
        brush
    });
    unsafe {
        SetBkColor(dc, COLORREF(t.card.colorref()));
        SetTextColor(dc, COLORREF(t.text.colorref()));
    }
    LRESULT(brush.0 as isize)
}

/// The kinds of button the window draws itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Filled with the accent colour: the main action.
    Primary = 1,
    Standard = 2,
    /// An item in the side menu, with an icon.
    Nav = 3,
    /// An on/off switch.
    Toggle = 4,
    /// Plain until the mouse is over it, with an icon.
    Subtle = 5,
    /// A drop-down list; its choices are kept by `combo`.
    Combo = 6,
    /// A box for a hotkey; its keys are kept by `shortcut`.
    Shortcut = 7,
}

/// A switch that is on, or the side-menu item of the page shown.
const ON: isize = 1 << 8;
/// Sits on the page rather than on a card, so its corners show the page.
const ON_PAGE: isize = 1 << 9;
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

/// Marks a button as sitting on the page itself rather than on a card.
pub fn set_on_page(hwnd: HWND) {
    let _ = unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, bits(hwnd) | ON_PAGE) };
}

pub fn kind(hwnd: HWND) -> Option<Kind> {
    match bits(hwnd) & 0xFF {
        1 => Some(Kind::Primary),
        2 => Some(Kind::Standard),
        3 => Some(Kind::Nav),
        4 => Some(Kind::Toggle),
        5 => Some(Kind::Subtle),
        6 => Some(Kind::Combo),
        7 => Some(Kind::Shortcut),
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
    let own = kind(hwnd);
    if let Some(result) = own.and_then(|kind| special(hwnd, kind, message, wparam, lparam)) {
        return result;
    }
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

/// The parts of drop-downs and shortcut boxes that plain buttons do not have.
fn special(
    hwnd: HWND,
    kind: Kind,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> Option<LRESULT> {
    match (kind, message) {
        (Kind::Combo, WM_GETDLGCODE) => {
            // The arrows change the choice; while the list is open, Enter and Escape are
            // the list's too.
            let base = unsafe { DefSubclassProc(hwnd, message, wparam, lparam) };
            let keys = if combo::is_open() {
                DLGC_WANTALLKEYS
            } else {
                DLGC_WANTARROWS
            };
            Some(LRESULT(base.0 | keys as isize))
        }
        (Kind::Combo, WM_KEYDOWN | WM_SYSKEYDOWN) => {
            let alt = message == WM_SYSKEYDOWN;
            combo::on_key(hwnd, wparam.0 as u16, alt).then_some(LRESULT(0))
        }
        (Kind::Combo, WM_MOUSEWHEEL) if combo::is_open() => {
            combo::scroll(i32::from((wparam.0 >> 16) as u16 as i16));
            Some(LRESULT(0))
        }
        (Kind::Combo, WM_KILLFOCUS) if combo::is_open() => {
            combo::close();
            None
        }
        (Kind::Combo, WM_NCDESTROY) => {
            combo::forget(hwnd);
            None
        }
        (Kind::Shortcut, shortcut::WM_UNHOOK) => {
            shortcut::on_unhook(hwnd);
            Some(LRESULT(0))
        }
        (Kind::Shortcut, WM_KILLFOCUS) => {
            shortcut::stop();
            None
        }
        (Kind::Shortcut, WM_NCDESTROY) => {
            shortcut::forget(hwnd);
            None
        }
        _ => None,
    }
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
    let chosen = (kind == Kind::Combo).then(|| combo::face(hwnd)).flatten();
    let keys = (kind == Kind::Shortcut).then(|| shortcut::face(hwnd));
    let open = chosen.as_ref().is_some_and(|(_, open)| *open);
    let state = State {
        hover: HOVER.get() == hwnd,
        pressed: flags.0 & ODS_SELECTED.0 != 0 || open,
        focus: flags.0 & ODS_FOCUS.0 != 0 && flags.0 & ODS_NOFOCUSRECT.0 == 0,
        disabled: flags.0 & ODS_DISABLED.0 != 0,
        on: is_on(hwnd),
    };
    let label = match chosen {
        Some((text, _)) => text,
        None => window_text(hwnd),
    };
    let glyph = char::from_u32((bits(hwnd) >> GLYPH_SHIFT) as u32 & 0xFFFF).filter(|c| *c != '\0');
    let rect = item.rcItem;
    let view = View {
        kind,
        state,
        theme: theme::current(),
        dpi,
        area: Area::new(
            rect.left as f32,
            rect.top as f32,
            (rect.right - rect.left) as f32,
            (rect.bottom - rect.top) as f32,
        ),
        rect,
        label: &label,
        glyph,
        caps: keys.map(|(key, listening)| caps(key, listening, fonts, dpi)),
        on_page: bits(hwnd) & ON_PAGE != 0,
    };
    off_screen(
        item.hDC,
        rect,
        |c| view.shapes(c),
        |dc| view.texts(dc, fonts),
    );
}

/// The keys of a shortcut box, as key caps with their widths.
struct Caps {
    keys: Vec<(String, i32)>,
    listening: bool,
}

fn caps(key: deskreplay::settings::Hotkey, listening: bool, fonts: &Fonts, dpi: u32) -> Caps {
    let keys = if key.is_set() && !listening {
        key.text()
            .split('+')
            .map(|k| {
                let width = text_width(fonts.small_strong, k) + scale(16, dpi);
                (k.to_string(), width.max(scale(28, dpi)))
            })
            .collect()
    } else {
        Vec::new()
    };
    Caps { keys, listening }
}

/// A button as it is to be drawn.
struct View<'a> {
    kind: Kind,
    state: State,
    theme: Theme,
    dpi: u32,
    area: Area,
    rect: RECT,
    label: &'a str,
    glyph: Option<char>,
    caps: Option<Caps>,
    on_page: bool,
}

impl View<'_> {
    fn s(&self, v: f32) -> f32 {
        v * self.dpi as f32 / 96.0
    }

    fn px(&self, v: f32) -> i32 {
        self.s(v).round() as i32
    }

    fn shapes(&self, c: &mut Canvas) {
        let (t, st, area) = (&self.theme, self.state, self.area);
        let under = if self.on_page { t.page } else { t.card };
        match self.kind {
            Kind::Primary => {
                c.fill(under);
                let fill = match st {
                    State { disabled: true, .. } => t.accent_off,
                    State { pressed: true, .. } => t.accent_pressed,
                    State { hover: true, .. } => t.accent_hover,
                    _ => t.accent,
                };
                c.rounded(area, self.s(4.0), fill);
                if !st.disabled && !st.pressed {
                    let edge = Rgb(0, 0, 0).over(fill, if t.dark { 0.14 } else { 0.25 });
                    self.edge(c, area, edge, false);
                }
            }
            Kind::Standard | Kind::Combo => {
                c.fill(under);
                self.raised(c, area);
            }
            Kind::Shortcut => {
                c.fill(t.card);
                self.shortcut_shapes(c);
            }
            Kind::Nav | Kind::Subtle => {
                c.fill(t.page);
                let fill = if st.disabled {
                    None
                } else if st.pressed {
                    Some(t.subtle_pressed)
                } else if st.hover || (st.on && self.kind == Kind::Nav) {
                    Some(t.subtle_hover)
                } else {
                    None
                };
                if let Some(fill) = fill {
                    c.rounded(area, self.s(4.0), fill);
                }
                if st.on && self.kind == Kind::Nav {
                    let pill = Area::new(
                        area.x,
                        area.y + area.h / 2.0 - self.s(8.0),
                        self.s(3.0),
                        self.s(16.0),
                    );
                    c.rounded(pill, self.s(1.5), t.accent);
                }
            }
            Kind::Toggle => {
                c.fill(t.card);
                self.toggle_shapes(c);
            }
        }
        if st.focus {
            let ring = if self.kind == Kind::Toggle {
                self.switch_area().inset(-self.s(3.0))
            } else {
                area
            };
            c.outline(ring, self.s(6.0), self.s(2.0).round(), t.focus);
        }
    }

    /// A button raised a little from its card: a border, and a lighter edge at the top in
    /// dark or a darker one at the bottom in light, as WinUI's.
    fn raised(&self, c: &mut Canvas, area: Area) {
        let (t, st) = (&self.theme, self.state);
        let fill = match st {
            State { disabled: true, .. } => t.control_off,
            State { pressed: true, .. } => t.control_pressed,
            State { hover: true, .. } => t.control_hover,
            _ => t.control,
        };
        c.framed(area, self.s(4.0), fill, t.control_border);
        if !st.disabled && !st.pressed {
            self.edge(c, area, t.control_edge, t.dark);
        }
    }

    fn edge(&self, c: &mut Canvas, area: Area, colour: Rgb, at_top: bool) {
        let inset = self.s(3.0);
        let y = if at_top {
            area.y
        } else {
            area.y + area.h - 1.0
        };
        let line = Area::new(area.x + inset, y, area.w - 2.0 * inset, 1.0);
        c.rounded(line, 0.0, colour);
    }

    /// Where a switch sits in its button: at the right, centred top to bottom.
    fn switch_area(&self) -> Area {
        let (w, h) = (self.s(40.0), self.s(20.0));
        Area::new(
            self.area.x + self.area.w - w - self.s(SWITCH_MARGIN as f32),
            (self.area.y + (self.area.h - h) / 2.0).round(),
            w,
            h,
        )
    }

    fn toggle_shapes(&self, c: &mut Canvas) {
        let (t, st, switch) = (&self.theme, self.state, self.switch_area());
        let radius = switch.h / 2.0;
        let lively = !st.disabled;
        let knob = match st {
            State { pressed: true, .. } if lively => self.s(7.0),
            State { hover: true, .. } if lively => self.s(7.0),
            _ => self.s(6.0),
        };
        let cy = switch.y + radius;
        // Pressed, the knob reaches a little towards the other side.
        let reach = if st.pressed && lively {
            self.s(1.5)
        } else {
            0.0
        };
        if st.on {
            let track = match st {
                State { disabled: true, .. } => t.accent_off,
                State { pressed: true, .. } => t.accent_pressed,
                State { hover: true, .. } => t.accent_hover,
                _ => t.accent,
            };
            let knob_colour = if st.disabled {
                t.on_accent_off
            } else {
                t.on_accent
            };
            c.rounded(switch, radius, track);
            c.circle(switch.x + switch.w - radius - reach, cy, knob, knob_colour);
        } else {
            let line = if st.disabled { t.text_off } else { t.strong };
            let fill = if st.hover && lively {
                t.switch_off_hover
            } else {
                t.switch_off
            };
            c.rounded(switch, radius, fill);
            c.outline(switch, radius, self.s(1.0).max(1.0), line);
            c.circle(switch.x + radius + reach, cy, knob, line);
        }
    }

    fn shortcut_shapes(&self, c: &mut Canvas) {
        let t = &self.theme;
        let Some(caps) = &self.caps else { return };
        if caps.listening {
            typing_box(c, self.area, t, self.dpi);
            return;
        }
        self.raised(c, self.area);
        let mut x = self.area.x + self.s(8.0);
        let h = self.s(24.0).round();
        let y = (self.area.y + (self.area.h - h) / 2.0).round();
        for (_, width) in &caps.keys {
            let cap = Area::new(x, y, *width as f32, h);
            let fill = if self.state.disabled {
                t.accent_off
            } else {
                t.accent
            };
            c.rounded(cap, self.s(4.0), fill);
            x += *width as f32 + self.s(6.0);
        }
    }

    fn text_colour(&self) -> Rgb {
        let (t, st) = (&self.theme, self.state);
        match (self.kind, st) {
            (Kind::Primary, State { disabled: true, .. }) => t.on_accent_off,
            (_, State { disabled: true, .. }) => t.text_off,
            (Kind::Primary, _) => t.on_accent,
            (Kind::Standard, State { pressed: true, .. }) => t.text_soft,
            _ => t.text,
        }
    }

    fn texts(&self, dc: HDC, fonts: &Fonts) {
        let (rect, colour) = (self.rect, self.text_colour());
        match self.kind {
            Kind::Primary => text(dc, fonts.strong, colour, rect, self.label, CENTRE),
            Kind::Standard => text(dc, fonts.body, colour, rect, self.label, CENTRE),
            Kind::Nav | Kind::Subtle => self.icon_text(dc, fonts, colour),
            Kind::Toggle => {
                let words = RECT {
                    right: rect.right - self.px(56.0),
                    ..rect
                };
                let state = if self.state.on { "On" } else { "Off" };
                text(dc, fonts.body, colour, words, state, RIGHT);
            }
            Kind::Combo => {
                let words = RECT {
                    left: rect.left + self.px(12.0),
                    right: rect.right - self.px(36.0),
                    ..rect
                };
                text(dc, fonts.body, colour, words, self.label, LEFT);
                self.mark(dc, fonts, '\u{E70D}');
            }
            Kind::Shortcut => self.shortcut_texts(dc, fonts),
        }
    }

    /// A small icon at the right, such as a drop-down's arrow.
    fn mark(&self, dc: HDC, fonts: &Fonts, glyph: char) {
        let icon = RECT {
            left: self.rect.right - self.px(34.0),
            right: self.rect.right - self.px(8.0),
            ..self.rect
        };
        let t = &self.theme;
        let colour = if self.state.disabled {
            t.text_off
        } else {
            t.text_soft
        };
        text(
            dc,
            fonts.icons_small,
            colour,
            icon,
            &glyph.to_string(),
            CENTRE,
        );
    }

    fn icon_text(&self, dc: HDC, fonts: &Fonts, colour: Rgb) {
        let mut left = self.rect.left + self.px(12.0);
        if let Some(glyph) = self.glyph {
            let icon = RECT {
                left,
                right: left + self.px(18.0),
                ..self.rect
            };
            text(dc, fonts.icons, colour, icon, &glyph.to_string(), CENTRE);
            left += self.px(if self.kind == Kind::Nav { 32.0 } else { 26.0 });
        }
        let words = RECT { left, ..self.rect };
        text(dc, fonts.body, colour, words, self.label, LEFT);
    }

    fn shortcut_texts(&self, dc: HDC, fonts: &Fonts) {
        let t = &self.theme;
        let Some(caps) = &self.caps else { return };
        let words = RECT {
            left: self.rect.left + self.px(12.0),
            ..self.rect
        };
        if caps.listening {
            text(dc, fonts.body, t.text_soft, words, "Press the keys…", LEFT);
            return;
        }
        self.mark(dc, fonts, '\u{E70F}');
        if caps.keys.is_empty() {
            text(dc, fonts.body, t.text_soft, words, "None", LEFT);
            return;
        }
        let colour = if self.state.disabled {
            t.on_accent_off
        } else {
            t.on_accent
        };
        let mut x = self.rect.left + self.px(8.0);
        for (key, width) in &caps.keys {
            let cap = RECT {
                left: x,
                right: x + width,
                ..self.rect
            };
            text(dc, fonts.small_strong, colour, cap, key, CENTRE);
            x += width + self.px(6.0);
        }
    }
}

/// A box being typed in: a line of the accent along its bottom, as WinUI's has.
pub fn typing_box(c: &mut Canvas, area: Area, t: &Theme, dpi: u32) {
    let s = |v: f32| v * dpi as f32 / 96.0;
    c.framed(area, s(4.0), t.input_focus, t.control_border);
    let height = s(2.0).round();
    let line = Area::new(
        area.x + s(1.0),
        area.y + area.h - height,
        area.w - s(2.0),
        height,
    );
    c.rounded(line, s(1.0), t.accent);
}

/// Draws a slider the WinUI way, for its NM_CUSTOMDRAW: a thin track, filled up to a round
/// thumb. All of it is drawn with the track; Windows draws none of its own parts.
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
    let t = theme::current();
    let s = |v: f32| v * dpi as f32 / 96.0;
    c.fill(t.card);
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
        (t.accent, t.strong)
    } else {
        (t.accent_off, t.control_border)
    };
    c.rounded(line, height / 2.0, rest);
    let filled = Area {
        w: (cx - line.x).max(height),
        ..line
    };
    c.rounded(filled, height / 2.0, fill);
    c.circle(cx, cy, s(10.0), t.control_border);
    c.circle(cx, cy, s(10.0) - 1.0, t.thumb);
    let inner = if held { s(5.0) } else { s(6.0) };
    c.circle(cx, cy, inner, fill);
}
