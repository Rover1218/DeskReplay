//! The setup window: installs, updates or removes the app, in the app's own look. In the
//! Store's and the portable copy it is the welcome, which asks the same before the first
//! recording. The work is done by `install` on a thread of its own, so the window never freezes.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};

use deskreplay::paint::{Area, Canvas};
use deskreplay::plan::{Screen, output_size};
use deskreplay::settings::Settings;
use deskreplay::setup::{Answers, Job, startup_begins_on};
use deskreplay::win::{detect, with_main_screen_scale};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, HBRUSH, HDC, PAINTSTRUCT, RDW_ALLCHILDREN, RDW_INVALIDATE, RedrawWindow,
};
use windows::Win32::System::LibraryLoader::{
    LOAD_LIBRARY_SEARCH_SYSTEM32, SetDefaultDllDirectories,
};
use windows::Win32::UI::Controls::DRAWITEMSTRUCT;
use windows::Win32::UI::HiDpi::AdjustWindowRectExForDpi;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetFocus, SetFocus};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

use super::choices::{Choices, FRAME_RATE, QUALITY, RESOLUTION, resolution_note, screen_size};
use super::install::{self, Places};
use super::look::{self, Fonts, Kind, scale};
use super::scene::Rect;
use super::tray::{self, Light};
use super::ui::{self, Builder};
use super::{
    Names, combo, portable, sample, snapshot, start_window_parts, startup, system, theme,
    use_window_com,
};

/// The work is done; its result waits in the sheet.
const WM_DONE: u32 = WM_APP + 1;
const ID_SWITCH: i32 = 10;
const ID_MICROPHONE: i32 = 11;
const ID_FOLDER: i32 = 12;
const ID_CHOICE: i32 = 13;
const PICTURE_TIMER: usize = 1;
const PICTURE_AFTER_MS: u32 = 1000;

/// Places in the window, in 96-dpi units. The card of choices grows down from `CARD_Y`, and
/// the rest follows it.
const WIDTH: i32 = 560;
const MARGIN: i32 = 28;
const INNER: i32 = WIDTH - 2 * MARGIN;
const ICON: i32 = 48;
const TITLE: Rect = (MARGIN + ICON + 16, 24, INNER - ICON - 16, 36);
const SUBTITLE: Rect = (MARGIN + ICON + 16, 60, INNER - ICON - 16, 20);
const WORDS: Rect = (MARGIN, 100, INNER, 64);
const CARD_Y: i32 = 176;
/// What installing and updating ask.
const ROWS: i32 = 6;
const PAD: i32 = 16;
/// A row of the card, and the least it can shrink to on a small screen.
const ROW_H: i32 = 56;
const LEAST_ROW_H: i32 = 42;
const BUTTON_H: i32 = 32;
const BUTTON_W: i32 = 112;
/// The main button, whose words can be longer.
const MAIN_W: i32 = 144;
const CONTROL_W: i32 = 184;
const SWITCH_W: i32 = 96;
/// From the card to the line under it, from the card to the buttons, and under those.
const PLACE_GAP: i32 = 10;
const BUTTON_GAP: i32 = 46;
const BOTTOM: i32 = 24;
/// A title bar with some room to spare.
const TITLE_BAR: i32 = 40;

/// Does a setup or uninstall run of the program; returns the process exit code.
pub fn run(job: Job, args: &[String]) -> i32 {
    use_only_windows_files();
    let names = Names::of_this_copy();
    let has = |flag: &str| args.iter().any(|a| a == flag);
    let silent = has("--silent");
    if !super::only_copy(names.setup_running) {
        // Two at once would work on the same files.
        show_open(names.setup);
        return i32::from(silent);
    }
    use_window_com();
    start_window_parts();
    if silent {
        return without_window(job);
    }
    match show(job, &names, args) {
        Some(_) => 0,
        None => 1,
    }
}

/// Setup runs from wherever it was downloaded to: files lying beside it are not loaded.
fn use_only_windows_files() {
    let _ = unsafe { SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32) };
}

/// An update of the portable copy at `program`, without a window; returns the process exit
/// code.
pub fn renew(program: &Path) -> i32 {
    use_only_windows_files();
    if !super::only_copy(Names::of_this_copy().setup_running) {
        return 1;
    }
    exit_code(if portable::is_portable() {
        install::renew(program).and_then(|()| launch_quietly(program))
    } else {
        Err(format!("{} is no portable copy", program.display()))
    })
}

/// The first start of the Store's or a portable copy: asks, and keeps the answers. False if the person does not
/// want to start yet.
pub fn welcome(names: &Names, args: &[String]) -> bool {
    show(Job::Welcome, names, args) == Some(true)
}

/// Shows the window until it is closed; returns whether its work was done.
fn show(job: Job, names: &Names, args: &[String]) -> Option<bool> {
    let pictures = super::folder_after("--snapshot", args);
    let off_screen = pictures.is_some() || args.iter().any(|a| a == "--off-screen");
    let Some(hwnd) = open(job, names.setup, off_screen) else {
        let text = "Windows refused to open DeskReplay's setup. Try again after a restart.";
        ui::tell(HWND(std::ptr::null_mut()), "DeskReplay", text);
        return None;
    };
    if let Some(folder) = pictures {
        with(|sheet| sheet.pictures = Some(folder));
        unsafe { SetTimer(Some(hwnd), PICTURE_TIMER, PICTURE_AFTER_MS, None) };
    }
    message_loop(hwnd);
    let done = with(|sheet| sheet.done);
    // The fonts go after the controls that used them.
    SHEET.with(|cell| drop(cell.borrow_mut().take()));
    done
}

/// Brings the window of another copy of setup, or of the welcome, to the front.
pub fn show_open(class: PCWSTR) {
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
        install::install(&places, switch_begins_on(&places), None)
            .and_then(|()| launch_quietly(&places.program))
    };
    exit_code(done)
}

fn launch_quietly(program: &Path) -> Result<(), String> {
    install::launch(program, true).map_err(|e| format!("It did not start: {e}"))
}

fn exit_code(done: Result<(), String>) -> i32 {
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

/// What the welcome says at the bottom.
fn welcome_foot(save_keys: &str, portable: bool) -> String {
    let more = if portable {
        "Its settings stay in the “data” folder beside the program."
    } else {
        "If Windows asks about a border, Yes hides its yellow frame."
    };
    format!("{save_keys} saves a clip. {more}")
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
    /// The main button, and the one beside it.
    action: &'static str,
    cancel: &'static str,
    working: &'static str,
}

impl Says {
    fn new(job: Job, updating: bool, clips: &Path, minutes: u32) -> Self {
        let recording = || {
            format!(
                "While it runs, it records your screen and sound on this PC, so one hotkey can \
                 save the last {}. Older parts are deleted, and nothing is sent anywhere. You \
                 can change all of this later.",
                minutes_text(minutes)
            )
        };
        match (job, updating) {
            (Job::Remove, _) => Self {
                title: "Remove DeskReplay?",
                words: format!(
                    "Your saved clips stay in {}. Your settings and the last minutes it is \
                     holding are deleted.",
                    sample::folder_text(clips)
                ),
                action: "Remove",
                cancel: "Cancel",
                working: "Removing…",
            },
            (Job::Welcome, _) => Self {
                title: "Welcome to DeskReplay",
                words: recording(),
                action: "Start recording",
                cancel: "Not now",
                working: "Starting…",
            },
            (_, true) => Self {
                title: "Update DeskReplay",
                words: "Your clips stay as they are, and these are your settings now. If \
                        DeskReplay is saving a clip, it finishes that first."
                    .into(),
                action: "Update",
                cancel: "Cancel",
                working: "Updating…",
            },
            (_, false) => Self {
                title: "Install DeskReplay",
                words: recording(),
                action: "Install",
                cancel: "Cancel",
                working: "Installing…",
            },
        }
    }

    fn removed(clips: &Path) -> Self {
        Self {
            title: "DeskReplay is removed",
            words: format!(
                "Your saved clips are still in {}.",
                sample::folder_text(clips)
            ),
            action: "Close",
            cancel: "",
            working: "",
        }
    }
}

fn minutes_text(minutes: u32) -> String {
    if minutes == 1 {
        "minute".into()
    } else {
        format!("{minutes} minutes")
    }
}

/// A row of the card: its words, and where they stop for the control at the right.
struct Line {
    title: &'static str,
    note: String,
    right: i32,
    /// The note is a folder, shortened in the middle when long.
    folder: bool,
}

/// What setup asks, filled in with the settings it finds: on an update, the person's own.
struct Asked {
    /// The screen's size, for the notes.
    screen: (u32, u32),
    resolution: HWND,
    frame_rate: HWND,
    quality: HWND,
    microphone: HWND,
    change_folder: HWND,
    start_with_windows: HWND,
}

/// Rows of the card whose notes follow the choices.
const FOLDER_ROW: usize = 0;
const RESOLUTION_ROW: usize = 1;
const QUALITY_ROW: usize = 3;

/// The window's state. Kept apart from its messages, and never borrowed across a message box.
struct Sheet {
    hwnd: HWND,
    job: Job,
    stage: Stage,
    says: Says,
    dpi: u32,
    fonts: Fonts,
    icon: Option<HICON>,
    lines: Vec<Line>,
    row_h: i32,
    /// None when removing.
    asked: Option<Asked>,
    main: HWND,
    cancel: HWND,
    /// The settings found, and the folder picked; the other choices are in the controls.
    settings: Settings,
    /// The line under the card.
    foot: String,
    result: Option<Receiver<Result<(), String>>>,
    /// The work was done, and well.
    done: bool,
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

/// A row's height, so that `rows` of them leave the buttons in view on a screen with `free`
/// units from top to bottom.
fn row_height(rows: i32, free: i32) -> i32 {
    let rest = TITLE_BAR + CARD_Y + BUTTON_GAP + BUTTON_H + BOTTOM;
    ((free - rest) / rows.max(1)).clamp(LEAST_ROW_H, ROW_H)
}

fn button_y(rows: i32, row_h: i32) -> i32 {
    CARD_Y + rows * row_h + if rows == 0 { 0 } else { BUTTON_GAP }
}

/// The part of the main screen that the taskbar leaves free, in pixels.
fn free_area() -> RECT {
    let mut area = RECT::default();
    // SAFETY: for this question Windows writes one RECT to the place given.
    let known = unsafe {
        SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some((&raw mut area).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    if known.is_err() {
        let (w, h) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
        (area.right, area.bottom) = (w, h);
    }
    area
}

fn open(job: Job, class: PCWSTR, off_screen: bool) -> Option<HWND> {
    theme::reload();
    register(class);
    // Asked here, because inside the next part Windows scales the sizes of other screens.
    let screens = detect::screens().unwrap_or_default();
    let hwnd = with_main_screen_scale(|| {
        let dpi = sample::dpi();
        let (rows, free) = (if job == Job::Remove { 0 } else { ROWS }, free_area());
        let row_h = row_height(rows, (free.bottom - free.top) * 96 / dpi as i32);
        let hwnd = make_window(button_y(rows, row_h) + BUTTON_H + BOTTOM, class, dpi, free)?;
        let sheet = Sheet {
            off_screen,
            ..fill(hwnd, job, dpi, row_h, &screens)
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

fn make_window(height: i32, class: PCWSTR, dpi: u32, free: RECT) -> Option<HWND> {
    let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN;
    let mut rect = RECT {
        right: scale(WIDTH, dpi),
        bottom: scale(height, dpi),
        ..Default::default()
    };
    let _ = unsafe { AdjustWindowRectExForDpi(&mut rect, style, false, WINDOW_EX_STYLE(0), dpi) };
    let (w, h) = (rect.right - rect.left, rect.bottom - rect.top);
    let hwnd = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class,
            w!("DeskReplay"),
            style,
            (free.left + free.right - w) / 2,
            free.top + ((free.bottom - free.top - h) / 2).max(0),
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

/// Lays out the card: a row of words at the left with its control at the right.
struct Card<'a> {
    b: &'a Builder,
    row_h: i32,
    lines: Vec<Line>,
}

impl Card<'_> {
    /// Adds a row; returns the place for its control, `width` wide: its left and its middle.
    fn row(&mut self, title: &'static str, note: &str, width: i32) -> (i32, i32, i32) {
        let left = MARGIN + INNER - PAD - width;
        let middle = CARD_Y + self.lines.len() as i32 * self.row_h + self.row_h / 2;
        self.lines.push(Line {
            title,
            note: note.into(),
            right: left - PAD,
            folder: false,
        });
        (left, middle, width)
    }

    fn switch(&mut self, title: &'static str, note: &str, id: i32, on: bool) -> HWND {
        let place = self.row(title, note, SWITCH_W);
        let switch = self.b.toggle(place, id);
        // Not drawn, but read out by screen readers.
        ui::set_text(switch, title);
        look::set_on(switch, on);
        switch
    }

    fn choice<T: Copy + PartialEq>(
        &mut self,
        (title, note): (&'static str, &str),
        choices: &Choices<T>,
        value: T,
    ) -> HWND {
        let place = self.row(title, note, CONTROL_W);
        let combo = self.b.combo(place, ID_CHOICE);
        choices.show(combo, value);
        combo
    }

    /// Everything setup asks.
    fn ask(&mut self, s: &Settings, screen: (u32, u32), starts: bool) -> Asked {
        let (left, middle, width) = self.row("Save clips in", "", BUTTON_W);
        if let Some(line) = self.lines.last_mut() {
            line.folder = true;
        }
        let place = (left, middle - BUTTON_H / 2, width, BUTTON_H);
        let change_folder = self
            .b
            .owner(Kind::Standard, "Change…", place, ID_FOLDER, None);
        let smoother = "60 is smoother. 30 makes smaller files.";
        let voice = "Adds your voice to clips.";
        let ready = "Ready in the tray each time you sign in.";
        Asked {
            screen,
            change_folder,
            resolution: self.choice(("Resolution", ""), &RESOLUTION, s.max_height),
            frame_rate: self.choice(("Frame rate", smoother), &FRAME_RATE, s.fps),
            quality: self.choice(("Quality", ""), &QUALITY, s.quality),
            microphone: self.switch("Microphone", voice, ID_MICROPHONE, s.mic),
            start_with_windows: self.switch("Start with Windows", ready, ID_SWITCH, starts),
        }
    }
}

fn fill(hwnd: HWND, job: Job, dpi: u32, row_h: i32, screens: &[Screen]) -> Sheet {
    let places = Places::of_this_person();
    let updating = job != Job::Welcome && places.installed();
    let settings = Settings::load(&super::settings_path());
    let fonts = Fonts::new(dpi);
    let b = Builder {
        parent: hwnd,
        dpi,
        font: fonts.body,
    };
    let mut card = Card {
        b: &b,
        row_h,
        lines: Vec::new(),
    };
    let asked = (job != Job::Remove).then(|| {
        let screen = screen_size(screens, &settings);
        // A portable copy leaves nothing in Windows unless the person says so.
        let starts = match job {
            Job::Welcome => !portable::is_portable(),
            _ => switch_begins_on(&places),
        };
        card.ask(&settings, screen, starts)
    });
    let lines = card.lines;
    let says = Says::new(
        job,
        updating,
        &clips_folder(&settings),
        settings.keep_minutes,
    );
    let y = button_y(lines.len() as i32, row_h);
    let right = WIDTH - MARGIN - BUTTON_W;
    let button = |kind, text, (x, width), id| {
        let hwnd = b.owner(kind, text, (x, y, width, BUTTON_H), id, None);
        look::set_on_page(hwnd);
        hwnd
    };
    let place = (right - MAIN_W - 8, MAIN_W);
    let main = button(Kind::Primary, says.action, place, IDOK.0);
    let cancel = button(Kind::Standard, says.cancel, (right, BUTTON_W), IDCANCEL.0);
    let foot = match job {
        Job::Welcome => welcome_foot(&settings.save_hotkey.text(), portable::is_portable()),
        _ => format!("The app goes in {}", sample::folder_text(places.folder())),
    };
    let mut sheet = Sheet {
        hwnd,
        job,
        stage: Stage::Asking,
        says,
        dpi,
        fonts,
        icon: tray::icon(Light::Recording, scale(ICON, dpi)),
        lines,
        row_h,
        asked,
        main,
        cancel,
        settings,
        foot,
        result: None,
        done: false,
        off_screen: false,
        pictures: None,
    };
    sheet.write_notes();
    sheet
}

fn clips_folder(s: &Settings) -> PathBuf {
    s.clips_folder
        .clone()
        .unwrap_or_else(system::default_clips_folder)
}

// ---- What was chosen ----

impl Sheet {
    /// What is chosen in the window; none if it did not ask.
    fn answers(&self) -> Option<Answers> {
        let asked = self.asked.as_ref()?;
        Some(Answers {
            max_height: RESOLUTION.read(asked.resolution),
            fps: FRAME_RATE.read(asked.frame_rate),
            quality: QUALITY.read(asked.quality),
            mic: look::is_on(asked.microphone),
            clips_folder: self.settings.clips_folder.clone(),
        })
    }

    /// The notes that follow from the choices.
    fn write_notes(&mut self) {
        let (Some(answers), Some(asked)) = (self.answers(), &self.asked) else {
            return;
        };
        let s = answers.put_in(self.settings.clone());
        let notes = [
            (FOLDER_ROW, sample::folder_text(&clips_folder(&s))),
            (RESOLUTION_ROW, resolution_note(asked.screen, &s)),
            (QUALITY_ROW, size_note(asked.screen, &s)),
        ];
        for (row, note) in notes {
            if let Some(line) = self.lines.get_mut(row) {
                line.note = note;
            }
        }
    }
}

impl Sheet {
    fn controls(&self) -> Vec<HWND> {
        let asked = self.asked.iter().flat_map(|a| {
            [
                a.change_folder,
                a.resolution,
                a.frame_rate,
                a.quality,
                a.microphone,
                a.start_with_windows,
            ]
        });
        asked.chain([self.main, self.cancel]).collect()
    }
}

/// What the choices mean for the size of a clip, to the nearest 10 MB.
fn size_note(screen: (u32, u32), s: &Settings) -> String {
    let bits = u64::from(s.bitrate(output_size(screen, s.max_height)));
    let megabytes = (bits / 8 * u64::from(s.replay_seconds())) as f64 / (1024.0 * 1024.0);
    let rounded = (megabytes / 10.0).round().max(1.0) * 10.0;
    format!(
        "A {}-minute clip is up to about {rounded:.0} MB.",
        s.keep_minutes
    )
}

/// Something was chosen: the notes follow.
fn choice_made(hwnd: HWND) {
    with(Sheet::write_notes);
    let _ = unsafe { RedrawWindow(Some(hwnd), None, None, RDW_INVALIDATE) };
}

fn pick_folder(hwnd: HWND) {
    let Some(now) = with(|s| clips_folder(&s.settings)) else {
        return;
    };
    // The folder itself is made when installing; the picker starts in the nearest that exists.
    let start = now.ancestors().find(|p| p.is_dir()).unwrap_or(&now);
    let Some(picked) = system::pick_folder(hwnd, start) else {
        return;
    };
    with(|s| {
        s.settings.clips_folder = (picked != system::default_clips_folder()).then_some(picked);
    });
    choice_made(hwnd);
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

    fn area(&self, rect: Rect) -> Area {
        let r = self.rect(rect);
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        Area::new(r.left as f32, r.top as f32, w as f32, h as f32)
    }

    fn shapes(&self, c: &mut Canvas) {
        let t = theme::current();
        c.fill(t.page);
        let rows = self.lines.len() as i32;
        if rows == 0 {
            return;
        }
        let card = self.area((MARGIN, CARD_Y, INNER, rows * self.row_h));
        let radius = 6.0 * self.dpi as f32 / 96.0;
        c.framed(card, radius, t.card, t.card_border);
        for row in 1..rows {
            let y = CARD_Y + row * self.row_h;
            let line = self.area((MARGIN + 1, y, INNER - 2, 1));
            c.rounded(Area { h: 1.0, ..line }, 0.0, t.divider);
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
        for (row, line) in self.lines.iter().enumerate() {
            let top = CARD_Y + row as i32 * self.row_h + (self.row_h - 40) / 2;
            let (x, width) = (MARGIN + PAD, line.right - MARGIN - PAD);
            draw(f.body, t.text, (x, top, width, 20), line.title, look::LEFT);
            let format = if line.folder { look::PATH } else { look::LEFT };
            let place = (x, top + 20, width, 20);
            draw(f.small, t.text_soft, place, &line.note, format);
        }
        let rows = self.lines.len() as i32;
        if rows > 0 {
            let y = CARD_Y + rows * self.row_h + PLACE_GAP;
            let place = (MARGIN, y, INNER, 20);
            draw(f.small, t.text_soft, place, &self.foot, look::PATH);
        }
        if self.stage == Stage::Working {
            let line = (MARGIN, button_y(rows, self.row_h), INNER / 2, BUTTON_H);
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
        (s.hwnd, s.main, s.controls())
    }) else {
        return;
    };
    combo::close();
    for control in controls {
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
        let asked = sheet.asked.as_ref();
        let start_with_windows = asked.is_some_and(|a| look::is_on(a.start_with_windows));
        let answers = sheet.answers();
        let (job, window) = (sheet.job, sheet.hwnd.0 as isize);
        std::thread::spawn(move || {
            use_window_com();
            let places = Places::of_this_person();
            let done = match (job, &answers) {
                (Job::Remove, _) => install::remove(&places),
                (Job::Welcome, Some(answers)) => install::begin(start_with_windows, answers),
                _ => install::install(&places, start_with_windows, answers.as_ref()),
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
        // The app goes on in this same program once the window has closed.
        (Ok(()), Job::Welcome) => Ok(()),
        (Ok(()), _) => install::launch(&Places::of_this_person().program, quiet)
            .map_err(|e| format!("DeskReplay is installed, but it did not start: {e}")),
        (failed, _) => failed,
    };
    match done {
        Ok(()) => {
            with(|s| s.done = true);
            close(hwnd);
        }
        Err(why) => {
            set_stage(Stage::Asking);
            ui::tell(hwnd, "DeskReplay", &why);
        }
    }
}

fn show_removed() {
    let buttons = with(|s| {
        s.says = Says::removed(&clips_folder(&s.settings));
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

fn on_click(hwnd: HWND, id: i32, control: HWND) {
    let cancel = with(|s| s.cancel).unwrap_or_default();
    // Enter arrives as the main button wherever the focus is.
    let on_cancel = !cancel.is_invalid() && unsafe { GetFocus() } == cancel;
    match id {
        ID_SWITCH | ID_MICROPHONE => look::flip(control),
        ID_CHOICE => combo::toggle(control),
        ID_FOLDER => pick_folder(hwnd),
        _ if id == IDCANCEL.0 || on_cancel => try_to_close(hwnd),
        _ if id == IDOK.0 => act(),
        _ => {}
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
            match code {
                BN_CLICKED => on_click(hwnd, id, HWND(lparam.0 as *mut _)),
                ui::CHANGED => choice_made(hwnd),
                _ => {}
            }
        }
        WM_DONE => work_done(hwnd),
        WM_TIMER if wparam.0 == PICTURE_TIMER => take_picture(hwnd),
        WM_SETTINGCHANGE | WM_SYSCOLORCHANGE | WM_THEMECHANGED if theme::reload() => {
            theme::style_window(hwnd, &theme::current());
            let all = RDW_INVALIDATE | RDW_ALLCHILDREN;
            let _ = unsafe { RedrawWindow(Some(hwnd), None, None, all) };
        }
        WM_ACTIVATE if (wparam.0 & 0xFFFF) as u32 == WA_INACTIVE => combo::close(),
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
        for says in [Says::new(Job::Remove, true, clips, 2), Says::removed(clips)] {
            assert!(says.words.contains(r"F:\Clips"), "{}", says.words);
        }
    }

    #[test]
    fn a_second_setup_is_an_update() {
        let clips = Path::new("");
        assert_eq!(Says::new(Job::Install, false, clips, 2).action, "Install");
        assert_eq!(Says::new(Job::Install, true, clips, 2).action, "Update");
    }

    #[test]
    fn the_window_has_room_for_every_row_and_each_note_is_in_its_own() {
        // With no window to be in, no control is made, but the rows are the same.
        let b = Builder {
            parent: HWND::default(),
            dpi: 96,
            font: Default::default(),
        };
        let mut card = Card {
            b: &b,
            row_h: ROW_H,
            lines: Vec::new(),
        };
        card.ask(&Settings::default(), (1920, 1080), true);
        assert_eq!(card.lines.len() as i32, ROWS);
        let title = |row: usize| card.lines[row].title;
        assert_eq!(title(FOLDER_ROW), "Save clips in");
        assert_eq!(title(RESOLUTION_ROW), "Resolution");
        assert_eq!(title(QUALITY_ROW), "Quality");
    }

    #[test]
    fn setup_names_the_length_that_is_kept() {
        for job in [Job::Install, Job::Welcome] {
            let words = |m| Says::new(job, false, Path::new(""), m).words;
            assert!(words(2).contains("the last 2 minutes."));
            assert!(words(1).contains("the last minute."));
        }
    }

    #[test]
    fn the_welcome_says_what_is_recorded_before_it_starts() {
        let says = Says::new(Job::Welcome, false, Path::new(""), 2);
        assert!(says.words.contains("records your screen and sound"));
        assert!(says.words.contains("nothing is sent anywhere"));
        assert_eq!(says.action, "Start recording");
        assert_eq!(says.cancel, "Not now");
    }

    #[test]
    fn the_portable_welcome_says_where_its_files_are() {
        let foot = welcome_foot("Alt+F10", true);
        assert!(foot.starts_with("Alt+F10 saves a clip. "));
        assert!(foot.contains("“data” folder beside the program"));
        assert!(welcome_foot("Alt+F10", false).contains("yellow frame"));
    }

    #[test]
    fn the_buttons_stay_in_view_on_small_screens() {
        // 1080p at 125% and 175%, and 1366×768 at 100% and 125%, less the taskbar.
        for free in [825, 589, 720, 576] {
            let row_h = row_height(ROWS, free);
            let height = button_y(ROWS, row_h) + BUTTON_H + BOTTOM;
            assert!(
                height + TITLE_BAR <= free + BUTTON_GAP,
                "{height} of {free}"
            );
        }
        assert_eq!(row_height(ROWS, 825), ROW_H);
    }

    #[test]
    fn a_better_picture_makes_a_bigger_clip() {
        let best = Settings::default();
        let note = size_note((1920, 1080), &best);
        assert_eq!(note, "A 2-minute clip is up to about 290 MB.");
        let small = Settings {
            max_height: 720,
            fps: 30,
            ..best
        };
        let note = size_note((1920, 1080), &small);
        assert_eq!(note, "A 2-minute clip is up to about 90 MB.");
    }
}
