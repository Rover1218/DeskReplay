//! Puts the app in its place for this person, and takes it away again. No admin rights: it
//! goes in the person's own programs folder, with their own startup entry and Start menu.

use std::fs::File;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use deskreplay::settings::Settings;
use deskreplay::setup::Answers;
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, WAIT_OBJECT_0, WPARAM};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
    QueryFullProcessImageNameW, WaitForSingleObject,
};
use windows::Win32::UI::Shell::{
    FOLDERID_Programs, FOLDERID_UserProgramFiles, IShellLinkW, ShellLink,
};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, GetWindowThreadProcessId, IsWindow, PostMessageW, WM_CLOSE,
};
use windows::core::{HSTRING, Interface, Owned, PCWSTR, PWSTR};

use super::registry::{self, keys};
use super::system::{self, fine_if_missing};
use super::{Names, startup};

/// The app may first finish a clip (up to a minute) and then stop recording.
const LONGEST_CLOSE: Duration = Duration::from_secs(90);
/// Just after the app ends, Windows or a virus scanner can hold its file a little longer.
const FILE_TRIES: u32 = 20;
const FILE_WAIT: Duration = Duration::from_millis(250);

/// The app's own licence and those of the libraries in it, which ask to go along with it.
const LICENCES: [&str; 2] = [
    include_str!("../../LICENSE"),
    include_str!("../../THIRD-PARTY-NOTICES.txt"),
];

/// Where the app goes.
pub struct Places {
    pub program: PathBuf,
    shortcut: PathBuf,
    /// A folder for things that may be deleted.
    discarded: PathBuf,
}

impl Places {
    pub fn of_this_person() -> Self {
        if let Some(home) = system::test_home() {
            return Self::under(
                &home.join("Programs"),
                &home.join("Start"),
                &home.join("Temp"),
            );
        }
        let local = system::local_data();
        let programs = system::known_folder(&FOLDERID_UserProgramFiles)
            .unwrap_or_else(|| local.join("Programs"));
        let start =
            system::known_folder(&FOLDERID_Programs).unwrap_or_else(|| local.join("DeskReplay"));
        Self::under(&programs, &start, &local.join("Temp"))
    }

    fn under(programs: &Path, start: &Path, discarded: &Path) -> Self {
        Self {
            program: programs.join("DeskReplay").join("DeskReplay.exe"),
            shortcut: start.join("DeskReplay.lnk"),
            discarded: discarded.to_path_buf(),
        }
    }

    pub fn folder(&self) -> &Path {
        self.program.parent().unwrap_or(&self.program)
    }

    pub fn installed(&self) -> bool {
        self.program.is_file()
    }
}

/// Installs or updates the app from this program file, with the person's answers, if setup
/// asked. If that fails, a copy that was running is started again, so recording does not
/// stop because of it.
pub fn install(
    places: &Places,
    start_with_windows: bool,
    answers: Option<&Answers>,
) -> Result<(), String> {
    let in_use = places
        .installed()
        .then(|| Settings::load(&super::settings_path()).clips_folder)
        .flatten();
    if let Some(folder) = answers.and_then(|a| new_folder(a, in_use.as_deref())) {
        check_folder(folder)?;
    }
    with_app_closed(&places.program, || {
        put_in_place(places, start_with_windows, answers)
    })
}

/// Puts this program in the place of a portable copy, and nothing anywhere else.
pub fn renew(program: &Path) -> Result<(), String> {
    with_app_closed(program, || put_program(&this_program()?, program))
}

/// Does `work` while the app does not run. If it fails, a copy that was running is started
/// again.
fn with_app_closed(
    program: &Path,
    work: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    let closed = close_running(program)?;
    let result = work();
    if result.is_err()
        && let Some(program) = closed
        && let Err(e) = launch(&program, true)
    {
        system::log(&format!("the closed app could not be started again: {e}"));
    }
    result
}

/// For the Store's copy, which Windows has put in its place, and for a portable one: only
/// keeps the answers. Saved last, because their file says that the person was asked.
pub fn begin(start_with_windows: bool, answers: &Answers) -> Result<(), String> {
    if let Some(folder) = new_folder(answers, None) {
        check_folder(folder)?;
    }
    startup::set_for_this_copy(start_with_windows).map_err(startup_words)?;
    keep_answers(answers)
}

fn put_in_place(
    places: &Places,
    start_with_windows: bool,
    answers: Option<&Answers>,
) -> Result<(), String> {
    put_program(&this_program()?, &places.program)?;
    if let Some(answers) = answers {
        keep_answers(answers)?;
    }
    make_shortcut(places).map_err(|e| format!("The Start menu entry failed: {}", e.message()))?;
    list_in_settings(places).map_err(|e| format!("Windows' list of apps refused it: {e}"))?;
    startup::set(&places.program, start_with_windows).map_err(startup_words)
}

/// The program and the licences, which lie beside it.
fn put_program(from: &Path, to: &Path) -> Result<(), String> {
    if !same_file(from, to) {
        copy_program(from, to)
            .map_err(|e| format!("The app could not be copied into place: {e}"))?;
    }
    std::fs::write(licences_beside(to), LICENCES.join("\n"))
        .map_err(|e| format!("The file with the licences could not be written: {e}"))
}

fn licences_beside(program: &Path) -> PathBuf {
    program.with_file_name("Licences.txt")
}

fn startup_words(why: String) -> String {
    format!("“Start with Windows” could not be set: {why}")
}

fn keep_answers(answers: &Answers) -> Result<(), String> {
    save_answers(answers, &super::settings_path())
        .map_err(|e| format!("Your choices could not be saved: {e}"))
}

/// Takes the app away: all but the person's clips.
pub fn remove(places: &Places) -> Result<(), String> {
    close_running(&places.program)?;
    startup::forget(&places.program)
        .map_err(|e| format!("“Start with Windows” could not be turned off: {e}"))?;
    let words = |e: io::Error| format!("Some files could not be deleted: {e}");
    fine_if_missing(std::fs::remove_file(&places.shortcut)).map_err(words)?;
    system::remove_data(&system::app_dir()).map_err(words)?;
    discard_program(places).map_err(words)?;
    // Last, so a removal that failed can be tried again from Settings.
    registry::delete_key(keys().installed)
        .map_err(|e| format!("Windows' list of apps could not be changed: {e}"))
}

/// Starts the app at `program`, in the tray only if `quiet`.
pub fn launch(program: &Path, quiet: bool) -> io::Result<()> {
    let mut command = std::process::Command::new(program);
    if quiet {
        command.arg("--background");
    }
    if let Some(folder) = program.parent() {
        command.current_dir(folder);
    }
    command.spawn().map(drop)
}

fn this_program() -> Result<PathBuf, String> {
    std::env::current_exe().map_err(|e| format!("This program's own path is unknown: {e}"))
}

pub fn same_file(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

// ---- The running copy ----

/// Asks the running app to quit and waits until it has; returns its program, if it ran. That
/// is `usual`, should Windows not say.
fn close_running(usual: &Path) -> Result<Option<PathBuf>, String> {
    let Ok(window) = (unsafe { FindWindowW(Names::of_this_copy().host, PCWSTR::null()) }) else {
        return Ok(None);
    };
    // Windows says no for an app started as administrator; or it just ended by itself.
    let refused = || {
        if unsafe { IsWindow(Some(window)) }.as_bool() {
            Err(
                "DeskReplay is running and could not be closed. Quit it from its icon next to \
                 the clock, then try again.",
            )
        } else {
            Ok(())
        }
    };
    let Some(process) = process_of(window) else {
        return refused().map(|()| None).map_err(String::from);
    };
    let program = program_of(*process).unwrap_or_else(|| usual.to_path_buf());
    if unsafe { PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0)) }.is_err() {
        refused()?;
    }
    let ended = unsafe { WaitForSingleObject(*process, LONGEST_CLOSE.as_millis() as u32) };
    if ended == WAIT_OBJECT_0 {
        Ok(Some(program))
    } else {
        Err(
            "DeskReplay has not closed yet and may have stopped recording. If it shows a \
             message, answer that first, then try again here."
                .into(),
        )
    }
}

fn process_of(window: HWND) -> Option<Owned<HANDLE>> {
    let mut id = 0;
    unsafe { GetWindowThreadProcessId(window, Some(&mut id)) };
    let access = PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION;
    let process = unsafe { OpenProcess(access, false, id) }.ok()?;
    // SAFETY: the handle is new and nothing else closes it.
    Some(unsafe { Owned::new(process) })
}

pub fn program_of(process: HANDLE) -> Option<PathBuf> {
    let mut buffer = [0u16; 1024];
    let mut length = buffer.len() as u32;
    let text = PWSTR(buffer.as_mut_ptr());
    unsafe { QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, text, &mut length) }.ok()?;
    Some(String::from_utf16_lossy(&buffer[..length as usize]).into())
}

// ---- Files ----

/// Writes the program beside its place first, so a failure leaves the old one working. Only
/// its contents are copied, not the "from the internet" mark of a download: the person has
/// answered for that by running setup, and Windows would ask again at every sign-in.
fn copy_program(from: &Path, to: &Path) -> io::Result<()> {
    if let Some(folder) = to.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let fresh = to.with_extension("new");
    let result =
        copy_contents(from, &fresh).and_then(|()| when_free(|| std::fs::rename(&fresh, to)));
    if result.is_err() {
        let _ = std::fs::remove_file(&fresh);
    }
    result
}

/// The folder for clips, if it is not the one in use. That one may be on a drive that is
/// unplugged just now, which is no reason to refuse an update.
fn new_folder<'a>(answers: &'a Answers, in_use: Option<&Path>) -> Option<&'a Path> {
    let folder = answers.clips_folder.as_deref()?;
    (in_use != Some(folder)).then_some(folder)
}

/// Saves the answers with the other settings as they are now. The app must have ended, so it
/// does not change them in between.
fn save_answers(answers: &Answers, saved: &Path) -> io::Result<()> {
    answers.put_in(Settings::load(saved)).save(saved)
}

/// Whether the app can keep its files in its own folder. A portable copy cannot when it was
/// unzipped in a folder for administrators, or on a disk that cannot be written to.
pub fn check_own_folder() -> Result<(), String> {
    try_folder(&system::app_dir()).map_err(|e| {
        format!(
            "DeskReplay cannot keep its files in the folder it was unzipped to. Move it to \
             another one, such as Documents, and start it again. ({e})"
        )
    })
}

fn check_folder(folder: &Path) -> Result<(), String> {
    try_folder(folder).map_err(|e| {
        let folder = folder.display();
        format!("Clips cannot be saved in {folder}. Choose another folder. ({e})")
    })
}

/// Whether clips can be saved in `folder`: makes it if need be, and writes a small file.
fn try_folder(folder: &Path) -> io::Result<()> {
    std::fs::create_dir_all(folder)?;
    let file = folder.join(format!("deskreplay-{}.tmp", std::process::id()));
    std::fs::write(&file, "x")?;
    std::fs::remove_file(&file)
}

fn copy_contents(from: &Path, to: &Path) -> io::Result<()> {
    let data = std::fs::read(from)?;
    let mut file = File::create(to)?;
    file.write_all(&data)?;
    file.sync_all()
}

/// Tries again for a few seconds while another program holds the file.
fn when_free(act: impl Fn() -> io::Result<()>) -> io::Result<()> {
    for _ in 1..FILE_TRIES {
        match act() {
            Err(e) if e.kind() != io::ErrorKind::NotFound => std::thread::sleep(FILE_WAIT),
            other => return other,
        }
    }
    act()
}

/// A running program cannot delete its own file, but it can move it: the uninstaller, which
/// is that file, moves itself among the temporary files, for Windows' disk clean-up. It can
/// only move within its drive, so if those are on another one it moves beside its folder.
fn discard_program(places: &Places) -> io::Result<()> {
    let program = &places.program;
    let itself = this_program().is_ok_and(|this| same_file(&this, program));
    if itself {
        let name = format!("DeskReplay-removed-{}.tmp", std::process::id());
        std::fs::create_dir_all(&places.discarded)
            .and_then(|()| std::fs::rename(program, places.discarded.join(&name)))
            .or_else(|_| std::fs::rename(program, places.folder().with_file_name(&name)))?;
    } else {
        when_free(|| fine_if_missing(std::fs::remove_file(program)))?;
    }
    fine_if_missing(std::fs::remove_file(licences_beside(program)))?;
    // Only goes if it is empty: nothing else in it is ours.
    let _ = std::fs::remove_dir(places.folder());
    Ok(())
}

// ---- Windows' Start menu and list of apps ----

/// COM must be ready on this thread.
fn make_shortcut(places: &Places) -> windows::core::Result<()> {
    if let Some(folder) = places.shortcut.parent() {
        std::fs::create_dir_all(folder)?;
    }
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(&HSTRING::from(places.program.as_path()))?;
        link.SetWorkingDirectory(&HSTRING::from(places.folder()))?;
        link.SetDescription(&HSTRING::from("Instant replay for the desktop and games"))?;
        link.cast::<IPersistFile>()?
            .Save(&HSTRING::from(places.shortcut.as_path()), true)
    }
}

/// The app's line in Settings > Apps, with the way to remove it.
fn list_in_settings(places: &Places) -> Result<(), String> {
    let key = keys().installed;
    let program = places.program.display();
    let size = std::fs::metadata(&places.program).map_or(0, |m| m.len().div_ceil(1024));
    for (name, text) in [
        ("DisplayName", "DeskReplay".to_string()),
        ("DisplayVersion", env!("CARGO_PKG_VERSION").to_string()),
        ("Publisher", env!("CARGO_PKG_AUTHORS").to_string()),
        ("DisplayIcon", program.to_string()),
        ("InstallLocation", places.folder().display().to_string()),
        ("UninstallString", format!("\"{program}\" --uninstall")),
        (
            "QuietUninstallString",
            format!("\"{program}\" --uninstall --silent"),
        ),
    ] {
        registry::set_text(key, name, &text)?;
    }
    let size = u32::try_from(size).unwrap_or(0);
    for (name, number) in [("EstimatedSize", size), ("NoModify", 1), ("NoRepair", 1)] {
        registry::set_number(key, name, number)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use deskreplay::settings::Quality;

    use super::*;

    /// A folder of a test's own, deleted with it.
    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let id = std::process::id();
            let path = std::env::temp_dir().join(format!("deskreplay-{name}-{id}"));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn places(folder: &Folder) -> Places {
        let at = |name: &str| folder.0.join(name);
        Places::under(&at("Programs"), &at("Start"), &at("Temp"))
    }

    #[test]
    fn a_folder_for_clips_is_made_and_left_clean() {
        let folder = Folder::new("clips");
        let clips = folder.0.join("My games").join("Clips");
        try_folder(&clips).unwrap();
        assert_eq!(std::fs::read_dir(&clips).unwrap().count(), 0);
        // A file is in the way, so there can be no folder.
        let file = folder.0.join("file");
        std::fs::write(&file, "x").unwrap();
        assert!(try_folder(&file.join("Clips")).is_err());
    }

    fn answers(clips_folder: Option<&Path>) -> Answers {
        Answers {
            max_height: 720,
            fps: 30,
            quality: Quality::Medium,
            mic: true,
            clips_folder: clips_folder.map(Path::to_path_buf),
        }
    }

    #[test]
    fn what_the_app_changed_while_setup_was_open_is_kept() {
        let folder = Folder::new("answers");
        let saved = folder.0.join("settings.json");
        let changed_meanwhile = Settings {
            keep_minutes: 5,
            mic_volume: 150,
            show_cursor: false,
            ..Settings::default()
        };
        changed_meanwhile.save(&saved).unwrap();

        save_answers(&answers(None), &saved).unwrap();

        let expected = Settings {
            max_height: 720,
            fps: 30,
            quality: Quality::Medium,
            mic: true,
            ..changed_meanwhile
        };
        assert_eq!(Settings::load(&saved), expected);
    }

    #[test]
    fn a_folder_that_cannot_be_used_is_refused_in_words() {
        let folder = Folder::new("refused");
        let file = folder.0.join("file");
        std::fs::write(&file, "x").unwrap();
        let why = check_folder(&file.join("Clips")).unwrap_err();
        assert!(why.contains("Choose another folder."), "{why}");
        assert!(check_folder(&folder.0.join("Clips")).is_ok());
    }

    #[test]
    fn only_a_new_folder_for_clips_is_tried() {
        let (unplugged, other) = (Path::new(r"Q:\Clips"), Path::new(r"C:\Other"));
        let in_use = Some(unplugged);
        assert_eq!(new_folder(&answers(Some(unplugged)), in_use), None);
        assert_eq!(new_folder(&answers(Some(other)), in_use), Some(other));
        assert_eq!(new_folder(&answers(None), in_use), None);
        // A new install has no folder in use yet.
        assert_eq!(new_folder(&answers(Some(other)), None), Some(other));
    }

    #[test]
    fn an_update_replaces_the_program_and_leaves_nothing_beside_it() {
        let folder = Folder::new("update");
        let places = places(&folder);
        let from = folder.0.join("DeskReplay-Setup.exe");
        assert!(!places.installed());
        for contents in ["the first version", "v2"] {
            std::fs::write(&from, contents).unwrap();
            copy_program(&from, &places.program).unwrap();
            assert_eq!(std::fs::read_to_string(&places.program).unwrap(), contents);
        }
        assert!(places.installed());
        assert_eq!(std::fs::read_dir(places.folder()).unwrap().count(), 1);
    }

    #[test]
    fn a_portable_copy_is_replaced_where_it_lies_and_keeps_its_files() {
        let folder = Folder::new("portable");
        let program = folder.0.join("My DeskReplay.exe");
        let from = folder.0.join("data").join("DeskReplay-Setup.exe");
        std::fs::create_dir_all(from.parent().unwrap()).unwrap();
        std::fs::write(&program, "old").unwrap();
        std::fs::write(&from, "new").unwrap();
        std::fs::write(folder.0.join("portable.txt"), "").unwrap();

        put_program(&from, &program).unwrap();

        assert_eq!(std::fs::read_to_string(&program).unwrap(), "new");
        let mut names: Vec<_> = std::fs::read_dir(&folder.0)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        let expected = ["Licences.txt", "My DeskReplay.exe", "data", "portable.txt"];
        assert_eq!(names, expected);
    }

    #[test]
    fn the_mark_of_a_download_is_not_copied() {
        let folder = Folder::new("mark");
        let places = places(&folder);
        let from = folder.0.join("DeskReplay-Setup.exe");
        std::fs::write(&from, "program").unwrap();
        let mark = |p: &Path| PathBuf::from(format!("{}:Zone.Identifier", p.display()));
        std::fs::write(mark(&from), "[ZoneTransfer]\r\nZoneId=3\r\n").unwrap();

        copy_program(&from, &places.program).unwrap();

        assert!(std::fs::read(mark(&from)).is_ok());
        assert!(std::fs::read(mark(&places.program)).is_err());
    }

    #[test]
    fn a_failed_update_leaves_the_old_program() {
        let folder = Folder::new("failed");
        let places = places(&folder);
        let from = folder.0.join("DeskReplay-Setup.exe");
        std::fs::write(&from, "old").unwrap();
        copy_program(&from, &places.program).unwrap();

        let missing = folder.0.join("missing.exe");
        assert!(copy_program(&missing, &places.program).is_err());

        assert_eq!(std::fs::read_to_string(&places.program).unwrap(), "old");
        assert_eq!(std::fs::read_dir(places.folder()).unwrap().count(), 1);
    }

    #[test]
    fn the_licences_name_every_author_who_asks_for_it_and_go_with_the_program() {
        let text = LICENCES.join("\n");
        for owner in ["Rover1218", "Xiph.Org Foundation", "The Rust Project"] {
            assert!(text.contains(owner), "{owner}");
        }
        let folder = Folder::new("licences");
        let places = places(&folder);
        std::fs::create_dir_all(places.folder()).unwrap();
        std::fs::write(&places.program, "program").unwrap();
        std::fs::write(licences_beside(&places.program), text).unwrap();

        discard_program(&places).unwrap();
        assert!(!places.folder().exists());
    }

    #[test]
    fn discarding_the_program_leaves_files_that_are_not_ours() {
        let folder = Folder::new("discard");
        let places = places(&folder);
        let from = folder.0.join("DeskReplay-Setup.exe");
        std::fs::write(&from, "program").unwrap();
        copy_program(&from, &places.program).unwrap();
        let other = places.folder().join("notes.txt");
        std::fs::write(&other, "mine").unwrap();

        discard_program(&places).unwrap();
        assert!(!places.installed());
        assert!(other.exists());

        std::fs::remove_file(&other).unwrap();
        discard_program(&places).unwrap();
        assert!(!places.folder().exists());
    }
}
