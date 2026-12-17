//! The tray app. One hidden window owns the tray icon, the hotkeys and the timer; the main
//! window exists only while it is open, so it costs nothing the rest of the time.
//!
//! All state lives in `APP` on the UI thread. It is only ever borrowed with `try_borrow_mut`
//! and never across a menu, dialog or message box, because those run messages of their own.

mod engine;
mod report;
mod snapshot;
mod system;
mod tray;
mod ui;
mod window;

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use deskreplay::library::{length_text, size_text};
use deskreplay::settings::{CLIP_CHOICES, Hotkey, Settings};
use deskreplay::win::{MediaFoundation, audio, detect, use_com, use_real_pixels};
use windows::Win32::Foundation::{
    COLORREF, ERROR_ALREADY_EXISTS, GetLastError, HWND, LPARAM, LRESULT, WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    COLOR_WINDOW, GetSysColor, GetSysColorBrush, HDC, SetBkColor, SetTextColor,
};
use windows::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx,
};
use windows::Win32::System::Diagnostics::Debug::MessageBeep;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Controls::{
    ICC_BAR_CLASSES, ICC_HOTKEY_CLASS, ICC_LISTVIEW_CLASSES, ICC_STANDARD_CLASSES, ICC_TAB_CLASSES,
    INITCOMMONCONTROLSEX, InitCommonControlsEx, LVN_ENDLABELEDITW, LVN_ITEMCHANGED, LVN_KEYDOWN,
    NM_DBLCLK, NMHDR, NMLVDISPINFOW, NMLVKEYDOWN, TCN_SELCHANGE,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetFocus, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, RegisterHotKey, UnregisterHotKey,
    VK_DELETE, VK_F2,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

use engine::{Engine, Notice, Status};
use tray::{Item, Light, Tray};
use window::{Choices, MainWindow};

const HOST_CLASS: PCWSTR = w!("DeskReplay.Host");
/// A second copy of the app asks the first one to show its window.
const WM_SHOW: u32 = WM_APP + 4;
const TICK: usize = 1;
const TICK_MS: u32 = 1000;
const SNAPSHOT_TIMER: usize = 2;

const HOTKEY_SAVE: i32 = 1;
const HOTKEY_PAUSE: i32 = 2;
const HOTKEY_MIC: i32 = 3;

const MENU_SAVE: u32 = 101;
const MENU_PAUSE: u32 = 110;
const MENU_MUTE: u32 = 111;
const MENU_OPEN: u32 = 120;
const MENU_FOLDER: u32 = 121;
const MENU_QUIT: u32 = 130;

/// Tray icon events in the low word of the message (Shell_NotifyIcon version 4).
const NIN_SELECT: u32 = WM_USER;
const NIN_KEYSELECT: u32 = WM_USER + 1;
const NIN_BALLOONUSERCLICK: u32 = WM_USER + 5;

/// Power events.
const PBT_APMSUSPEND: u32 = 4;
const PBT_APMRESUMESUSPEND: u32 = 7;
const PBT_APMRESUMEAUTOMATIC: u32 = 18;
const SETTLE_AFTER_WAKE: Duration = Duration::from_secs(3);
const SETTLE_AFTER_DISPLAY_CHANGE: Duration = Duration::from_secs(2);
const LONGEST_QUIT_WAIT: Duration = Duration::from_secs(10);

const HINT_GREY: COLORREF = COLORREF(0x00606060);

struct App {
    host: HWND,
    engine: Engine,
    tray: Tray,
    tip: String,
    window: Option<MainWindow>,
    settings_path: PathBuf,
    key_problems: Vec<String>,
    last_problem: Option<String>,
    reports: (Sender<String>, Receiver<String>),
    report_running: bool,
    told_about_tray: bool,
}

/// What the colour handler needs, kept apart from `App` so painting never waits on it.
#[derive(Default)]
struct Colours {
    title: HWND,
    title_colour: COLORREF,
    hints: Vec<HWND>,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
    static COLOURS: RefCell<Colours> = RefCell::new(Colours::default());
    static MAIN: Cell<HWND> = const { Cell::new(HWND(std::ptr::null_mut())) };
    static TASKBAR_CREATED: Cell<u32> = const { Cell::new(0) };
}

/// Runs `f` on the app state, unless it is already in use further up the stack.
fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|cell| {
        let mut guard = cell.try_borrow_mut().ok()?;
        Some(f(guard.as_mut()?))
    })
}

fn settings_path() -> PathBuf {
    system::app_dir().join("settings.json")
}

/// Starts the app; returns the process exit code.
pub fn run() -> i32 {
    use_real_pixels();
    std::panic::set_hook(Box::new(|info| system::log(&format!("crash: {info}"))));
    let args: Vec<String> = std::env::args().collect();
    let background = args.iter().any(|a| a == "--background");
    let snapshot_dir = args
        .iter()
        .position(|a| a == "--snapshot")
        .and_then(|i| args.get(i + 1))
        .map(PathBuf::from);

    // One copy at a time; a second start shows the first one's window.
    let _single = unsafe { CreateMutexW(None, true, w!("Local\\DeskReplay.Running")) };
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        if let Ok(host) = unsafe { FindWindowW(HOST_CLASS, PCWSTR::null()) } {
            let _ = unsafe { PostMessageW(Some(host), WM_SHOW, WPARAM(0), LPARAM(0)) };
        }
        return 0;
    }
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
    let controls = INITCOMMONCONTROLSEX {
        dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
        dwICC: ICC_LISTVIEW_CLASSES
            | ICC_TAB_CLASSES
            | ICC_BAR_CLASSES
            | ICC_HOTKEY_CLASS
            | ICC_STANDARD_CLASSES,
    };
    let _ = unsafe { InitCommonControlsEx(&controls) };
    let _media = match MediaFoundation::start() {
        Ok(mf) => Some(mf),
        Err(e) => {
            system::log(&format!("Media Foundation did not start: {}", e.message()));
            None
        }
    };
    let Some(host) = create_host() else {
        system::log("the app's hidden window could not be made");
        return 1;
    };
    start_app(host);
    if snapshot_dir.is_some() || !background {
        open_window(0);
    }
    if let Some(dir) = snapshot_dir {
        snapshot::begin(dir);
        unsafe { SetTimer(Some(host), SNAPSHOT_TIMER, snapshot::STEP_MS, None) };
    }
    message_loop();
    APP.with(|cell| drop(cell.borrow_mut().take()));
    0
}

fn create_host() -> Option<HWND> {
    let class = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(host_proc),
        lpszClassName: HOST_CLASS,
        ..Default::default()
    };
    unsafe { RegisterClassExW(&class) };
    let icon = tray::dot(Light::Recording, unsafe { GetSystemMetrics(SM_CXICON) });
    window::register(Some(window_proc), icon);
    TASKBAR_CREATED.set(unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) });
    // A hidden ordinary window, not a message-only one: only these hear about sleep,
    // screen changes, sign-out and Explorer restarting.
    unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            HOST_CLASS,
            w!("DeskReplay"),
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            None,
            None,
            None,
            None,
        )
    }
    .ok()
}

fn start_app(host: HWND) {
    let path = settings_path();
    let mut settings = Settings::load(&path);
    settings.start_with_windows = system::starts_with_windows();
    let key_problems = register_hotkeys(host, &settings);
    let mut tray = Tray::new(host, unsafe { GetSystemMetrics(SM_CXSMICON) });
    let tip = "DeskReplay: starting".to_string();
    tray.add(Light::Paused, &tip);
    let mut engine = Engine::new(settings, host);
    engine.start();
    let app = App {
        host,
        engine,
        tray,
        tip,
        window: None,
        settings_path: path,
        key_problems,
        last_problem: None,
        reports: channel(),
        report_running: false,
        told_about_tray: false,
    };
    APP.with(|cell| *cell.borrow_mut() = Some(app));
    unsafe { SetTimer(Some(host), TICK, TICK_MS, None) };
    system::log("started");
}

fn message_loop() {
    let mut message = MSG::default();
    while unsafe { GetMessageW(&mut message, None, 0, 0) }.as_bool() {
        let main = MAIN.get();
        // Lets Tab move between the main window's controls.
        if !main.is_invalid() && unsafe { IsDialogMessageW(main, &message) }.as_bool() {
            continue;
        }
        unsafe {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

/// Registers the three hotkeys; returns what went wrong, in words.
fn register_hotkeys(host: HWND, s: &Settings) -> Vec<String> {
    let keys = [
        (HOTKEY_SAVE, s.save_hotkey, "saving a clip"),
        (HOTKEY_PAUSE, s.pause_hotkey, "pausing"),
        (HOTKEY_MIC, s.mic_hotkey, "muting the microphone"),
    ];
    let mut problems = Vec::new();
    let mut used: Vec<Hotkey> = Vec::new();
    for (id, key, what) in keys {
        let _ = unsafe { UnregisterHotKey(Some(host), id) };
        if !key.is_set() {
            continue;
        }
        if used.contains(&key) {
            problems.push(format!(
                "{} is set twice, so {what} has no hotkey.",
                key.text()
            ));
            continue;
        }
        let mut modifiers = MOD_NOREPEAT;
        for (on, flag) in [
            (key.ctrl, MOD_CONTROL),
            (key.shift, MOD_SHIFT),
            (key.alt, MOD_ALT),
        ] {
            if on {
                modifiers |= flag;
            }
        }
        if unsafe { RegisterHotKey(Some(host), id, modifiers, u32::from(key.key)) }.is_ok() {
            used.push(key);
        } else {
            problems.push(format!(
                "{} is taken by another program, so {what} has no hotkey.",
                key.text()
            ));
        }
    }
    problems
}

fn light(status: &Status) -> Light {
    match status {
        Status::Recording => Light::Recording,
        Status::Starting | Status::Paused | Status::Asleep => Light::Paused,
        Status::Problem(_) => Light::Problem,
    }
}

impl App {
    fn tray_tip(&self) -> String {
        let keep = self.engine.settings.keep_minutes;
        let state = match &self.engine.status {
            Status::Recording => format!("recording, keeps the last {keep} min"),
            Status::Starting => "starting".into(),
            Status::Paused => "paused".into(),
            Status::Asleep => "paused while the PC sleeps".into(),
            Status::Problem(_) => "not recording, see the window".into(),
        };
        let saving = if self.engine.is_saving() {
            " (saving a clip)"
        } else {
            ""
        };
        format!("DeskReplay: {state}{saving}")
    }

    /// Brings the tray icon and the open window up to date.
    fn refresh(&mut self) {
        let tip = self.tray_tip();
        if tip != self.tip {
            self.tray.update(light(&self.engine.status), &tip);
            self.tip = tip;
        }
        if matches!(self.engine.status, Status::Recording) {
            self.last_problem = None;
        }
        let problem_keys = !self.key_problems.is_empty();
        if let Some(window) = &mut self.window {
            window.refresh_status(&self.engine, problem_keys);
            let colour = window.title_colour;
            COLOURS.with(|c| {
                if let Ok(mut c) = c.try_borrow_mut() {
                    c.title_colour = colour;
                }
            });
        }
    }

    fn handle(&mut self, notices: Vec<Notice>) {
        for notice in notices {
            match notice {
                Notice::Saved(clip) => self.saved(&clip),
                Notice::SaveFailed(why) => self.tray.balloon("Clip not saved", &why, true),
                Notice::Problem(why) => {
                    if self.last_problem.as_ref() != Some(&why) && self.engine.settings.notify {
                        self.tray.balloon("DeskReplay is not recording", &why, true);
                    }
                    self.last_problem = Some(why);
                }
            }
        }
    }

    fn saved(&mut self, clip: &engine::SavedClip) {
        let s = &self.engine.settings;
        if s.save_sound {
            let _ = unsafe { MessageBeep(MB_OK) };
        }
        let name = clip
            .path
            .file_stem()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let mut text = format!(
            "{name}\n{}, {}",
            length_text(clip.seconds),
            size_text(clip.bytes)
        );
        if let Some(warning) = &clip.warning {
            text.push_str(&format!("\n{warning}"));
        }
        if s.notify || clip.warning.is_some() {
            self.tray
                .balloon("Clip saved", &text, clip.warning.is_some());
        }
        let folder = self.engine.clips_folder();
        if let Some(window) = &mut self.window {
            window.refresh_clips(&folder, Some(&clip.path));
        }
    }

    /// Takes new settings; returns problems to show.
    fn apply(&mut self, mut new: Settings) -> Vec<String> {
        let mut problems = Vec::new();
        let old = self.engine.settings.clone();
        if new.start_with_windows != old.start_with_windows
            && let Err(e) = system::set_start_with_windows(new.start_with_windows)
        {
            problems.push(format!("Starting with Windows could not be changed: {e}"));
            new.start_with_windows = old.start_with_windows;
        }
        if let Err(e) = new.save(&self.settings_path) {
            problems.push(format!("The settings could not be saved: {e}"));
        }
        let keys = |s: &Settings| (s.save_hotkey, s.pause_hotkey, s.mic_hotkey);
        if keys(&new) != keys(&old) {
            self.key_problems = register_hotkeys(self.host, &new);
        }
        let folder_changed = new.clips_folder != old.clips_folder;
        self.engine.apply(new);
        system::log("settings changed");
        let folder = self.engine.clips_folder();
        if let Some(window) = &mut self.window {
            window.load(&self.engine.settings);
            window.set_key_problems(&self.key_problems);
            if folder_changed {
                window.refresh_clips(&folder, None);
            }
        }
        self.tip.clear();
        self.refresh();
        problems
    }

    fn menu_items(&self) -> Vec<Item> {
        let s = &self.engine.settings;
        let muted = self.engine.mic_muted.load(Ordering::Relaxed);
        let mut items = vec![Item::Command {
            id: 1,
            text: self.tray_tip(),
            checked: false,
            enabled: false,
        }];
        items.push(Item::Separator);
        for (i, seconds) in CLIP_CHOICES.iter().enumerate() {
            let length = if *seconds < 60 {
                format!("{seconds} s")
            } else {
                format!("{} min", seconds / 60)
            };
            let key = if *seconds == s.clip_seconds && s.save_hotkey.is_set() {
                format!("\t{}", s.save_hotkey.text())
            } else {
                String::new()
            };
            let text = format!("Save the last {length}{key}");
            items.push(Item::Command {
                id: MENU_SAVE + i as u32,
                text,
                checked: false,
                enabled: true,
            });
        }
        items.push(Item::Separator);
        let pause = Item::Command {
            id: MENU_PAUSE,
            text: "Pause recording".into(),
            checked: self.engine.is_paused(),
            enabled: true,
        };
        let mute = Item::Command {
            id: MENU_MUTE,
            text: "Mute the microphone".into(),
            checked: muted,
            enabled: s.mic,
        };
        items.extend([pause, mute, Item::Separator]);
        let open = Item::Command {
            id: MENU_OPEN,
            text: "Open DeskReplay".into(),
            checked: false,
            enabled: true,
        };
        let folder = Item::Command {
            id: MENU_FOLDER,
            text: "Open the clips folder".into(),
            checked: false,
            enabled: true,
        };
        let quit = Item::Command {
            id: MENU_QUIT,
            text: "Quit".into(),
            checked: false,
            enabled: true,
        };
        items.extend([open, folder, Item::Separator, quit]);
        items
    }

    fn toggle_mic(&mut self) {
        let muted = !self.engine.mic_muted.load(Ordering::Relaxed);
        self.engine.mic_muted.store(muted, Ordering::Relaxed);
        if self.engine.settings.notify && self.engine.settings.mic {
            let text = if muted {
                "The microphone is muted in the recording."
            } else {
                "The microphone is recorded again."
            };
            self.tray.balloon("Microphone", text, false);
        }
    }

    fn toggle_pause(&mut self, tell: bool) {
        self.engine.toggle_pause();
        if tell && self.engine.settings.notify {
            let text = if self.engine.is_paused() {
                "Recording is paused."
            } else {
                "Recording again."
            };
            self.tray.balloon("DeskReplay", text, false);
        }
    }

    fn save(&mut self, seconds: u32) {
        if let Err(why) = self.engine.save(seconds) {
            self.tray.balloon("Clip not saved", &why, true);
        }
    }

    fn quit(&mut self) {
        let until = Instant::now() + LONGEST_QUIT_WAIT;
        while self.engine.is_saving() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(100));
            let _ = self.engine.events();
        }
        self.engine.shutdown();
        self.tray.remove();
        system::log("quit");
    }
}

// ---- The hidden window ----

unsafe extern "system" fn host_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_TIMER if wparam.0 == TICK => tick(true),
        WM_TIMER if wparam.0 == SNAPSHOT_TIMER => snapshot_step(hwnd),
        engine::WM_ENGINE => tick(false),
        tray::WM_TRAY => on_tray(hwnd, lparam),
        WM_HOTKEY => on_hotkey(wparam.0 as i32, lparam),
        WM_SHOW => open_window(0),
        window::WM_REPORT => report_done(),
        WM_POWERBROADCAST => {
            on_power(wparam.0 as u32);
            return LRESULT(1);
        }
        WM_DISPLAYCHANGE => {
            with_app(|app| app.engine.wake_up(SETTLE_AFTER_DISPLAY_CHANGE));
        }
        WM_QUERYENDSESSION => return LRESULT(1),
        // Asked to close from outside, for example by an uninstaller: quit properly.
        WM_CLOSE => quit(),
        WM_ENDSESSION if wparam.0 != 0 => {
            with_app(App::quit);
        }
        m if m != 0 && m == TASKBAR_CREATED.get() => {
            with_app(|app| {
                app.tray.add(light(&app.engine.status), &app.tip.clone());
            });
        }
        _ => return unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
    LRESULT(0)
}

fn tick(timer: bool) {
    with_app(|app| {
        let mut notices = app.engine.events();
        if timer {
            notices.extend(app.engine.tick());
        }
        app.handle(notices);
        app.refresh();
        if timer {
            sync_dirty(app);
        }
    });
}

fn on_power(event: u32) {
    match event {
        PBT_APMSUSPEND => {
            with_app(|app| {
                system::log("going to sleep");
                app.engine.sleep();
                app.refresh();
            });
        }
        PBT_APMRESUMESUSPEND | PBT_APMRESUMEAUTOMATIC => {
            with_app(|app| {
                system::log("woke up");
                app.engine.wake_up(SETTLE_AFTER_WAKE);
                app.refresh();
            });
        }
        _ => {}
    }
}

fn on_tray(host: HWND, lparam: LPARAM) {
    match (lparam.0 & 0xFFFF) as u32 {
        WM_CONTEXTMENU => show_menu(host),
        NIN_SELECT | NIN_KEYSELECT => open_window(0),
        NIN_BALLOONUSERCLICK => open_window(0),
        _ => {}
    }
}

fn show_menu(host: HWND) {
    let Some(items) = with_app(|app| app.menu_items()) else {
        return;
    };
    let Some(chosen) = tray::menu(host, &items) else {
        return;
    };
    match chosen {
        id if (MENU_SAVE..MENU_SAVE + CLIP_CHOICES.len() as u32).contains(&id) => {
            let seconds = CLIP_CHOICES[(id - MENU_SAVE) as usize];
            with_app(|app| app.save(seconds));
        }
        MENU_PAUSE => {
            with_app(|app| app.toggle_pause(false));
        }
        MENU_MUTE => {
            with_app(App::toggle_mic);
        }
        MENU_OPEN => open_window(0),
        MENU_FOLDER => open_clips_folder(),
        MENU_QUIT => quit(),
        _ => {}
    }
    with_app(App::refresh);
}

fn on_hotkey(id: i32, lparam: LPARAM) {
    // While a hotkey box has the focus, the keys pressed are being chosen, not used.
    let focus = unsafe { GetFocus() };
    let chosen = with_app(|app| {
        app.window
            .as_ref()
            .is_some_and(|w| w.hotkey_boxes().contains(&focus))
    });
    if chosen == Some(true) {
        let modifiers = (lparam.0 & 0xFFFF) as u32;
        let key = Hotkey {
            ctrl: modifiers & MOD_CONTROL.0 != 0,
            shift: modifiers & MOD_SHIFT.0 != 0,
            alt: modifiers & MOD_ALT.0 != 0,
            key: ((lparam.0 >> 16) & 0xFFFF) as u16,
        };
        ui::set_hotkey(focus, key);
        settings_changed();
        return;
    }
    with_app(|app| {
        match id {
            HOTKEY_SAVE => {
                let seconds = app.engine.settings.clip_seconds;
                app.save(seconds);
            }
            HOTKEY_PAUSE => app.toggle_pause(true),
            HOTKEY_MIC => app.toggle_mic(),
            _ => {}
        }
        app.refresh();
    });
}

fn quit() {
    close_window(false);
    with_app(App::quit);
    unsafe { PostQuitMessage(0) };
}

fn open_clips_folder() {
    let Some(folder) = with_app(|app| app.engine.clips_folder()) else {
        return;
    };
    let _ = std::fs::create_dir_all(&folder);
    system::open(&folder);
}

fn start_report() {
    with_app(|app| {
        if app.report_running {
            return;
        }
        app.report_running = true;
        let plan = matches!(app.engine.status, Status::Recording)
            .then(|| app.engine.plan.clone())
            .flatten();
        let state = match &app.engine.status {
            Status::Recording | Status::Starting => "Starting…".to_string(),
            Status::Paused => "Paused.".to_string(),
            Status::Asleep => "Paused while the PC sleeps.".to_string(),
            Status::Problem(why) => format!("Not recording: {why}"),
        };
        let (sender, host) = (app.reports.0.clone(), app.host.0 as isize);
        std::thread::spawn(move || {
            use_com();
            let _ = sender.send(report::build(plan.as_ref(), &state));
            let _ = unsafe {
                PostMessageW(
                    Some(HWND(host as *mut _)),
                    window::WM_REPORT,
                    WPARAM(0),
                    LPARAM(0),
                )
            };
        });
    });
}

fn report_done() {
    with_app(|app| {
        app.report_running = false;
        while let Ok(text) = app.reports.1.try_recv() {
            if let Some(window) = &app.window {
                ui::set_text(window.report, &text);
            }
        }
    });
}

fn snapshot_step(host: HWND) {
    let Some(target) = with_app(|app| app.window.as_ref().map(|w| (w.hwnd, w.page()))).flatten()
    else {
        return;
    };
    match snapshot::step(target.0, target.1) {
        Some(next) => {
            with_app(|app| {
                if let Some(window) = &app.window {
                    window.select_page(next);
                }
            });
            if next == window::PAGE_PC {
                start_report();
            }
        }
        None => {
            let _ = unsafe { KillTimer(Some(host), SNAPSHOT_TIMER) };
            quit();
        }
    }
}

// ---- The main window ----

fn open_window(page: usize) {
    let existing = with_app(|app| app.window.as_ref().map(|w| w.hwnd)).flatten();
    if let Some(hwnd) = existing {
        unsafe {
            let _ = ShowWindow(hwnd, SW_RESTORE);
            let _ = SetForegroundWindow(hwnd);
        }
        return;
    }
    let Some(settings) = with_app(|app| app.engine.settings.clone()) else {
        return;
    };
    let found = Choices {
        screens: detect::screens().unwrap_or_default(),
        chips: detect::chips().unwrap_or_default(),
        mics: audio::microphones().unwrap_or_default(),
        speakers: audio::default_device(true).ok().map(|d| d.name),
    };
    let Some(window) = MainWindow::create(&settings, found) else {
        system::log("the main window could not be made");
        return;
    };
    let hwnd = window.hwnd;
    COLOURS.with(|c| {
        *c.borrow_mut() = Colours {
            title: window.status_title,
            title_colour: window.title_colour,
            hints: window.hints.clone(),
        };
    });
    with_app(|app| {
        let folder = app.engine.clips_folder();
        let mut window = window;
        window.refresh_clips(&folder, None);
        window.set_key_problems(&app.key_problems);
        window.select_page(page);
        app.window = Some(window);
        app.tip.clear();
        app.refresh();
    });
    MAIN.set(hwnd);
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
    }
}

/// Closes the main window; with `ask`, offers to keep changes not yet applied.
fn close_window(ask: bool) {
    let state = with_app(|app| {
        app.window
            .as_ref()
            .map(|w| (w.hwnd, w.read(&app.engine.settings) != app.engine.settings))
    })
    .flatten();
    let Some((hwnd, changed)) = state else { return };
    if ask && changed {
        let answer = unsafe {
            MessageBoxW(
                Some(hwnd),
                w!("You changed some settings. Apply them before closing?"),
                w!("DeskReplay"),
                MB_YESNOCANCEL | MB_ICONQUESTION,
            )
        };
        if answer == IDCANCEL {
            return;
        }
        if answer == IDYES {
            apply_from_window();
        }
    }
    let window = with_app(|app| app.window.take()).flatten();
    MAIN.set(HWND(std::ptr::null_mut()));
    COLOURS.with(|c| *c.borrow_mut() = Colours::default());
    if let Some(window) = window {
        let _ = unsafe { DestroyWindow(window.hwnd) };
        // The fonts go after the controls that use them.
        drop(window);
    }
    if ask {
        with_app(|app| {
            if !app.told_about_tray && app.engine.settings.notify {
                app.told_about_tray = true;
                let text = "DeskReplay keeps recording. Its icon is next to the clock.";
                app.tray.balloon("Still running", text, false);
            }
        });
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_CTLCOLORSTATIC => {
            return colour_static(HDC(wparam.0 as *mut _), HWND(lparam.0 as *mut _));
        }
        WM_CLOSE => {
            close_window(true);
            return LRESULT(0);
        }
        WM_COMMAND => {
            on_command((wparam.0 & 0xFFFF) as i32);
            return LRESULT(0);
        }
        WM_HSCROLL => settings_changed(),
        WM_NOTIFY => {
            // SAFETY: for WM_NOTIFY, lparam points at an NMHDR (or a larger struct starting with one)
            // that stays valid for the duration of this call.
            let header = unsafe { &*(lparam.0 as *const NMHDR) };
            if let Some(result) = unsafe { on_notify(header, lparam) } {
                return result;
            }
        }
        _ => {}
    }
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

fn colour_static(hdc: HDC, control: HWND) -> LRESULT {
    let colour = COLOURS.with(|c| {
        let c = c.try_borrow().ok()?;
        if control == c.title {
            Some(c.title_colour)
        } else if c.hints.contains(&control) {
            Some(HINT_GREY)
        } else {
            None
        }
    });
    unsafe {
        SetBkColor(hdc, COLORREF(GetSysColor(COLOR_WINDOW)));
        if let Some(colour) = colour {
            SetTextColor(hdc, colour);
        }
        LRESULT(GetSysColorBrush(COLOR_WINDOW).0 as isize)
    }
}

fn on_command(id: i32) {
    use window::*;
    if let Some(i) = ID_SAVE.iter().position(|x| *x == id) {
        with_app(|app| {
            app.save(CLIP_CHOICES[i]);
            app.refresh();
        });
        return;
    }
    match id {
        ID_PAUSE => {
            with_app(|app| {
                app.toggle_pause(false);
                app.refresh();
            });
        }
        ID_PLAY => with_selected(system::open),
        ID_SHOW => with_selected(system::show_in_folder),
        ID_RENAME => start_rename(),
        ID_DELETE => delete_selected(),
        ID_OPEN_FOLDER | ID_FOLDER_OPEN => open_clips_folder(),
        ID_FOLDER_CHANGE => change_folder(),
        ID_REFRESH => start_report(),
        ID_APPLY => apply_from_window(),
        ID_UNDO => {
            with_app(|app| {
                if let Some(window) = &mut app.window {
                    window.load(&app.engine.settings);
                }
            });
        }
        ID_QUIT => quit(),
        ID_SETTING => settings_changed(),
        _ => {}
    }
}

/// Safety: `lparam` must be the WM_NOTIFY parameter that `header` was read from.
unsafe fn on_notify(header: &NMHDR, lparam: LPARAM) -> Option<LRESULT> {
    use window::{ID_LIST, ID_TABS};
    match (header.idFrom as i32, header.code) {
        (ID_TABS, TCN_SELCHANGE) => {
            let page = with_app(|app| {
                let window = app.window.as_ref()?;
                let page = window.page();
                window.show_page(page);
                Some(page)
            })
            .flatten();
            if page == Some(window::PAGE_PC) {
                start_report();
            }
        }
        (ID_LIST, LVN_ITEMCHANGED) => {
            with_app(|app| app.window.as_ref().map(MainWindow::refresh_clip_buttons));
        }
        (ID_LIST, NM_DBLCLK) => with_selected(system::open),
        (ID_LIST, LVN_KEYDOWN) => {
            // SAFETY: LVN_KEYDOWN carries an NMLVKEYDOWN.
            let key = unsafe { &*(lparam.0 as *const NMLVKEYDOWN) }.wVKey;
            if key == VK_DELETE.0 {
                delete_selected();
            } else if key == VK_F2.0 {
                start_rename();
            }
        }
        (ID_LIST, LVN_ENDLABELEDITW) => {
            // SAFETY: LVN_ENDLABELEDITW carries an NMLVDISPINFOW; pszText is null when cancelled.
            let info = unsafe { &*(lparam.0 as *const NMLVDISPINFOW) };
            let text = (!info.item.pszText.is_null())
                .then(|| unsafe { info.item.pszText.to_string() }.ok())
                .flatten();
            if let Some(text) = text {
                rename(info.item.iItem, &text);
            }
            return Some(LRESULT(0));
        }
        _ => {}
    }
    None
}

fn settings_changed() {
    with_app(sync_dirty);
}

/// Shows what the current choices mean and whether there is anything to apply.
fn sync_dirty(app: &mut App) {
    let Some(window) = &app.window else { return };
    let chosen = window.read(&app.engine.settings);
    window.refresh_derived(&chosen);
    window.set_dirty(chosen != app.engine.settings);
}

fn apply_from_window() {
    let problems = with_app(|app| {
        let chosen = app.window.as_ref()?.read(&app.engine.settings);
        Some(app.apply(chosen))
    })
    .flatten()
    .unwrap_or_default();
    if !problems.is_empty() {
        ui::tell(MAIN.get(), "DeskReplay", &problems.join("\n"));
    }
}

fn with_selected(f: impl FnOnce(&Path)) {
    let path =
        with_app(|app| app.window.as_ref()?.selected_clip().map(|c| c.path.clone())).flatten();
    if let Some(path) = path {
        f(&path);
    }
}

fn start_rename() {
    let target = with_app(|app| {
        let window = app.window.as_ref()?;
        window.list.selected().map(|row| (window.list.0, row))
    })
    .flatten();
    if let Some((list, row)) = target {
        ui::List(list).edit(row);
    }
}

/// A file name from what was typed: no characters Windows forbids, no trailing dots.
fn clean_name(typed: &str) -> String {
    let kept: String = typed
        .chars()
        .filter(|c| !c.is_control() && !r#"\/:*?"<>|"#.contains(*c))
        .collect();
    let kept = kept.trim().trim_end_matches(['.', ' ']);
    let kept = kept.strip_suffix(".mp4").unwrap_or(kept);
    kept.trim().to_string()
}

fn rename(row: i32, typed: &str) {
    let name = clean_name(typed);
    let Some(old) = with_app(|app| {
        app.window
            .as_ref()?
            .clips
            .get(row as usize)
            .map(|c| c.path.clone())
    })
    .flatten() else {
        return;
    };
    if name.is_empty() {
        return;
    }
    let new = old.with_file_name(format!("{name}.mp4"));
    if new == old {
        return;
    }
    let problem = if new.exists() {
        Some("A clip with that name is already there.".to_string())
    } else {
        std::fs::rename(&old, &new)
            .err()
            .map(|e| format!("The clip could not be renamed: {e}"))
    };
    if let Some(problem) = problem {
        ui::tell(MAIN.get(), "Rename", &problem);
        return;
    }
    with_app(|app| {
        let folder = app.engine.clips_folder();
        if let Some(window) = &mut app.window {
            window.refresh_clips(&folder, Some(&new));
        }
    });
}

fn delete_selected() {
    let Some(path) =
        with_app(|app| app.window.as_ref()?.selected_clip().map(|c| c.path.clone())).flatten()
    else {
        return;
    };
    let name = path
        .file_stem()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let question = format!("Move \"{name}\" to the Recycle Bin?");
    if !ui::ask(MAIN.get(), "Delete clip", &question) {
        return;
    }
    if !system::recycle(&path) {
        ui::tell(
            MAIN.get(),
            "Delete clip",
            "The clip could not be deleted. Is it open in a player?",
        );
    }
    with_app(|app| {
        let folder = app.engine.clips_folder();
        if let Some(window) = &mut app.window {
            window.refresh_clips(&folder, None);
        }
    });
}

fn change_folder() {
    let Some(start) = with_app(|app| {
        app.window.as_ref().map(|w| {
            w.folder
                .clone()
                .unwrap_or_else(system::default_clips_folder)
        })
    })
    .flatten() else {
        return;
    };
    let _ = std::fs::create_dir_all(&start);
    let Some(picked) = system::pick_folder(MAIN.get(), &start) else {
        return;
    };
    with_app(|app| {
        if let Some(window) = &mut app.window {
            let default = system::default_clips_folder();
            window.folder = (picked != default).then_some(picked);
        }
        sync_dirty(app);
    });
}

#[cfg(test)]
mod tests {
    use super::clean_name;

    #[test]
    fn typed_names_lose_forbidden_characters() {
        assert_eq!(clean_name("Boss fight: round 2?"), "Boss fight round 2");
        assert_eq!(clean_name("  clip.mp4 "), "clip");
        assert_eq!(clean_name("a/b\\c"), "abc");
        assert_eq!(clean_name("ends with dots..."), "ends with dots");
        assert_eq!(clean_name("..."), "");
    }
}
