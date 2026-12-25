//! Everything the person can choose, stored as JSON. Values out of range are corrected on
//! load, so a hand-edited or old file never stops the app from starting.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Which graphics chip records and encodes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChipChoice {
    /// The chip that shows the desktop, so the game chip can sleep, and the game chip while
    /// a game keeps it busy anyway. On a PC with one chip, that chip.
    #[default]
    Auto,
    /// The chip that shows the desktop. Lets the game chip sleep, uses more RAM.
    Desktop,
    /// The fast chip games run on.
    Game,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum CaptureChoice {
    /// Windows Graphics Capture, Desktop Duplication if that fails.
    #[default]
    Auto,
    Wgc,
    Duplication,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Quality {
    Low,
    Medium,
    #[default]
    High,
}

/// A key with Ctrl, Shift and Alt as the Windows hotkey control stores it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hotkey {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    /// Windows virtual-key code; 0 means no hotkey.
    pub key: u16,
}

const VK_F1: u16 = 0x70;

impl Hotkey {
    pub const NONE: Self = Self {
        ctrl: false,
        shift: false,
        alt: false,
        key: 0,
    };

    pub const fn ctrl_shift(key: u16) -> Self {
        Self {
            ctrl: true,
            shift: true,
            alt: false,
            key,
        }
    }

    pub fn is_set(&self) -> bool {
        self.key != 0
    }

    /// Set, and safe to take from every other program: a letter or digit alone would stop
    /// working everywhere else, but function keys and keys such as Pause are free to use.
    pub fn is_usable(&self) -> bool {
        let works_alone = matches!(
            self.key,
            VK_F1..=0x87 | 0x13 | 0x91 | 0x2D | 0x24 | 0x23 | 0x21 | 0x22 | 0x2C
        );
        self.is_set() && (self.ctrl || self.shift || self.alt || works_alone)
    }

    /// Text such as "Ctrl+Shift+F10".
    pub fn text(&self) -> String {
        if !self.is_set() {
            return "None".into();
        }
        let mut parts: Vec<String> = Vec::new();
        for (on, name) in [
            (self.ctrl, "Ctrl"),
            (self.shift, "Shift"),
            (self.alt, "Alt"),
        ] {
            if on {
                parts.push(name.into());
            }
        }
        parts.push(key_name(self.key));
        parts.join("+")
    }
}

fn key_name(key: u16) -> String {
    match key {
        VK_F1..=0x87 => format!("F{}", key - VK_F1 + 1),
        0x30..=0x39 | 0x41..=0x5A => char::from(key as u8).to_string(),
        0x60..=0x69 => format!("Num {}", key - 0x60),
        0x20 => "Space".into(),
        0x13 => "Pause".into(),
        0x2C => "Print Screen".into(),
        0x2D => "Insert".into(),
        0x2E => "Delete".into(),
        0x24 => "Home".into(),
        0x23 => "End".into(),
        0x21 => "Page Up".into(),
        0x22 => "Page Down".into(),
        other => format!("Key {other}"),
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Windows' name for the screen, such as `\\.\DISPLAY1`; `None` is the main screen.
    pub screen: Option<String>,
    pub chip: ChipChoice,
    pub capture: CaptureChoice,
    /// Highest picture height; 0 keeps the screen's own size.
    pub max_height: u32,
    pub fps: u32,
    pub quality: Quality,
    /// The replay length, in minutes: how much recording is kept, and how much a save
    /// writes, for the desktop and games alike.
    pub keep_minutes: u32,
    pub show_cursor: bool,
    /// Clips of a game show only the game, also while another program is in front of it.
    pub stay_on_game: bool,
    pub system_sound: bool,
    /// Percent, 100 is unchanged.
    pub system_volume: u32,
    pub mic: bool,
    /// Windows' id of the microphone; `None` is the default one.
    pub mic_device: Option<String>,
    pub mic_volume: u32,
    /// Takes background noise out of the microphone.
    pub mic_clean: bool,
    /// `None` is Videos\DeskReplay.
    pub clips_folder: Option<PathBuf>,
    /// Starts each clip's name with the program that was in front, such as "Valorant".
    pub name_after_app: bool,
    /// Saves each game's clips in a folder named after it, and other clips in "Desktop".
    pub folder_per_game: bool,
    pub save_hotkey: Hotkey,
    pub pause_hotkey: Hotkey,
    pub mic_hotkey: Hotkey,
    pub start_with_windows: bool,
    /// The badge at the top right when a clip is saved. Problems are always told.
    pub badge: bool,
    /// A short sound when a clip is saved, so it is noticed during a game.
    pub save_sound: bool,
    /// Looks for a newer version by itself. The Store's copy never does.
    pub look_for_updates: bool,
}

pub const FPS_CHOICES: [u32; 2] = [30, 60];
pub const HEIGHT_CHOICES: [u32; 4] = [0, 1440, 1080, 720];
pub const KEEP_CHOICES: [u32; 7] = [1, 2, 3, 5, 10, 15, 20];
pub const MAX_SYSTEM_VOLUME: u32 = 200;
pub const MAX_MIC_VOLUME: u32 = 400;

impl Default for Settings {
    fn default() -> Self {
        Self {
            screen: None,
            chip: ChipChoice::Auto,
            capture: CaptureChoice::Auto,
            max_height: 1080,
            fps: 60,
            quality: Quality::High,
            keep_minutes: 2,
            show_cursor: true,
            stay_on_game: true,
            system_sound: true,
            system_volume: 100,
            mic: false,
            mic_device: None,
            mic_volume: 100,
            mic_clean: true,
            clips_folder: None,
            name_after_app: true,
            folder_per_game: true,
            // NVIDIA's overlay uses Alt+F10; these do not clash with it.
            save_hotkey: Hotkey::ctrl_shift(VK_F1 + 9),
            pause_hotkey: Hotkey::ctrl_shift(VK_F1 + 8),
            mic_hotkey: Hotkey::ctrl_shift(VK_F1 + 7),
            start_with_windows: false,
            badge: true,
            save_sound: true,
            look_for_updates: true,
        }
    }
}

fn nearest(choices: &[u32], value: u32) -> u32 {
    *choices
        .iter()
        .min_by_key(|c| c.abs_diff(value))
        .unwrap_or(&choices[0])
}

impl Settings {
    /// Brings every value back into the range the app supports.
    pub fn corrected(self) -> Self {
        Self {
            fps: nearest(&FPS_CHOICES, self.fps),
            max_height: nearest(&HEIGHT_CHOICES, self.max_height),
            keep_minutes: nearest(&KEEP_CHOICES, self.keep_minutes),
            system_volume: self.system_volume.min(MAX_SYSTEM_VOLUME),
            mic_volume: self.mic_volume.min(MAX_MIC_VOLUME),
            ..self
        }
    }

    /// How long a saved clip is: the whole replay.
    pub fn replay_seconds(&self) -> u32 {
        self.keep_minutes.saturating_mul(60)
    }

    /// Reads the settings; a missing or broken file gives the defaults.
    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            // Notepad and PowerShell may start the file with a byte-order mark.
            .and_then(|text| serde_json::from_str::<Self>(text.trim_start_matches('\u{feff}')).ok())
            .unwrap_or_default()
            .corrected()
    }

    /// Writes through a temporary file, so a power cut never leaves half a file.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let text = serde_json::to_string_pretty(self).map_err(std::io::Error::other)?;
        let temporary = path.with_extension("tmp");
        std::fs::write(&temporary, text)?;
        std::fs::rename(&temporary, path)
    }

    /// Bits per second for a picture of `height` lines: 20 Mbit/s at 1080p60 on High.
    pub fn bitrate(&self, (width, height): (u32, u32)) -> u32 {
        let at_1080p60 = match self.quality {
            Quality::Low => 8_000_000u64,
            Quality::Medium => 12_000_000,
            Quality::High => 20_000_000,
        };
        let pixels = u64::from(width) * u64::from(height);
        // Fewer pixels need less, but not proportionally less.
        let size = (pixels as f64 / (1920.0 * 1080.0)).powf(0.75);
        let rate = if self.fps <= 30 { 0.6 } else { 1.0 };
        ((at_1080p60 as f64 * size * rate) as u64).clamp(1_000_000, 100_000_000) as u32
    }

    /// Whether these changes need the recording to start again.
    pub fn needs_restart(&self, old: &Self) -> bool {
        let recording = |s: &Self| {
            (
                s.screen.clone(),
                s.chip,
                s.capture,
                s.max_height,
                s.fps,
                s.quality,
                s.keep_minutes,
                s.show_cursor,
            )
        };
        let sound = |s: &Self| {
            (
                s.system_sound,
                s.system_volume,
                s.mic,
                s.mic_device.clone(),
                s.mic_volume,
                s.mic_clean,
            )
        };
        recording(self) != recording(old) || sound(self) != sound(old)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_this_version_does_not_know_leave_the_others_as_they_are() {
        // As a test version with statistics over games wrote them.
        let text = r#"{"fps": 30, "stats": {"on": true, "view": "Advanced"}, "keep_minutes": 3}"#;
        let settings: Settings = serde_json::from_str(text).unwrap();
        assert_eq!((settings.fps, settings.keep_minutes), (30, 3));
    }

    #[test]
    fn defaults_record_1080p60_high_and_keep_a_two_minute_replay() {
        let s = Settings::default();
        assert_eq!(
            (s.max_height, s.fps, s.quality, s.keep_minutes),
            (1080, 60, Quality::High, 2)
        );
        assert_eq!(s.replay_seconds(), 120);
        let huge = Settings {
            keep_minutes: u32::MAX,
            ..Settings::default()
        };
        assert_eq!(
            huge.replay_seconds(),
            u32::MAX,
            "no wrap past the largest number"
        );
        assert_eq!(s.save_hotkey.text(), "Ctrl+Shift+F10");
        assert_eq!(s.pause_hotkey.text(), "Ctrl+Shift+F9");
        assert!(s.folder_per_game);
    }

    #[test]
    fn values_out_of_range_are_corrected() {
        let s = Settings {
            fps: 144,
            max_height: 1000,
            keep_minutes: 99,
            mic_volume: 5000,
            ..Settings::default()
        }
        .corrected();
        assert_eq!(
            (s.fps, s.max_height, s.keep_minutes, s.mic_volume),
            (60, 1080, 20, 400)
        );
    }

    #[test]
    fn a_file_from_before_the_single_replay_length_keeps_its_length() {
        let dir = std::env::temp_dir().join(format!("deskreplay-length-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        std::fs::write(&path, r#"{"keep_minutes": 5, "clip_seconds": 60}"#).unwrap();
        assert_eq!(Settings::load(&path).replay_seconds(), 300);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_badge_is_on_until_it_is_switched_off() {
        let dir = std::env::temp_dir().join(format!("deskreplay-badge-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        for (file, badge) in [
            // Windows' notification of the first versions, which is something else.
            (r#"{"notify": false}"#, true),
            (r#"{"badge": false}"#, false),
            ("{}", true),
        ] {
            std::fs::write(&path, file).unwrap();
            assert_eq!(Settings::load(&path).badge, badge, "{file}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn plain_letters_need_ctrl_shift_or_alt_but_function_keys_do_not() {
        let plain = |key| Hotkey {
            ctrl: false,
            shift: false,
            alt: false,
            key,
        };
        assert!(
            !plain(0x41).is_usable(),
            "A alone would stop working everywhere else"
        );
        assert!(
            Hotkey {
                ctrl: true,
                ..plain(0x41)
            }
            .is_usable()
        );
        assert!(plain(0x78).is_usable(), "F9 alone is fine");
        assert!(plain(0x13).is_usable(), "Pause alone is fine");
        assert!(!Hotkey::NONE.is_usable());
    }

    #[test]
    fn a_file_starting_with_a_byte_order_mark_still_loads() {
        let dir = std::env::temp_dir().join(format!("deskreplay-bom-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        std::fs::write(&path, "\u{feff}{\"fps\": 30}").unwrap();
        assert_eq!(Settings::load(&path).fps, 30);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_broken_or_old_file_gives_working_settings() {
        let dir = std::env::temp_dir().join(format!("deskreplay-settings-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        std::fs::write(&path, "{ not json").unwrap();
        assert_eq!(Settings::load(&path), Settings::default());
        std::fs::write(&path, r#"{"fps": 30, "unknown_old_option": 1}"#).unwrap();
        let s = Settings::load(&path);
        assert_eq!((s.fps, s.keep_minutes), (30, 2));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn saved_settings_load_back_the_same() {
        let dir = std::env::temp_dir().join(format!("deskreplay-roundtrip-{}", std::process::id()));
        let path = dir.join("settings.json");
        let s = Settings {
            mic: true,
            mic_device: Some("{0.0.1}.{abc}".into()),
            ..Settings::default()
        };
        s.save(&path).unwrap();
        assert_eq!(Settings::load(&path), s);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn bitrate_follows_quality_size_and_frame_rate() {
        let high = Settings::default();
        assert_eq!(high.bitrate((1920, 1080)), 20_000_000);
        let low30 = Settings {
            quality: Quality::Low,
            fps: 30,
            ..Settings::default()
        };
        assert_eq!(low30.bitrate((1920, 1080)), 4_800_000);
        let small = high.bitrate((1280, 720));
        assert!((10_000_000..15_000_000).contains(&small), "{small}");
    }

    #[test]
    fn only_recording_changes_restart_the_recording() {
        let old = Settings::default();
        assert!(
            !Settings {
                badge: false,
                start_with_windows: true,
                ..old.clone()
            }
            .needs_restart(&old)
        );
        assert!(
            Settings {
                fps: 30,
                ..old.clone()
            }
            .needs_restart(&old)
        );
        assert!(
            Settings {
                mic: true,
                ..old.clone()
            }
            .needs_restart(&old)
        );
        assert!(
            Settings {
                mic_clean: false,
                ..old.clone()
            }
            .needs_restart(&old)
        );
    }

    #[test]
    fn hotkey_text_names_keys_people_know() {
        assert_eq!(
            Hotkey {
                ctrl: false,
                shift: false,
                alt: true,
                key: 0x53
            }
            .text(),
            "Alt+S"
        );
        assert_eq!(Hotkey::ctrl_shift(0x61).text(), "Ctrl+Shift+Num 1");
        assert_eq!(Hotkey::NONE.text(), "None");
    }
}
