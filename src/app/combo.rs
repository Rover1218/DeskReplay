//! Drop-down lists in WinUI's style: a button that shows the choice, and a rounded list that
//! opens over it with the choice under the mouse. Windows' own drop-down list cannot take the
//! dark look or the rounded corners.
//!
//! The list window never takes the focus, so the window behind it keeps looking active; it
//! holds the mouse while open, and a click anywhere else closes it. The keys go to the button,
//! which passes them on here.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use deskreplay::paint::Area;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, GetMonitorInfoW, HDC, InvalidateRect, MONITOR_DEFAULTTONULL, MONITORINFO,
    MonitorFromWindow, PAINTSTRUCT,
};
use windows::Win32::UI::HiDpi::GetDpiForSystem;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetCapture, ReleaseCapture, SetCapture, VK_DOWN, VK_END, VK_ESCAPE, VK_F4, VK_HOME, VK_RETURN,
    VK_SPACE, VK_TAB, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CS_DROPSHADOW, CreateWindowExW, DefWindowProcW, DestroyWindow, GA_ROOT, GetAncestor,
    GetClientRect, GetWindowRect, IDC_ARROW, LoadCursorW, RegisterClassExW, SW_SHOWNOACTIVATE,
    ShowWindow, WM_CAPTURECHANGED, WM_ERASEBKGND, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
    WM_MOUSEWHEEL, WM_PAINT, WM_RBUTTONDOWN, WNDCLASSEXW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_POPUP,
};
use windows::core::{HSTRING, w};

use super::look::{self, Fonts, scale};
use super::scene;
use super::theme;

/// Each choice's height in the list, and the list's padding, in 96-dpi units.
const ITEM_H: i32 = 36;
const PADDING: i32 = 4;
/// Longer lists scroll.
const MOST_SHOWN: usize = 10;

struct Combo {
    items: Vec<String>,
    selected: usize,
}

struct Popup {
    window: HWND,
    combo: HWND,
    /// The choice under the mouse or picked with the keys.
    hot: usize,
    /// The first choice shown, when the list scrolls.
    first: usize,
    shown: usize,
    /// Wheel movement not yet worth a whole row; touchpads send small steps.
    wheel: i32,
}

thread_local! {
    static COMBOS: RefCell<HashMap<isize, Combo>> = RefCell::new(HashMap::new());
    static OPEN: RefCell<Option<Popup>> = const { RefCell::new(None) };
    static REGISTERED: Cell<bool> = const { Cell::new(false) };
}

fn key(combo: HWND) -> isize {
    combo.0 as isize
}

/// Gives a drop-down its choices and picks one.
pub fn fill(combo: HWND, items: &[String], selected: usize) {
    let selected = selected.min(items.len().saturating_sub(1));
    COMBOS.with(|c| {
        c.borrow_mut().insert(
            key(combo),
            Combo {
                items: items.to_vec(),
                selected,
            },
        )
    });
    redraw(combo);
}

/// The choice made, counted from 0.
pub fn index(combo: HWND) -> usize {
    COMBOS.with(|c| c.borrow().get(&key(combo)).map_or(0, |c| c.selected))
}

/// What the button shows: the choice, and whether its list is open.
pub fn face(combo: HWND) -> Option<(String, bool)> {
    let text = COMBOS.with(|c| {
        let combos = c.borrow();
        let combo = combos.get(&key(combo))?;
        combo.items.get(combo.selected).cloned()
    })?;
    Some((text, open_for() == Some(combo)))
}

/// Drops what is kept for a drop-down that is going away.
pub fn forget(combo: HWND) {
    if open_for() == Some(combo) {
        close();
    }
    COMBOS.with(|c| c.borrow_mut().remove(&key(combo)));
}

fn open_for() -> Option<HWND> {
    OPEN.with(|o| o.try_borrow().ok()?.as_ref().map(|p| p.combo))
}

pub fn is_open() -> bool {
    open_for().is_some()
}

fn redraw(hwnd: HWND) {
    let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
}

/// Opens the list, or closes it when it is already open; for a click on the button.
pub fn toggle(combo: HWND) {
    if open_for() == Some(combo) {
        close();
    } else {
        open(combo);
    }
}

/// Closes the list without changing the choice.
pub fn close() {
    let Some(popup) = OPEN.with(|o| o.try_borrow_mut().ok()?.take()) else {
        return;
    };
    unsafe {
        if GetCapture() == popup.window {
            let _ = ReleaseCapture();
        }
        let _ = DestroyWindow(popup.window);
    }
    redraw(popup.combo);
}

fn choose(item: usize) {
    let Some(combo) = open_for() else { return };
    close();
    set_choice(combo, item);
}

/// Picks `item` and tells the window, as a choice from the list does.
fn set_choice(combo: HWND, item: usize) {
    let changed = COMBOS.with(|c| {
        let mut combos = c.borrow_mut();
        let entry = combos.get_mut(&key(combo))?;
        let item = item.min(entry.items.len().checked_sub(1)?);
        let changed = entry.selected != item;
        entry.selected = item;
        Some(changed)
    });
    if changed != Some(true) {
        return;
    }
    redraw(combo);
    super::ui::tell_changed(combo);
}

/// For a key pressed on a drop-down; returns whether it was used.
pub fn on_key(combo: HWND, vk: u16, alt: bool) -> bool {
    let open = open_for() == Some(combo);
    let count = COMBOS.with(|c| c.borrow().get(&key(combo)).map_or(0, |c| c.items.len()));
    if count == 0 {
        return false;
    }
    let toggle_keys = vk == VK_F4.0 || (alt && (vk == VK_DOWN.0 || vk == VK_UP.0));
    if toggle_keys {
        toggle(combo);
        return true;
    }
    if !open {
        // Closed, the arrows change the choice right away, as in WinUI.
        let now = index(combo);
        let next = match vk {
            v if v == VK_UP.0 => now.saturating_sub(1),
            v if v == VK_DOWN.0 => (now + 1).min(count - 1),
            v if v == VK_HOME.0 => 0,
            v if v == VK_END.0 => count - 1,
            _ => return false,
        };
        set_choice(combo, next);
        return true;
    }
    match vk {
        v if v == VK_ESCAPE.0 || v == VK_TAB.0 => close(),
        v if v == VK_RETURN.0 || v == VK_SPACE.0 => {
            let hot = OPEN.with(|o| o.borrow().as_ref().map(|p| p.hot));
            if let Some(hot) = hot {
                choose(hot);
            }
        }
        v if v == VK_UP.0 => move_hot(-1, count),
        v if v == VK_DOWN.0 => move_hot(1, count),
        v if v == VK_HOME.0 => move_hot(-(count as i32), count),
        v if v == VK_END.0 => move_hot(count as i32, count),
        _ => return false,
    }
    true
}

fn move_hot(by: i32, count: usize) {
    let window = OPEN.with(|o| {
        let mut open = o.borrow_mut();
        let popup = open.as_mut()?;
        popup.hot = (popup.hot as i32 + by).clamp(0, count as i32 - 1) as usize;
        popup.first = shown_from(popup.hot, popup.first, popup.shown);
        Some(popup.window)
    });
    if let Some(window) = window {
        redraw(window);
    }
}

/// The first choice to show so that `hot` is in view.
fn shown_from(hot: usize, first: usize, shown: usize) -> usize {
    if hot < first {
        hot
    } else if hot >= first + shown {
        hot + 1 - shown
    } else {
        first
    }
}

/// Where the list goes: over the button, with the choice made on top of it as in WinUI, but
/// kept inside the screen's free area. All in pixels; returns the list's top.
pub fn list_top(button_top: i32, selected_offset: i32, height: i32, area: (i32, i32)) -> i32 {
    let wanted = button_top - selected_offset;
    let (top, bottom) = area;
    wanted.min(bottom - height).max(top)
}

fn class() -> windows::core::PCWSTR {
    let name = w!("DeskReplay.Popup");
    if !REGISTERED.replace(true) {
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_DROPSHADOW,
            lpfnWndProc: Some(popup_proc),
            hCursor: unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default(),
            lpszClassName: name,
            ..Default::default()
        };
        unsafe { RegisterClassExW(&class) };
    }
    name
}

/// The width the longest choice needs, in pixels.
fn widest(items: &[String], fonts: &Fonts) -> i32 {
    items
        .iter()
        .map(|item| look::text_width(fonts.body, item))
        .max()
        .unwrap_or(0)
}

fn open(combo: HWND) {
    close();
    let Some((items, selected)) = COMBOS.with(|c| {
        let combos = c.borrow();
        let entry = combos.get(&key(combo))?;
        Some((entry.items.clone(), entry.selected))
    }) else {
        return;
    };
    if items.is_empty() {
        return;
    }
    let shown = items.len().min(MOST_SHOWN);
    let first = shown_from(selected, 0, shown);
    let place = placed(combo, &items, shown, selected - first);
    let Some(window) = make_popup(combo, place) else {
        return;
    };
    OPEN.with(|o| {
        *o.borrow_mut() = Some(Popup {
            window,
            combo,
            hot: selected,
            first,
            shown,
            wheel: 0,
        })
    });
    unsafe {
        let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
        SetCapture(window);
    }
    redraw(combo);
}

/// Where the list of `items` goes on the screen: `shown` rows, the choice made `row` rows
/// down.
fn placed(combo: HWND, items: &[String], shown: usize, row: usize) -> RECT {
    let dpi = unsafe { GetDpiForSystem() };
    let px = |v: i32| scale(v, dpi);
    let mut button = RECT::default();
    let _ = unsafe { GetWindowRect(combo, &mut button) };
    let height = px(ITEM_H) * shown as i32 + 2 * px(PADDING);
    let text_w = scene::with_fonts(|fonts, _| widest(items, fonts)).unwrap_or(0);
    let width = (button.right - button.left).max(text_w + px(48));
    // The chosen item sits over the button, as WinUI places it.
    let offset =
        px(PADDING) + row as i32 * px(ITEM_H) - ((button.bottom - button.top) - px(ITEM_H)) / 2;
    let (left, top) = match work_area(combo) {
        Some(area) => (
            button.left.min(area.right - width).max(area.left),
            list_top(button.top, offset, height, (area.top, area.bottom)),
        ),
        None => (button.left, button.top - offset),
    };
    RECT {
        left,
        top,
        right: left + width,
        bottom: top + height,
    }
}

/// Makes the list's window, still hidden. It gets the scaling of the main window, whose
/// messages are being handled when it is made.
fn make_popup(combo: HWND, place: RECT) -> Option<HWND> {
    let window = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class(),
            &HSTRING::new(),
            WS_POPUP,
            place.left,
            place.top,
            place.right - place.left,
            place.bottom - place.top,
            Some(GetAncestor(combo, GA_ROOT)),
            None,
            None,
            None,
        )
    }
    .ok()?;
    let corner = DWMWCP_ROUND;
    // SAFETY: Windows reads `corner`, a 32-bit number as this setting needs, during the call.
    unsafe {
        let _ = DwmSetWindowAttribute(
            window,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            (&raw const corner).cast(),
            size_of::<i32>() as u32,
        );
    }
    theme::style_popup(window, &theme::current());
    Some(window)
}

/// The free area (without the taskbar) of the screen `hwnd` is on; none when it is on no
/// screen, as in snapshots.
fn work_area(hwnd: HWND) -> Option<RECT> {
    let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONULL) };
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let known = !monitor.is_invalid() && unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool();
    known.then_some(info.rcWork)
}

/// The choice at a point in the list's window, if any.
fn item_at(window: HWND, point: POINT) -> Option<usize> {
    let dpi = unsafe { GetDpiForSystem() };
    let mut client = RECT::default();
    let _ = unsafe { GetClientRect(window, &mut client) };
    let inside = point.x >= 0 && point.x < client.right && point.y >= 0 && point.y < client.bottom;
    if !inside {
        return None;
    }
    let row = (point.y - scale(PADDING, dpi)).div_euclid(scale(ITEM_H, dpi));
    let (first, shown, count) = OPEN.with(|o| {
        let open = o.borrow();
        let popup = open.as_ref()?;
        let count = COMBOS.with(|c| {
            c.borrow()
                .get(&key(popup.combo))
                .map_or(0, |c| c.items.len())
        });
        Some((popup.first, popup.shown, count))
    })?;
    (0..shown as i32)
        .contains(&row)
        .then(|| first + row as usize)
        .filter(|i| *i < count)
}

fn point(lparam: LPARAM) -> POINT {
    POINT {
        x: (lparam.0 & 0xFFFF) as i16 as i32,
        y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
    }
}

unsafe extern "system" fn popup_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_PAINT => {
            paint(hwnd);
            return LRESULT(0);
        }
        WM_ERASEBKGND => return LRESULT(1),
        WM_MOUSEMOVE => {
            if let Some(item) = item_at(hwnd, point(lparam)) {
                let changed = OPEN.with(|o| {
                    let mut open = o.borrow_mut();
                    let popup = open.as_mut()?;
                    let changed = popup.hot != item;
                    popup.hot = item;
                    Some(changed)
                });
                if changed == Some(true) {
                    redraw(hwnd);
                }
            }
        }
        // A press outside the list closes it, as clicking away from a WinUI list does.
        WM_LBUTTONDOWN | WM_RBUTTONDOWN if item_at(hwnd, point(lparam)).is_none() => close(),
        WM_LBUTTONUP => {
            if let Some(item) = item_at(hwnd, point(lparam)) {
                choose(item);
            }
        }
        WM_MOUSEWHEEL => {
            scroll(i32::from((wparam.0 >> 16) as u16 as i16));
        }
        WM_CAPTURECHANGED if HWND(lparam.0 as *mut _) != hwnd => close(),
        _ => {}
    }
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

/// Moves a long list as the wheel turned: 120 is a row up.
pub fn scroll(turned: i32) {
    let window = OPEN.with(|o| {
        let mut open = o.borrow_mut();
        let popup = open.as_mut()?;
        let count = COMBOS.with(|c| {
            c.borrow()
                .get(&key(popup.combo))
                .map_or(0, |c| c.items.len())
        });
        let rows;
        (rows, popup.wheel) = whole_rows(popup.wheel + turned);
        let most = count.saturating_sub(popup.shown) as i32;
        popup.first = (popup.first as i32 - rows).clamp(0, most) as usize;
        Some(popup.window)
    });
    if let Some(window) = window {
        redraw(window);
    }
}

/// The whole rows in a wheel movement, and what is left over for the next one.
fn whole_rows(turned: i32) -> (i32, i32) {
    (turned / 120, turned % 120)
}

fn paint(hwnd: HWND) {
    let mut ps = PAINTSTRUCT::default();
    let dc = unsafe { BeginPaint(hwnd, &mut ps) };
    let view = OPEN.with(|o| {
        let open = o.borrow();
        let popup = open.as_ref()?;
        let (items, selected) = COMBOS.with(|c| {
            let combos = c.borrow();
            let entry = combos.get(&key(popup.combo))?;
            Some((entry.items.clone(), entry.selected))
        })?;
        Some((items, selected, popup.hot, popup.first, popup.shown))
    });
    let mut drawn = true;
    if let Some((items, selected, hot, first, shown)) = view {
        let mut client = RECT::default();
        let _ = unsafe { GetClientRect(hwnd, &mut client) };
        drawn = scene::with_fonts(|fonts, dpi| {
            let list = List {
                items: &items,
                selected,
                hot,
                first,
                shown,
                dpi,
                width: client.right,
            };
            look::off_screen(
                dc,
                ps.rcPaint,
                |c| list.shapes(c),
                |dc| list.texts(dc, fonts),
            );
        })
        .is_some();
    }
    let _ = unsafe { EndPaint(hwnd, &ps) };
    scene::paint_again_if_busy(hwnd, drawn);
}

struct List<'a> {
    items: &'a [String],
    selected: usize,
    hot: usize,
    first: usize,
    shown: usize,
    dpi: u32,
    width: i32,
}

impl List<'_> {
    fn px(&self, v: i32) -> i32 {
        scale(v, self.dpi)
    }

    fn s(&self, v: f32) -> f32 {
        v * self.dpi as f32 / 96.0
    }

    /// The highlight of item `i`, inset from the list's edges.
    fn item_area(&self, i: usize) -> Area {
        let top = self.px(PADDING) + (i - self.first) as i32 * self.px(ITEM_H);
        Area::new(
            self.s(5.0),
            (top + self.px(2)) as f32,
            self.width as f32 - self.s(10.0),
            (self.px(ITEM_H) - self.px(4)) as f32,
        )
    }

    fn visible(&self) -> std::ops::Range<usize> {
        self.first..(self.first + self.shown).min(self.items.len())
    }

    fn shapes(&self, c: &mut deskreplay::paint::Canvas) {
        let t = theme::current();
        c.fill(t.flyout);
        for i in self.visible() {
            let area = self.item_area(i);
            if i == self.hot || i == self.selected {
                c.rounded(area, self.s(4.0), t.flyout_hover);
            }
            if i == self.selected {
                let pill = Area::new(
                    area.x,
                    area.y + area.h / 2.0 - self.s(8.0),
                    self.s(3.0),
                    self.s(16.0),
                );
                c.rounded(pill, self.s(1.5), t.accent);
            }
        }
        if self.items.len() > self.shown {
            // A thin bar shows where in a long list the view is.
            let track = (self.px(ITEM_H) * self.shown as i32) as f32;
            let bar = track * self.shown as f32 / self.items.len() as f32;
            let top = self.px(PADDING) as f32 + track * self.first as f32 / self.items.len() as f32;
            let area = Area::new(self.width as f32 - self.s(5.0), top, self.s(2.0), bar);
            c.rounded(area, self.s(1.0), t.strong);
        }
    }

    fn texts(&self, dc: HDC, fonts: &Fonts) {
        let t = theme::current();
        for i in self.visible() {
            let area = self.item_area(i);
            let rect = RECT {
                left: (area.x + self.s(12.0)) as i32,
                top: area.y as i32,
                right: (area.x + area.w - self.s(8.0)) as i32,
                bottom: (area.y + area.h) as i32,
            };
            look::text(dc, fonts.body, t.text, rect, &self.items[i], look::LEFT);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_opens_with_the_choice_over_the_button() {
        // The third choice, 2 rows down, lines up with a button at 500.
        assert_eq!(list_top(500, 76, 200, (0, 1000)), 424);
    }

    #[test]
    fn the_list_stays_inside_the_free_area() {
        assert_eq!(list_top(20, 76, 200, (0, 1000)), 0, "not above the top");
        assert_eq!(
            list_top(950, 4, 200, (0, 1000)),
            800,
            "not under the taskbar"
        );
    }

    #[test]
    fn small_wheel_steps_add_up_to_a_row() {
        assert_eq!(whole_rows(50), (0, 50));
        assert_eq!(whole_rows(50 + 80), (1, 10));
        assert_eq!(whole_rows(-130), (-1, -10));
    }

    #[test]
    fn a_long_list_scrolls_to_keep_the_choice_in_view() {
        assert_eq!(shown_from(3, 0, 10), 0);
        assert_eq!(shown_from(12, 0, 10), 3);
        assert_eq!(shown_from(2, 5, 10), 2);
    }
}
