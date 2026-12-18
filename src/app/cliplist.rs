//! The list of clips on Home, in WinUI's style: rows of two lines (the clip, then its
//! folder and when it was saved) with the length and size at the right. Windows' own list
//! cannot take the dark look.
//!
//! It tells the window what happens with WM_COMMAND and one of the codes below.

use std::cell::{Cell, RefCell};

use deskreplay::paint::{Area, Canvas, Rgb};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateSolidBrush, DeleteObject, EndPaint, HBRUSH, HDC, InvalidateRect, PAINTSTRUCT,
    SetBkColor, SetTextColor,
};
use windows::Win32::UI::Controls::{EM_SETSEL, WM_MOUSELEAVE};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetCapture, GetFocus, ReleaseCapture, SetCapture, SetFocus, TME_LEAVE, TRACKMOUSEEVENT,
    TrackMouseEvent, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_F2, VK_HOME, VK_NEXT, VK_PRIOR,
    VK_RETURN, VK_UP,
};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, w};

use super::look::{self, Fonts, scale};
use super::scene;
use super::theme::{self, Theme};
use super::ui::Builder;

/// What the list tells the window, as WM_COMMAND's code.
pub const SELECTED: u32 = 0x10;
pub const OPENED: u32 = 0x11;
pub const DELETE: u32 = 0x12;
pub const RENAME: u32 = 0x13;
/// A new name was typed; `take_renamed` gives it.
pub const RENAMED: u32 = 0x14;
pub const CANCELLED: u32 = 0x15;

/// Ends renaming from inside the box being typed in: 1 keeps the name, 0 leaves it.
const WM_FINISH: u32 = WM_APP + 22;

const ROW_H: i32 = 56;
/// Kept free at the right for the scroll bar.
const BAR_ZONE: i32 = 14;
/// The box a new name is typed in.
const NAME_W: i32 = 420;
const EDITOR_H: i32 = 32;

/// One clip, as words.
pub struct ClipRow {
    pub name: String,
    pub folder: String,
    pub length: String,
    pub size: String,
    pub saved: String,
}

struct State {
    list: HWND,
    id: i32,
    dpi: u32,
    rows: Vec<ClipRow>,
    selected: Option<usize>,
    hover: Option<usize>,
    /// Pixels scrolled down.
    top: i32,
    /// Where the scroll bar was held, and the scroll then.
    drag: Option<(i32, i32)>,
    editor: HWND,
    renamed: Option<String>,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
    static REGISTERED: Cell<bool> = const { Cell::new(false) };
    /// The box's background brush and its colour.
    static BRUSH: Cell<Option<(Rgb, HBRUSH)>> = const { Cell::new(None) };
}

fn with<R>(f: impl FnOnce(&mut State) -> R) -> Option<R> {
    STATE.with(|s| s.try_borrow_mut().ok()?.as_mut().map(f))
}

impl State {
    fn px(&self, v: i32) -> i32 {
        scale(v, self.dpi)
    }

    fn height(&self) -> i32 {
        let mut client = RECT::default();
        let _ = unsafe { GetClientRect(self.list, &mut client) };
        client.bottom
    }

    fn content(&self) -> i32 {
        self.px(ROW_H) * self.rows.len() as i32
    }

    fn most_scrolled(&self) -> i32 {
        (self.content() - self.height()).max(0)
    }

    fn scroll_to(&mut self, top: i32) {
        if !self.editor.is_invalid() {
            // The box a name is being typed in would stay behind.
            return;
        }
        let top = top.clamp(0, self.most_scrolled());
        if top != self.top {
            self.top = top;
            self.redraw();
        }
    }

    fn redraw(&self) {
        let _ = unsafe { InvalidateRect(Some(self.list), None, false) };
    }

    fn row_at(&self, y: i32) -> Option<usize> {
        let row = (y + self.top).div_euclid(self.px(ROW_H));
        usize::try_from(row).ok().filter(|r| *r < self.rows.len())
    }

    fn select(&mut self, row: Option<usize>) {
        if self.selected != row {
            self.selected = row;
            self.redraw();
        }
        if let Some(row) = row {
            let top = self.px(ROW_H) * row as i32;
            let bottom = top + self.px(ROW_H);
            let view = self.height();
            let to = if top < self.top {
                top
            } else if bottom > self.top + view {
                bottom - view
            } else {
                self.top
            };
            self.scroll_to(to);
        }
    }
}

/// Makes the list at `rect` (96-dpi units) in the window.
pub fn create(b: &Builder, rect: (i32, i32, i32, i32), id: i32) -> HWND {
    let class = w!("DeskReplay.Clips");
    if !REGISTERED.replace(true) {
        let info = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS,
            lpfnWndProc: Some(list_proc),
            hCursor: unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default(),
            lpszClassName: class,
            ..Default::default()
        };
        unsafe { RegisterClassExW(&info) };
    }
    let list = b.add(class, "", WS_TABSTOP.0 | WS_CLIPCHILDREN.0, 0, rect, id);
    STATE.with(|s| {
        *s.borrow_mut() = Some(State {
            list,
            id,
            dpi: b.dpi,
            rows: Vec::new(),
            selected: None,
            hover: None,
            top: 0,
            drag: None,
            editor: HWND::default(),
            renamed: None,
        })
    });
    list
}

pub fn set_rows(rows: Vec<ClipRow>, select: Option<usize>) {
    with(|s| {
        s.rows = rows;
        s.hover = None;
        s.selected = None;
        s.top = s.top.clamp(0, s.most_scrolled());
        s.select(select.filter(|r| *r < s.rows.len()));
        s.redraw();
    });
}

pub fn selected() -> Option<usize> {
    with(|s| s.selected).flatten()
}

pub fn is_renaming() -> bool {
    with(|s| !s.editor.is_invalid()).unwrap_or(false)
}

/// The name typed, once, after RENAMED.
pub fn take_renamed() -> Option<String> {
    with(|s| s.renamed.take()).flatten()
}

/// Lets a new name be typed for the chosen clip, in place.
pub fn start_rename() {
    let Some((list, rect, name)) = with(|s| {
        if !s.editor.is_invalid() {
            return None;
        }
        let row = s.selected?;
        let name = s.rows.get(row)?.name.clone();
        let (x, y, w, h) = editor_frame(s, row);
        let inset = (s.px(8), s.px(6));
        let rect = (x + inset.0, y + inset.1, w - 2 * inset.0, h - 2 * inset.1);
        Some((s.list, rect, name))
    })
    .flatten() else {
        return;
    };
    let (x, y, w, h) = rect;
    let edit = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("EDIT"),
            &HSTRING::from(name.as_str()),
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(ES_AUTOHSCROLL as u32),
            x,
            y,
            w,
            h,
            Some(list),
            None,
            None,
            None,
        )
    };
    let Ok(edit) = edit else { return };
    scene::with_fonts(|fonts, _| {
        super::ui::send(edit, WM_SETFONT, fonts.body.0 as usize, 1);
    });
    unsafe {
        let _ = SetWindowSubclass(edit, Some(editor_proc), 1, 0);
        super::ui::send(edit, EM_SETSEL, 0, -1);
        let _ = SetFocus(Some(edit));
    }
    with(|s| {
        s.editor = edit;
        s.redraw();
    });
}

/// The box around the name being typed, in the list's pixels: in the middle of its row, whose
/// second line is not drawn meanwhile.
fn editor_frame(s: &State, row: usize) -> (i32, i32, i32, i32) {
    let y = s.px(ROW_H) * row as i32 - s.top;
    (
        s.px(12),
        y + s.px((ROW_H - EDITOR_H) / 2),
        s.px(NAME_W),
        s.px(EDITOR_H),
    )
}

/// Ends renaming, from WM_FINISH.
fn finish_rename(keep: bool) {
    let Some(editor) = with(|s| {
        let editor = s.editor;
        s.editor = HWND::default();
        (!editor.is_invalid()).then_some(editor)
    })
    .flatten() else {
        return;
    };
    let text = keep.then(|| super::ui::text(editor));
    let list = with(|s| {
        s.renamed = text.clone();
        s.redraw();
        s.list
    });
    unsafe {
        let _ = DestroyWindow(editor);
        if let Some(list) = list {
            let _ = SetFocus(Some(list));
        }
    }
    tell(if text.is_some() { RENAMED } else { CANCELLED });
}

/// Enter and Escape in the box end renaming, as does clicking elsewhere.
unsafe extern "system" fn editor_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    let finish = |keep: usize| unsafe {
        let parent = GetParent(hwnd).unwrap_or_default();
        let _ = PostMessageW(Some(parent), WM_FINISH, WPARAM(keep), LPARAM(0));
    };
    let key = wparam.0 as u16;
    match message {
        // Otherwise the dialog keys would take Enter and Escape.
        WM_GETDLGCODE => return LRESULT(DLGC_WANTALLKEYS as isize),
        WM_KEYDOWN if key == VK_RETURN.0 => {
            finish(1);
            return LRESULT(0);
        }
        WM_KEYDOWN if key == VK_ESCAPE.0 => {
            finish(0);
            return LRESULT(0);
        }
        // Their characters would only make the box beep.
        WM_CHAR if key == 13 || key == 27 => return LRESULT(0),
        WM_KILLFOCUS => finish(1),
        WM_NCDESTROY => {
            let _ = unsafe { RemoveWindowSubclass(hwnd, Some(editor_proc), 1) };
        }
        _ => {}
    }
    unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
}

fn tell(code: u32) {
    let Some((list, id)) = with(|s| (s.list, s.id)) else {
        return;
    };
    unsafe {
        let parent = GetParent(list).unwrap_or_default();
        let wparam = WPARAM((id as usize & 0xFFFF) | ((code as usize) << 16));
        let _ = PostMessageW(Some(parent), WM_COMMAND, wparam, LPARAM(list.0 as isize));
    }
}

fn point(lparam: LPARAM) -> POINT {
    POINT {
        x: (lparam.0 & 0xFFFF) as i16 as i32,
        y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
    }
}

/// How far the scroll bar's thumb reaches, in the list's pixels: top and height; none when
/// everything fits.
fn bar(view: i32, content: i32, top: i32) -> Option<(i32, i32)> {
    if content <= view || view <= 0 {
        return None;
    }
    let height = (view * view / content).max(24).min(view);
    let most = content - view;
    Some(((view - height) * top / most, height))
}

unsafe extern "system" fn list_proc(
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
        WM_GETDLGCODE => {
            let enter = lparam.0 != 0 && wparam.0 as u16 == VK_RETURN.0;
            let keys = if enter {
                DLGC_WANTALLKEYS
            } else {
                DLGC_WANTARROWS
            };
            return LRESULT((keys | DLGC_WANTCHARS) as isize);
        }
        WM_LBUTTONDOWN => {
            let _ = unsafe { SetFocus(Some(hwnd)) };
            press(hwnd, point(lparam));
        }
        WM_LBUTTONDBLCLK => {
            let row = with(|s| s.row_at(point(lparam).y)).flatten();
            if row.is_some() {
                tell(OPENED);
            }
        }
        WM_MOUSEMOVE => mouse(hwnd, point(lparam)),
        WM_LBUTTONUP => {
            with(|s| s.drag = None);
            if unsafe { GetCapture() } == hwnd {
                let _ = unsafe { ReleaseCapture() };
            }
        }
        // Another window took the mouse in the middle of a drag.
        WM_CAPTURECHANGED => {
            with(|s| s.drag = None);
        }
        WM_MOUSELEAVE => {
            with(|s| {
                if s.hover.take().is_some() {
                    s.redraw();
                }
            });
        }
        WM_MOUSEWHEEL => {
            let notch = i32::from((wparam.0 >> 16) as u16 as i16);
            with(|s| {
                let step = s.px(ROW_H) * notch / 120;
                s.scroll_to(s.top - step);
            });
            return LRESULT(0);
        }
        WM_KEYDOWN => {
            if on_key(wparam.0 as u16) {
                return LRESULT(0);
            }
        }
        WM_SETFOCUS | WM_KILLFOCUS => {
            with(|s| s.redraw());
        }
        WM_CTLCOLOREDIT => {
            return LRESULT(editor_colours(HDC(wparam.0 as *mut _)).0 as isize);
        }
        WM_FINISH => finish_rename(wparam.0 == 1),
        WM_NCDESTROY => {
            STATE.with(|s| *s.borrow_mut() = None);
        }
        _ => {}
    }
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

fn press(hwnd: HWND, at: POINT) {
    let told = with(|s| {
        let mut client = RECT::default();
        let _ = unsafe { GetClientRect(hwnd, &mut client) };
        let zone = client.right - s.px(BAR_ZONE);
        if at.x >= zone && bar(s.height(), s.content(), s.top).is_some() {
            s.drag = Some((at.y, s.top));
            return false;
        }
        let row = s.row_at(at.y);
        let changed = s.selected != row;
        s.select(row);
        changed
    });
    match told {
        Some(true) => tell(SELECTED),
        Some(false) if with(|s| s.drag.is_some()) == Some(true) => unsafe {
            SetCapture(hwnd);
        },
        _ => {}
    }
}

fn mouse(hwnd: HWND, at: POINT) {
    with(|s| {
        if let Some((from, top)) = s.drag {
            let view = s.height();
            let content = s.content();
            if let Some((_, thumb)) = bar(view, content, s.top) {
                let room = (view - thumb).max(1);
                s.scroll_to(top + (at.y - from) * (content - view) / room);
            }
            return;
        }
        let hover = s.row_at(at.y);
        if s.hover != hover {
            s.hover = hover;
            s.redraw();
        }
    });
    let mut track = TRACKMOUSEEVENT {
        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
        dwFlags: TME_LEAVE,
        hwndTrack: hwnd,
        dwHoverTime: 0,
    };
    let _ = unsafe { TrackMouseEvent(&mut track) };
}

fn on_key(vk: u16) -> bool {
    let code = match vk {
        v if v == VK_RETURN.0 => Some(OPENED),
        v if v == VK_DELETE.0 => Some(DELETE),
        v if v == VK_F2.0 => Some(RENAME),
        _ => None,
    };
    if let Some(code) = code {
        tell(code);
        return true;
    }
    let moved = with(|s| {
        let last = s.rows.len().checked_sub(1)?;
        let page = (s.height() / s.px(ROW_H)).max(1) as usize;
        let now = s.selected;
        let next = match vk {
            v if v == VK_UP.0 => now.map_or(0, |n| n.saturating_sub(1)),
            v if v == VK_DOWN.0 => now.map_or(0, |n| (n + 1).min(last)),
            v if v == VK_HOME.0 => 0,
            v if v == VK_END.0 => last,
            v if v == VK_PRIOR.0 => now.map_or(0, |n| n.saturating_sub(page)),
            v if v == VK_NEXT.0 => now.map_or(0, |n| (n + page).min(last)),
            _ => return None,
        };
        let changed = s.selected != Some(next);
        s.select(Some(next));
        Some(changed)
    })
    .flatten();
    if moved == Some(true) {
        tell(SELECTED);
    }
    moved.is_some()
}

/// The box being typed in takes the theme's colours.
fn editor_colours(dc: HDC) -> HBRUSH {
    let t = theme::current();
    unsafe {
        SetBkColor(dc, COLORREF(t.input_focus.colorref()));
        SetTextColor(dc, COLORREF(t.text.colorref()));
    }
    BRUSH.with(|b| {
        if let Some((colour, brush)) = b.get() {
            if colour == t.input_focus {
                return brush;
            }
            let _ = unsafe { DeleteObject(brush.into()) };
        }
        let brush = unsafe { CreateSolidBrush(COLORREF(t.input_focus.colorref())) };
        b.set(Some((t.input_focus, brush)));
        brush
    })
}

fn paint(hwnd: HWND) {
    let mut ps = PAINTSTRUCT::default();
    let dc = unsafe { BeginPaint(hwnd, &mut ps) };
    let drawn = scene::with_fonts(|fonts, _| {
        with(|s| {
            let t = theme::current();
            let focused = unsafe { GetFocus() } == hwnd;
            look::off_screen(
                dc,
                ps.rcPaint,
                |c| shapes(s, c, &t, focused),
                |dc| texts(s, dc, &t, fonts),
            );
        });
    });
    let _ = unsafe { EndPaint(hwnd, &ps) };
    scene::paint_again_if_busy(hwnd, drawn.is_some());
}

fn row_area(s: &State, row: usize, width: i32) -> Area {
    let y = s.px(ROW_H) * row as i32 - s.top;
    Area::new(
        s.px(4) as f32,
        (y + s.px(2)) as f32,
        (width - s.px(8)) as f32,
        (s.px(ROW_H) - s.px(4)) as f32,
    )
}

fn visible(s: &State) -> std::ops::Range<usize> {
    let row_h = s.px(ROW_H).max(1);
    let first = (s.top / row_h) as usize;
    let count = (s.height() / row_h) as usize + 2;
    first..(first + count).min(s.rows.len())
}

fn shapes(s: &State, c: &mut Canvas, t: &Theme, focused: bool) {
    c.fill(t.card);
    let mut client = RECT::default();
    let _ = unsafe { GetClientRect(s.list, &mut client) };
    let px = |v: f32| v * s.dpi as f32 / 96.0;
    for row in visible(s) {
        let area = row_area(s, row, client.right);
        let chosen = s.selected == Some(row);
        if chosen || s.hover == Some(row) {
            c.rounded(area, px(4.0), t.row_hover);
        }
        if chosen {
            let pill = Area::new(area.x, area.y + area.h / 2.0 - px(10.0), px(3.0), px(20.0));
            c.rounded(pill, px(1.5), t.accent);
            if focused {
                c.outline(area, px(4.0), px(1.0).max(1.0), t.focus);
            }
        }
    }
    if let Some((top, height)) = bar(client.bottom, s.content(), s.top) {
        let x = (client.right - s.px(7)) as f32;
        let area = Area::new(x, top as f32 + 2.0, px(3.0), height as f32 - 4.0);
        c.rounded(area, px(1.5), t.strong);
    }
    if !s.editor.is_invalid()
        && let Some(row) = s.selected
    {
        let (x, y, w, h) = editor_frame(s, row);
        let frame = Area::new(x as f32, y as f32, w as f32, h as f32);
        look::typing_box(c, frame, t, s.dpi);
    }
}

fn texts(s: &State, dc: HDC, t: &Theme, fonts: &Fonts) {
    let mut client = RECT::default();
    let _ = unsafe { GetClientRect(s.list, &mut client) };
    let right = client.right - s.px(BAR_ZONE + 8);
    let column = right - s.px(110);
    for row in visible(s) {
        let clip = &s.rows[row];
        let y = s.px(ROW_H) * row as i32 - s.top;
        let line = |top: i32, height: i32, left: i32, right: i32| RECT {
            left,
            top: y + s.px(top),
            right,
            bottom: y + s.px(top + height),
        };
        let renaming = !s.editor.is_invalid() && s.selected == Some(row);
        if !renaming {
            let (left, end) = (s.px(20), column - s.px(12));
            let name = line(9, 20, left, end);
            look::text(dc, fonts.body, t.text, name, &clip.name, look::LEFT);
            let folder = if clip.folder.is_empty() {
                String::new()
            } else {
                format!("{}  ·  ", clip.folder)
            };
            let about = line(30, 17, left, end);
            let words = format!("{folder}{}", clip.saved);
            look::text(dc, fonts.small, t.text_soft, about, &words, look::LEFT);
        }
        let length = line(9, 20, column, right);
        look::text(dc, fonts.body, t.text, length, &clip.length, look::RIGHT);
        let size = line(30, 17, column, right);
        look::text(dc, fonts.small, t.text_soft, size, &clip.size, look::RIGHT);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_scroll_bar_when_everything_fits() {
        assert_eq!(bar(300, 300, 0), None);
        assert_eq!(bar(300, 100, 0), None);
    }

    #[test]
    fn the_scroll_bar_reaches_both_ends() {
        let (top, height) = bar(300, 1200, 0).unwrap();
        assert_eq!((top, height), (0, 75));
        let (top, height) = bar(300, 1200, 900).unwrap();
        assert_eq!(top + height, 300, "at the end it touches the bottom");
        let (_, small) = bar(300, 100_000, 0).unwrap();
        assert_eq!(small, 24, "long lists keep a thumb big enough to see");
    }
}
