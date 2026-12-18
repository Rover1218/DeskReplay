//! For pictures of DeskReplay that anybody may see: a test copy started with
//! `DESKREPLAY_SAMPLE=144` shows made-up names in place of this PC's devices and folders, and
//! Windows' own blue. The number is its size, in dots per inch; 96 is 100%. The graphics
//! chips stay real, since the RAM it shows depends on them, and so does all of This PC.

use std::path::{Path, PathBuf};

use deskreplay::library::{self, ClipFile};
use deskreplay::settings::{ChipChoice, Settings};
use deskreplay::win::audio::Device;
use windows::Win32::UI::HiDpi::GetDpiForSystem;

use super::system;
use super::window::Choices;

const PERSON: &str = r"C:\Users\You";

/// The size for pictures; none in every other run.
fn size() -> Option<u32> {
    system::test_home()?;
    let size = std::env::var("DESKREPLAY_SAMPLE").ok()?.parse().ok()?;
    (96..=384).contains(&size).then_some(size)
}

pub fn is_on() -> bool {
    size().is_some()
}

/// How big the app draws its windows, in dots per inch.
pub fn dpi() -> u32 {
    // SAFETY: it takes nothing and can be called at any time.
    size().unwrap_or_else(|| unsafe { GetDpiForSystem() })
}

/// A folder as the app's windows show it.
pub fn folder_text(folder: &Path) -> String {
    if !is_on() {
        return folder.display().to_string();
    }
    let person = std::env::var_os("USERPROFILE").map(PathBuf::from);
    made_up(folder, system::test_home(), person)
        .display()
        .to_string()
}

/// The folder as it would be for somebody else.
fn made_up(folder: &Path, home: Option<PathBuf>, person: Option<PathBuf>) -> PathBuf {
    let videos = home.as_ref().map(|home| home.join(system::VIDEOS));
    for (real, shown) in [
        (videos, Path::new(PERSON).join(system::VIDEOS)),
        (home, Path::new(PERSON).join("AppData").join("Local")),
        (person, PERSON.into()),
    ] {
        if let Some(rest) = real.and_then(|real| folder.strip_prefix(real).ok()) {
            return shown.join(rest);
        }
    }
    folder.to_path_buf()
}

/// What the main window shows of the settings and the PC. Only the window: nothing is
/// recorded differently because of it.
pub fn shown(settings: Settings, found: Choices) -> (Settings, Choices) {
    if !is_on() {
        return (settings, found);
    }
    let settings = Settings {
        chip: ChipChoice::Auto,
        mic: true,
        clips_folder: None,
        start_with_windows: true,
        badge: true,
        save_sound: true,
        ..settings
    };
    let microphone = Device {
        id: "sample".into(),
        name: "Microphone (USB)".into(),
    };
    let found = Choices {
        mics: vec![microphone],
        speakers: Some("Speakers".into()),
        ..found
    };
    (settings, found)
}

/// The made-up clips, newest first; none in every other run.
pub fn clips(folder: &Path) -> Vec<ClipFile> {
    if is_on() {
        library::list(folder).unwrap_or_default()
    } else {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_of_this_person_get_somebody_elses_name() {
        let home = || Some(PathBuf::from(r"E:\Tests\Home"));
        let person = || Some(PathBuf::from(r"C:\Users\Real Name"));
        for (folder, shown) in [
            (
                r"C:\Users\Real Name\Videos\DeskReplay",
                r"C:\Users\You\Videos\DeskReplay",
            ),
            (
                r"E:\Tests\Home\Videos\DeskReplay",
                r"C:\Users\You\Videos\DeskReplay",
            ),
            (
                r"E:\Tests\Home\Programs\DeskReplay",
                r"C:\Users\You\AppData\Local\Programs\DeskReplay",
            ),
            (r"D:\Clips", r"D:\Clips"),
        ] {
            let got = made_up(Path::new(folder), home(), person());
            assert_eq!(got, Path::new(shown));
        }
    }
}
