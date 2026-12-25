//! The main window, in WinUI 3's style: a side menu of pages, with the state, the save
//! button and the clips on Home. Its controls are drawn by `look`, and everything around them
//! by `scene`. It is only built while open, so it costs no memory the rest of the time.

use std::path::PathBuf;

use deskreplay::library::{self, ClipFile, length_text, size_text};
use deskreplay::plan::{Chip, Plan, Screen};
use deskreplay::settings::{
    CaptureChoice, ChipChoice, Hotkey, KEEP_CHOICES, MAX_MIC_VOLUME, MAX_SYSTEM_VOLUME, Settings,
};
use deskreplay::win::audio::Device;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Gdi::HBRUSH;
use windows::Win32::UI::HiDpi::AdjustWindowRectExForDpi;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

use super::choices::{FRAME_RATE, QUALITY, RESOLUTION, resolution_note, screen_size, size_name};
use super::cliplist::{self, ClipRow};
use super::engine::{Engine, Status};
use super::look::{self, Fonts, Kind, scale};
use super::scene::{
    self, At, CARD_GAP, CLIPS, CLIPS_HEADING, Card, Footer, HEADING_H, HEIGHT, HERO, LIST, NAV_W,
    PAD, Page, ROW_H, Row, SIDE_W, SIDE_X, TOP, Tone, UPDATE, W, WIDTH, X,
};
use super::ui::{self, Builder, plain_name};
use super::{combo, portable, sample, shortcut, store, theme, update, when};

pub const WM_REPORT: u32 = WM_APP + 10;

pub const PAGE_HOME: usize = 0;
pub const PAGE_VIDEO: usize = 1;
pub const PAGE_SOUND: usize = 2;
pub const PAGE_KEYS: usize = 3;
pub const PAGE_SAVING: usize = 4;
pub const PAGE_PC: usize = 5;
pub const PAGE_ABOUT: usize = 6;
/// The side menu: names and icons from the Segoe icon font.
const NAV: [(&str, char); 7] = [
    ("Home", '\u{E80F}'),
    ("Video", '\u{E714}'),
    ("Sound", '\u{E767}'),
    ("Hotkeys", '\u{E765}'),
    ("Saving", '\u{E8B7}'),
    ("This PC", '\u{E7F4}'),
    ("About", '\u{E946}'),
];
const QUIT_GLYPH: char = '\u{E7E8}';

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
/// Looks for a newer version, or puts the one that is ready in place.
pub const ID_LOOK: i32 = 1650;
pub const ID_UPDATE: i32 = 1651;
/// Opens the maker's channel.
pub const ID_YOUTUBE: i32 = 1660;
/// Any setting control; changes to it offer Apply.
pub const ID_SETTING: i32 = 1700;

/// The maker's channel.
pub const YOUTUBE: &str = "https://www.youtube.com/@Rover_Op";

const COMBO_W: i32 = 300;
const TOGGLE_W: i32 = 110;
const SLIDER_W: i32 = 240;
const KEYS_W: i32 = 250;

/// Rows whose notes or looks follow the choices.
const CHIP_ROW: At = (PAGE_VIDEO, 0, 1);
const CAPTURE_ROW: At = (PAGE_VIDEO, 0, 2);
const RESOLUTION_ROW: At = (PAGE_VIDEO, 0, 3);
const QUALITY_ROW: At = (PAGE_VIDEO, 0, 5);
const SYSTEM_VOLUME_ROW: At = (PAGE_SOUND, 0, 1);
const MIC_DEVICE_ROW: At = (PAGE_SOUND, 1, 1);
const MIC_VOLUME_ROW: At = (PAGE_SOUND, 1, 2);
const MIC_CLEAN_ROW: At = (PAGE_SOUND, 1, 3);
/// Saving, pausing and muting, in this order.
const KEY_ROWS: [At; 3] = [(PAGE_KEYS, 0, 0), (PAGE_KEYS, 0, 1), (PAGE_KEYS, 0, 2)];
const PAUSE_KEY_NOTE: &str = "Stops recording until pressed again.";
const MUTE_KEY_NOTE: &str = "Silences the microphone in clips.";
const LENGTH_ROW: At = (PAGE_SAVING, 0, 0);
const FOLDER_ROW: At = (PAGE_SAVING, 0, 1);
const NEWEST_ROW: At = (PAGE_ABOUT, 1, 1);

const KEYS_TIP: &str = "Click a box, then press the keys, such as Alt and F10 together. Esc \
                        leaves it as it was and Backspace clears it. Keys need Ctrl, Shift or \
                        Alt, so they still work everywhere else.";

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
    stay: HWND,
}

struct Sound {
    system: HWND,
    system_volume: HWND,
    mic: HWND,
    mic_device: HWND,
    mic_volume: HWND,
    mic_clean: HWND,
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
    badge: HWND,
    sound: HWND,
    autostart: HWND,
}

/// What the About page has for updates, except in the Store's copy.
struct Updating {
    by_itself: HWND,
    look: HWND,
}

pub struct MainWindow {
    pub hwnd: HWND,
    nav: Vec<HWND>,
    /// In the side menu while a newer version is ready.
    update: HWND,
    /// The controls of each page, shown only with it.
    pages: Vec<Vec<HWND>>,
    home: Home,
    list: HWND,
    pub clips: Vec<ClipFile>,
    /// The clips changed while a name was being typed; the list waits until that is done.
    clips_late: bool,
    video: Video,
    screens: Vec<Screen>,
    chips: Vec<Chip>,
    sound: Sound,
    mics: Vec<Device>,
    keys: Keys,
    saving: Saving,
    updating: Option<Updating>,
    pub folder: Option<PathBuf>,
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

    fn row(&mut self, row: usize) -> Option<&mut Row> {
        self.cards.last_mut()?.rows.get_mut(row)
    }

    /// The words under the cards.
    fn footer(&self, text: &str, height: i32) -> Footer {
        Footer {
            area: (X + 2, self.y + 12, W - 4, height),
            text: text.to_string(),
        }
    }

    fn page(self, title: &'static str, footer: Option<Footer>) -> Page {
        Page {
            title,
            cards: self.cards,
            footer,
            settings: true,
            scrolls: false,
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
    theme::style_window(hwnd, &theme::current());
    Some(hwnd)
}

fn create_nav(b: &Builder) -> Vec<HWND> {
    let mut nav: Vec<HWND> = NAV
        .iter()
        .enumerate()
        .map(|(i, (name, glyph))| {
            let rect = (12, 24 + i as i32 * 40, NAV_W - 24, 36);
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

/// What can be done with the chosen clip, and opening their folder, in a bar over the list.
const CLIP_ACTIONS: [(&str, char, i32, i32); 5] = [
    ("Play", '\u{E768}', 78, ID_PLAY),
    ("Show in folder", '\u{E8DA}', 142, ID_SHOW),
    ("Rename", '\u{E8AC}', 100, ID_RENAME),
    ("Delete", '\u{E74D}', 92, ID_DELETE),
    ("Open folder", '\u{E838}', 126, ID_OPEN_FOLDER),
];

fn create_home(b: &Builder) -> (Home, HWND, Page, Vec<HWND>) {
    let save = b.owner(
        Kind::Primary,
        "Save the replay",
        (SIDE_X, TOP + 28, SIDE_W, 44),
        ID_SAVE,
        None,
    );
    let pause = b.owner(
        Kind::Standard,
        "Pause",
        (SIDE_X, TOP + 84, SIDE_W, 34),
        ID_PAUSE,
        None,
    );
    let width: i32 = CLIP_ACTIONS.iter().map(|(_, _, w, _)| w).sum();
    let mut x = X + W - width;
    let actions: Vec<HWND> = CLIP_ACTIONS
        .iter()
        .map(|(text, glyph, width, id)| {
            let rect = (x, CLIPS_HEADING.1 - 2, *width, 34);
            x += width;
            b.owner(Kind::Subtle, text, rect, *id, Some(*glyph))
        })
        .collect();
    let list = cliplist::create(b, LIST, ID_LIST);
    let mut controls = vec![save, pause, list];
    controls.extend(&actions);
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
        scrolls: false,
    };
    let home = Home {
        save,
        pause,
        // All but the last, which works without a clip.
        clip_buttons: actions[..actions.len() - 1].to_vec(),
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
            ("Resolution", ""),
            (
                "Frame rate",
                "The most pictures a second. A still screen needs fewer.",
            ),
            ("Quality", ""),
            ("Mouse pointer", "Shows the pointer in clips."),
            (
                "Stay on the game",
                "Clips go on showing the game after you Alt+Tab out of it.",
            ),
        ],
    );
    let mut combo = |row: usize| {
        let (x, middle) = stack.control(row, COMBO_W);
        b.combo((x, middle, COMBO_W), ID_SETTING)
    };
    let (screen, chip, capture, height, fps, quality) =
        (combo(0), combo(1), combo(2), combo(3), combo(4), combo(5));
    let (x, middle) = stack.control(6, TOGGLE_W);
    let cursor = b.toggle((x, middle, TOGGLE_W), ID_SETTING);
    let (x, middle) = stack.control(7, TOGGLE_W);
    let stay = b.toggle((x, middle, TOGGLE_W), ID_SETTING);
    let video = Video {
        screen,
        chip,
        capture,
        height,
        fps,
        quality,
        cursor,
        stay,
    };
    let controls = vec![screen, chip, capture, height, fps, quality, cursor, stay];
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
    let system = b.toggle((x, middle, TOGGLE_W), ID_SETTING);
    let (x, middle) = stack.control(1, SLIDER_W);
    let system_volume = b.slider((x, middle, SLIDER_W), ID_SLIDER_SYSTEM, MAX_SYSTEM_VOLUME);
    stack.card(
        Some("Microphone"),
        &[
            (
                "Record my microphone",
                "The mute hotkey silences it in clips.",
            ),
            ("Microphone", "Windows' default, or one you choose."),
            ("Volume", ""),
            (
                "Reduce background noise",
                "Quiets fans, hum and typing. Your voice stays.",
            ),
        ],
    );
    let (x, middle) = stack.control(0, TOGGLE_W);
    let mic = b.toggle((x, middle, TOGGLE_W), ID_SETTING);
    let (x, middle) = stack.control(1, COMBO_W);
    let mic_device = b.combo((x, middle, COMBO_W), ID_SETTING);
    let (x, middle) = stack.control(2, SLIDER_W);
    let mic_volume = b.slider((x, middle, SLIDER_W), ID_SLIDER_MIC, MAX_MIC_VOLUME);
    let (x, middle) = stack.control(3, TOGGLE_W);
    let mic_clean = b.toggle((x, middle, TOGGLE_W), ID_SETTING);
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
        mic_clean,
    };
    let controls = vec![
        system,
        system_volume,
        mic,
        mic_device,
        mic_volume,
        mic_clean,
    ];
    (sound, stack.page("Sound", Some(footer)), controls)
}

fn create_keys(b: &Builder) -> (Keys, Page, Vec<HWND>) {
    let mut stack = Stack::new();
    stack.card(
        None,
        &[
            ("Save the replay", ""),
            ("Pause or resume", PAUSE_KEY_NOTE),
            ("Mute the microphone", MUTE_KEY_NOTE),
        ],
    );
    let mut boxes = Vec::new();
    for row in 0..3 {
        let (x, middle) = stack.control(row, KEYS_W);
        boxes.push(b.shortcut((x, middle, KEYS_W), ID_SETTING));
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
                "Such as \u{201C}Night Race 2026-12-18 21-04-11\u{201D}.",
            ),
            (
                "A folder for each game",
                "For clips that mostly show a game. Others go in \u{201C}Desktop\u{201D}.",
            ),
        ],
    );
    let (x, middle) = stack.control(0, 160);
    let keep = b.combo((x, middle, 160), ID_SETTING);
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
        b.toggle((x, middle, TOGGLE_W), ID_SETTING)
    };
    let name_app = toggle(&mut stack, 2);
    let folder_game = toggle(&mut stack, 3);
    stack.card(
        Some("Badge, sound and startup"),
        &[
            (
                "Show a badge",
                "At the top right, with a picture of the saved clip.",
            ),
            ("Play a sound", "A short sound when a clip is saved."),
            ("Start with Windows", "In the background, when you sign in."),
        ],
    );
    let badge = toggle(&mut stack, 0);
    let sound = toggle(&mut stack, 1);
    let autostart = toggle(&mut stack, 2);
    let saving = Saving {
        keep,
        name_app,
        folder_game,
        badge,
        sound,
        autostart,
    };
    let controls = vec![
        keep,
        change,
        open,
        name_app,
        folder_game,
        badge,
        sound,
        autostart,
    ];
    (saving, stack.page("Saving", None), controls)
}

fn create_pc(b: &Builder) -> (Page, Vec<HWND>) {
    let look_again = b.owner(
        Kind::Standard,
        "Look again",
        (X + W - 116, 26, 116, 32),
        ID_REFRESH,
        None,
    );
    look::set_on_page(look_again);
    let mut stack = Stack::new();
    stack.card(None, &[("Looking at this PC…", "")]);
    let page = Page {
        title: "This PC",
        cards: stack.cards,
        footer: None,
        settings: false,
        scrolls: true,
    };
    (page, vec![look_again])
}

/// The version, which people are asked for when they report a problem, and what is done about
/// newer ones.
fn create_about(b: &Builder, from_store: bool) -> (Option<Updating>, Page, Vec<HWND>) {
    let source = env!("CARGO_PKG_REPOSITORY").trim_start_matches("https://");
    let licence = format!("Open source, MIT licence  ·  {source}");
    let version = if portable::is_portable() {
        concat!("DeskReplay ", env!("CARGO_PKG_VERSION"), ", portable")
    } else {
        concat!("DeskReplay ", env!("CARGO_PKG_VERSION"))
    };
    let mut stack = Stack::new();
    let channel = YOUTUBE.trim_start_matches("https://www.");
    stack.card(None, &[(version, &licence), ("Videos", channel)]);
    let (x, middle) = stack.control(1, 112);
    let place = (x, middle - 16, 112, 32);
    let youtube = b.owner(Kind::Standard, "YouTube", place, ID_YOUTUBE, None);
    if from_store {
        let note = "They come from the Microsoft Store by themselves.";
        stack.card(None, &[("Updates", note)]);
        let footer = stack.footer(SENDS_NOTHING, 40);
        return (None, stack.page("About", Some(footer)), vec![youtube]);
    }
    let switch_note = "Every hour, on GitHub. You say when to install one.";
    stack.card(
        Some("Updates"),
        &[("Look for updates", switch_note), ("Newest version", "")],
    );
    let (x, middle) = stack.control(0, TOGGLE_W);
    let by_itself = b.toggle((x, middle, TOGGLE_W), ID_SETTING);
    let (x, middle) = stack.control(1, 112);
    let place = (x, middle - 16, 112, 32);
    let look = b.owner(Kind::Standard, "Look now", place, ID_LOOK, None);
    let footer = stack.footer(
        &format!("{SENDS_NOTHING} Looking for updates only fetches files from GitHub."),
        40,
    );
    let updating = Updating { by_itself, look };
    let page = stack.page("About", Some(footer));
    (Some(updating), page, vec![youtube, by_itself, look])
}

const SENDS_NOTHING: &str = "DeskReplay sends nothing about you, your PC or your clips.";

/// Hidden until a newer version is ready.
fn create_update(b: &Builder) -> HWND {
    let update = b.owner(Kind::Primary, "Update", UPDATE, ID_UPDATE, None);
    look::set_on_page(update);
    ui::show(update, false);
    update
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
        let dpi = sample::dpi();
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
        let (pc_page, pc_controls) = create_pc(&b);
        let (updating, about_page, about_controls) = create_about(&b, store::is_store_copy());
        let update = create_update(&b);
        let bar = create_bar(&b);
        let pages = vec![
            home_page,
            video_page,
            sound_page,
            keys_page,
            saving_page,
            pc_page,
            about_page,
        ];
        scene::install(Some(scene::Scene::new(hwnd, dpi, fonts, pages)));
        let mut window = Self {
            hwnd,
            nav,
            update,
            pages: vec![
                home_controls,
                video_controls,
                sound_controls,
                keys_controls,
                saving_controls,
                pc_controls,
                about_controls,
            ],
            home,
            list,
            clips: Vec::new(),
            clips_late: false,
            video,
            screens: found.screens,
            chips: found.chips,
            sound,
            mics: found.mics,
            keys,
            saving,
            updating,
            folder: settings.clips_folder.clone(),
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
            ui::show(self.list, !self.clips.is_empty());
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
        combo::fill(v.mic_device, &mics, mic);
        ui::set_slider(v.mic_volume, s.mic_volume);
        look::set_on(v.mic_clean, s.mic_clean);

        shortcut::set(self.keys.save, s.save_hotkey);
        shortcut::set(self.keys.pause, s.pause_hotkey);
        shortcut::set(self.keys.mic, s.mic_hotkey);
        let v = &self.saving;
        let keeps: Vec<String> = KEEP_CHOICES.iter().map(|m| minutes(*m)).collect();
        combo::fill(v.keep, &keeps, choices(&KEEP_CHOICES, s.keep_minutes));
        look::set_on(v.name_app, s.name_after_app);
        look::set_on(v.folder_game, s.folder_per_game);
        look::set_on(v.badge, s.badge);
        look::set_on(v.sound, s.save_sound);
        look::set_on(v.autostart, s.start_with_windows);
        if let Some(updating) = &self.updating {
            look::set_on(updating.by_itself, s.look_for_updates);
        }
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
                let main = if x.primary && self.screens.len() > 1 {
                    " (main)"
                } else {
                    ""
                };
                format!(
                    "{}, {}×{}, {} Hz{main}",
                    x.name, x.size.0, x.size.1, x.refresh
                )
            })
            .collect();
        let screen = self
            .screens
            .iter()
            .position(|x| s.screen.as_ref() == Some(&x.device));
        let main = self.screens.iter().position(|x| x.primary).unwrap_or(0);
        combo::fill(v.screen, &screens, screen.unwrap_or(main));
        let chip = choices(
            &[ChipChoice::Auto, ChipChoice::Desktop, ChipChoice::Game],
            s.chip,
        );
        combo::fill(v.chip, &self.chip_choice_names(), chip);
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
        combo::fill(v.capture, &capture_names.map(String::from), capture);
        RESOLUTION.show(v.height, s.max_height);
        FRAME_RATE.show(v.fps, s.fps);
        QUALITY.show(v.quality, s.quality);
        look::set_on(v.cursor, s.show_cursor);
        look::set_on(v.stay, s.stay_on_game);
    }

    /// Reads the controls into settings, starting from `base` for anything not shown.
    pub fn read(&self, base: &Settings) -> Settings {
        let (v, sound, saving) = (&self.video, &self.sound, &self.saving);
        let mic = combo::index(sound.mic_device);
        Settings {
            // The main screen stays "the main screen" rather than one named screen.
            screen: self
                .screens
                .get(combo::index(v.screen))
                .filter(|s| !(s.primary && base.screen.is_none()))
                .map(|s| s.device.clone()),
            chip: [ChipChoice::Auto, ChipChoice::Desktop, ChipChoice::Game]
                [combo::index(v.chip).min(2)],
            capture: [
                CaptureChoice::Auto,
                CaptureChoice::Wgc,
                CaptureChoice::Duplication,
            ][combo::index(v.capture).min(2)],
            max_height: RESOLUTION.read(v.height),
            fps: FRAME_RATE.read(v.fps),
            quality: QUALITY.read(v.quality),
            keep_minutes: KEEP_CHOICES[combo::index(saving.keep).min(KEEP_CHOICES.len() - 1)],
            show_cursor: look::is_on(v.cursor),
            stay_on_game: look::is_on(v.stay),
            system_sound: look::is_on(sound.system),
            system_volume: ui::slider(sound.system_volume),
            mic: look::is_on(sound.mic),
            mic_device: if mic == 0 {
                None
            } else {
                self.mics.get(mic - 1).map(|d| d.id.clone())
            },
            mic_volume: ui::slider(sound.mic_volume),
            mic_clean: look::is_on(sound.mic_clean),
            clips_folder: self.folder.clone(),
            name_after_app: look::is_on(saving.name_app),
            folder_per_game: look::is_on(saving.folder_game),
            save_hotkey: shortcut::get(self.keys.save),
            pause_hotkey: shortcut::get(self.keys.pause),
            mic_hotkey: shortcut::get(self.keys.mic),
            start_with_windows: look::is_on(saving.autostart),
            badge: look::is_on(saving.badge),
            save_sound: look::is_on(saving.sound),
            look_for_updates: self
                .updating
                .as_ref()
                .map_or(base.look_for_updates, |u| look::is_on(u.by_itself)),
        }
        .corrected()
    }

    /// Notes that follow from the choices: sizes, volumes, the folder.
    pub fn refresh_derived(&self, s: &Settings) {
        let screen = screen_size(&self.screens, s);
        let size = deskreplay::plan::output_size(screen, s.max_height);
        scene::set_row(RESOLUTION_ROW, Some(&resolution_note(screen, s)), None);
        let bits = u64::from(s.bitrate(size));
        let quality = format!(
            "Records {} at {:.0} Mbit/s.",
            size_name(size, s.max_height),
            bits as f64 / 1e6
        );
        scene::set_row(QUALITY_ROW, Some(&quality), None);
        let disk = bits / 8 * u64::from(s.replay_seconds());
        let length = format!(
            "A new clip starts where the last one ended. About {} of disk.",
            size_text(disk)
        );
        scene::set_row(LENGTH_ROW, Some(&length), None);
        scene::set_row(CHIP_ROW, Some(chip_note(s.chip)), None);
        scene::set_row(CAPTURE_ROW, Some(capture_note(s.capture)), None);
        let volume = format!("{}%", s.system_volume);
        scene::set_row(SYSTEM_VOLUME_ROW, Some(&volume), Some(s.system_sound));
        let volume = format!("{}%", s.mic_volume);
        scene::set_row(MIC_VOLUME_ROW, Some(&volume), Some(s.mic));
        for row in [MIC_DEVICE_ROW, MIC_CLEAN_ROW] {
            scene::set_row(row, None, Some(s.mic));
        }
        ui::enable(self.sound.system_volume, s.system_sound);
        let mic = [
            self.sound.mic_device,
            self.sound.mic_volume,
            self.sound.mic_clean,
        ];
        for control in mic {
            ui::enable(control, s.mic);
        }
        let folder = s
            .clips_folder
            .clone()
            .unwrap_or_else(super::system::default_clips_folder);
        scene::set_row(FOLDER_ROW, Some(&sample::folder_text(&folder)), None);
    }

    /// Under each hotkey, what it does or why it does not work, and under them all what to do
    /// about it. `own` are the keys this app holds itself; those always look taken to Windows.
    pub fn refresh_keys(&self, s: &Settings, own: &[Hotkey]) {
        let save = format!(
            "Saves the last {} as a clip, from any game or app.",
            minutes(s.keep_minutes)
        );
        let nvidia = self.chips.iter().any(|c| c.name.contains("NVIDIA"));
        let keys = [s.save_hotkey, s.pause_hotkey, s.mic_hotkey];
        let notes = [save.as_str(), PAUSE_KEY_NOTE, MUTE_KEY_NOTE];
        let mut advice = None;
        for (i, (key, note)) in keys.into_iter().zip(notes).enumerate() {
            let has_it = own.contains(&key) || shortcut::is_free(key) || sample::is_on();
            let trouble = shortcut::trouble(key, &keys[..i], has_it, nvidia);
            match trouble {
                Some(t) => scene::warn_row(KEY_ROWS[i], &shortcut::note(key, t), true),
                None => scene::warn_row(KEY_ROWS[i], note, false),
            }
            advice = advice.or_else(|| shortcut::advice(key, trouble?));
        }
        scene::set_footer(PAGE_KEYS, advice.as_deref().unwrap_or(KEYS_TIP));
    }

    pub fn set_dirty(&self, dirty: bool) {
        ui::enable(self.bar[0], dirty);
        ui::enable(self.bar[1], dirty);
        self.show_bar(scene::set_dirty(dirty));
    }

    /// Brings the state on Home up to date.
    pub fn refresh_status(&mut self, engine: &Engine, own: &[Hotkey]) {
        let name_screen = self.screens.len() > 1;
        scene::set_status(status_view(engine, own, name_screen));
        let length = minutes(engine.settings.keep_minutes);
        ui::set_text(self.home.save, &format!("Save last {length}"));
        let pause = if engine.is_paused() {
            "Resume"
        } else {
            "Pause"
        };
        ui::set_text(self.home.pause, pause);
        let (_, in_ram) = deskreplay::win::metrics::process_memory();
        scene::set_memory(format!("Using {} of RAM", size_text(in_ram)));
    }

    /// Shows where updates stand: in the side menu when one is ready, and on the About page.
    pub fn refresh_update(&self, status: &update::Status) {
        let ready = match status {
            update::Status::Ready(version) => Some(version),
            _ => None,
        };
        if let Some(version) = ready {
            ui::set_text(self.update, &format!("Update to {version}"));
        }
        ui::show(self.update, ready.is_some());
        let Some(updating) = &self.updating else {
            return;
        };
        let words = status.words(std::time::SystemTime::now());
        scene::set_row(NEWEST_ROW, Some(&words), None);
        let action = if ready.is_some() {
            "Update now"
        } else {
            "Look now"
        };
        ui::set_text(updating.look, action);
        let busy = matches!(status, update::Status::Looking | update::Status::Installing);
        ui::enable(updating.look, !busy);
    }

    pub fn refresh_clips(&mut self, folder: &std::path::Path, select: Option<&std::path::Path>) {
        self.clips_late = cliplist::is_renaming();
        if self.clips_late {
            return;
        }
        self.clips = library::list(folder).unwrap_or_default();
        let now = std::time::SystemTime::now();
        let rows = self
            .clips
            .iter()
            .map(|clip| ClipRow {
                name: clip.name.clone(),
                folder: clip.folder.clone().unwrap_or_default(),
                length: clip.seconds.map_or("?".into(), length_text),
                size: size_text(clip.bytes),
                saved: when::saved(clip.modified, now),
            })
            .collect();
        let chosen = select.and_then(|p| self.clips.iter().position(|c| c.path == p));
        cliplist::set_rows(rows, chosen);
        scene::set_clips_empty(self.clips.is_empty());
        if self.page() == PAGE_HOME {
            ui::show(self.list, !self.clips.is_empty());
        }
        self.refresh_clip_buttons();
    }

    /// Shows the clips that came while a name was being typed, keeping the one chosen.
    pub fn catch_up(&mut self, folder: &std::path::Path) {
        if self.clips_late {
            let chosen = self.selected_clip().map(|c| c.path.clone());
            self.refresh_clips(folder, chosen.as_deref());
        }
    }

    pub fn refresh_clip_buttons(&self) {
        let any = cliplist::selected().is_some();
        for button in &self.home.clip_buttons {
            ui::enable(*button, any);
        }
    }

    pub fn selected_clip(&self) -> Option<&ClipFile> {
        self.clips.get(cliplist::selected()?)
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
fn status_view(engine: &Engine, own: &[Hotkey], name_screen: bool) -> scene::Status {
    let s = &engine.settings;
    let staying = engine.staying_on();
    let (tone, title) = match &engine.status {
        Status::Recording => match staying {
            None => (Tone::Recording, "Recording"),
            Some((_, true)) => (Tone::Recording, "Recording only the game"),
            Some((_, false)) => (Tone::Quiet, "Waiting for the game"),
        },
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
    let mut hint = match engine.status {
        Status::Recording => match staying {
            None => save_hint(s, own),
            Some((game, can_be_seen)) => staying_hint(game, can_be_seen),
        },
        Status::Paused if own.contains(&s.pause_hotkey) => format!(
            "{} resumes. Clips can still be saved from before the pause.",
            s.pause_hotkey.text()
        ),
        Status::Paused => "Clips can still be saved from before the pause.".into(),
        _ => String::new(),
    };
    if engine.mic_muted.load(std::sync::atomic::Ordering::Relaxed) && s.mic {
        hint.push_str(" Microphone muted.");
    }
    scene::Status {
        tone,
        title: title.into(),
        detail,
        hint: hint.trim().to_string(),
    }
}

/// Why clips don't show what is on the screen now.
fn staying_hint(game: &str, can_be_seen: bool) -> String {
    if can_be_seen {
        format!("Clips stay on {game} while you are in other programs.")
    } else {
        format!("{game} can't be seen now. Recording goes on when you are back in it.")
    }
}

/// How to save from a game: with the hotkey, when Windows let this app have it.
fn save_hint(s: &Settings, own: &[Hotkey]) -> String {
    let (key, length) = (s.save_hotkey.text(), minutes(s.keep_minutes));
    if !s.save_hotkey.is_set() {
        "Set a save hotkey on the Hotkeys page to save from games.".into()
    } else if own.contains(&s.save_hotkey) {
        format!("{key} saves the last {length} from any game or app.")
    } else {
        format!("{key} does not work yet; the Hotkeys page says why.")
    }
}

/// What is recorded, on two lines; the screen is named only when there are more.
fn plan_text(plan: &Plan, s: &Settings, name_screen: bool) -> String {
    let sound = match (s.system_sound, s.mic) {
        (true, true) => "PC sound and microphone",
        (true, false) => "PC sound",
        (false, true) => "microphone",
        (false, false) => "no sound",
    };
    let chip = plain_name(&plan.chip.name);
    let by = if name_screen {
        format!("{} on {chip}", plan.screen.name)
    } else {
        chip
    };
    format!(
        "{} at {} FPS · {sound}\n{by}",
        size_name(plan.size, s.max_height),
        s.fps
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn home_only_promises_a_hotkey_that_works() {
        let s = Settings::default();
        let key = s.save_hotkey.text();
        assert!(save_hint(&s, &[s.save_hotkey]).starts_with(&format!("{key} saves")));
        assert!(save_hint(&s, &[]).starts_with(&format!("{key} does not work")));
        let none = Settings {
            save_hotkey: Hotkey::NONE,
            ..s
        };
        assert!(save_hint(&none, &[]).starts_with("Set a save hotkey"));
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
        let (left, middle) = stack.control(5, 100);
        assert_eq!((left, middle), (X + W - PAD - 100, stack.y + ROW_H / 2));
    }
}
