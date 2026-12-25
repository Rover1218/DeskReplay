//! The small badge that comes in at the top right of the screen when a clip is saved, with a
//! picture from it. Windows holds its own notifications back while a game is full screen, so
//! the app shows its own, as other recorders do.
//!
//! It is an ordinary small window on top of the others; nothing is put into the game. It
//! never takes the focus, lets clicks through to a full-screen game, and asks Windows to
//! leave it out of recordings, so it is not in the next clip.

use std::cell::{Cell, RefCell};
use std::time::{Duration, Instant};

use deskreplay::library::{length_text, size_text};
use deskreplay::paint::{Area, Canvas};
use deskreplay::picture::Picture;
use deskreplay::win::detect;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, GetMonitorInfoW, HDC, HMONITOR, InvalidateRect, MONITOR_DEFAULTTOPRIMARY,
    MONITORINFO, MonitorFromWindow, PAINTSTRUCT, UpdateWindow,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GW_HWNDPREV, GetClientRect,
    GetForegroundWindow, GetWindow, HWND_TOPMOST, IDC_ARROW, IsWindowVisible, LWA_ALPHA,
    LoadCursorW, PostMessageW, RegisterClassExW, SPI_GETCLIENTAREAANIMATION, SW_SHOWNOACTIVATE,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW,
    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SetLayeredWindowAttributes, SetTimer,
    SetWindowDisplayAffinity, SetWindowPos, SetWindowTextW, ShowWindow, SystemParametersInfoW,
    WDA_EXCLUDEFROMCAPTURE, WM_ERASEBKGND, WM_LBUTTONUP, WM_PAINT, WM_TIMER, WNDCLASSEXW,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::{BOOL, HSTRING, PCWSTR, w};

use super::look::{self, Fonts, scale};
use super::{sample, theme};

/// Sizes in 96-dpi units.
const WIDTH: i32 = 324;
const NARROW: i32 = 276;
const HEIGHT: i32 = 80;
const PADDING: i32 = 10;
const PICTURE: (i32, i32) = (107, 60);
const TILE: i32 = 40;
/// From the edges of the screen; the badge slides in over this distance.
const MARGIN: i32 = 16;

const ENTER: Duration = Duration::from_millis(180);
const STAY: Duration = Duration::from_millis(4000);
const LEAVE: Duration = Duration::from_millis(250);
const FRAME: Duration = Duration::from_millis(10);
/// So often it looks whether a game went over it.
const LOOK: Duration = Duration::from_millis(250);
const TIMER: usize = 1;

/// Symbols of Windows' icon font.
const CHECK: char = '\u{E73E}';
pub const PAUSE: char = '\u{E769}';
pub const RECORD: char = '\u{E7C8}';
pub const MIC: char = '\u{E720}';
pub const MIC_OFF: char = '\u{F781}';
pub const UPDATE: char = '\u{E896}';
pub const DONE: char = '\u{E73E}';
const WARNING: char = '\u{E7BA}';
const SAVE: char = '\u{E74E}';

pub enum Face {
    /// A clip is being saved. Another message takes its place without coming in anew.
    Saving,
    /// A clip was saved; how its last moment looks, if that is known.
    Clip(Option<Picture>),
    Symbol(char),
    Problem,
}

pub struct Message {
    pub face: Face,
    pub title: String,
    pub text: String,
    /// Under the text. Without it the text may take two lines.
    pub note: String,
}

impl Message {
    pub fn new(face: Face, title: &str, text: &str) -> Self {
        Self {
            face,
            title: title.into(),
            text: text.into(),
            note: String::new(),
        }
    }

    /// Tells at once that the hotkey worked: writing a clip takes a moment.
    pub fn saving(name: &str) -> Self {
        Self::new(Face::Saving, "Saving clip…", name)
    }

    /// Tells of a saved clip, with its last picture if that is known.
    pub fn saved(picture: Option<Picture>, name: &str, seconds: f64, bytes: u64) -> Self {
        Self {
            note: format!("{} · {}", length_text(seconds), size_text(bytes)),
            ..Self::new(Face::Clip(picture), "Clip saved", name)
        }
    }

    /// What screen readers say.
    fn name(&self) -> String {
        format!("{}. {}", self.title, self.text)
    }

    fn width(&self) -> i32 {
        match self.face {
            Face::Symbol(_) => NARROW,
            Face::Saving | Face::Clip(_) | Face::Problem => WIDTH,
        }
    }

    /// Where the words start.
    fn words_left(&self) -> i32 {
        match self.face {
            Face::Clip(Some(_)) => PADDING + PICTURE.0 + 12,
            _ => 16 + TILE + 12,
        }
    }
}

struct Badge {
    window: HWND,
    /// The app's hidden window, told when the badge is clicked.
    host: HWND,
    message: Message,
    fonts: Fonts,
    dpi: u32,
    /// The top left once it is fully in.
    place: (i32, i32),
    since: Instant,
    animated: bool,
    /// Whether a game may go over it.
    over_game: bool,
    /// Whether one did.
    was_under: bool,
}

thread_local! {
    static OPEN: RefCell<Option<Badge>> = const { RefCell::new(None) };
    static REGISTERED: Cell<bool> = const { Cell::new(false) };
}

/// Shows `message` at the top right of the screen in use, in place of one still there.
pub fn show(host: HWND, message: Message) {
    let Some(message) = replace(message) else {
        return;
    };
    close();
    let front = unsafe { GetForegroundWindow() };
    let over_game = detect::is_full_screen(front);
    let monitor = unsafe { MonitorFromWindow(front, MONITOR_DEFAULTTOPRIMARY) };
    let Some(area) = free_area(monitor, over_game) else {
        super::system::log("the badge was not shown: Windows does not know the screen");
        return;
    };
    let dpi = dpi_of(monitor);
    let place = corner(area, scale(message.width(), dpi), scale(MARGIN, dpi));
    let Some(window) = make(&message, dpi, place, over_game) else {
        return;
    };
    if let Err(e) = unsafe { SetWindowDisplayAffinity(window, WDA_EXCLUDEFROMCAPTURE) } {
        super::system::log(&format!("the badge may be in clips: {}", e.message()));
    }
    keep(Badge {
        window,
        host,
        message,
        fonts: Fonts::new(dpi),
        dpi,
        place,
        since: Instant::now(),
        animated: animations_are_on(),
        over_game,
        was_under: false,
    });
    step(window);
    // Once on top of the others, not with every move: a game draws slower while windows over
    // it change places.
    if let Err(e) = put_on_top(window) {
        super::system::log(&format!("the badge was not shown: {}", e.message()));
    }
}

/// Puts `message` in the badge that says a clip is being saved. Gives it back if there is
/// none, or it has another size.
fn replace(message: Message) -> Option<Message> {
    let name = HSTRING::from(message.name());
    let window = OPEN.with(|o| {
        let mut open = o.borrow_mut();
        let badge = open
            .as_mut()
            .filter(|b| matches!(b.message.face, Face::Saving))
            .filter(|b| b.message.width() == message.width());
        let Some(badge) = badge else {
            return Err(message);
        };
        badge.message = message;
        // It is there as long as a new one, but does not come in again.
        let shown = badge.since.elapsed();
        badge.since += shown.saturating_sub(ENTER);
        Ok(badge.window)
    });
    let window = match window {
        Ok(window) => window,
        Err(message) => return Some(message),
    };
    // SAFETY: the window is this thread's own; a failure leaves the old words for screen
    // readers.
    unsafe {
        let _ = SetWindowTextW(window, &name);
        let _ = InvalidateRect(Some(window), None, false);
    }
    step(window);
    None
}

/// Takes away the message that a clip is being saved, when it was not.
pub fn close_saving() {
    let is_saving = OPEN.with(|o| {
        let open = o.borrow();
        open.as_ref()
            .is_some_and(|b| matches!(b.message.face, Face::Saving))
    });
    if is_saving {
        close();
    }
}

/// Shows the badge on top of all other windows.
fn put_on_top(window: HWND) -> windows::core::Result<()> {
    let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW;
    // SAFETY: only changes the place of a window, and fails if that is gone.
    unsafe { SetWindowPos(window, Some(HWND_TOPMOST), 0, 0, 0, 0, flags) }
}

/// Whether `window` is somewhere under `other`.
fn is_under(window: HWND, other: HWND) -> bool {
    /// Far more than there are on top of other windows.
    const MOST: usize = 256;
    // SAFETY: only asks, and copes with a window that is gone.
    let over = |w: &HWND| unsafe { GetWindow(*w, GW_HWNDPREV) }.ok();
    std::iter::successors(over(&window), over)
        .take(MOST)
        .any(|w| w == other)
}

/// For snapshots: the badge far off screen, for a picture of it. It does not ask to be left
/// out of recordings, because Windows would leave it out of that picture too.
pub fn show_off_screen(message: Message) -> Option<HWND> {
    close();
    let dpi = sample::dpi();
    let place = (-32000, -32000);
    let window = make(&message, dpi, place, false)?;
    keep(Badge {
        window,
        host: HWND::default(),
        message,
        fonts: Fonts::new(dpi),
        dpi,
        place,
        since: Instant::now(),
        animated: false,
        over_game: false,
        was_under: false,
    });
    unsafe {
        let _ = SetLayeredWindowAttributes(window, COLORREF(0), 255, LWA_ALPHA);
        let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
        let _ = UpdateWindow(window);
    }
    Some(window)
}

fn keep(badge: Badge) {
    OPEN.with(|o| *o.borrow_mut() = Some(badge));
}

pub fn close() {
    // Taken out first: destroying the window runs its window procedure.
    let badge = OPEN.with(|o| o.borrow_mut().take());
    if let Some(badge) = badge {
        let _ = unsafe { DestroyWindow(badge.window) };
    }
}

/// The part of a screen the badge may use: all of it over a full-screen game, else without
/// the taskbar.
fn free_area(monitor: HMONITOR, whole: bool) -> Option<RECT> {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let known = unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool();
    known.then_some(if whole { info.rcMonitor } else { info.rcWork })
}

fn dpi_of(monitor: HMONITOR) -> u32 {
    let (mut x, mut y) = (0, 0);
    match unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut x, &mut y) } {
        Ok(()) => x,
        Err(_) => sample::dpi(),
    }
}

/// The top left of something `width` wide in the top right corner of `area`.
fn corner(area: RECT, width: i32, margin: i32) -> (i32, i32) {
    (area.right - margin - width, area.top + margin)
}

/// Whether Windows' animation effects are on (Settings > Accessibility > Visual effects).
fn animations_are_on() -> bool {
    let mut on = BOOL::from(true);
    let asked = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&raw mut on).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    asked.is_err() || on.as_bool()
}

/// How far in the badge is after `since`, from 0 to 1, and how long that stays so; none once
/// it is over.
fn pose(since: Duration, animated: bool) -> Option<(f32, Duration)> {
    let (enter, leave) = if animated {
        (ENTER, LEAVE)
    } else {
        (Duration::ZERO, Duration::ZERO)
    };
    let leaves = enter + STAY;
    if since < enter {
        let left = 1.0 - since.as_secs_f32() / enter.as_secs_f32();
        Some((1.0 - left.powi(3), FRAME))
    } else if since < leaves {
        Some((1.0, leaves - since))
    } else if since < leaves + leave {
        let gone = (since - leaves).as_secs_f32() / leave.as_secs_f32();
        Some((1.0 - gone, FRAME))
    } else {
        None
    }
}

/// Moves the badge to where it is by now, or closes it when its time is over.
fn step(window: HWND) {
    let now = OPEN.with(|o| {
        let open = o.borrow();
        let badge = open.as_ref().filter(|b| b.window == window)?;
        let (shown, next) = pose(badge.since.elapsed(), badge.animated)?;
        let aside = (scale(MARGIN, badge.dpi) as f32 * (1.0 - shown)) as i32;
        let next = if badge.over_game {
            next.min(LOOK)
        } else {
            next
        };
        Some((shown, next, (badge.place.0 + aside, badge.place.1)))
    });
    let Some((shown, next, (x, y))) = now else {
        close();
        return;
    };
    let flags = SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER;
    unsafe {
        let alpha = (shown * 255.0) as u8;
        let _ = SetLayeredWindowAttributes(window, COLORREF(0), alpha, LWA_ALPHA);
        let _ = SetWindowPos(window, None, x, y, 0, 0, flags);
        // At least a millisecond more, so the timer never comes just before the change.
        SetTimer(Some(window), TIMER, next.as_millis() as u32 + 1, None);
    }
    stay_on_top(window);
}

/// Puts the badge back on top of a game that went over it, as some do a moment later.
fn stay_on_top(window: HWND) {
    let is_first = OPEN.with(|o| {
        let mut open = o.borrow_mut();
        let badge = open
            .as_mut()
            .filter(|b| b.window == window && b.over_game)?;
        // SAFETY: only asks.
        let front = unsafe { GetForegroundWindow() };
        // Hidden until its first step, when it has not been put on top yet.
        let is_shown = unsafe { IsWindowVisible(window) }.as_bool();
        (is_shown && is_under(window, front))
            .then(|| !std::mem::replace(&mut badge.was_under, true))
    });
    let Some(is_first) = is_first else {
        return;
    };
    if is_first {
        super::system::log("the game went over the badge");
    }
    let _ = put_on_top(window);
}

fn class() -> PCWSTR {
    let name = w!("DeskReplay.Badge");
    if !REGISTERED.replace(true) {
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(badge_proc),
            hCursor: unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default(),
            lpszClassName: name,
            ..Default::default()
        };
        unsafe { RegisterClassExW(&class) };
    }
    name
}

/// Makes the badge's window, still hidden.
fn make(message: &Message, dpi: u32, place: (i32, i32), click_through: bool) -> Option<HWND> {
    let mut style = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED;
    if click_through {
        style |= WS_EX_TRANSPARENT;
    }
    let name = HSTRING::from(message.name());
    let made = unsafe {
        CreateWindowExW(
            style,
            class(),
            &name,
            WS_POPUP,
            place.0,
            place.1,
            scale(message.width(), dpi),
            scale(HEIGHT, dpi),
            None,
            None,
            None,
            None,
        )
    };
    let window = match made {
        Ok(window) => window,
        Err(e) => {
            super::system::log(&format!("the badge could not be made: {}", e.message()));
            return None;
        }
    };
    let round = DWMWCP_ROUND;
    // SAFETY: Windows reads `round`, a 32-bit number as this setting needs, during the call.
    unsafe {
        let _ = DwmSetWindowAttribute(
            window,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            (&raw const round).cast(),
            size_of::<i32>() as u32,
        );
    }
    theme::style_popup(window, &theme::current());
    Some(window)
}

unsafe extern "system" fn badge_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_PAINT => {
            paint(hwnd);
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_TIMER if wparam.0 == TIMER => {
            step(hwnd);
            LRESULT(0)
        }
        // A click opens DeskReplay, where the clip is first in the list.
        WM_LBUTTONUP => {
            let host = OPEN.with(|o| o.borrow().as_ref().map(|b| b.host));
            close();
            if let Some(host) = host {
                let _ = unsafe { PostMessageW(Some(host), super::WM_SHOW, WPARAM(0), LPARAM(0)) };
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}

fn paint(hwnd: HWND) {
    let mut ps = PAINTSTRUCT::default();
    let dc = unsafe { BeginPaint(hwnd, &mut ps) };
    let mut client = RECT::default();
    let _ = unsafe { GetClientRect(hwnd, &mut client) };
    OPEN.with(|o| {
        let open = o.borrow();
        if let Some(badge) = open.as_ref() {
            look::off_screen(
                dc,
                ps.rcPaint,
                |canvas| badge.shapes(canvas),
                |dc| badge.words(dc, client.right),
            );
        }
    });
    let _ = unsafe { EndPaint(hwnd, &ps) };
}

impl Badge {
    fn px(&self, v: i32) -> i32 {
        scale(v, self.dpi)
    }

    /// An area given in 96-dpi units, on whole pixels.
    fn area(&self, x: i32, y: i32, w: i32, h: i32) -> Area {
        let edge = |v: i32| self.px(v) as f32;
        Area::new(edge(x), edge(y), edge(w), edge(h))
    }

    fn tile(&self) -> Area {
        self.area(16, (HEIGHT - TILE) / 2, TILE, TILE)
    }

    fn shapes(&self, canvas: &mut Canvas) {
        let t = theme::current();
        canvas.fill(t.flyout);
        let corner = self.px(4) as f32;
        match &self.message.face {
            Face::Clip(Some(picture)) => {
                let (w, h) = PICTURE;
                canvas.picture(self.area(PADDING, PADDING, w, h), corner, picture);
            }
            Face::Saving | Face::Clip(None) => canvas.rounded(self.tile(), corner, t.accent),
            Face::Symbol(_) => canvas.rounded(self.tile(), corner, t.flyout_hover),
            Face::Problem => canvas.rounded(self.tile(), corner, t.caution_tint),
        }
    }

    fn words(&self, dc: HDC, width: i32) {
        let t = theme::current();
        let left = self.px(self.message.words_left());
        let line = |left: i32, top: i32, height: i32| RECT {
            left,
            top: self.px(top),
            right: width - self.px(12),
            bottom: self.px(top + height),
        };
        let tile = self.tile();
        let tile = RECT {
            left: tile.x as i32,
            top: tile.y as i32,
            right: (tile.x + tile.w) as i32,
            bottom: (tile.y + tile.h) as i32,
        };
        let mut title_left = left;
        let symbol = match &self.message.face {
            Face::Clip(Some(_)) => {
                let mark = RECT {
                    right: left + self.px(12),
                    ..line(left, 11, 20)
                };
                let check = CHECK.to_string();
                look::text(
                    dc,
                    self.fonts.icons_small,
                    t.accent_text,
                    mark,
                    &check,
                    look::CENTRE,
                );
                title_left += self.px(18);
                None
            }
            Face::Saving => Some((SAVE, t.on_accent)),
            Face::Clip(None) => Some((CHECK, t.on_accent)),
            Face::Symbol(symbol) => Some((*symbol, t.text)),
            Face::Problem => Some((WARNING, t.caution_text)),
        };
        if let Some((symbol, colour)) = symbol {
            let symbol = symbol.to_string();
            look::text(dc, self.fonts.icons, colour, tile, &symbol, look::CENTRE);
        }
        let (small, soft, m) = (self.fonts.small, t.text_soft, &self.message);
        look::text(
            dc,
            self.fonts.strong,
            t.text,
            line(title_left, 11, 20),
            &m.title,
            look::LEFT,
        );
        if m.note.is_empty() {
            look::text(dc, small, soft, line(left, 33, 36), &m.text, look::WRAP);
        } else {
            look::text(dc, small, soft, line(left, 32, 18), &m.text, look::LEFT);
            look::text(dc, small, soft, line(left, 50, 18), &m.note, look::LEFT);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn ms(ms: u64) -> Duration {
        Duration::from_millis(ms)
    }

    #[test]
    fn the_badge_comes_in_stays_and_goes() {
        assert_eq!(pose(ms(0), true), Some((0.0, FRAME)));
        let half = pose(ms(90), true).unwrap().0;
        assert!(half > 0.5 && half < 1.0, "fast first, then slower: {half}");
        assert_eq!(
            pose(ENTER, true),
            Some((1.0, STAY)),
            "one wake-up, not many"
        );
        assert_eq!(pose(ENTER + ms(1000), true), Some((1.0, STAY - ms(1000))));
        let leaving = pose(ENTER + STAY + ms(125), true).unwrap().0;
        assert!((leaving - 0.5).abs() < 0.01, "{leaving}");
        assert_eq!(pose(ENTER + STAY + LEAVE, true), None);
    }

    #[test]
    fn it_knows_when_a_window_went_over_it() {
        // Neither window is ever shown.
        let open = || unsafe {
            CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                w!("Static"),
                None,
                WS_POPUP,
                0,
                0,
                1,
                1,
                None,
                None,
                None,
                None,
            )
            .unwrap()
        };
        // Like `put_on_top`, but without showing it.
        let put_on_top = |window| unsafe {
            let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
            SetWindowPos(window, Some(HWND_TOPMOST), 0, 0, 0, 0, flags).unwrap();
        };
        let (overlay, game) = (open(), open());

        put_on_top(game);
        assert!(is_under(overlay, game));

        put_on_top(overlay);
        assert!(!is_under(overlay, game));

        for window in [overlay, game] {
            unsafe { DestroyWindow(window) }.unwrap();
        }
    }

    #[test]
    fn without_animations_it_is_there_and_then_gone() {
        assert_eq!(pose(ms(0), false), Some((1.0, STAY)));
        assert_eq!(pose(STAY, false), None);
    }

    #[test]
    fn it_sits_in_the_top_right_corner_of_its_own_screen() {
        // A second screen to the left of the main one.
        let area = RECT {
            left: -1920,
            top: 40,
            right: 0,
            bottom: 1080,
        };
        assert_eq!(corner(area, 324, 16), (-340, 56));
    }

    #[test]
    fn sliding_in_stays_on_the_same_screen() {
        // Fully aside it is moved right by the margin, so it just touches the edge.
        let area = RECT {
            right: 1920,
            bottom: 1080,
            ..Default::default()
        };
        let (x, _) = corner(area, scale(WIDTH, 120), scale(MARGIN, 120));
        assert_eq!(x + scale(MARGIN, 120) + scale(WIDTH, 120), 1920);
    }

    #[test]
    fn the_words_have_room_next_to_the_picture() {
        let clip = Message::new(Face::Symbol(PAUSE), "", "");
        assert!(clip.width() - clip.words_left() - 12 >= 190);
        assert!(WIDTH - (PADDING + PICTURE.0 + 12) - 12 >= 180);
        assert!(PICTURE.1 + 2 * PADDING <= HEIGHT);
    }
}
