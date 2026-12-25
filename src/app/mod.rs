//! The tray app. One hidden window owns the tray icon, the hotkeys and the timer; the main
//! window exists only while it is open, so it costs nothing the rest of the time.
//!
//! All state lives in `APP` on the UI thread. It is only ever borrowed with `try_borrow_mut`
//! and never across a menu, dialog or message box, because those run messages of their own.

mod badge;
mod chime;
mod choices;
mod cliplist;
mod combo;
mod engine;
mod install;
mod look;
mod portable;
mod registry;
mod report;
mod sample;
mod scene;
mod setup;
mod shortcut;
mod snapshot;
mod startup;
mod store;
mod system;
mod theme;
mod tray;
mod ui;
mod update;
mod watcher;
mod when;
mod window;

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use deskreplay::comeback::Hushed;
use deskreplay::settings::{Hotkey, Settings};
use deskreplay::setup::Job;
use deskreplay::win::{
    MediaFoundation, audio, detect, keep_full_speed, use_com, use_real_pixels,
    with_main_screen_scale,
};
use windows::Win32::Foundation::{
    ERROR_ALREADY_EXISTS, GetLastError, HWND, LPARAM, LRESULT, WPARAM,
};
use windows::Win32::Graphics::Gdi::{HDC, RDW_ALLCHILDREN, RDW_INVALIDATE, RedrawWindow};
use windows::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx,
};
use windows::Win32::System::Threading::{CreateMutexW, GetCurrentProcessId};
use windows::Win32::UI::Controls::{
    DRAWITEMSTRUCT, ICC_BAR_CLASSES, ICC_STANDARD_CLASSES, INITCOMMONCONTROLSEX,
    InitCommonControlsEx, NM_CUSTOMDRAW, NMCUSTOMDRAW, NMHDR,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{RegisterHotKey, UnregisterHotKey};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

use engine::{Engine, Notice, Status};
use shortcut::modifiers;
use tray::{Item, Light, Tray};
use update::{Finished, News, Updates};
use window::{Choices, MainWindow};

/// The names that make the app one of a kind: the locks held while it or its setup runs, and
/// the classes of its hidden window and of its setup window.
struct Names {
    running: PCWSTR,
    host: PCWSTR,
    setup_running: PCWSTR,
    setup: PCWSTR,
}

impl Names {
    /// A test copy with its own home has other names, so it can run beside the everyday copy
    /// and neither opens the other's window.
    fn of_this_copy() -> Self {
        if system::test_home().is_some() {
            Self {
                running: w!("Local\\DeskReplay.Running.Test"),
                host: w!("DeskReplay.Host.Test"),
                setup_running: w!("Local\\DeskReplay.Setup.Running.Test"),
                setup: w!("DeskReplay.Setup.Test"),
            }
        } else {
            Self {
                running: w!("Local\\DeskReplay.Running"),
                host: w!("DeskReplay.Host"),
                setup_running: w!("Local\\DeskReplay.Setup.Running"),
                setup: w!("DeskReplay.Setup"),
            }
        }
    }
}

/// A second copy of the app asks the first one to show its window.
const WM_SHOW: u32 = WM_APP + 4;
/// The person let the app record without Windows' yellow border.
const WM_BORDER: u32 = WM_APP + 6;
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
const MENU_UPDATE: u32 = 122;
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
/// How often hotkeys another program holds are asked for again.
const KEYS_RETRY: Duration = Duration::from_secs(5);
/// A 5-minute clip at a high bit rate takes a while to copy out of the buffer.
const LONGEST_QUIT_WAIT: Duration = Duration::from_secs(60);

/// Events that arrived while the app state was busy; handled on the next tick.
const LATER_SLEEP: u8 = 1;
const LATER_WAKE: u8 = 2;
const LATER_SCREENS: u8 = 4;
const LATER_TASKBAR: u8 = 8;
const LATER_BORDER: u8 = 16;

struct App {
    host: HWND,
    engine: Engine,
    tray: Tray,
    tip: String,
    window: Option<MainWindow>,
    settings_path: PathBuf,
    keys: Keys,
    keys_tried: Instant,
    last_problem: Option<String>,
    reports: (Sender<Vec<report::Section>>, Receiver<Vec<report::Section>>),
    report_running: bool,
    told_about_tray: bool,
    /// The last program the user was in (process id, name), for naming clips saved from the
    /// tray or the window, which are in front themselves by then. No name means the desktop.
    last_app: (u32, Option<detect::App>),
    /// The clip being renamed, kept by path because the list can refill during the edit.
    renaming: Option<PathBuf>,
    updates: Updates,
}

/// What came of asking Windows for the hotkeys.
#[derive(Default, PartialEq)]
struct Keys {
    /// The ones this app has.
    own: Vec<Hotkey>,
    /// What went wrong, in words.
    problems: Vec<String>,
    /// Another program holds at least one, so asking again later may help.
    taken: bool,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
    static MAIN: Cell<HWND> = const { Cell::new(HWND(std::ptr::null_mut())) };
    static TASKBAR_CREATED: Cell<u32> = const { Cell::new(0) };
    static LATER: Cell<u8> = const { Cell::new(0) };
}

/// Runs `f` on the app state, unless it is already in use further up the stack.
fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|cell| {
        let mut guard = cell.try_borrow_mut().ok()?;
        Some(f(guard.as_mut()?))
    })
}

fn settings_path() -> PathBuf {
    system::app_dir().join(system::SETTINGS_FILE)
}

/// Runs the app, or its setup; returns the process exit code.
pub fn run() -> i32 {
    use_real_pixels();
    std::panic::set_hook(Box::new(|info| system::log(&format!("crash: {info}"))));
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == update::LOOK) {
        return update::look();
    }
    if let Some(app) = watcher::to_watch(&args) {
        return watcher::watch(app);
    }
    if let Some(program) = portable::to_update(&args) {
        return setup::renew(&program);
    }
    let program = std::env::current_exe().unwrap_or_default();
    // Windows installs and removes the Store's copy itself, and a portable one is not installed.
    let job = if store::is_store_copy() || portable::is_portable() {
        Job::App
    } else {
        Job::of(&program, &args)
    };
    match job {
        Job::App => run_app(&args),
        job => setup::run(job, &args),
    }
}

/// The folder given after `flag`.
fn folder_after(flag: &str, args: &[String]) -> Option<PathBuf> {
    let at = args.iter().position(|a| a == flag)?;
    args.get(at + 1).map(PathBuf::from)
}

/// Takes the lock called `name` until the program ends; false if another copy has it.
fn only_copy(name: PCWSTR) -> bool {
    // Never closed: Windows lets go of the lock when the program ends.
    let lock = unsafe { CreateMutexW(None, true, name) };
    lock.is_err() || unsafe { GetLastError() } != ERROR_ALREADY_EXISTS
}

/// Readies COM for a thread with windows, or one that uses the shell.
fn use_window_com() {
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
}

/// What every window of the app needs first.
fn start_window_parts() {
    let controls = INITCOMMONCONTROLSEX {
        dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
        dwICC: ICC_BAR_CLASSES | ICC_STANDARD_CLASSES,
    };
    let _ = unsafe { InitCommonControlsEx(&controls) };
}

fn run_app(args: &[String]) -> i32 {
    // First of all: asking Windows about the Store's copy would ready COM in another way.
    use_window_com();
    if let Err(e) = keep_full_speed() {
        system::log(&format!(
            "Windows may slow recording down in the background: {}",
            e.message()
        ));
    }
    let background = args.iter().any(|a| a == "--background") || store::started_at_sign_in();
    let snapshot_dir = folder_after("--snapshot", args);

    // One copy at a time; a second start shows the first one's window.
    let names = Names::of_this_copy();
    if !only_copy(names.running) {
        if !background {
            show_other_copy(&names);
        }
        return 0;
    }
    start_window_parts();
    if portable::is_portable()
        && let Err(why) = install::check_own_folder()
    {
        ui::tell(HWND(std::ptr::null_mut()), "DeskReplay", &why);
        return 1;
    }
    if (store::is_store_copy() || portable::is_portable()) && !settings_path().exists() {
        // No setup has asked anything, so the first start does. Nothing is recorded before
        // the person has answered.
        if background || !setup::welcome(&names, args) {
            return 0;
        }
    }
    let _media = match MediaFoundation::start() {
        Ok(mf) => Some(mf),
        Err(e) => {
            system::log(&format!("Media Foundation did not start: {}", e.message()));
            None
        }
    };
    let Some(host) = create_host(names.host) else {
        system::log("the app's hidden window could not be made");
        ui::tell(
            HWND(std::ptr::null_mut()),
            "DeskReplay",
            "DeskReplay could not start: Windows refused to make its window. Try again after a restart.",
        );
        return 1;
    };
    let after_crash = args.iter().any(|a| a == watcher::AGAIN);
    start_app(host, after_crash);
    // After a crash, the one that started this copy goes on watching.
    if !after_crash && snapshot_dir.is_none() {
        watcher::begin();
    }
    if snapshot_dir.is_some() || args.iter().any(|a| a == "--off-screen") {
        // Off screen and without the focus, so a game being played is not disturbed.
        open_window_quietly();
    } else if !background {
        open_window(0);
    }
    if !background {
        store::ask_to_hide_border(host);
    }
    if let Some(dir) = snapshot_dir {
        snapshot::begin(dir);
        unsafe { SetTimer(Some(host), SNAPSHOT_TIMER, snapshot::STEP_MS, None) };
    }
    message_loop();
    APP.with(|cell| drop(cell.borrow_mut().take()));
    0
}

/// Shows the window of the copy that runs already, or its welcome if that is still open.
fn show_other_copy(names: &Names) {
    match unsafe { FindWindowW(names.host, PCWSTR::null()) } {
        Ok(host) => {
            let _ = unsafe { PostMessageW(Some(host), WM_SHOW, WPARAM(0), LPARAM(0)) };
        }
        Err(_) => setup::show_open(names.setup),
    }
}

fn create_host(class_name: PCWSTR) -> Option<HWND> {
    let class = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(host_proc),
        lpszClassName: class_name,
        ..Default::default()
    };
    unsafe { RegisterClassExW(&class) };
    // Drawn at exactly the sizes Windows shows them, so they are sharp. They last as long as
    // the app.
    let (small, big) = unsafe { (GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CXICON)) };
    let icon = |size| tray::icon(Light::Recording, size);
    window::register(Some(window_proc), icon(small), icon(big));
    TASKBAR_CREATED.set(unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) });
    // A hidden ordinary window, not a message-only one: only these hear about sleep,
    // screen changes, sign-out and Explorer restarting.
    unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class_name,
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

/// `after_crash` if it was started again by itself, so that it goes on as the person left it.
fn start_app(host: HWND, after_crash: bool) {
    let left = system::marked_running();
    let hushed = left.filter(|_| after_crash).unwrap_or_default();
    system::mark_running(hushed);
    let path = settings_path();
    let mut settings = Settings::load(&path);
    settings.start_with_windows = startup::on_for_this_copy();
    let keys = register_hotkeys(host, &settings);
    let mut tray = Tray::new(host, unsafe { GetSystemMetrics(SM_CXSMICON) });
    let tip = "DeskReplay: starting".to_string();
    tray.add(Light::Paused, &tip);
    Engine::forget_last_run();
    let mut engine = Engine::new(settings, host);
    engine.mic_muted.store(hushed.mic, Ordering::Relaxed);
    if hushed.paused {
        engine.toggle_pause();
    }
    engine.start();
    let (updates, updated) = Updates::begin();
    let app = App {
        host,
        engine,
        tray,
        tip,
        window: None,
        settings_path: path,
        keys,
        keys_tried: Instant::now(),
        last_problem: None,
        reports: channel(),
        report_running: false,
        told_about_tray: false,
        last_app: (0, None),
        renaming: None,
        updates,
    };
    let mut warnings = Vec::new();
    if left.is_some() {
        system::log("the last run did not end properly");
        warnings.push(after_crash_words(hushed).to_string());
    }
    warnings.extend(app.keys.problems.iter().cloned());
    if !warnings.is_empty() {
        app.tray.balloon("DeskReplay", &warnings.join("\n"), true);
    }
    if let Some(how) = updated {
        app.tell_updated(how);
    }
    APP.with(|cell| *cell.borrow_mut() = Some(app));
    unsafe { SetTimer(Some(host), TICK, TICK_MS, None) };
    store::come_back_after_updates();
    system::log(concat!("started, version ", env!("CARGO_PKG_VERSION")));
}

fn after_crash_words(hushed: Hushed) -> &'static str {
    if hushed.paused {
        "DeskReplay closed unexpectedly. It runs again, and is still paused."
    } else {
        "DeskReplay closed unexpectedly last time. It is recording again."
    }
}

fn message_loop() {
    let mut message = MSG::default();
    // GetMessage returns -1 on an error, which must end the loop too.
    while unsafe { GetMessageW(&mut message, None, 0, 0) }.0 > 0 {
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

/// Lets go of the hotkeys and asks Windows for the ones in `s`.
fn register_hotkeys(host: HWND, s: &Settings) -> Keys {
    // All let go first, so two hotkeys can swap keys.
    for id in [HOTKEY_SAVE, HOTKEY_PAUSE, HOTKEY_MIC] {
        let _ = unsafe { UnregisterHotKey(Some(host), id) };
    }
    ask_for_hotkeys(host, s, &[])
}

/// Asks Windows for the hotkeys in `s`, leaving alone the ones this app has already.
fn ask_for_hotkeys(host: HWND, s: &Settings, have: &[Hotkey]) -> Keys {
    let keys = [
        (HOTKEY_SAVE, s.save_hotkey, "saving a clip"),
        (HOTKEY_PAUSE, s.pause_hotkey, "pausing"),
        (HOTKEY_MIC, s.mic_hotkey, "muting the microphone"),
    ];
    let mut problems = Vec::new();
    let mut used: Vec<Hotkey> = Vec::new();
    let mut taken = false;
    for (id, key, what) in keys {
        if !key.is_set() {
            continue;
        }
        if !key.is_usable() {
            problems.push(format!(
                "{} needs Ctrl, Shift or Alt with it, or it would stop that key working \
                 everywhere else, so {what} has no hotkey.",
                key.text()
            ));
            continue;
        }
        if used.contains(&key) {
            problems.push(format!(
                "{} is set twice, so {what} has no hotkey.",
                key.text()
            ));
            continue;
        }
        let mine = have.contains(&key)
            || unsafe { RegisterHotKey(Some(host), id, modifiers(key), u32::from(key.key)) }
                .is_ok();
        if mine {
            used.push(key);
        } else {
            taken = true;
            problems.push(format!(
                "{} is taken by another program, so {what} has no hotkey.",
                key.text()
            ));
        }
    }
    Keys {
        own: used,
        problems,
        taken,
    }
}

fn light(status: &Status) -> Light {
    match status {
        Status::Recording => Light::Recording,
        Status::Starting | Status::Paused | Status::Asleep => Light::Paused,
        Status::Problem(_) => Light::Problem,
    }
}

fn clip_name(path: &Path) -> String {
    path.file_stem()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

impl App {
    fn light(&self) -> Light {
        match self.engine.staying_on() {
            Some((_, false)) if self.engine.status == Status::Recording => Light::Paused,
            _ => light(&self.engine.status),
        }
    }

    fn tray_tip(&self) -> String {
        let keep = self.engine.settings.keep_minutes;
        let state = match &self.engine.status {
            Status::Recording => match self.engine.staying_on() {
                None => format!("recording, keeps the last {keep} min"),
                Some((_, true)) => format!("recording only the game, the last {keep} min"),
                Some((_, false)) => "waiting until the game can be seen again".into(),
            },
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

    /// Asks again for hotkeys another program held, in case it has let them go: after the
    /// shortcut is changed in NVIDIA's overlay, for example.
    fn retry_hotkeys(&mut self) {
        let due = self.keys_tried.elapsed() >= KEYS_RETRY;
        if !self.keys.taken || !due || shortcut::is_listening() {
            return;
        }
        self.keys_tried = Instant::now();
        let keys = ask_for_hotkeys(self.host, &self.engine.settings, &self.keys.own);
        if keys != self.keys {
            system::log("the hotkeys this app has changed");
            self.keys = keys;
        }
    }

    /// Brings the tray icon and the open window up to date.
    fn refresh(&mut self) {
        let tip = self.tray_tip();
        if tip != self.tip {
            self.tray.update(self.light(), &tip);
            self.tip = tip;
        }
        if matches!(self.engine.status, Status::Recording) {
            self.last_problem = None;
        }
        if let Some(window) = &mut self.window {
            window.refresh_status(&self.engine, &self.keys.own);
            window.refresh_update(&self.updates.status());
        }
    }

    /// Once a second: looks for a newer version when it is time to, and tells what came of it.
    fn follow_updates(&mut self) {
        let by_itself = self.engine.settings.look_for_updates;
        let played = || detect::is_full_screen(unsafe { GetForegroundWindow() });
        match self.updates.tick(by_itself, played) {
            Some(News::Ready(version)) => self.badge(badge::Message::new(
                badge::Face::Symbol(badge::UPDATE),
                &format!("DeskReplay {version} is ready"),
                "Click here, then “Update”.",
            )),
            Some(News::NotInstalled) => self.alert(
                "DeskReplay was not updated",
                "This version keeps recording. Try the update again later.",
            ),
            None => {}
        }
    }

    /// Tells how an update went, at the start after it.
    fn tell_updated(&self, how: Finished) {
        system::log(match how {
            Finished::New => "the update worked",
            Finished::Not => "the update did not work",
        });
        match how {
            Finished::New => self.badge(badge::Message::new(
                badge::Face::Symbol(badge::UPDATE),
                "DeskReplay is updated",
                concat!("Version ", env!("CARGO_PKG_VERSION"), " is recording."),
            )),
            Finished::Not => self.alert(
                "DeskReplay was not updated",
                "The version before is recording again. Try the update again later.",
            ),
        }
    }

    fn handle(&mut self, notices: Vec<Notice>) {
        for notice in notices {
            match notice {
                Notice::Saved(clip) => self.saved(clip),
                Notice::SaveFailed(why) => self.alert("Clip not saved", &why),
                Notice::Problem(why) => {
                    // Recording must never stop without the user knowing.
                    if self.last_problem.as_ref() != Some(&why) {
                        self.alert("DeskReplay is not recording", &why);
                    }
                    self.last_problem = Some(why);
                }
            }
        }
    }

    /// Shows the badge at the top right, unless it is switched off.
    fn badge(&self, message: badge::Message) {
        if self.engine.settings.badge {
            self.show_badge(message);
        }
    }

    fn show_badge(&self, message: badge::Message) {
        if self.window.is_none() {
            // An open window hears of new colours itself.
            theme::reload();
        }
        badge::show(self.host, message);
    }

    /// Tells that something is wrong, whatever the settings. Windows holds notifications back
    /// while a game is full screen, so then the badge says it as well.
    fn alert(&self, title: &str, text: &str) {
        badge::close_saving();
        self.tray.balloon(title, text, true);
        if detect::is_full_screen(unsafe { GetForegroundWindow() }) {
            self.show_badge(badge::Message::new(badge::Face::Problem, title, text));
        }
    }

    fn saved(&mut self, clip: engine::SavedClip) {
        let name = clip_name(&clip.path);
        match &clip.warning {
            Some(warning) => self.alert("Clip saved, but check it", &format!("{name}\n{warning}")),
            None => self.badge(badge::Message::saved(
                clip.picture,
                &name,
                clip.seconds,
                clip.bytes,
            )),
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
            && let Err(e) = startup::set_for_this_copy(new.start_with_windows)
        {
            problems.push(format!("Starting with Windows could not be changed: {e}"));
            new.start_with_windows = old.start_with_windows;
        }
        if let Err(e) = new.save(&self.settings_path) {
            problems.push(format!("The settings could not be saved: {e}"));
        }
        let keys = |s: &Settings| (s.save_hotkey, s.pause_hotkey, s.mic_hotkey);
        if keys(&new) != keys(&old) {
            self.keys = register_hotkeys(self.host, &new);
        }
        let folder_changed = new.clips_folder != old.clips_folder;
        self.engine.apply(new);
        system::log("settings changed");
        let folder = self.engine.clips_folder();
        if let Some(window) = &mut self.window {
            window.load(&self.engine.settings);
            window.refresh_keys(&self.engine.settings, &self.keys.own);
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
        let key = if s.save_hotkey.is_set() {
            format!("\t{}", s.save_hotkey.text())
        } else {
            String::new()
        };
        items.push(Item::Command {
            id: MENU_SAVE,
            text: format!("Save the last {} min{key}", s.keep_minutes),
            checked: false,
            enabled: true,
        });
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
        items.extend([open, folder, Item::Separator]);
        if let update::Status::Ready(version) = self.updates.status() {
            items.push(Item::Command {
                id: MENU_UPDATE,
                text: format!("Update to {version}"),
                checked: false,
                enabled: true,
            });
        }
        items.push(quit);
        items
    }

    fn toggle_mic(&mut self) {
        let muted = !self.engine.mic_muted.load(Ordering::Relaxed);
        self.engine.mic_muted.store(muted, Ordering::Relaxed);
        self.note_hushed();
        if self.engine.settings.mic {
            let (symbol, title, text) = if muted {
                (
                    badge::MIC_OFF,
                    "Microphone muted",
                    "Clips do not get your voice now.",
                )
            } else {
                (badge::MIC, "Microphone on", "Clips get your voice again.")
            };
            self.badge(badge::Message::new(
                badge::Face::Symbol(symbol),
                title,
                text,
            ));
        }
    }

    /// Notes what is switched off for now, so it stays off should the app crash.
    fn note_hushed(&self) {
        system::mark_running(Hushed {
            paused: self.engine.is_paused(),
            mic: self.engine.mic_muted.load(Ordering::Relaxed),
        });
    }

    fn toggle_pause(&mut self, tell: bool) {
        self.engine.toggle_pause();
        self.note_hushed();
        if tell {
            let (symbol, title, text) = if self.engine.is_paused() {
                (
                    badge::PAUSE,
                    "Recording paused",
                    "Nothing is recorded for now.",
                )
            } else {
                (badge::RECORD, "Recording again", "Clips start from now.")
            };
            self.badge(badge::Message::new(
                badge::Face::Symbol(symbol),
                title,
                text,
            ));
        }
    }

    /// Saves the replay since the last clip: the desktop and games keep and save the same
    /// length.
    fn save_replay(&mut self) {
        let seconds = self.engine.settings.replay_seconds();
        self.save(seconds);
    }

    fn save(&mut self, seconds: u32) {
        // Looked up afresh: a game may have gone full screen since it came to the front.
        self.note_foreground(true);
        let front = self.last_app.1.as_ref().map(|app| self.engine.front(app));
        match self.engine.save(seconds, front) {
            Ok(path) => {
                // Writing the clip takes a moment, longer while a game works the PC hard.
                if self.engine.settings.save_sound {
                    chime::play();
                }
                self.badge(badge::Message::saving(&clip_name(&path)));
            }
            Err(engine::NotSaved::NothingNew) => self.badge(badge::Message::new(
                badge::Face::Symbol(badge::DONE),
                "Already saved",
                "Nothing new since your last clip.",
            )),
            Err(engine::NotSaved::Failed(why)) => self.alert("Clip not saved", &why),
        }
    }

    /// Remembers which program the user is in, ignoring this app and the taskbar. Looking
    /// it up reads the program file, so unless `fresh`, only when the program changes.
    /// False if this app or the taskbar is in front now.
    fn note_foreground(&mut self, fresh: bool) -> bool {
        let window = unsafe { GetForegroundWindow() };
        if window.is_invalid() || is_taskbar(window) {
            return false;
        }
        let mut process = 0;
        unsafe { GetWindowThreadProcessId(window, Some(&mut process)) };
        if process == 0 || process == unsafe { GetCurrentProcessId() } {
            return false;
        }
        if fresh || process != self.last_app.0 {
            self.last_app = (process, detect::foreground_app());
        } else if let Some(app) = &mut self.last_app.1 {
            app.fullscreen = detect::covers_screen(window);
            app.window = window.0 as isize;
        }
        true
    }

    /// Notes what is in front, also for telling later which game a clip shows.
    fn watch_foreground(&mut self) {
        let in_front = self.note_foreground(false);
        let app = self.last_app.1.as_ref().filter(|_| in_front);
        self.engine.note_front(app);
    }

    /// Handles events that may also have been put off with `LATER`.
    fn react(&mut self, events: u8) {
        if events & LATER_SLEEP != 0 {
            system::log("going to sleep");
            self.engine.sleep();
        }
        if events & LATER_WAKE != 0 {
            system::log("woke up");
            self.engine.wake_up(SETTLE_AFTER_WAKE);
        }
        if events & LATER_SCREENS != 0 {
            system::log("the screens changed");
            self.engine.screens_changed(SETTLE_AFTER_DISPLAY_CHANGE);
        }
        if events & LATER_BORDER != 0 {
            system::log("the border may be hidden");
            self.engine.start();
        }
        if events & LATER_TASKBAR != 0 {
            let tip = self.tip.clone();
            self.tray.add(self.light(), &tip);
        }
        self.refresh();
    }

    /// Waits for clips being saved, then stops; returns why any of them failed.
    fn quit(&mut self) -> Vec<String> {
        // First, so that a fault from here on does not start the app again.
        system::mark_quit();
        // A message shown while quitting runs messages of its own; the timer must not act.
        let _ = unsafe { KillTimer(Some(self.host), TICK) };
        self.updates.stop();
        let until = Instant::now() + LONGEST_QUIT_WAIT;
        let mut failed = Vec::new();
        while self.engine.is_saving() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(100));
            for notice in self.engine.events() {
                if let Notice::SaveFailed(why) = notice {
                    system::log(&format!("a clip failed while quitting: {why}"));
                    failed.push(why);
                }
            }
        }
        if self.engine.is_saving() {
            failed
                .push("A clip was still being saved after a minute and may be incomplete.".into());
        }
        self.engine.shutdown();
        self.tray.remove();
        system::log("quit");
        failed
    }
}

/// The taskbar or its tray overflow, which come to the front when the tray icon is used.
fn is_taskbar(window: HWND) -> bool {
    let mut class = [0u16; 64];
    let length = unsafe { GetClassNameW(window, &mut class) };
    let class = String::from_utf16_lossy(&class[..length.max(0) as usize]);
    matches!(
        class.as_str(),
        "Shell_TrayWnd"
            | "Shell_SecondaryTrayWnd"
            | "NotifyIconOverflowWindow"
            | "TopLevelWindowForOverflowXamlIsland"
            | "Xaml_WindowedPopupClass"
    )
}

/// Handles an event now, or on the next tick if the app state is busy.
fn react_or_later(events: u8) {
    if with_app(|app| app.react(events)).is_none() {
        LATER.set(LATER.get() | events);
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
        WM_HOTKEY => on_hotkey(wparam.0 as i32),
        WM_SHOW => open_window(0),
        window::WM_REPORT => report_done(),
        WM_POWERBROADCAST => {
            on_power(wparam.0 as u32);
            return LRESULT(1);
        }
        WM_DISPLAYCHANGE => react_or_later(LATER_SCREENS),
        WM_BORDER => react_or_later(LATER_BORDER),
        WM_QUERYENDSESSION => return LRESULT(1),
        // Asked to close from outside, for example by an uninstaller: quit properly.
        WM_CLOSE => quit(),
        WM_ENDSESSION if wparam.0 != 0 => {
            if with_app(App::quit).is_none() {
                system::mark_quit();
            }
            // When the Store updates the app, Windows waits until it has ended.
            unsafe { PostQuitMessage(0) };
        }
        m if m != 0 && m == TASKBAR_CREATED.get() => react_or_later(LATER_TASKBAR),
        _ => return unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
    LRESULT(0)
}

fn tick(timer: bool) {
    let later = LATER.replace(0);
    let done = with_app(|app| {
        if later != 0 {
            app.react(later);
        }
        if timer {
            app.watch_foreground();
            app.retry_hotkeys();
            app.follow_updates();
        }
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
    if done.is_none() {
        LATER.set(LATER.get() | later);
    }
}

fn on_power(event: u32) {
    match event {
        PBT_APMSUSPEND => react_or_later(LATER_SLEEP),
        PBT_APMRESUMESUSPEND | PBT_APMRESUMEAUTOMATIC => react_or_later(LATER_WAKE),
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
        MENU_SAVE => {
            with_app(App::save_replay);
        }
        MENU_PAUSE => {
            with_app(|app| app.toggle_pause(false));
        }
        MENU_MUTE => {
            with_app(App::toggle_mic);
        }
        MENU_OPEN => open_window(0),
        MENU_FOLDER => open_clips_folder(),
        MENU_UPDATE => install_update(),
        MENU_QUIT => quit(),
        _ => {}
    }
    with_app(App::refresh);
}

fn on_hotkey(id: i32) {
    // While a box listens for new keys, they are being chosen, not used.
    if shortcut::is_listening() {
        return;
    }
    with_app(|app| {
        match id {
            HOTKEY_SAVE => app.save_replay(),
            HOTKEY_PAUSE => app.toggle_pause(true),
            HOTKEY_MIC => app.toggle_mic(),
            _ => {}
        }
        app.refresh();
    });
}

fn quit() {
    close_window(false);
    let failed = with_app(App::quit).unwrap_or_default();
    if !failed.is_empty() {
        let text = format!("A clip was not saved:\n{}", failed.join("\n"));
        ui::tell(HWND(std::ptr::null_mut()), "DeskReplay", &text);
    }
    unsafe { PostQuitMessage(0) };
}

/// Puts the newer version in place. Its setup then asks this copy to quit.
fn install_update() {
    // This close is no time to tell where the icon is.
    let told = with_app(|app| std::mem::replace(&mut app.told_about_tray, true));
    // Changes not applied yet would be lost; the person may also think better of it.
    close_window(true);
    if !MAIN.get().is_invalid() {
        with_app(|app| app.told_about_tray = told.unwrap_or(false));
        return;
    }
    if let Some(Err(why)) = with_app(|app| app.updates.install()) {
        ui::tell(HWND(std::ptr::null_mut()), "DeskReplay", &why);
    }
}

/// The button on the About page: what it does depends on whether a version is ready.
fn look_or_update() {
    let ready = with_app(|app| {
        let ready = matches!(app.updates.status(), update::Status::Ready(_));
        if !ready {
            app.updates.look_now();
            app.refresh();
        }
        ready
    });
    if ready == Some(true) {
        install_update();
    }
}

/// The maker's videos, in the browser.
fn open_channel() {
    if !system::open_page(window::YOUTUBE) {
        let text = format!("{} could not be opened.", window::YOUTUBE);
        ui::tell(MAIN.get(), "DeskReplay", &text);
    }
}

fn open_clips_folder() {
    let Some(folder) = with_app(|app| app.engine.clips_folder()) else {
        return;
    };
    let _ = std::fs::create_dir_all(&folder);
    if !system::open(&folder) {
        let text = format!("The folder {} could not be opened.", folder.display());
        ui::tell(MAIN.get(), "DeskReplay", &text);
    }
}

fn play_selected() {
    with_selected(|path| {
        if !system::open(path) {
            ui::tell(
                MAIN.get(),
                "Play clip",
                "The clip could not be opened. Is a video player installed?",
            );
        }
    });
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
        while let Ok(sections) = app.reports.1.try_recv() {
            if app.window.is_some() {
                scene::set_report(window::PAGE_PC, &sections);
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
            let folder = with_app(|app| app.engine.clips_folder()).unwrap_or_default();
            snapshot::save_badges(&sample::clips(&folder));
            quit();
        }
    }
}

// ---- The main window ----

fn open_window(page: usize) {
    let Some(hwnd) = make_window(page) else {
        return;
    };
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
    }
}

/// For snapshots: the window opens far off screen, behind everything, and never takes the
/// focus. Its pictures come from the window itself, so they are the same.
fn open_window_quietly() {
    let Some(hwnd) = make_window(0) else { return };
    let flags = SWP_NOSIZE | SWP_NOACTIVATE;
    unsafe {
        let _ = SetWindowPos(hwnd, Some(HWND_BOTTOM), -32000, -32000, 0, 0, flags);
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    }
}

/// Makes the main window showing `page`, or brings back the one already open; returns a new
/// one, still hidden.
fn make_window(page: usize) -> Option<HWND> {
    let existing = with_app(|app| app.window.as_ref().map(|w| w.hwnd)).flatten();
    if let Some(hwnd) = existing {
        unsafe {
            let _ = ShowWindow(hwnd, SW_RESTORE);
            let _ = SetForegroundWindow(hwnd);
        }
        return None;
    }
    // Windows may have gone dark or light while no window was open to hear of it.
    theme::reload();
    let settings = with_app(|app| app.engine.settings.clone())?;
    let found = Choices {
        screens: detect::screens().unwrap_or_default(),
        chips: detect::chips().unwrap_or_default(),
        mics: audio::microphones().unwrap_or_default(),
        speakers: audio::default_device(true).ok().map(|d| d.name),
    };
    let (settings, found) = sample::shown(settings, found);
    let made = with_main_screen_scale(|| MainWindow::create(&settings, found));
    let Some(window) = made else {
        system::log("the main window could not be made");
        return None;
    };
    let hwnd = window.hwnd;
    let mut waiting = Some(window);
    let placed = with_app(|app| {
        let Some(mut window) = waiting.take() else {
            return;
        };
        let folder = app.engine.clips_folder();
        let picked = sample::clips(&folder).into_iter().next().map(|c| c.path);
        window.refresh_clips(&folder, picked.as_deref());
        window.refresh_keys(&app.engine.settings, &app.keys.own);
        window.select_page(page);
        app.window = Some(window);
        app.tip.clear();
        app.refresh();
    });
    if placed.is_none() {
        // The app was busy, so the window could not be handed over: take it down whole
        // rather than leave an empty one. Its fonts go after it.
        system::log("the main window could not be set up");
        let _ = unsafe { DestroyWindow(hwnd) };
        drop(waiting);
        return None;
    }
    MAIN.set(hwnd);
    Some(hwnd)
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
    if let Some(window) = window {
        let _ = unsafe { DestroyWindow(window.hwnd) };
        // The fonts go after the controls that use them.
        drop(window);
    }
    if ask {
        with_app(|app| {
            if !app.told_about_tray {
                app.told_about_tray = true;
                let text = "DeskReplay's icon is next to the clock.";
                app.badge(badge::Message::new(
                    badge::Face::Symbol(badge::RECORD),
                    "Still recording",
                    text,
                ));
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
        WM_PAINT => {
            scene::paint(hwnd);
            return LRESULT(0);
        }
        // Everything is painted off screen in WM_PAINT; erasing first would flicker.
        WM_ERASEBKGND => return LRESULT(1),
        WM_DRAWITEM => {
            // SAFETY: for WM_DRAWITEM, lparam points at a DRAWITEMSTRUCT that stays valid for
            // the duration of this call.
            scene::draw_item(unsafe { &*(lparam.0 as *const DRAWITEMSTRUCT) });
            return LRESULT(1);
        }
        WM_CTLCOLORSTATIC => return look::on_card(HDC(wparam.0 as *mut _)),
        WM_CLOSE => {
            close_window(true);
            return LRESULT(0);
        }
        WM_COMMAND => {
            let control = HWND(lparam.0 as *mut _);
            let (id, code) = ((wparam.0 & 0xFFFF) as i32, (wparam.0 >> 16) as u32);
            on_control(id, code, control);
            return LRESULT(0);
        }
        WM_HSCROLL => settings_changed(),
        WM_MOUSEWHEEL => {
            let notch = i32::from((wparam.0 >> 16) as u16 as i16);
            if scene::scroll(-notch * WHEEL_STEP / 120) {
                return LRESULT(0);
            }
        }
        // Windows changed its settings, perhaps dark or light, or the accent colour.
        WM_SETTINGCHANGE | WM_SYSCOLORCHANGE | WM_THEMECHANGED if theme::reload() => {
            theme::style_window(hwnd, &theme::current());
            scene::retheme();
            let all = RDW_INVALIDATE | RDW_ALLCHILDREN;
            let _ = unsafe { RedrawWindow(Some(hwnd), None, None, all) };
        }
        WM_ACTIVATE if (wparam.0 & 0xFFFF) as u32 == WA_INACTIVE => {
            combo::close();
            shortcut::stop();
        }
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

/// How far one notch of the wheel scrolls This PC, in 96-dpi units.
const WHEEL_STEP: i32 = 60;

/// For WM_COMMAND: `code` says what happened to the control, 0 for a click or a menu item.
fn on_control(id: i32, code: u32, control: HWND) {
    if id == window::ID_LIST {
        on_clips(code);
        return;
    }
    let kind = (!control.is_invalid())
        .then(|| look::kind(control))
        .flatten();
    match (kind, code) {
        // A click opens a drop-down or starts listening; the choice comes as `CHANGED`.
        (Some(look::Kind::Combo), BN_CLICKED) => combo::toggle(control),
        (Some(look::Kind::Shortcut), BN_CLICKED) => {
            if !shortcut::listen(control) {
                let text = "Windows did not let DeskReplay listen for the keys. Please try again.";
                ui::tell(MAIN.get(), "Hotkeys", text);
            }
        }
        (Some(look::Kind::Combo | look::Kind::Shortcut), ui::CHANGED) => on_command(id),
        (_, BN_CLICKED) => {
            look::flip(control);
            on_command(id);
        }
        _ => {}
    }
}

/// What happened in the list of clips.
fn on_clips(code: u32) {
    match code {
        cliplist::SELECTED => {
            with_app(|app| app.window.as_ref().map(MainWindow::refresh_clip_buttons));
        }
        cliplist::OPENED => play_selected(),
        cliplist::DELETE => delete_selected(),
        cliplist::RENAME => start_rename(),
        cliplist::RENAMED => {
            if let Some(name) = cliplist::take_renamed() {
                rename(&name);
            }
            show_late_clips();
        }
        cliplist::CANCELLED => {
            with_app(|app| app.renaming = None);
            show_late_clips();
        }
        _ => {}
    }
}

/// Shows clips saved while a name was being typed.
fn show_late_clips() {
    with_app(|app| {
        let folder = app.engine.clips_folder();
        if let Some(window) = &mut app.window {
            window.catch_up(&folder);
        }
    });
}

fn on_command(id: i32) {
    use window::*;
    let pages = ID_NAV..ID_NAV + PAGE_ABOUT as i32 + 1;
    if pages.contains(&id) {
        show_page((id - ID_NAV) as usize);
        return;
    }
    match id {
        ID_SAVE => {
            with_app(|app| {
                app.save_replay();
                app.refresh();
            });
        }
        ID_PAUSE => {
            with_app(|app| {
                app.toggle_pause(false);
                app.refresh();
            });
        }
        ID_PLAY => play_selected(),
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
        ID_YOUTUBE => open_channel(),
        ID_LOOK => look_or_update(),
        ID_UPDATE => install_update(),
        ID_SETTING => settings_changed(),
        _ => {}
    }
}

/// Safety: `lparam` must be the WM_NOTIFY parameter that `header` was read from.
unsafe fn on_notify(header: &NMHDR, lparam: LPARAM) -> Option<LRESULT> {
    use window::{ID_SLIDER_MIC, ID_SLIDER_SYSTEM};
    let slider = matches!(header.idFrom as i32, ID_SLIDER_SYSTEM | ID_SLIDER_MIC);
    if !slider || header.code != NM_CUSTOMDRAW {
        return None;
    }
    // SAFETY: NM_CUSTOMDRAW from a slider carries an NMCUSTOMDRAW.
    let draw = unsafe { &*(lparam.0 as *const NMCUSTOMDRAW) };
    Some(look::draw_slider(draw, sample::dpi()))
}

/// Shows a page picked in the side menu; This PC looks at the PC afresh.
fn show_page(page: usize) {
    with_app(|app| app.window.as_ref().map(|w| w.show_page(page)));
    if page == window::PAGE_PC {
        start_report();
    }
}

fn settings_changed() {
    with_app(sync_dirty);
}

/// Shows what the current choices mean and whether there is anything to apply.
fn sync_dirty(app: &mut App) {
    let Some(window) = &app.window else { return };
    let chosen = window.read(&app.engine.settings);
    window.refresh_derived(&chosen);
    window.refresh_keys(&chosen, &app.keys.own);
    window.set_dirty(chosen != app.engine.settings && !sample::is_on());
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
    let path = with_app(|app| {
        let path = app.window.as_ref()?.selected_clip()?.path.clone();
        app.renaming = Some(path.clone());
        Some(path)
    })
    .flatten();
    if path.is_some() {
        cliplist::start_rename();
    }
}

/// Windows ignores case in names, so a change of case alone is not a clash with another clip.
fn only_case_differs(old: &Path, new: &Path) -> bool {
    old != new && old.to_string_lossy().to_lowercase() == new.to_string_lossy().to_lowercase()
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

fn rename(typed: &str) {
    let name = clean_name(typed);
    let Some(old) = with_app(|app| app.renaming.take()).flatten() else {
        return;
    };
    if name.is_empty() {
        return;
    }
    let new = old.with_file_name(format!("{name}.mp4"));
    if new == old {
        return;
    }
    let problem = if new.exists() && !only_case_differs(&old, &new) {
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
    use super::{clean_name, only_case_differs};
    use std::path::Path;

    #[test]
    fn a_change_of_case_alone_is_not_a_clash() {
        let old = Path::new(r"C:\Clips\boss fight.mp4");
        assert!(only_case_differs(
            old,
            Path::new(r"C:\Clips\Boss Fight.mp4")
        ));
        assert!(!only_case_differs(
            old,
            Path::new(r"C:\Clips\boss fight 2.mp4")
        ));
        assert!(!only_case_differs(old, old));
    }

    #[test]
    fn typed_names_lose_forbidden_characters() {
        assert_eq!(clean_name("Boss fight: round 2?"), "Boss fight round 2");
        assert_eq!(clean_name("  clip.mp4 "), "clip");
        assert_eq!(clean_name("a/b\\c"), "abc");
        assert_eq!(clean_name("ends with dots..."), "ends with dots");
        assert_eq!(clean_name("..."), "");
    }
}
