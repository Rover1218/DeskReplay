//! The rules behind installing and removing the app, apart from Windows: which job a start of
//! the program is for, and whether it starts with Windows.

use std::path::{Path, PathBuf};

use crate::settings::{Quality, Settings};

/// What a start of the program file is for. The one file is the app, its setup and its
/// uninstaller. The Store's copy is always the app, which welcomes the person first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Job {
    App,
    Welcome,
    Install,
    Remove,
}

impl Job {
    /// `--setup` and `--uninstall` say so; a file named like "DeskReplay-Setup.exe" is setup
    /// without being told, because that is how people are given it.
    pub fn of(program: &Path, args: &[String]) -> Self {
        let has = |flag: &str| args.iter().any(|a| a == flag);
        let name = program.file_stem().unwrap_or_default();
        if has("--uninstall") {
            Self::Remove
        } else if has("--setup") || name.to_string_lossy().to_lowercase().contains("setup") {
            Self::Install
        } else {
            Self::App
        }
    }
}

/// What the person answered in setup. Kept apart from the other settings, because the running
/// app can change those while setup is open.
#[derive(Clone, Debug, PartialEq)]
pub struct Answers {
    pub max_height: u32,
    pub fps: u32,
    pub quality: Quality,
    pub mic: bool,
    /// None is the usual folder.
    pub clips_folder: Option<PathBuf>,
}

impl Answers {
    /// These settings with the answers in them.
    pub fn put_in(&self, settings: Settings) -> Settings {
        Settings {
            max_height: self.max_height,
            fps: self.fps,
            quality: self.quality,
            mic: self.mic,
            clips_folder: self.clips_folder.clone(),
            ..settings
        }
        .corrected()
    }
}

/// What Windows runs at sign-in: the app, quietly in the tray.
pub fn startup_command(program: &Path) -> String {
    format!("\"{}\" --background", program.display())
}

/// Whether setup's "Start with Windows" switch begins on. It does for a new install; an
/// update keeps what the person chose.
pub fn startup_begins_on(installed: bool, on_now: bool) -> bool {
    !installed || on_now
}

/// Task Manager and Settings turn a startup app off with a mark kept apart from its entry:
/// the mark's first byte is odd for off. No mark means on.
pub fn turned_off_in_windows(mark: &[u8]) -> bool {
    mark.first().is_some_and(|first| first % 2 == 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(program: &str, args: &[&str]) -> Job {
        let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
        Job::of(Path::new(program), &args)
    }

    #[test]
    fn the_installed_program_is_the_app() {
        let installed = r"C:\Users\a\AppData\Local\Programs\DeskReplay\DeskReplay.exe";
        assert_eq!(job(installed, &[]), Job::App);
        assert_eq!(job(installed, &["--background"]), Job::App);
    }

    #[test]
    fn a_file_named_setup_is_setup_also_when_downloaded_twice() {
        for name in [
            "DeskReplay-Setup.exe",
            "deskreplay-setup.exe",
            "DeskReplay-Setup (1).exe",
        ] {
            let path = format!(r"C:\Users\a\Downloads\{name}");
            assert_eq!(job(&path, &[]), Job::Install, "{name}");
        }
    }

    #[test]
    fn a_folder_named_setup_does_not_make_the_app_setup() {
        assert_eq!(job(r"D:\Setup files\DeskReplay.exe", &[]), Job::App);
    }

    #[test]
    fn the_arguments_decide_before_the_name() {
        assert_eq!(job("DeskReplay.exe", &["--setup"]), Job::Install);
        assert_eq!(job("DeskReplay.exe", &["--uninstall"]), Job::Remove);
        assert_eq!(job("DeskReplay-Setup.exe", &["--uninstall"]), Job::Remove);
    }

    #[test]
    fn windows_starts_the_app_quietly_and_a_path_with_spaces_works() {
        assert_eq!(
            startup_command(Path::new(r"C:\My apps\DeskReplay.exe")),
            r#""C:\My apps\DeskReplay.exe" --background"#
        );
    }

    #[test]
    fn a_new_install_starts_with_windows_unless_the_person_says_no() {
        assert!(startup_begins_on(false, false));
        assert!(startup_begins_on(false, true));
    }

    #[test]
    fn an_update_keeps_the_choice_made_before() {
        assert!(startup_begins_on(true, true));
        assert!(!startup_begins_on(true, false));
    }

    #[test]
    fn a_mark_from_task_manager_turns_startup_off() {
        assert!(turned_off_in_windows(&[3, 0, 0, 0, 1, 2, 3, 4]));
        assert!(turned_off_in_windows(&[7, 0, 0, 0]));
        assert!(!turned_off_in_windows(&[2, 0, 0, 0]));
        assert!(!turned_off_in_windows(&[6, 0, 0, 0]));
        assert!(!turned_off_in_windows(&[]));
    }
}
