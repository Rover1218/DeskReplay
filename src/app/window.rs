//! The main window, in the style of Windows 11's Settings: a side menu of pages, with the
//! state and the save button on Home. Its controls are Windows' own; everything around them
//! is drawn by `scene`. It is only built while open, so it costs no memory the rest of the
//! time.

use std::path::PathBuf;

use deskreplay::library::{self, ClipFile, length_text, size_text};
use deskreplay::plan::{Chip, Method, Plan, Screen};
use deskreplay::settings::{
    CaptureChoice, ChipChoice, FPS_CHOICES, HEIGHT_CHOICES, KEEP_CHOICES, MAX_MIC_VOLUME,
    MAX_SYSTEM_VOLUME, Quality, Settings,
};
use deskreplay::win::audio::Device;
use windows::Win32::Foundation::{COLORREF, HWND, RECT};
use windows::Win32::Graphics::Dwm::{DWMWA_CAPTION_COLOR, DwmSetWindowAttribute};
use windows::Win32::Graphics::Gdi::HBRUSH;
use windows::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForSystem};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

use super::engine::{Engine, Status};
use super::look::{self, Fonts, Kind, scale};
use super::scene::{
    self, At, CARD_GAP, CLIP_BUTTONS_Y, CLIPS, CLIPS_HEADING, Card, Footer, HEADING_H, HEIGHT,
    HERO, LIST, NAV_W, PAD, Page, ROW_H, Row, SIDE_W, SIDE_X, TOP, Tone, W, WIDTH, X,
};
use super::ui::{self, Align, Builder, List};

pub const WM_REPORT: u32 = WM_APP + 10;

pub const PAGE_HOME: usize = 0;
pub const PAGE_VIDEO: usize = 1;
pub const PAGE_SOUND: usize = 2;
pub const PAGE_KEYS: usize = 3;
pub const PAGE_SAVING: usize = 4;
pub const PAGE_PC: usize = 5;
/// The side menu: names and icons from the Segoe icon font.
const NAV: [(&str, char); 6] = [
    ("Home", '\u{E80F}'),
    ("Video", '\u{E714}'),
    ("Sound", '\u{E767}'),
    ("Hotkeys", '\u{E765}'),
    ("Saving", '\u{E8B7}'),
    ("This PC", '\u{E7F4}'),
];
const QUIT_GLYPH: char = '\u{E7E8}';
const FOLDER_GLYPH: char = '\u{E838}';

pub const ID_SAVE: i32 = 1001;
pub const ID_PAUSE: i32 = 1010;
/// The side menu's items: one id per page, from this one.
pub const ID_NAV: i32 = 1020;
pub const ID_LIST: i32 = 1100;
pub const ID_PLAY: i32 = 1101;
pub const ID_SHOW: i32 = 1102;
pub const ID_RENAME: i32 = 1103;
pub const ID_DELETE: i32 = 1104;
pub const ID_OPEN_FOLDER: i32 = 1105;
pub const ID_SLIDER_SYSTEM: i32 = 1301;
pub const ID_SLIDER_MIC: i32 = 1304;
pub const ID_FOLDER_CHANGE: i32 = 1404;
pub const ID_FOLDER_OPEN: i32 = 1405;
pub const ID_REFRESH: i32 = 1501;
pub const ID_APPLY: i32 = 1600;
pub const ID_UNDO: i32 = 1601;
pub const ID_QUIT: i32 = 1602;
/// Any setting control; changes to it offer Apply.
pub const ID_SETTING: i32 = 1700;

const COMBO_W: i32 = 320;
const TOGGLE_W: i32 = 110;
const SLIDER_W: i32 = 240;
const FIELD_W: i32 = 200;

/// Rows whose notes or looks follow the choices.
const CHIP_ROW: At = (PAGE_VIDEO, 0, 1);
const CAPTURE_ROW: At = (PAGE_VIDEO, 0, 2);
const QUALITY_ROW: At = (PAGE_VIDEO, 0, 5);
const SYSTEM_VOLUME_ROW: At = (PAGE_SOUND, 0, 1);
const MIC_DEVICE_ROW: At = (PAGE_SOUND, 1, 1);
const MIC_VOLUME_ROW: At = (PAGE_SOUND, 1, 2);
const SAVE_KEY_ROW: At = (PAGE_KEYS, 0, 0);
const LENGTH_ROW: At = (PAGE_SAVING, 0, 0);
const FOLDER_ROW: At = (PAGE_SAVING, 0, 1);

const KEYS_TIP: &str = "Click a box, then press the keys. Each needs Ctrl, Shift or Alt, so the \
                        key still works everywhere else.";

/// What the window needs to know about the PC to offer choices.
pub struct Choices {
    pub screens: Vec<Screen>,
    pub chips: Vec<Chip>,
    pub mics: Vec<Device>,
    pub speakers: Option<String>,
}

struct Home {
    save: HWND,
    pause: HWND,
    clip_buttons: Vec<HWND>,
}

struct Video {
    screen: HWND,
    chip: HWND,
    capture: HWND,
    height: HWND,
    fps: HWND,
    quality: HWND,
    cursor: HWND,
}

struct Sound {
    system: HWND,
    system_volume: HWND,
    mic: HWND,
    mic_device: HWND,
    mic_volume: HWND,
}

struct Keys {
    save: HWND,
    pause: HWND,
    mic: HWND,
}

struct Saving {
    keep: HWND,
    name_app: HWND,
    folder_game: HWND,
    notify: HWND,
    sound: HWND,
    autostart: HWND,
}

pub struct MainWindow {
    pub hwnd: HWND,
    nav: Vec<HWND>,
    /// The controls of each page, shown only with it.
    pages: Vec<Vec<HWND>>,
    home: Home,
    pub list: List,
    pub clips: Vec<ClipFile>,
    video: Video,
    screens: Vec<Screen>,
    chips: Vec<Chip>,
    sound: Sound,
    mics: Vec<Device>,
    keys: Keys,
    saving: Saving,
    pub folder: Option<PathBuf>,
    pub report: HWND,
    /// Undo and Apply, in the bar that shows when there are changes.
    bar: [HWND; 2],
}

const CLASS: windows::core::PCWSTR = w!("DeskReplay.Window");

/// Registers the window's class, with its title-bar and taskbar icons.
pub fn register(proc: WNDPROC, small: Option<HICON>, big: Option<HICON>) {
    let class = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: proc,
        hIcon: big.unwrap_or_default(),
        hIconSm: small.unwrap_or_default(),
        hCursor: unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default(),
        // Everything is painted by `scene`.
        hbrBackground: HBRUSH::default(),
        lpszClassName: CLASS,
        ..Default::default()
    };
    unsafe { RegisterClassExW(&class) };
}

fn choices<T: Copy + PartialEq>(list: &[T], value: T) -> usize {
    list.iter().position(|v| *v == value).unwrap_or(0)
}

fn minutes(m: u32) -> String {
    format!("{m} min")
}

/// How full the replay is: the part of the bar, and the words for it.
pub fn replay_amount(kept_seconds: u64, length_seconds: u64) -> (f32, String) {
    let kept = kept_seconds.min(length_seconds);
    let filled = if length_seconds == 0 {
        0.0
    } else {
        kept as f32 / length_seconds as f32
    };
    let words = format!(
        "{} of {}",
        length_text(kept as f64),
        length_text(length_seconds as f64)
    );
    (filled, words)
}

/// Lays out a page's cards of settings, top to bottom.
struct Stack {
    y: i32,
    cards: Vec<Card>,
}

impl Stack {
    fn new() -> Self {
        Self {
            y: TOP,
            cards: Vec::new(),
        }
    }

    /// Adds a card of rows, each a title and a note.
    fn card(&mut self, heading: Option<&str>, rows: &[(&str, &str)]) {
        if !self.cards.is_empty() {
            self.y += CARD_GAP;
        }
        let heading = heading.map(|text| {
            let y = self.y;
            self.y += HEADING_H;
            (text.to_string(), y)
        });
        let top = self.y;
        let rows: Vec<Row> = rows
            .iter()
            .enumerate()
            .map(|(i, (title, note))| Row::new(top + i as i32 * ROW_H, title, note))
            .collect();
        let height = rows.len() as i32 * ROW_H;
        self.cards.push(Card {
            heading,
            area: (X, top, W, height),
            rows,
        });
        self.y = top + height;
    }

    /// Makes room at the right of the last card's row for a control `width` wide; returns
    /// its left edge and the row's middle. A row that is not there gets the next free line.
    fn control(&mut self, row: usize, width: i32) -> (i32, i32) {
        let left = X + W - PAD - width;
        match self.row(row) {
            Some(row) => {
                row.text_right = left - PAD;
                (left, row.top + ROW_H / 2)
            }
            None => (left, self.y + ROW_H / 2),
        }
    }

    /// Like `control`, and draws a field box around it; returns the same.
    fn field(&mut self, row: usize, width: i32) -> (i32, i32) {
        let (left, middle) = self.control(row, width);
        if let Some(row) = self.row(row) {
            row.field = Some((left, middle - 16, width, 32));
        }
        (left, middle)
    }

    fn row(&mut self, row: usize) -> Option<&mut Row> {
        self.cards.last_mut()?.rows.get_mut(row)
    }

    /// The words under the cards.
    fn footer(&self, text: &str, height: i32) -> Footer {
        Footer {
            area: (X + 2, self.y + 12, W - 4, height),
            text: text.to_string(),
            warning: false,
        }
    }

    fn page(self, title: &'static str, footer: Option<Footer>) -> Page {
        Page {
            title,
            cards: self.cards,
            footer,
            settings: true,
        }
    }
}

fn make_window(dpi: u32) -> Option<HWND> {
    let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN;
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: scale(WIDTH, dpi),
        bottom: scale(HEIGHT, dpi),
    };
    unsafe {
        let _ = AdjustWindowRectExForDpi(&mut rect, style, false, WINDOW_EX_STYLE(0), dpi);
    }
    let (w, h) = (rect.right - rect.left, rect.bottom - rect.top);
    let (sw, sh) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
    let hwnd = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            CLASS,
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
    // The title bar takes the page's colour (Windows 11; older Windows ignores this).
    let colour = COLORREF(look::PAGE.colorref());
    let _ = unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_CAPTION_COLOR,
            (&raw const colour).cast(),
            size_of::<COLORREF>() as u32,
        )
    };
    Some(hwnd)
}

fn create_nav(b: &Builder) -> Vec<HWND> {
    let mut nav: Vec<HWND> = NAV
        .iter()
        .enumerate()
        .map(|(i, (name, glyph))| {
            let rect = (12, 70 + i as i32 * 40, NAV_W - 24, 36);
            b.owner(Kind::Nav, name, rect, ID_NAV + i as i32, Some(*glyph))
        })
        .collect();
    let quit = (12, HEIGHT - 56, NAV_W - 24, 36);
    nav.push(b.owner(
        Kind::Subtle,
        "Quit DeskReplay",
        quit,
        ID_QUIT,
        Some(QUIT_GLYPH),
    ));
    nav
}

fn create_home(b: &Builder) -> (Home, List, Page, Vec<HWND>) {
    let save = b.owner(
        Kind::Primary,
        "Save the replay",
        (SIDE_X, TOP + 32, SIDE_W, 44),
        ID_SAVE,
        None,
    );
    let pause = b.owner(
        Kind::Standard,
        "Pause",
        (SIDE_X, TOP + 88, SIDE_W, 34),
        ID_PAUSE,
        None,
    );
    let open = (X + W - 148, CLIPS_HEADING.1, 148, CLIPS_HEADING.3);
    let open = b.owner(
        Kind::Subtle,
        "Open folder",
        open,
        ID_OPEN_FOLDER,
        Some(FOLDER_GLYPH),
    );
    let list = List::create(
        b,
        LIST,
        ID_LIST,
        &[
            ("Name", 262, Align::Left),
            ("Folder", 110, Align::Left),
            ("Length", 64, Align::Right),
            ("Size", 76, Align::Right),
            ("Saved", 132, Align::Right),
        ],
    );
    let buttons = [
        ("Play", 88, ID_PLAY),
        ("Show in folder", 128, ID_SHOW),
        ("Rename", 96, ID_RENAME),
        ("Delete", 96, ID_DELETE),
    ];
    let mut x = X + PAD;
    let clip_buttons: Vec<HWND> = buttons
        .iter()
        .map(|(text, width, id)| {
            let button = b.owner(
                Kind::Standard,
                text,
                (x, CLIP_BUTTONS_Y, *width, 34),
                *id,
                None,
            );
            x += width + 8;
            button
        })
        .collect();
    let mut controls = vec![save, pause, open, list.0];
    controls.extend(&clip_buttons);
    let card = |area| Card {
        heading: None,
        area,
        rows: Vec::new(),
    };
    let page = Page {
        title: "Home",
        cards: vec![card(HERO), card(CLIPS)],
        footer: None,
        settings: false,
    };
    let home = Home {
        save,
        pause,
        clip_buttons,
    };
    (home, list, page, controls)
}

fn create_video(b: &Builder, two_chips: bool) -> (Video, Page, Vec<HWND>) {
    let chip_note = if two_chips {
        "Saves battery by using the desktop chip until a game runs."
    } else {
        "The chip that makes the video."
    };
    let mut stack = Stack::new();
    stack.card(
        None,
        &[
            ("Screen", "The screen that is recorded."),
            ("Recording chip", chip_note),
            ("How to capture", ""),
            ("Resolution", "Smaller pictures make smaller clips."),
            ("Frame rate", "Pictures a second in each clip."),
            ("Quality", ""),
            ("Mouse pointer", "Shows the pointer in clips."),
        ],
    );
    let mut combo = |row: usize| {
        let (x, middle) = stack.control(row, COMBO_W);
        b.combo((x, middle, COMBO_W), 460, ID_SETTING)
    };
    let (screen, chip, capture, height, fps, quality) =
        (combo(0), combo(1), combo(2), combo(3), combo(4), combo(5));
    let (x, middle) = stack.control(6, TOGGLE_W);
    let cursor = b.toggle((x, middle - 16, TOGGLE_W, 32), ID_SETTING);
    let video = Video {
        screen,
        chip,
        capture,
        height,
        fps,
        quality,
        cursor,
    };
    let controls = vec![screen, chip, capture, height, fps, quality, cursor];
    (video, stack.page("Video", None), controls)
}

fn create_sound(b: &Builder, speakers: Option<&str>) -> (Sound, Page, Vec<HWND>) {
    let plays_on = format!("Plays on: {}", speakers.unwrap_or("no speakers found"));
    let mut stack = Stack::new();
    stack.card(
        Some("PC sound"),
        &[("Record what the PC plays", &plays_on), ("Volume", "")],
    );
    let (x, middle) = stack.control(0, TOGGLE_W);
    let system = b.toggle((x, middle - 16, TOGGLE_W, 32), ID_SETTING);
    let (x, middle) = stack.control(1, SLIDER_W);
    let slider = (x, middle - 16, SLIDER_W, 32);
    let system_volume = b.slider(slider, ID_SLIDER_SYSTEM, MAX_SYSTEM_VOLUME);
    stack.card(
        Some("Microphone"),
        &[
            (
                "Record my microphone",
                "The mute hotkey silences it in clips.",
            ),
            ("Microphone", "Windows' default, or one you choose."),
            ("Volume", ""),
        ],
    );
    let (x, middle) = stack.control(0, TOGGLE_W);
    let mic = b.toggle((x, middle - 16, TOGGLE_W, 32), ID_SETTING);
    let (x, middle) = stack.control(1, COMBO_W);
    let mic_device = b.combo((x, middle, COMBO_W), 460, ID_SETTING);
    let (x, middle) = stack.control(2, SLIDER_W);
    let slider = (x, middle - 16, SLIDER_W, 32);
    let mic_volume = b.slider(slider, ID_SLIDER_MIC, MAX_MIC_VOLUME);
    let footer = stack.footer(
        "PC sound and the microphone are mixed into one sound track.",
        40,
    );
    let sound = Sound {
        system,
        system_volume,
        mic,
        mic_device,
        mic_volume,
    };
    let controls = vec![system, system_volume, mic, mic_device, mic_volume];
    (sound, stack.page("Sound", Some(footer)), controls)
}

fn create_keys(b: &Builder) -> (Keys, Page, Vec<HWND>) {
    let mut stack = Stack::new();
    stack.card(
        None,
        &[
            ("Save the replay", ""),
            ("Pause or resume", "Stops recording until pressed again."),
            ("Mute the microphone", "Silences the microphone in clips."),
        ],
    );
    let mut boxes = Vec::new();
    for row in 0..3 {
        let (x, middle) = stack.field(row, FIELD_W);
        boxes.push(b.hotkey((x + 10, middle - 10, FIELD_W - 20, 20), ID_SETTING));
    }
    let footer = stack.footer(KEYS_TIP, 60);
    let keys = Keys {
        save: boxes[0],
        pause: boxes[1],
        mic: boxes[2],
    };
    (keys, stack.page("Hotkeys", Some(footer)), boxes)
}

fn create_saving(b: &Builder) -> (Saving, Page, Vec<HWND>) {
    let mut stack = Stack::new();
    stack.card(
        Some("Replay and clips"),
        &[
            ("Replay length", ""),
            ("Clips folder", ""),
            (
                "Name clips after the app in front",
                "Such as \u{201C}VALORANT 2026-12-18 21-04-11\u{201D}.",
            ),
            (
                "A folder for each game",
                "Clips from anything else go in \u{201C}Desktop\u{201D}.",
            ),
        ],
    );
    let (x, middle) = stack.control(0, 160);
    let keep = b.combo((x, middle, 160), 160, ID_SETTING);
    let (x, middle) = stack.control(1, 96 + 8 + 80);
    let change = b.owner(
        Kind::Standard,
        "Change…",
        (x, middle - 16, 96, 32),
        ID_FOLDER_CHANGE,
        None,
    );
    let open = b.owner(
        Kind::Standard,
        "Open",
        (x + 104, middle - 16, 80, 32),
        ID_FOLDER_OPEN,
        None,
    );
    stack.cards[0].rows[1].path = true;
    let toggle = |stack: &mut Stack, row: usize| {
        let (x, middle) = stack.control(row, TOGGLE_W);
        b.toggle((x, middle - 16, TOGGLE_W, 32), ID_SETTING)
    };
    let name_app = toggle(&mut stack, 2);
    let folder_game = toggle(&mut stack, 3);
    stack.card(
        Some("Notifications and startup"),
        &[
            ("Show a notification", "When a clip is saved."),
            ("Play a sound", "A short sound when a clip is saved."),
            ("Start with Windows", "In the background, when you sign in."),
        ],
    );
    let notify = toggle(&mut stack, 0);
    let sound = toggle(&mut stack, 1);
    let autostart = toggle(&mut stack, 2);
    let saving = Saving {
        keep,
        name_app,
        folder_game,
        notify,
        sound,
        autostart,
    };
    let controls = vec![
        keep,
        change,
        open,
        name_app,
        folder_game,
        notify,
        sound,
        autostart,
    ];
    (saving, stack.page("Saving", None), controls)
}

fn create_pc(b: &Builder) -> (HWND, Page, Vec<HWND>) {
    let area = (X, TOP, W, HEIGHT - 24 - TOP);
    let style = ES_MULTILINE as u32 | ES_READONLY as u32 | WS_VSCROLL.0 | ES_AUTOVSCROLL as u32;
    let report_area = (X + PAD, TOP + 14, W - 2 * PAD, area.3 - 14 - 62);
    let report = b.add(w!("EDIT"), "Looking at this PC…", style, 0, report_area, 0);
    let y = TOP + area.3 - 14 - 34;
    let refresh = b.owner(
        Kind::Standard,
        "Look again",
        (X + PAD, y, 128, 34),
        ID_REFRESH,
        None,
    );
    let page = Page {
        title: "This PC",
        cards: vec![Card {
            heading: None,
            area,
            rows: Vec::new(),
        }],
        footer: None,
        settings: false,
    };
    (report, page, vec![report, refresh])
}

fn create_bar(b: &Builder) -> [HWND; 2] {
    let (x, y, w, h) = scene::BAR;
    let top = y + (h - 34) / 2;
    let apply = (x + w - PAD - 96, top, 96, 34);
    let undo = (apply.0 - 8 - 96, top, 96, 34);
    [
        b.owner(Kind::Standard, "Undo", undo, ID_UNDO, None),
        b.owner(Kind::Primary, "Apply", apply, ID_APPLY, None),
    ]
}

/// Whether the main screen is on one chip and games run on another.
fn has_two_chips(screens: &[Screen], chips: &[Chip]) -> bool {
    let game = chips.iter().find(|c| c.game);
    let desktop = screens
        .iter()
        .find(|s| s.primary)
        .and_then(|s| chips.iter().find(|c| c.id == s.chip));
    matches!((desktop, game), (Some(d), Some(g)) if d.id != g.id)
}

impl MainWindow {
    pub fn create(settings: &Settings, found: Choices) -> Option<Self> {
        let dpi = unsafe { GetDpiForSystem() };
        let hwnd = make_window(dpi)?;
        let fonts = Fonts::new(dpi);
        let b = Builder {
            parent: hwnd,
            dpi,
            font: fonts.body,
        };
        let nav = create_nav(&b);
        let two_chips = has_two_chips(&found.screens, &found.chips);
        let (home, list, home_page, home_controls) = create_home(&b);
        let (video, video_page, video_controls) = create_video(&b, two_chips);
        let (sound, sound_page, sound_controls) = create_sound(&b, found.speakers.as_deref());
        let (keys, keys_page, keys_controls) = create_keys(&b);
        let (saving, saving_page, saving_controls) = create_saving(&b);
        let (report, pc_page, pc_controls) = create_pc(&b);
        let bar = create_bar(&b);
        let pages = vec![
            home_page,
            video_page,
            sound_page,
            keys_page,
            saving_page,
            pc_page,
        ];
        scene::install(Some(scene::Scene::new(hwnd, dpi, fonts, pages)));
        let mut window = Self {
            hwnd,
            nav,
            pages: vec![
                home_controls,
                video_controls,
                sound_controls,
                keys_controls,
                saving_controls,
                pc_controls,
            ],
            home,
            list,
            clips: Vec::new(),
            video,
            screens: found.screens,
            chips: found.chips,
            sound,
            mics: found.mics,
            keys,
            saving,
            folder: settings.clips_folder.clone(),
            report,
            bar,
        };
        window.load(settings);
        window.show_page(PAGE_HOME);
        Some(window)
    }

    pub fn show_page(&self, page: usize) {
        scene::set_page(page);
        for (i, item) in self.nav.iter().enumerate() {
            look::set_on(*item, i == page);
        }
        for (i, controls) in self.pages.iter().enumerate() {
            for control in controls {
                ui::show(*control, i == page);
            }
        }
        if page == PAGE_HOME {
            ui::show(self.list.0, !self.clips.is_empty());
        }
        self.show_bar(scene::bar_shown());
    }

    fn show_bar(&self, shown: bool) {
        for button in self.bar {
            ui::show(button, shown);
        }
    }

    pub fn page(&self) -> usize {
        scene::page()
    }

    pub fn select_page(&self, page: usize) {
        self.show_page(page);
    }

    fn chip_choice_names(&self) -> Vec<String> {
        let game = self.chips.iter().find(|c| c.game);
        let desktop = self
            .screens
            .iter()
            .find(|s| s.primary)
            .and_then(|s| self.chips.iter().find(|c| c.id == s.chip));
        fn name(chip: Option<&Chip>) -> &str {
            chip.map_or("none found", |c| c.name.as_str())
        }
        vec![
            "Automatic (recommended)".into(),
            format!("Desktop chip: {}", name(desktop)),
            format!("Game chip: {}", name(game)),
        ]
    }

    /// A screen or microphone that was chosen but is not there now stays in the list, so
    /// applying other changes does not quietly replace the choice.
    fn keep_missing_choices(&mut self, s: &Settings) {
        if let Some(id) = &s.mic_device
            && !self.mics.iter().any(|d| &d.id == id)
        {
            let name = "The chosen microphone (not plugged in now)".to_string();
            self.mics.push(Device {
                id: id.clone(),
                name,
            });
        }
        if let Some(device) = &s.screen
            && !self.screens.iter().any(|x| &x.device == device)
            && let Some(main) = self.screens.iter().find(|x| x.primary).cloned()
        {
            let name = "The chosen screen (not connected now)".to_string();
            self.screens.push(Screen {
                device: device.clone(),
                name,
                primary: false,
                ..main
            });
        }
    }

    /// Shows `settings` in the controls.
    pub fn load(&mut self, s: &Settings) {
        self.keep_missing_choices(s);
        self.load_video(s);
        let v = &self.sound;
        look::set_on(v.system, s.system_sound);
        ui::set_slider(v.system_volume, s.system_volume);
        look::set_on(v.mic, s.mic);
        let mut mics = vec!["Windows default microphone".to_string()];
        mics.extend(self.mics.iter().map(|d| d.name.clone()));
        let mic = s
            .mic_device
            .as_ref()
            .and_then(|id| self.mics.iter().position(|d| &d.id == id))
            .map_or(0, |i| i + 1);
        ui::fill_combo(v.mic_device, &mics, mic);
        ui::set_slider(v.mic_volume, s.mic_volume);

        ui::set_hotkey(self.keys.save, s.save_hotkey);
        ui::set_hotkey(self.keys.pause, s.pause_hotkey);
        ui::set_hotkey(self.keys.mic, s.mic_hotkey);
        let v = &self.saving;
        let keeps: Vec<String> = KEEP_CHOICES.iter().map(|m| minutes(*m)).collect();
        ui::fill_combo(v.keep, &keeps, choices(&KEEP_CHOICES, s.keep_minutes));
        look::set_on(v.name_app, s.name_after_app);
        look::set_on(v.folder_game, s.folder_per_game);
        look::set_on(v.notify, s.notify);
        look::set_on(v.sound, s.save_sound);
        look::set_on(v.autostart, s.start_with_windows);
        self.folder = s.clips_folder.clone();
        self.refresh_derived(s);
        self.set_dirty(false);
    }

    fn load_video(&self, s: &Settings) {
        let v = &self.video;
        let screens: Vec<String> = self
            .screens
            .iter()
            .map(|x| {
                let main = if x.primary { ", main screen" } else { "" };
                format!(
                    "{}: {}×{}, {} Hz{main}",
                    x.name, x.size.0, x.size.1, x.refresh
                )
            })
            .collect();
        let screen = self
            .screens
            .iter()
            .position(|x| s.screen.as_ref() == Some(&x.device));
        let main = self.screens.iter().position(|x| x.primary).unwrap_or(0);
        ui::fill_combo(v.screen, &screens, screen.unwrap_or(main));
        let chip = choices(
            &[ChipChoice::Auto, ChipChoice::Desktop, ChipChoice::Game],
            s.chip,
        );
        ui::fill_combo(v.chip, &self.chip_choice_names(), chip);
        let capture = choices(
            &[
                CaptureChoice::Auto,
                CaptureChoice::Wgc,
                CaptureChoice::Duplication,
            ],
            s.capture,
        );
        let capture_names = [
            "Automatic (recommended)",
            "Windows Graphics Capture",
            "Desktop Duplication",
        ];
        ui::fill_combo(v.capture, &capture_names.map(String::from), capture);
        let heights: Vec<String> = HEIGHT_CHOICES
            .iter()
            .map(|h| {
                if *h == 0 {
                    "Same as the screen".into()
                } else {
                    format!("{h}p")
                }
            })
            .collect();
        ui::fill_combo(v.height, &heights, choices(&HEIGHT_CHOICES, s.max_height));
        let rates: Vec<String> = FPS_CHOICES
            .iter()
            .rev()
            .map(|f| format!("{f} FPS"))
            .collect();
        let fps_order: Vec<u32> = FPS_CHOICES.iter().rev().copied().collect();
        ui::fill_combo(v.fps, &rates, choices(&fps_order, s.fps));
        let qualities = ["High", "Medium", "Low"].map(String::from);
        ui::fill_combo(
            v.quality,
            &qualities,
            choices(&[Quality::High, Quality::Medium, Quality::Low], s.quality),
        );
        look::set_on(v.cursor, s.show_cursor);
    }

    /// Reads the controls into settings, starting from `base` for anything not shown.
    pub fn read(&self, base: &Settings) -> Settings {
        let fps_order: Vec<u32> = FPS_CHOICES.iter().rev().copied().collect();
        let (v, sound, saving) = (&self.video, &self.sound, &self.saving);
        let mic = ui::combo_index(sound.mic_device);
        Settings {
            // The main screen stays "the main screen" rather than one named screen.
            screen: self
                .screens
                .get(ui::combo_index(v.screen))
                .filter(|s| !(s.primary && base.screen.is_none()))
                .map(|s| s.device.clone()),
            chip: [ChipChoice::Auto, ChipChoice::Desktop, ChipChoice::Game]
                [ui::combo_index(v.chip).min(2)],
            capture: [
                CaptureChoice::Auto,
                CaptureChoice::Wgc,
                CaptureChoice::Duplication,
            ][ui::combo_index(v.capture).min(2)],
            max_height: HEIGHT_CHOICES[ui::combo_index(v.height).min(HEIGHT_CHOICES.len() - 1)],
            fps: fps_order[ui::combo_index(v.fps).min(fps_order.len() - 1)],
            quality: [Quality::High, Quality::Medium, Quality::Low]
                [ui::combo_index(v.quality).min(2)],
            keep_minutes: KEEP_CHOICES[ui::combo_index(saving.keep).min(KEEP_CHOICES.len() - 1)],
            show_cursor: look::is_on(v.cursor),
            system_sound: look::is_on(sound.system),
            system_volume: ui::slider(sound.system_volume),
            mic: look::is_on(sound.mic),
            mic_device: if mic == 0 {
                None
            } else {
                self.mics.get(mic - 1).map(|d| d.id.clone())
            },
            mic_volume: ui::slider(sound.mic_volume),
            clips_folder: self.folder.clone(),
            name_after_app: look::is_on(saving.name_app),
            folder_per_game: look::is_on(saving.folder_game),
            save_hotkey: ui::hotkey(self.keys.save),
            pause_hotkey: ui::hotkey(self.keys.pause),
            mic_hotkey: ui::hotkey(self.keys.mic),
            start_with_windows: look::is_on(saving.autostart),
            notify: look::is_on(saving.notify),
            save_sound: look::is_on(saving.sound),
        }
        .corrected()
    }

    /// Notes that follow from the choices: sizes, volumes, the folder.
    pub fn refresh_derived(&self, s: &Settings) {
        let screen = self
            .screens
            .iter()
            .find(|x| s.screen.as_ref() == Some(&x.device))
            .or_else(|| self.screens.iter().find(|x| x.primary));
        let size = screen.map_or((1920, 1080), |x| {
            deskreplay::plan::output_size(x.size, s.max_height)
        });
        let bits = u64::from(s.bitrate(size));
        let quality = format!(
            "Records {}×{} at {:.0} Mbit/s.",
            size.0,
            size.1,
            bits as f64 / 1e6
        );
        scene::set_row(QUALITY_ROW, Some(&quality), None);
        let disk = bits / 8 * u64::from(s.replay_seconds());
        let length = format!(
            "For the desktop and games alike. About {} of disk, never RAM.",
            size_text(disk)
        );
        scene::set_row(LENGTH_ROW, Some(&length), None);
        let save_key = format!(
            "Saves the last {} as a clip, from any game or app.",
            minutes(s.keep_minutes)
        );
        scene::set_row(SAVE_KEY_ROW, Some(&save_key), None);
        scene::set_row(CHIP_ROW, Some(chip_note(s.chip)), None);
        scene::set_row(CAPTURE_ROW, Some(capture_note(s.capture)), None);
        let volume = format!("{}%", s.system_volume);
        scene::set_row(SYSTEM_VOLUME_ROW, Some(&volume), Some(s.system_sound));
        let volume = format!("{}%", s.mic_volume);
        scene::set_row(MIC_VOLUME_ROW, Some(&volume), Some(s.mic));
        scene::set_row(MIC_DEVICE_ROW, None, Some(s.mic));
        ui::enable(self.sound.system_volume, s.system_sound);
        for control in [self.sound.mic_device, self.sound.mic_volume] {
            ui::enable(control, s.mic);
        }
        let folder = s
            .clips_folder
            .clone()
            .unwrap_or_else(super::system::default_clips_folder);
        scene::set_row(FOLDER_ROW, Some(&folder.display().to_string()), None);
    }

    pub fn set_dirty(&self, dirty: bool) {
        ui::enable(self.bar[0], dirty);
        ui::enable(self.bar[1], dirty);
        self.show_bar(scene::set_dirty(dirty));
    }

    pub fn set_key_problems(&self, problems: &[String]) {
        if problems.is_empty() {
            scene::set_footer(PAGE_KEYS, KEYS_TIP, false);
        } else {
            scene::set_footer(PAGE_KEYS, &problems.join("\n"), true);
        }
    }

    /// Brings the state on Home up to date.
    pub fn refresh_status(&mut self, engine: &Engine, problem_keys: bool) {
        let name_screen = self.screens.len() > 1;
        scene::set_status(status_view(engine, problem_keys, name_screen));
        let length = minutes(engine.settings.keep_minutes);
        ui::set_text(self.home.save, &format!("Save last {length}"));
        let pause = if engine.is_paused() {
            "Resume"
        } else {
            "Pause"
        };
        ui::set_text(self.home.pause, pause);
        let (_, in_ram) = deskreplay::win::metrics::process_memory();
        let mut memory = format!("Using {} of RAM", size_text(in_ram));
        if let Some(rate) = engine.pictures_per_second() {
            memory.push_str(&format!("\n{rate} new pictures a second"));
        }
        scene::set_memory(memory);
    }

    pub fn refresh_clips(&mut self, folder: &std::path::Path, select: Option<&std::path::Path>) {
        self.clips = library::list(folder).unwrap_or_default();
        self.list.clear();
        for clip in &self.clips {
            self.list.push(&[
                clip.name.clone(),
                clip.folder.clone().unwrap_or_default(),
                clip.seconds.map_or("?".into(), length_text),
                size_text(clip.bytes),
                saved_text(clip.modified),
            ]);
        }
        if let Some(row) = select.and_then(|p| self.clips.iter().position(|c| c.path == p)) {
            self.list.select(row);
        }
        scene::set_clips_empty(self.clips.is_empty());
        if self.page() == PAGE_HOME {
            ui::show(self.list.0, !self.clips.is_empty());
        }
        self.refresh_clip_buttons();
    }

    pub fn refresh_clip_buttons(&self) {
        let any = self.list.selected().is_some();
        for button in &self.home.clip_buttons {
            ui::enable(*button, any);
        }
    }

    /// The boxes where hotkeys are chosen.
    pub fn hotkey_boxes(&self) -> [HWND; 3] {
        [self.keys.save, self.keys.pause, self.keys.mic]
    }

    pub fn selected_clip(&self) -> Option<&ClipFile> {
        self.clips.get(self.list.selected()?)
    }
}

impl Drop for MainWindow {
    fn drop(&mut self) {
        // The fonts go with the scene, after the controls that use them.
        scene::install(None);
    }
}

fn chip_note(chip: ChipChoice) -> &'static str {
    match chip {
        ChipChoice::Auto => "Desktop chip on the desktop, game chip in games.",
        ChipChoice::Desktop => "Saves battery, but uses more RAM.",
        ChipChoice::Game => "Uses the least RAM, but keeps that chip awake.",
    }
}

fn capture_note(capture: CaptureChoice) -> &'static str {
    match capture {
        CaptureChoice::Auto => "Picks what works best on this PC.",
        CaptureChoice::Wgc => "Works with every chip.",
        CaptureChoice::Duplication => "No mouse pointer; desktop chip only.",
    }
}

/// What the state card on Home shows; the screen is named only when there are more.
fn status_view(engine: &Engine, problem_keys: bool, name_screen: bool) -> scene::Status {
    let s = &engine.settings;
    let (tone, title) = match &engine.status {
        Status::Recording => (Tone::Recording, "Recording"),
        Status::Starting => (Tone::Quiet, "Starting…"),
        Status::Paused => (Tone::Quiet, "Paused"),
        Status::Asleep => (Tone::Quiet, "Paused while the PC sleeps"),
        Status::Problem(_) => (Tone::Problem, "Not recording right now"),
    };
    let detail = match (&engine.status, &engine.plan) {
        (Status::Problem(why), _) => why.clone(),
        (_, Some(plan)) => plan_text(plan, s, name_screen),
        _ => "Getting ready…".into(),
    };
    let length = u64::from(s.replay_seconds());
    let (filled, amount) = replay_amount(engine.kept_seconds(), length);
    let recording = matches!(engine.status, Status::Recording);
    let label = match &engine.status {
        Status::Recording if filled >= 1.0 => "Replay ready",
        Status::Recording => "Filling the replay",
        Status::Starting => "Starting",
        Status::Paused | Status::Asleep => "Replay paused",
        Status::Problem(_) => "No replay right now",
    };
    let mut hint = match engine.status {
        Status::Recording if s.save_hotkey.is_set() => format!(
            "{} saves the last {} from any game or app.",
            s.save_hotkey.text(),
            minutes(s.keep_minutes)
        ),
        Status::Recording => "Set a save hotkey on the Hotkeys page to save from games.".into(),
        Status::Paused if s.pause_hotkey.is_set() => format!(
            "{} resumes. Clips can still be saved from before the pause.",
            s.pause_hotkey.text()
        ),
        Status::Paused => "Clips can still be saved from before the pause.".into(),
        _ => String::new(),
    };
    if engine.mic_muted.load(std::sync::atomic::Ordering::Relaxed) && s.mic {
        hint.push_str(" Microphone muted.");
    }
    if problem_keys {
        hint.push_str(" A hotkey could not be set; see Hotkeys.");
    }
    scene::Status {
        tone,
        title: title.into(),
        detail,
        label: label.into(),
        amount: if recording { amount } else { String::new() },
        filled: if recording { filled } else { 0.0 },
        hint: hint.trim().to_string(),
    }
}

fn plan_text(plan: &Plan, s: &Settings, name_screen: bool) -> String {
    let method = match plan.method {
        Method::Wgc => "",
        Method::Duplication => " (Desktop Duplication)",
    };
    let sound = match (s.system_sound, s.mic) {
        (true, true) => "PC sound and microphone",
        (true, false) => "PC sound",
        (false, true) => "microphone only",
        (false, false) => "no sound",
    };
    let screen = if name_screen {
        format!("{} · ", plan.screen.name)
    } else {
        String::new()
    };
    format!(
        "{screen}{}×{} at {} FPS · {}{method} · {sound}",
        plan.size.0,
        plan.size.1,
        s.fps,
        plain_name(&plan.chip.name)
    )
}

/// A chip's name without its trademark signs, which only take room.
fn plain_name(name: &str) -> String {
    let name = ["(R)", "(TM)", "®", "™"]
        .iter()
        .fold(name.to_string(), |n, mark| n.replace(mark, ""));
    name.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn saved_text(time: std::time::SystemTime) -> String {
    use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};
    let Ok(since) = time.duration_since(std::time::UNIX_EPOCH) else {
        return String::new();
    };
    // Windows counts 100 ns steps from 1601.
    let ticks = since.as_nanos() as u64 / 100 + 116_444_736_000_000_000;
    let file = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let (mut utc, mut local) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    unsafe {
        if FileTimeToSystemTime(&file, &mut utc).is_err()
            || SystemTimeToTzSpecificLocalTime(None, &utc, &mut local).is_err()
        {
            return String::new();
        }
    }
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}",
        local.wYear, local.wMonth, local.wDay, local.wHour, local.wMinute
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_replay_fills_up_to_its_length_and_then_stays_full() {
        assert_eq!(replay_amount(0, 120), (0.0, "0:00 of 2:00".to_string()));
        let (filled, words) = replay_amount(42, 120);
        assert!((filled - 0.35).abs() < 1e-6);
        assert_eq!(words, "0:42 of 2:00");
        assert_eq!(replay_amount(120, 120), (1.0, "2:00 of 2:00".to_string()));
        assert_eq!(replay_amount(500, 120), (1.0, "2:00 of 2:00".to_string()));
    }

    #[test]
    fn chip_names_lose_their_trademark_signs() {
        assert_eq!(plain_name("Intel(R) UHD Graphics"), "Intel UHD Graphics");
        assert_eq!(plain_name("Intel® Core™ i5"), "Intel Core i5");
        let nvidia = "NVIDIA GeForce RTX 3060 Laptop GPU";
        assert_eq!(plain_name(nvidia), nvidia);
    }

    #[test]
    fn a_replay_of_no_length_shows_an_empty_bar() {
        assert_eq!(replay_amount(10, 0), (0.0, "0:00 of 0:00".to_string()));
    }

    #[test]
    fn settings_rows_stack_down_the_page_and_fit_above_the_bar() {
        let mut stack = Stack::new();
        stack.card(Some("One"), &[("a", ""), ("b", "")]);
        stack.card(Some("Two"), &[("c", ""), ("d", ""), ("e", "")]);
        let (first, second) = (&stack.cards[0], &stack.cards[1]);
        assert_eq!(first.heading.as_ref().map(|h| h.1), Some(TOP));
        assert_eq!(first.area.1, TOP + HEADING_H);
        assert_eq!(first.rows[1].top, first.rows[0].top + ROW_H);
        assert_eq!(
            second.area.1,
            first.area.1 + first.area.3 + CARD_GAP + HEADING_H
        );
        let (left, middle) = stack.control(1, 100);
        assert_eq!(left, X + W - PAD - 100);
        assert_eq!(middle, stack.cards[1].rows[1].top + ROW_H / 2);
        assert_eq!(stack.cards[1].rows[1].text_right, left - PAD);
        // The tallest page, Saving, ends above the bar that offers to apply changes.
        let mut saving = Stack::new();
        saving.card(Some("x"), &[("a", ""), ("b", ""), ("c", ""), ("d", "")]);
        saving.card(Some("y"), &[("e", ""), ("f", ""), ("g", "")]);
        assert!(saving.y < scene::BAR.1, "{} runs into the bar", saving.y);
    }

    #[test]
    fn a_row_that_is_not_there_still_gets_a_place_instead_of_failing() {
        let mut stack = Stack::new();
        assert_eq!(stack.control(0, 100), (X + W - PAD - 100, TOP + ROW_H / 2));
        stack.card(None, &[("a", "")]);
        let (left, middle) = stack.field(5, 100);
        assert_eq!(left, X + W - PAD - 100);
        assert_eq!(middle, stack.y + ROW_H / 2);
        let (_, middle) = stack.field(0, 100);
        let row = &stack.cards[0].rows[0];
        assert_eq!(row.field, Some((left, middle - 16, 100, 32)));
    }
}
