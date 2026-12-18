//! The setup window: installs, updates or removes the app, in the app's own look. The work
//! is done by `install` on a thread of its own, so the window never freezes.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};

use deskreplay::paint::{Area, Canvas};
use deskreplay::settings::Settings;
use deskreplay::setup::{Job, startup_begins_on};
use deskreplay::win::with_main_screen_scale;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, HBRUSH, HDC, PAINTSTRUCT, RDW_ALLCHILDREN, RDW_INVALIDATE, RedrawWindow,
};
use windows::Win32::System::LibraryLoader::{
    LOAD_LIBRARY_SEARCH_SYSTEM32, SetDefaultDllDirectories,
};
use windows::Win32::UI::Controls::DRAWITEMSTRUCT;
use windows::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForSystem};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetFocus, SetFocus};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

use super::install::{self, Places};
use super::look::{self, Fonts, Kind, scale};
use super::scene::Rect;
use super::tray::{self, Light};
use super::ui::{self, Builder};
use super::{Names, snapshot, start_window_parts, startup, system, theme};

/// The work is done; its result waits in the sheet.
const WM_DONE: u32 = WM_APP + 1;
const ID_SWITCH: i32 = 10;
const PICTURE_TIMER: usize = 1;
const PICTURE_AFTER_MS: u32 = 1000;

/// Places in the window, in 96-dpi units.
const WIDTH: i32 = 520;
const MARGIN: i32 = 28;
const INNER: i32 = WIDTH - 2 * MARGIN;
const ICON: i32 = 48;
const TITLE: Rect = (MARGIN + ICON + 16, 24, INNER - ICON - 16, 36);
const SUBTITLE: Rect = (MARGIN + ICON + 16, 60, INNER - ICON - 16, 20);
const WORDS: Rect = (MARGIN, 100, INNER, 64);
const CARD: Rect = (MARGIN, 176, INNER, 64);
const PLACE: Rect = (MARGIN, 250, INNER, 20);
const BUTTON_H: i32 = 32;
const BUTTON_W: i32 = 112;
const SWITCH_W: i32 = 96;

/// Does a setup or uninstall run of the program; returns the process exit code.
pub fn run(job: Job, args: &[String]) -> i32 {
    // Setup runs from wherever it was downloaded to: files lying beside it are not loaded.
    let _ = unsafe { SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32) };
    let names = Names::of_this_copy();
    let has = |flag: &str| args.iter().any(|a| a == flag);
    let silent = has("--silent");
    if !super::only_copy(names.setup_running) {
        // Two at once would work on the same files.
        show_open_setup(names.setup);
        return i32::from(silent);
    }
    start_window_parts();
    if silent {
        return without_window(job);
    }
    let pictures = super::folder_after("--snapshot", args);
    let off_screen = pictures.is_some() || has("--off-screen");
    let Some(hwnd) = open(job, names.setup, off_screen) else {
        let text = "Windows refused to open DeskReplay's setup. Try again after a restart.";
        ui::tell(HWND(std::ptr::null_mut()), "DeskReplay", text);
        return 1;
    };
    if let Some(folder) = pictures {
        with(|sheet| sheet.pictures = Some(folder));
        unsafe { SetTimer(Some(hwnd), PICTURE_TIMER, PICTURE_AFTER_MS, None) };
    }
    message_loop(hwnd);
    // The fonts go after the controls that used them.
    SHEET.with(|cell| drop(cell.borrow_mut().take()));
    0
}

fn show_open_setup(class: PCWSTR) {
    if let Ok(open) = unsafe { FindWindowW(class, PCWSTR::null()) } {
        unsafe {
            let _ = ShowWindow(open, SW_RESTORE);
            let _ = SetForegroundWindow(open);
        }
    }
}

/// `--silent`, for tools that install programs: setup's own defaults, and no questions.
fn without_window(job: Job) -> i32 {
    let places = Places::of_this_person();
    let done = if job == Job::Remove {
        install::remove(&places)
    } else {
        install::install(&places, switch_begins_on(&places)).and_then(|()| {
            install::launch(&places.program, true).map_err(|e| format!("It did not start: {e}"))
        })
    };
    match done {
        Ok(()) => 0,
        Err(why) => {
            system::log(&format!("setup failed: {why}"));
            1
        }
    }
}

fn switch_begins_on(places: &Places) -> bool {
    startup_begins_on(places.installed(), startup::on_for_any_copy())
}

// ---- What the window says ----

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    Asking,
    Working,
    Removed,
}

struct Says {
    title: &'static str,
    words: String,
    /// The main button.
    action: &'static str,
    working: &'static str,
}

impl Says {
    fn new(job: Job, updating: bool, clips: &Path) -> Self {
        match (job, updating) {
            (Job::Remove, _) => Self {
                title: "Remove DeskReplay?",
                words: format!(
                    "Your saved clips stay in {}. Your settings and the last minutes it is \
                     holding are deleted.",
                    clips.display()
                ),
                action: "Remove",
                working: "Removing…",
            },
            (_, true) => Self {
                title: "Update DeskReplay",
                words: "Your settings and clips stay as they are. If DeskReplay is saving a \
                        clip, it finishes that first."
                    .into(),
                action: "Update",
                working: "Updating…",
            },
            (_, false) => Self {
                title: "Install DeskReplay",
                words: "While it runs, it records your screen and sound on this PC, so one \
                        hotkey can save the last 2 minutes. Older parts are deleted as it \
                        goes. Nothing is sent anywhere."
                    .into(),
                action: "Install",
                working: "Installing…",
            },
        }
    }

    fn removed(clips: &Path) -> Self {
        Self {
            title: "DeskReplay is removed",
            words: format!("Your saved clips are still in {}.", clips.display()),
            action: "Close",
            working: "",
        }
    }
}

/// The window's state. Kept apart from its messages, and never borrowed across a message box.
struct Sheet {
    hwnd: HWND,
    job: Job,
    stage: Stage,
    says: Says,
    dpi: u32,
    fonts: Fonts,
    icon: Option<HICON>,
    /// The "Start with Windows" switch; none when removing.
    switch: Option<HWND>,
    main: HWND,
    cancel: HWND,
    clips: PathBuf,
    /// Where the app goes, in words.
    place: String,
    result: Option<Receiver<Result<(), String>>>,
    /// Being tested: nothing may show on the screen, not even the app that was installed.
    off_screen: bool,
    pictures: Option<PathBuf>,
}

thread_local! {
    static SHEET: RefCell<Option<Sheet>> = const { RefCell::new(None) };
}

fn with<R>(f: impl FnOnce(&mut Sheet) -> R) -> Option<R> {
    SHEET.with(|cell| cell.try_borrow_mut().ok()?.as_mut().map(f))
}

// ---- Making it ----

fn height(job: Job) -> i32 {
    button_y(job) + BUTTON_H + 24
}

fn button_y(job: Job) -> i32 {
    if job == Job::Remove { 176 } else { 290 }
}

fn open(job: Job, class: PCWSTR, off_screen: bool) -> Option<HWND> {
    theme::reload();
    register(class);
    let hwnd = with_main_screen_scale(|| {
        let dpi = unsafe { GetDpiForSystem() };
        let hwnd = make_window(job, class, dpi)?;
        let sheet = Sheet {
            off_screen,
            ..fill(hwnd, job, dpi)
        };
        SHEET.with(|cell| *cell.borrow_mut() = Some(sheet));
        Some(hwnd)
    })?;
    unsafe {
        if off_screen {
            // For tests and pictures: far off screen, behind everything, without the focus.
            let flags = SWP_NOSIZE | SWP_NOACTIVATE;
            let _ = SetWindowPos(hwnd, Some(HWND_BOTTOM), -32000, -32000, 0, 0, flags);
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        } else {
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = SetForegroundWindow(hwnd);
            if let Some(main) = with(|sheet| sheet.main) {
                let _ = SetFocus(Some(main));
            }
        }
    }
    Some(hwnd)
}

fn register(class: PCWSTR) {
    let icon = |metric| tray::icon(Light::Recording, unsafe { GetSystemMetrics(metric) });
    let class = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(window_proc),
        hIcon: icon(SM_CXICON).unwrap_or_default(),
        hIconSm: icon(SM_CXSMICON).unwrap_or_default(),
        hCursor: unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default(),
        hbrBackground: HBRUSH::default(),
        lpszClassName: class,
        ..Default::default()
    };
    unsafe { RegisterClassExW(&class) };
}

fn make_window(job: Job, class: PCWSTR, dpi: u32) -> Option<HWND> {
    let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN;
    let mut rect = RECT {
        right: scale(WIDTH, dpi),
        bottom: scale(height(job), dpi),
        ..Default::default()
    };
    let _ = unsafe { AdjustWindowRectExForDpi(&mut rect, style, false, WINDOW_EX_STYLE(0), dpi) };
    let (w, h) = (rect.right - rect.left, rect.bottom - rect.top);
    let (sw, sh) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
    let hwnd = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class,
            w!("DeskReplay"),
            style,
            (sw - w) / 2,
            (sh - h) / 2,
            w,
            h,
            None,
            None,
            None,
            None,
        )
    }
    .ok()?;
    theme::style_window(hwnd, &theme::current());
    Some(hwnd)
}

fn fill(hwnd: HWND, job: Job, dpi: u32) -> Sheet {
    let places = Places::of_this_person();
    let clips = clips_folder();
    let says = Says::new(job, places.installed(), &clips);
    let fonts = Fonts::new(dpi);
    let b = Builder {
        parent: hwnd,
        dpi,
        font: fonts.body,
    };
    let switch = (job == Job::Install).then(|| {
        let middle = CARD.1 + CARD.3 / 2;
        let left = CARD.0 + CARD.2 - 16 - SWITCH_W;
        let switch = b.toggle((left, middle, SWITCH_W), ID_SWITCH);
        // Not drawn, but read out by screen readers.
        ui::set_text(switch, "Start with Windows");
        look::set_on(switch, switch_begins_on(&places));
        switch
    });
    let y = button_y(job);
    let right = WIDTH - MARGIN - BUTTON_W;
    let button = |kind, text, x, id| {
        let hwnd = b.owner(kind, text, (x, y, BUTTON_W, BUTTON_H), id, None);
        look::set_on_page(hwnd);
        hwnd
    };
    let main = button(Kind::Primary, says.action, right - BUTTON_W - 8, IDOK.0);
    let cancel = button(Kind::Standard, "Cancel", right, IDCANCEL.0);
    Sheet {
        hwnd,
        job,
        stage: Stage::Asking,
        says,
        dpi,
        fonts,
        icon: tray::icon(Light::Recording, scale(ICON, dpi)),
        switch,
        main,
        cancel,
        clips,
        place: format!("Goes in {}", places.folder().display()),
        result: None,
        off_screen: false,
        pictures: None,
    }
}

fn clips_folder() -> PathBuf {
    Settings::load(&super::settings_path())
        .clips_folder
        .unwrap_or_else(system::default_clips_folder)
}

// ---- Drawing it ----

impl Sheet {
    fn rect(&self, (x, y, w, h): Rect) -> RECT {
        let px = |v| scale(v, self.dpi);
        RECT {
            left: px(x),
            top: px(y),
            right: px(x + w),
            bottom: px(y + h),
        }
    }

    fn shapes(&self, c: &mut Canvas) {
        let t = theme::current();
        c.fill(t.page);
        if self.switch.is_some() {
            let r = self.rect(CARD);
            let (w, h) = ((r.right - r.left) as f32, (r.bottom - r.top) as f32);
            let area = Area::new(r.left as f32, r.top as f32, w, h);
            let radius = 6.0 * self.dpi as f32 / 96.0;
            c.framed(area, radius, t.card, t.card_border);
        }
    }

    fn texts(&self, dc: HDC) {
        let (f, t) = (&self.fonts, theme::current());
        let draw = |font, colour, rect, text: &str, format| {
            look::text(dc, font, colour, self.rect(rect), text, format);
        };
        if let Some(icon) = self.icon {
            let at = self.rect((MARGIN, 28, ICON, ICON));
            let size = at.right - at.left;
            let _ =
                unsafe { DrawIconEx(dc, at.left, at.top, icon, size, size, 0, None, DI_NORMAL) };
        }
        draw(f.title, t.text, TITLE, self.says.title, look::LEFT);
        let subtitle = "Instant replay for your desktop and games";
        draw(f.body, t.text_soft, SUBTITLE, subtitle, look::LEFT);
        draw(f.body, t.text, WORDS, &self.says.words, look::WRAP);
        if self.switch.is_some() {
            let (x, y, w, _) = CARD;
            let width = w - 48 - SWITCH_W;
            let title = (x + 16, y + 11, width, 20);
            draw(f.body, t.text, title, "Start with Windows", look::LEFT);
            let note = "Ready in the tray each time you sign in.";
            let place = (x + 16, y + 32, width, 20);
            draw(f.small, t.text_soft, place, note, look::LEFT);
            draw(f.small, t.text_soft, PLACE, &self.place, look::PATH);
        }
        if self.stage == Stage::Working {
            let line = (MARGIN, button_y(self.job), INNER / 2, BUTTON_H);
            draw(f.body, t.text_soft, line, self.says.working, look::LEFT);
        }
    }
}

fn paint(hwnd: HWND) {
    let mut ps = PAINTSTRUCT::default();
    let dc = unsafe { BeginPaint(hwnd, &mut ps) };
    with(|s| look::off_screen(dc, ps.rcPaint, |c| s.shapes(c), |dc| s.texts(dc)));
    let _ = unsafe { EndPaint(hwnd, &ps) };
}

// ---- Doing it ----

/// Moves the window on to `stage`. The controls are told outside the sheet's borrow, because
/// they may ask to be drawn at once.
fn set_stage(stage: Stage) {
    let Some((hwnd, main, controls)) = with(|s| {
        s.stage = stage;
        (s.hwnd, s.main, [Some(s.main), Some(s.cancel), s.switch])
    }) else {
        return;
    };
    for control in controls.into_iter().flatten() {
        ui::enable(control, stage != Stage::Working);
    }
    unsafe {
        if stage != Stage::Working {
            let _ = SetFocus(Some(main));
        }
        let _ = RedrawWindow(Some(hwnd), None, None, RDW_INVALIDATE | RDW_ALLCHILDREN);
    }
}

/// The main button: starts the work, or closes the window when all is done.
fn act() {
    let Some((stage, hwnd)) = with(|s| (s.stage, s.hwnd)) else {
        return;
    };
    match stage {
        Stage::Asking => start_work(),
        Stage::Working => {}
        Stage::Removed => close(hwnd),
    }
}

fn start_work() {
    with(|sheet| {
        let (sender, receiver) = channel();
        sheet.result = Some(receiver);
        let start_with_windows = sheet.switch.is_some_and(look::is_on);
        let (job, window) = (sheet.job, sheet.hwnd.0 as isize);
        std::thread::spawn(move || {
            super::use_window_com();
            let places = Places::of_this_person();
            let done = if job == Job::Remove {
                install::remove(&places)
            } else {
                install::install(&places, start_with_windows)
            };
            let _ = sender.send(done);
            let window = Some(HWND(window as *mut _));
            let _ = unsafe { PostMessageW(window, WM_DONE, WPARAM(0), LPARAM(0)) };
        });
    });
    set_stage(Stage::Working);
}

fn work_done(hwnd: HWND) {
    let taken = with(|s| (s.job, s.off_screen, s.result.take()));
    let Some((job, quiet, Some(result))) = taken else {
        return;
    };
    let done = result
        .recv()
        .unwrap_or_else(|_| Err("Setup stopped unexpectedly.".into()));
    let done = match (done, job) {
        (Ok(()), Job::Remove) => {
            show_removed();
            return;
        }
        (Ok(()), _) => install::launch(&Places::of_this_person().program, quiet)
            .map_err(|e| format!("DeskReplay is installed, but it did not start: {e}")),
        (failed, _) => failed,
    };
    match done {
        Ok(()) => close(hwnd),
        Err(why) => {
            set_stage(Stage::Asking);
            ui::tell(hwnd, "DeskReplay", &why);
        }
    }
}

fn show_removed() {
    let buttons = with(|s| {
        s.says = Says::removed(&s.clips);
        (s.main, s.cancel, s.says.action)
    });
    if let Some((main, cancel, action)) = buttons {
        ui::set_text(main, action);
        ui::show(cancel, false);
        // The only button now, so at the right, where Cancel was.
        ui::move_over(main, cancel);
    }
    set_stage(Stage::Removed);
}

fn close(hwnd: HWND) {
    let _ = unsafe { DestroyWindow(hwnd) };
}

fn take_picture(hwnd: HWND) {
    if let Some(folder) = with(|s| s.pictures.clone()).flatten()
        && let Err(e) = snapshot::save_one(hwnd, &folder, "setup")
    {
        system::log(&format!("snapshot failed: {e}"));
    }
    close(hwnd);
}

// ---- Messages ----

fn message_loop(hwnd: HWND) {
    let mut message = MSG::default();
    while unsafe { GetMessageW(&mut message, None, 0, 0) }.0 > 0 {
        // Tab, Enter and Esc work as in a dialog.
        if unsafe { IsDialogMessageW(hwnd, &message) }.as_bool() {
            continue;
        }
        unsafe {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

fn on_command(hwnd: HWND, id: i32, control: HWND) {
    let cancel = with(|s| s.cancel).unwrap_or_default();
    // Enter arrives as the main button wherever the focus is.
    let on_cancel = !cancel.is_invalid() && unsafe { GetFocus() } == cancel;
    if id == ID_SWITCH {
        look::flip(control);
    } else if id == IDCANCEL.0 || on_cancel {
        try_to_close(hwnd);
    } else if id == IDOK.0 {
        act();
    }
}

/// Not in the middle of the work: half an install helps nobody.
fn try_to_close(hwnd: HWND) {
    if with(|s| s.stage) != Some(Stage::Working) {
        close(hwnd);
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_PAINT => paint(hwnd),
        // Everything is painted off screen in WM_PAINT; erasing first would flicker.
        WM_ERASEBKGND => return LRESULT(1),
        WM_DRAWITEM => {
            // SAFETY: for WM_DRAWITEM, lparam points at a DRAWITEMSTRUCT that stays valid for
            // the duration of this call.
            let item = unsafe { &*(lparam.0 as *const DRAWITEMSTRUCT) };
            with(|s| look::draw_button(item, &s.fonts, s.dpi));
            return LRESULT(1);
        }
        WM_COMMAND => {
            let (id, code) = ((wparam.0 & 0xFFFF) as i32, (wparam.0 >> 16) as u32);
            if code == BN_CLICKED {
                on_command(hwnd, id, HWND(lparam.0 as *mut _));
            }
        }
        WM_DONE => work_done(hwnd),
        WM_TIMER if wparam.0 == PICTURE_TIMER => take_picture(hwnd),
        WM_SETTINGCHANGE | WM_SYSCOLORCHANGE | WM_THEMECHANGED if theme::reload() => {
            theme::style_window(hwnd, &theme::current());
            let all = RDW_INVALIDATE | RDW_ALLCHILDREN;
            let _ = unsafe { RedrawWindow(Some(hwnd), None, None, all) };
        }
        WM_CLOSE => try_to_close(hwnd),
        WM_DESTROY => unsafe { PostQuitMessage(0) },
        _ => return unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
    LRESULT(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removing_says_where_the_clips_stay() {
        let clips = Path::new(r"F:\Clips");
        for says in [Says::new(Job::Remove, true, clips), Says::removed(clips)] {
            assert!(says.words.contains(r"F:\Clips"), "{}", says.words);
        }
    }

    #[test]
    fn a_second_setup_is_an_update() {
        let clips = Path::new("");
        assert_eq!(Says::new(Job::Install, false, clips).action, "Install");
        assert_eq!(Says::new(Job::Install, true, clips).action, "Update");
    }
}
