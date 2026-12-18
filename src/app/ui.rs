//! Helpers for the standard Windows controls the window is built from.

use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::HFONT;
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR, w};

use deskreplay::settings::Hotkey;

use super::look::{self, Kind};

/// The slider's "get position" message, as Windows defines it.
const TBM_GETPOS: u32 = WM_USER;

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

    /// An on/off switch.
    pub fn toggle(&self, rect: (i32, i32, i32, i32), id: i32) -> HWND {
        self.owner(Kind::Toggle, "", rect, id, None)
    }

    /// A drop-down list, centred top to bottom on `middle`; its list may be wider than it.
    pub fn combo(&self, (x, middle, w): (i32, i32, i32), list_w: i32, id: i32) -> HWND {
        let style = CBS_DROPDOWNLIST as u32 | WS_VSCROLL.0 | WS_TABSTOP.0;
        let hwnd = self.add(w!("COMBOBOX"), "", style, 0, (x, middle, w, 300), id);
        send(hwnd, CB_SETDROPPEDWIDTH, self.px(list_w.max(w)) as usize, 0);
        let mut rect = RECT::default();
        let _ = unsafe { GetWindowRect(hwnd, &mut rect) };
        let height = rect.bottom - rect.top;
        let flags = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE;
        let top = self.px(middle) - height / 2;
        let _ = unsafe { SetWindowPos(hwnd, None, self.px(x), top, 0, 0, flags) };
        hwnd
    }

    pub fn slider(&self, rect: (i32, i32, i32, i32), id: i32, max: u32) -> HWND {
        let style = TBS_HORZ | TBS_NOTICKS | TBS_BOTH;
        let hwnd = self.add(TRACKBAR_CLASSW, "", style | WS_TABSTOP.0, 0, rect, id);
        send(hwnd, TBM_SETRANGEMIN, 0, 0);
        send(hwnd, TBM_SETRANGEMAX, 1, max as isize);
        send(hwnd, TBM_SETPAGESIZE, 0, 10);
        hwnd
    }

    pub fn hotkey(&self, rect: (i32, i32, i32, i32), id: i32) -> HWND {
        let hwnd = self.add(HOTKEY_CLASSW, "", WS_TABSTOP.0, 0, rect, id);
        // Windows gives it a sunken border of its own; the window draws a box around it
        // instead.
        unsafe {
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) & !(WS_EX_CLIENTEDGE.0 as isize);
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex);
            let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED;
            let _ = SetWindowPos(hwnd, None, 0, 0, 0, 0, flags);
        }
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

pub fn fill_combo(hwnd: HWND, items: &[String], selected: usize) {
    send(hwnd, CB_RESETCONTENT, 0, 0);
    for item in items {
        let wide = HSTRING::from(item.as_str());
        send(hwnd, CB_ADDSTRING, 0, wide.as_ptr() as isize);
    }
    send(
        hwnd,
        CB_SETCURSEL,
        selected.min(items.len().saturating_sub(1)),
        0,
    );
}

pub fn combo_index(hwnd: HWND) -> usize {
    send(hwnd, CB_GETCURSEL, 0, 0).max(0) as usize
}

pub fn set_slider(hwnd: HWND, value: u32) {
    send(hwnd, TBM_SETPOS, 1, value as isize);
}

pub fn slider(hwnd: HWND) -> u32 {
    send(hwnd, TBM_GETPOS, 0, 0).max(0) as u32
}

const HOTKEY_SHIFT: u16 = 1;
const HOTKEY_CONTROL: u16 = 2;
const HOTKEY_ALT: u16 = 4;

pub fn set_hotkey(hwnd: HWND, key: Hotkey) {
    let mut mods = 0;
    if key.shift {
        mods |= HOTKEY_SHIFT;
    }
    if key.ctrl {
        mods |= HOTKEY_CONTROL;
    }
    if key.alt {
        mods |= HOTKEY_ALT;
    }
    send(
        hwnd,
        HKM_SETHOTKEY,
        usize::from((mods << 8) | (key.key & 0xFF)),
        0,
    );
}

pub fn hotkey(hwnd: HWND) -> Hotkey {
    let value = send(hwnd, HKM_GETHOTKEY, 0, 0) as u16;
    let mods = value >> 8;
    Hotkey {
        ctrl: mods & HOTKEY_CONTROL != 0,
        shift: mods & HOTKEY_SHIFT != 0,
        alt: mods & HOTKEY_ALT != 0,
        key: value & 0xFF,
    }
}

/// A list with columns, such as the clips.
pub struct List(pub HWND);

/// How a list column lines up its text: words to the left, numbers to the right.
#[derive(Clone, Copy)]
pub enum Align {
    Left,
    Right,
}

impl List {
    pub fn create(
        b: &Builder,
        rect: (i32, i32, i32, i32),
        id: i32,
        columns: &[(&str, i32, Align)],
    ) -> Self {
        let style = LVS_REPORT | LVS_SHOWSELALWAYS | LVS_SINGLESEL | LVS_EDITLABELS;
        // No border of its own: it sits inside a card.
        let hwnd = b.add(WC_LISTVIEWW, "", style | WS_TABSTOP.0, 0, rect, id);
        let extended = LVS_EX_FULLROWSELECT | LVS_EX_DOUBLEBUFFER;
        send(
            hwnd,
            LVM_SETEXTENDEDLISTVIEWSTYLE,
            extended as usize,
            extended as isize,
        );
        let _ = unsafe { SetWindowTheme(hwnd, w!("Explorer"), PCWSTR::null()) };
        for (i, (title, width, align)) in columns.iter().enumerate() {
            let title = HSTRING::from(*title);
            let column = LVCOLUMNW {
                mask: LVCF_TEXT | LVCF_WIDTH | LVCF_FMT,
                fmt: match align {
                    Align::Left => LVCFMT_LEFT,
                    Align::Right => LVCFMT_RIGHT,
                },
                cx: b.px(*width),
                pszText: windows::core::PWSTR(title.as_ptr() as *mut _),
                ..Default::default()
            };
            send(hwnd, LVM_INSERTCOLUMNW, i, &raw const column as isize);
        }
        Self(hwnd)
    }

    pub fn clear(&self) {
        send(self.0, LVM_DELETEALLITEMS, 0, 0);
    }

    pub fn push(&self, cells: &[String]) {
        let row = send(self.0, LVM_GETITEMCOUNT, 0, 0) as i32;
        for (column, cell) in cells.iter().enumerate() {
            let text = HSTRING::from(cell.as_str());
            let item = LVITEMW {
                mask: LVIF_TEXT,
                iItem: row,
                iSubItem: column as i32,
                pszText: windows::core::PWSTR(text.as_ptr() as *mut _),
                ..Default::default()
            };
            let message = if column == 0 {
                LVM_INSERTITEMW
            } else {
                LVM_SETITEMW
            };
            send(self.0, message, 0, &raw const item as isize);
        }
    }

    pub fn selected(&self) -> Option<usize> {
        let index = send(self.0, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED as isize);
        (index >= 0).then_some(index as usize)
    }

    pub fn select(&self, row: usize) {
        let state = LIST_VIEW_ITEM_STATE_FLAGS(LVIS_SELECTED.0 | LVIS_FOCUSED.0);
        let item = LVITEMW {
            stateMask: state,
            state,
            ..Default::default()
        };
        send(self.0, LVM_SETITEMSTATE, row, &raw const item as isize);
        send(self.0, LVM_ENSUREVISIBLE, row, 0);
    }

    pub fn edit(&self, row: usize) {
        unsafe {
            let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetFocus(Some(self.0));
        }
        send(self.0, LVM_EDITLABELW, row, 0);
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
