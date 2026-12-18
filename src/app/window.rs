//! The main window: the state and save buttons on top, then clips and settings in tabs.
//! It is only built while open, so it costs no memory the rest of the time.

use std::path::PathBuf;

use deskreplay::library::{self, ClipFile, length_text, size_text};
use deskreplay::plan::{Chip, Method, Plan, Screen};
use deskreplay::settings::{
    CLIP_CHOICES, CaptureChoice, ChipChoice, FPS_CHOICES, HEIGHT_CHOICES, KEEP_CHOICES,
    MAX_MIC_VOLUME, MAX_SYSTEM_VOLUME, Quality, Settings,
};
use deskreplay::win::audio::Device;
use windows::Win32::Foundation::{COLORREF, HWND, RECT};
use windows::Win32::Graphics::Gdi::{COLOR_WINDOW, DeleteObject, HBRUSH, HFONT};
use windows::Win32::UI::Controls::{
    TCIF_TEXT, TCITEMW, TCM_GETCURSEL, TCM_INSERTITEMW, WC_TABCONTROLW,
};
use windows::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForSystem};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PWSTR, w};

use super::engine::{Engine, Status};
use super::tray::{Light, dot};
use super::ui::{self, Align, Builder, List, send};

pub const WM_REPORT: u32 = WM_APP + 10;
/// The "This PC" page.
pub const PAGE_PC: usize = 4;

pub const ID_SAVE: [i32; 4] = [1001, 1002, 1003, 1004];
pub const ID_PAUSE: i32 = 1010;
pub const ID_TABS: i32 = 1020;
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
/// Any setting control; changes to it enable Apply.
pub const ID_SETTING: i32 = 1700;

const WIDTH: i32 = 800;
const HEIGHT: i32 = 640;
const TAB_TOP: i32 = 132;
const TAB_HEIGHT: i32 = 30;
const PAGE_TOP: i32 = TAB_TOP + 48;
const BOTTOM: i32 = HEIGHT - 52;
const LABEL_X: i32 = 36;
const FIELD_X: i32 = 230;
const FIELD_W: i32 = 400;
const ROW: i32 = 40;

const RED: COLORREF = COLORREF(0x002E2EE8);
const GREY: COLORREF = COLORREF(0x00707070);
const AMBER: COLORREF = COLORREF(0x000080D0);

pub struct MainWindow {
    pub hwnd: HWND,
    fonts: [HFONT; 2],
    icons: [Option<HICON>; 3],
    status_icon: HWND,
    pub status_title: HWND,
    status_detail: HWND,
    status_hint: HWND,
    pub memory: HWND,
    pause: HWND,
    tabs: HWND,
    pages: Vec<Vec<HWND>>,
    pub hints: Vec<HWND>,
    pub list: List,
    pub clips: Vec<ClipFile>,
    empty: HWND,
    clip_buttons: Vec<HWND>,
    screen: HWND,
    chip: HWND,
    capture: HWND,
    height: HWND,
    fps: HWND,
    quality: HWND,
    keep: HWND,
    cursor: HWND,
    video_hint: HWND,
    screens: Vec<Screen>,
    chips: Vec<Chip>,
    system: HWND,
    system_volume: HWND,
    system_text: HWND,
    mic: HWND,
    mic_device: HWND,
    mic_volume: HWND,
    mic_text: HWND,
    mics: Vec<Device>,
    save_key: HWND,
    clip_length: HWND,
    pause_key: HWND,
    mic_key: HWND,
    folder_text: HWND,
    pub folder: Option<PathBuf>,
    name_app: HWND,
    folder_game: HWND,
    notify: HWND,
    sound: HWND,
    autostart: HWND,
    key_problems: HWND,
    pub report: HWND,
    apply: HWND,
    undo: HWND,
    pub title_colour: COLORREF,
    /// Which state light the icon on top shows now.
    light_shown: Option<usize>,
}

/// What the window needs to know about the PC to offer choices.
pub struct Choices {
    pub screens: Vec<Screen>,
    pub chips: Vec<Chip>,
    pub mics: Vec<Device>,
    pub speakers: Option<String>,
}

const CLASS: windows::core::PCWSTR = w!("DeskReplay.Window");

pub fn register(proc: WNDPROC, icon: Option<HICON>) {
    let class = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: proc,
        hIcon: icon.unwrap_or_default(),
        hIconSm: icon.unwrap_or_default(),
        hCursor: unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default(),
        hbrBackground: HBRUSH((COLOR_WINDOW.0 + 1) as isize as *mut _),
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

fn seconds_text(s: u32) -> String {
    if s < 60 {
        format!("{s} s")
    } else {
        format!("{} min", s / 60)
    }
}

impl MainWindow {
    pub fn create(settings: &Settings, found: Choices) -> Option<Self> {
        let dpi = unsafe { GetDpiForSystem() };
        let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN;
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: WIDTH * dpi as i32 / 96,
            bottom: HEIGHT * dpi as i32 / 96,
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
        let fonts = [ui::font(9, dpi, false), ui::font(15, dpi, true)];
        let b = Builder {
            parent: hwnd,
            dpi,
            font: fonts[0],
        };
        let big = Builder {
            parent: hwnd,
            dpi,
            font: fonts[1],
        };
        let icon_size = b.px(20);
        let icons = [Light::Recording, Light::Paused, Light::Problem].map(|l| dot(l, icon_size));

        // The state, always in view.
        let status_icon = b.add(
            w!("STATIC"),
            "",
            ui::SS_ICON | ui::SS_CENTERIMAGE,
            0,
            (24, 20, 24, 28),
            0,
        );
        let status_title = big.label("Starting…", (54, 16, 520, 34));
        let status_detail = b.label("", (56, 52, 720, 20));
        let status_hint = b.label("", (56, 72, 720, 20));
        let save_labels = [
            "Save last 30 s",
            "Save last 1 min",
            "Save last 2 min",
            "Save last 5 min",
        ];
        for (i, label) in save_labels.iter().enumerate() {
            b.button(label, (56 + i as i32 * 126, 96, 118, 30), ID_SAVE[i]);
        }
        let pause = b.button("Pause", (WIDTH - 24 - 110, 96, 110, 30), ID_PAUSE);

        // Only the row of tabs: the pages sit on the window itself, so every control shares
        // its background.
        let tabs = b.add(
            WC_TABCONTROLW,
            "",
            WS_TABSTOP.0 | WS_CLIPSIBLINGS.0,
            0,
            (16, TAB_TOP, WIDTH - 32, TAB_HEIGHT),
            ID_TABS,
        );
        for (i, name) in ["Clips", "Video", "Sound", "Hotkeys and saving", "This PC"]
            .iter()
            .enumerate()
        {
            let text = HSTRING::from(*name);
            let item = TCITEMW {
                mask: TCIF_TEXT,
                pszText: PWSTR(text.as_ptr() as *mut _),
                ..Default::default()
            };
            send(tabs, TCM_INSERTITEMW, i, &raw const item as isize);
        }

        let mut hints = vec![status_detail, status_hint];
        let mut pages: Vec<Vec<HWND>> = vec![Vec::new(); 5];

        // Clips.
        let list_h = BOTTOM - PAGE_TOP - 64;
        let list = List::create(
            &b,
            (32, PAGE_TOP, WIDTH - 64, list_h),
            ID_LIST,
            &[
                ("Name", 300, Align::Left),
                ("Folder", 120, Align::Left),
                ("Length", 70, Align::Right),
                ("Size", 80, Align::Right),
                ("Saved", 150, Align::Right),
            ],
        );
        let empty = b.label(
            "No clips yet. Press a Save button above, or the save hotkey during a game.",
            (48, PAGE_TOP + 40, WIDTH - 96, 40),
        );
        hints.push(empty);
        let by = PAGE_TOP + list_h + 12;
        let clip_buttons = vec![
            b.button("Play", (32, by, 90, 30), ID_PLAY),
            b.button("Show in folder", (130, by, 120, 30), ID_SHOW),
            b.button("Rename", (258, by, 90, 30), ID_RENAME),
            b.button("Delete", (356, by, 90, 30), ID_DELETE),
        ];
        let open_folder = b.button(
            "Open clips folder",
            (WIDTH - 32 - 150, by, 150, 30),
            ID_OPEN_FOLDER,
        );
        pages[0].extend([list.0, empty, open_folder]);
        pages[0].extend(clip_buttons.iter().copied());

        // Video.
        let row = |n: i32| PAGE_TOP + 4 + n * ROW;
        let labels = [
            "Screen",
            "Recording chip",
            "How to capture",
            "Resolution",
            "Frame rate",
            "Quality",
            "Keep the last",
        ];
        for (n, text) in labels.iter().enumerate() {
            pages[1].push(b.label(text, (LABEL_X, row(n as i32) + 4, 180, 20)));
        }
        let combo = |n: i32| b.combo((FIELD_X, row(n), FIELD_W + 120, 0), ID_SETTING);
        let (screen, chip, capture, height, fps, quality, keep) = (
            combo(0),
            combo(1),
            combo(2),
            combo(3),
            combo(4),
            combo(5),
            combo(6),
        );
        let cursor = b.check(
            "Show the mouse pointer",
            (FIELD_X, row(7), 300, 24),
            ID_SETTING,
        );
        let video_hint = b.label("", (FIELD_X, row(7) + 32, FIELD_W + 120, 40));
        hints.push(video_hint);
        pages[1].extend([
            screen, chip, capture, height, fps, quality, keep, cursor, video_hint,
        ]);

        // Sound.
        let system = b.check(
            "Record what the PC plays",
            (LABEL_X, row(0), 300, 24),
            ID_SETTING,
        );
        let speakers = b.label(
            &format!(
                "Plays on: {}",
                found.speakers.as_deref().unwrap_or("no speakers found")
            ),
            (FIELD_X + 120, row(0) + 3, 400, 20),
        );
        let system_label = b.label("Volume", (LABEL_X + 22, row(1) + 6, 150, 20));
        let system_volume = b.slider(
            (FIELD_X, row(1), 300, 32),
            ID_SLIDER_SYSTEM,
            MAX_SYSTEM_VOLUME,
        );
        let system_text = b.label("100%", (FIELD_X + 310, row(1) + 6, 60, 20));
        let mic = b.check(
            "Record my microphone",
            (LABEL_X, row(2) + 16, 300, 24),
            ID_SETTING,
        );
        let mic_label = b.label("Microphone", (LABEL_X + 22, row(3) + 20, 150, 20));
        let mic_device = b.combo((FIELD_X, row(3) + 16, FIELD_W, 0), ID_SETTING);
        let mic_volume_label = b.label("Volume", (LABEL_X + 22, row(4) + 22, 150, 20));
        let mic_volume = b.slider(
            (FIELD_X, row(4) + 16, 300, 32),
            ID_SLIDER_MIC,
            MAX_MIC_VOLUME,
        );
        let mic_text = b.label("100%", (FIELD_X + 310, row(4) + 22, 60, 20));
        let sound_hint = b.label(
            "PC sound and microphone are mixed into one track. The mute hotkey silences the \
             microphone in the recording without stopping it.",
            (LABEL_X, row(5) + 28, WIDTH - 2 * LABEL_X - 16, 40),
        );
        hints.extend([speakers, sound_hint]);
        pages[2].extend([
            system,
            speakers,
            system_label,
            system_volume,
            system_text,
            mic,
            mic_label,
            mic_device,
            mic_volume_label,
            mic_volume,
            mic_text,
            sound_hint,
        ]);

        // Hotkeys and saving.
        let key_labels = [
            "Save a clip",
            "Pause or resume",
            "Mute the microphone",
            "Clips folder",
        ];
        for (n, text) in key_labels.iter().enumerate() {
            pages[3].push(b.label(text, (LABEL_X, row(n as i32) + 4, 180, 20)));
        }
        let save_key = b.hotkey((FIELD_X, row(0), 180, 26), ID_SETTING);
        let length_label = b.label("saves the last", (FIELD_X + 192, row(0) + 4, 100, 20));
        let clip_length = b.combo((FIELD_X + 296, row(0), 100, 0), ID_SETTING);
        let pause_key = b.hotkey((FIELD_X, row(1), 180, 26), ID_SETTING);
        let mic_key = b.hotkey((FIELD_X, row(2), 180, 26), ID_SETTING);
        let folder_text = b.add(
            w!("EDIT"),
            "",
            ES_READONLY as u32 | ES_AUTOHSCROLL as u32,
            WS_EX_CLIENTEDGE.0,
            (FIELD_X, row(3), 300, 26),
            0,
        );
        let change = b.button("Change…", (FIELD_X + 308, row(3), 90, 26), ID_FOLDER_CHANGE);
        let open = b.button("Open", (FIELD_X + 404, row(3), 70, 26), ID_FOLDER_OPEN);
        let name_app = b.check(
            "Name clips after the program in front, such as \"VALORANT 2026-12-18 21-04-11\"",
            (LABEL_X, row(4) + 8, WIDTH - 2 * LABEL_X - 16, 24),
            ID_SETTING,
        );
        let folder_game = b.check(
            "Put each game's clips in a folder named after it, and all others in \"Desktop\"",
            (LABEL_X, row(4) + 36, WIDTH - 2 * LABEL_X - 16, 24),
            ID_SETTING,
        );
        let notify = b.check(
            "Show a notification when a clip is saved",
            (LABEL_X, row(5) + 24, 500, 24),
            ID_SETTING,
        );
        let sound = b.check(
            "Play a short sound when a clip is saved",
            (LABEL_X, row(6) + 12, 500, 24),
            ID_SETTING,
        );
        let autostart = b.check(
            "Start DeskReplay when I sign in to Windows",
            (LABEL_X, row(7), 500, 24),
            ID_SETTING,
        );
        let key_problems = b.label("", (LABEL_X, row(8) - 4, WIDTH - 2 * LABEL_X - 16, 40));
        pages[3].extend([
            save_key,
            length_label,
            clip_length,
            pause_key,
            mic_key,
            folder_text,
            change,
            open,
            name_app,
            folder_game,
            notify,
            sound,
            autostart,
            key_problems,
        ]);

        // This PC.
        let report_style =
            ES_MULTILINE as u32 | ES_READONLY as u32 | WS_VSCROLL.0 | ES_AUTOVSCROLL as u32;
        let report = b.add(
            w!("EDIT"),
            "Looking at this PC…",
            report_style,
            0,
            (32, PAGE_TOP, WIDTH - 64, BOTTOM - PAGE_TOP - 64),
            0,
        );
        let refresh = b.button("Look again", (32, BOTTOM - 56, 110, 30), ID_REFRESH);
        pages[4].extend([report, refresh]);

        // Bottom bar.
        let memory = b.label("", (24, BOTTOM + 14, 430, 20));
        hints.push(memory);
        let apply = b.button(
            "Apply",
            (WIDTH - 24 - 3 * 100 - 16, BOTTOM + 8, 100, 32),
            ID_APPLY,
        );
        let undo = b.button(
            "Undo changes",
            (WIDTH - 24 - 2 * 100 - 8, BOTTOM + 8, 100, 32),
            ID_UNDO,
        );
        b.button("Quit", (WIDTH - 24 - 100, BOTTOM + 8, 100, 32), ID_QUIT);

        // The tab control goes under the page controls, which sit on top of it.
        unsafe {
            let _ = SetWindowPos(
                tabs,
                Some(HWND_BOTTOM),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
        let mut window = Self {
            hwnd,
            fonts,
            icons,
            status_icon,
            status_title,
            status_detail,
            status_hint,
            memory,
            pause,
            tabs,
            pages,
            hints,
            list,
            clips: Vec::new(),
            empty,
            clip_buttons,
            screen,
            chip,
            capture,
            height,
            fps,
            quality,
            keep,
            cursor,
            video_hint,
            screens: found.screens,
            chips: found.chips,
            system,
            system_volume,
            system_text,
            mic,
            mic_device,
            mic_volume,
            mic_text,
            mics: found.mics,
            save_key,
            clip_length,
            pause_key,
            mic_key,
            folder_text,
            folder: settings.clips_folder.clone(),
            name_app,
            folder_game,
            notify,
            sound,
            autostart,
            key_problems,
            report,
            apply,
            undo,
            title_colour: GREY,
            light_shown: None,
        };
        window.load(settings);
        window.show_page(0);
        Some(window)
    }

    pub fn show_page(&self, page: usize) {
        for (i, controls) in self.pages.iter().enumerate() {
            for control in controls {
                ui::show(*control, i == page);
            }
        }
        if page == 0 {
            ui::show(self.empty, self.clips.is_empty());
            ui::show(self.list.0, !self.clips.is_empty());
        }
    }

    pub fn page(&self) -> usize {
        send(self.tabs, TCM_GETCURSEL, 0, 0).max(0) as usize
    }

    pub fn select_page(&self, page: usize) {
        send(
            self.tabs,
            windows::Win32::UI::Controls::TCM_SETCURSEL,
            page,
            0,
        );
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
        let two_chips = matches!((desktop, game), (Some(d), Some(g)) if d.id != g.id);
        vec![
            if two_chips {
                "Automatic (recommended): desktop chip, game chip while a game runs".into()
            } else {
                "Automatic (recommended)".into()
            },
            format!(
                "Desktop chip: {} (saves battery, uses more RAM)",
                name(desktop)
            ),
            format!(
                "Game chip: {} (uses the least RAM, keeps it awake)",
                name(game)
            ),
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
        ui::fill_combo(self.screen, &screens, screen.unwrap_or(main));
        let chip = choices(
            &[ChipChoice::Auto, ChipChoice::Desktop, ChipChoice::Game],
            s.chip,
        );
        ui::fill_combo(self.chip, &self.chip_choice_names(), chip);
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
            "Desktop Duplication (no mouse pointer, desktop chip only)",
        ];
        ui::fill_combo(self.capture, &capture_names.map(String::from), capture);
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
        ui::fill_combo(
            self.height,
            &heights,
            choices(&HEIGHT_CHOICES, s.max_height),
        );
        let rates: Vec<String> = FPS_CHOICES
            .iter()
            .rev()
            .map(|f| format!("{f} FPS"))
            .collect();
        let fps_order: Vec<u32> = FPS_CHOICES.iter().rev().copied().collect();
        ui::fill_combo(self.fps, &rates, choices(&fps_order, s.fps));
        let qualities = [
            "High (sharpest, biggest files)",
            "Medium",
            "Low (smallest files)",
        ]
        .map(String::from);
        ui::fill_combo(
            self.quality,
            &qualities,
            choices(&[Quality::High, Quality::Medium, Quality::Low], s.quality),
        );
        let keeps: Vec<String> = KEEP_CHOICES.iter().map(|m| minutes(*m)).collect();
        ui::fill_combo(self.keep, &keeps, choices(&KEEP_CHOICES, s.keep_minutes));
        ui::set_checked(self.cursor, s.show_cursor);

        ui::set_checked(self.system, s.system_sound);
        ui::set_slider(self.system_volume, s.system_volume);
        ui::set_checked(self.mic, s.mic);
        let mut mics = vec!["Windows default microphone".to_string()];
        mics.extend(self.mics.iter().map(|d| d.name.clone()));
        let mic = s
            .mic_device
            .as_ref()
            .and_then(|id| self.mics.iter().position(|d| &d.id == id))
            .map_or(0, |i| i + 1);
        ui::fill_combo(self.mic_device, &mics, mic);
        ui::set_slider(self.mic_volume, s.mic_volume);

        ui::set_hotkey(self.save_key, s.save_hotkey);
        ui::set_hotkey(self.pause_key, s.pause_hotkey);
        ui::set_hotkey(self.mic_key, s.mic_hotkey);
        let lengths: Vec<String> = CLIP_CHOICES.iter().map(|c| seconds_text(*c)).collect();
        ui::fill_combo(
            self.clip_length,
            &lengths,
            choices(&CLIP_CHOICES, s.clip_seconds),
        );
        self.folder = s.clips_folder.clone();
        ui::set_checked(self.name_app, s.name_after_app);
        ui::set_checked(self.folder_game, s.folder_per_game);
        ui::set_checked(self.notify, s.notify);
        ui::set_checked(self.sound, s.save_sound);
        ui::set_checked(self.autostart, s.start_with_windows);
        self.refresh_derived(s);
        self.set_dirty(false);
    }

    /// Reads the controls into settings, starting from `base` for anything not shown.
    pub fn read(&self, base: &Settings) -> Settings {
        let fps_order: Vec<u32> = FPS_CHOICES.iter().rev().copied().collect();
        let mic = ui::combo_index(self.mic_device);
        Settings {
            // The main screen stays "the main screen" rather than one named screen.
            screen: self
                .screens
                .get(ui::combo_index(self.screen))
                .filter(|s| !(s.primary && base.screen.is_none()))
                .map(|s| s.device.clone()),
            chip: [ChipChoice::Auto, ChipChoice::Desktop, ChipChoice::Game]
                [ui::combo_index(self.chip).min(2)],
            capture: [
                CaptureChoice::Auto,
                CaptureChoice::Wgc,
                CaptureChoice::Duplication,
            ][ui::combo_index(self.capture).min(2)],
            max_height: HEIGHT_CHOICES[ui::combo_index(self.height).min(HEIGHT_CHOICES.len() - 1)],
            fps: fps_order[ui::combo_index(self.fps).min(fps_order.len() - 1)],
            quality: [Quality::High, Quality::Medium, Quality::Low]
                [ui::combo_index(self.quality).min(2)],
            keep_minutes: KEEP_CHOICES[ui::combo_index(self.keep).min(KEEP_CHOICES.len() - 1)],
            show_cursor: ui::checked(self.cursor),
            system_sound: ui::checked(self.system),
            system_volume: ui::slider(self.system_volume),
            mic: ui::checked(self.mic),
            mic_device: if mic == 0 {
                None
            } else {
                self.mics.get(mic - 1).map(|d| d.id.clone())
            },
            mic_volume: ui::slider(self.mic_volume),
            clips_folder: self.folder.clone(),
            name_after_app: ui::checked(self.name_app),
            folder_per_game: ui::checked(self.folder_game),
            save_hotkey: ui::hotkey(self.save_key),
            pause_hotkey: ui::hotkey(self.pause_key),
            mic_hotkey: ui::hotkey(self.mic_key),
            clip_seconds: CLIP_CHOICES
                [ui::combo_index(self.clip_length).min(CLIP_CHOICES.len() - 1)],
            start_with_windows: ui::checked(self.autostart),
            notify: ui::checked(self.notify),
            save_sound: ui::checked(self.sound),
        }
        .corrected()
    }

    /// Texts that follow from other choices: volume numbers, disk use, folder.
    pub fn refresh_derived(&self, s: &Settings) {
        ui::set_text(self.system_text, &format!("{}%", s.system_volume));
        ui::set_text(self.mic_text, &format!("{}%", s.mic_volume));
        ui::enable(self.system_volume, s.system_sound);
        for control in [self.mic_device, self.mic_volume] {
            ui::enable(control, s.mic);
        }
        let screen = self
            .screens
            .iter()
            .find(|x| s.screen.as_ref() == Some(&x.device))
            .or_else(|| self.screens.iter().find(|x| x.primary));
        let size = screen.map_or((1920, 1080), |x| {
            deskreplay::plan::output_size(x.size, s.max_height)
        });
        let bits = u64::from(s.bitrate(size));
        let disk = bits / 8 * u64::from(s.keep_minutes) * 60;
        ui::set_text(
            self.video_hint,
            &format!(
                "Records {}×{} at {:.0} Mbit/s. Keeping {} uses about {} of disk space, never RAM.",
                size.0,
                size.1,
                bits as f64 / 1e6,
                minutes(s.keep_minutes),
                size_text(disk)
            ),
        );
        let folder = s
            .clips_folder
            .clone()
            .unwrap_or_else(super::system::default_clips_folder);
        ui::set_text(self.folder_text, &folder.display().to_string());
    }

    pub fn set_dirty(&self, dirty: bool) {
        ui::enable(self.apply, dirty);
        ui::enable(self.undo, dirty);
    }

    pub fn set_key_problems(&self, problems: &[String]) {
        let text = if problems.is_empty() {
            String::new()
        } else {
            problems.join("\n")
        };
        ui::set_text(self.key_problems, &text);
    }

    /// Updates the state shown on top.
    pub fn refresh_status(&mut self, engine: &Engine, problem_keys: bool) {
        let (light, title) = match &engine.status {
            Status::Recording => (Light::Recording, "Recording".to_string()),
            Status::Starting => (Light::Paused, "Starting…".to_string()),
            Status::Paused => (Light::Paused, "Paused".to_string()),
            Status::Asleep => (Light::Paused, "Paused while the PC sleeps".to_string()),
            Status::Problem(_) => (Light::Problem, "Not recording right now".to_string()),
        };
        self.title_colour = match light {
            Light::Recording => RED,
            Light::Paused => GREY,
            Light::Problem => AMBER,
        };
        let index = light as usize;
        if self.light_shown != Some(index) {
            self.light_shown = Some(index);
            if let Some(icon) = self.icons[index] {
                send(self.status_icon, STM_SETICON, icon.0 as usize, 0);
            }
            // The title's colour comes with the light.
            unsafe {
                let _ = windows::Win32::Graphics::Gdi::InvalidateRect(
                    Some(self.status_title),
                    None,
                    true,
                );
            }
        }
        if ui::text(self.status_title) != title {
            ui::set_text(self.status_title, &title);
        }
        let s = &engine.settings;
        let detail = match (&engine.status, &engine.plan) {
            (Status::Problem(why), _) => why.clone(),
            (_, Some(plan)) => plan_text(plan, s),
            _ => "Getting ready…".into(),
        };
        if ui::text(self.status_detail) != detail {
            ui::set_text(self.status_detail, &detail);
        }
        let kept = engine.kept_seconds();
        let mut hint = match engine.status {
            Status::Recording => format!(
                "Keeps the last {} ({} so far). {} saves the last {}.",
                minutes(s.keep_minutes),
                length_text(kept as f64),
                s.save_hotkey.text(),
                seconds_text(s.clip_seconds)
            ),
            Status::Paused => format!(
                "{} resumes. Clips can still be saved from before the pause.",
                s.pause_hotkey.text()
            ),
            _ => String::new(),
        };
        if engine.mic_muted.load(std::sync::atomic::Ordering::Relaxed) && s.mic {
            hint.push_str("  Microphone muted.");
        }
        if problem_keys {
            hint.push_str("  A hotkey could not be set; see Hotkeys and saving.");
        }
        if ui::text(self.status_hint) != hint {
            ui::set_text(self.status_hint, &hint);
        }
        let pause = if engine.is_paused() {
            "Resume"
        } else {
            "Pause"
        };
        if ui::text(self.pause) != pause {
            ui::set_text(self.pause, pause);
        }
        let (_, in_ram) = deskreplay::win::metrics::process_memory();
        let mut memory = format!("DeskReplay is using {} of RAM.", size_text(in_ram));
        if let Some(rate) = engine.pictures_per_second() {
            memory.push_str(&format!("  New pictures: {rate} a second."));
        }
        ui::set_text(self.memory, &memory);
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
        if self.page() == 0 {
            ui::show(self.empty, self.clips.is_empty());
            ui::show(self.list.0, !self.clips.is_empty());
        }
        self.refresh_clip_buttons();
    }

    pub fn refresh_clip_buttons(&self) {
        let any = self.list.selected().is_some();
        for button in &self.clip_buttons {
            ui::enable(*button, any);
        }
    }

    /// The boxes where hotkeys are chosen.
    pub fn hotkey_boxes(&self) -> [HWND; 3] {
        [self.save_key, self.pause_key, self.mic_key]
    }

    pub fn selected_clip(&self) -> Option<&ClipFile> {
        self.clips.get(self.list.selected()?)
    }
}

impl Drop for MainWindow {
    fn drop(&mut self) {
        for font in self.fonts {
            let _ = unsafe { DeleteObject(font.into()) };
        }
        for icon in self.icons.iter().flatten() {
            let _ = unsafe { DestroyIcon(*icon) };
        }
    }
}

fn plan_text(plan: &Plan, s: &Settings) -> String {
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
    format!(
        "{}{method}, {}×{} at {} FPS, on {}, with {sound}.",
        plan.screen.name, plan.size.0, plan.size.1, s.fps, plan.chip.name
    )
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
