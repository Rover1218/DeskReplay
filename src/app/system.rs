//! Small things the app asks Windows for: folders, free space, time, opening files,
//! the Recycle Bin, and a short log.

use std::io::Write;
use std::path::{Path, PathBuf};

use deskreplay::comeback::Hushed;
use deskreplay::library::LocalTime;
use windows::Win32::Foundation::HWND;
use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::UI::Shell::{
    FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, FOF_WANTNUKEWARNING,
    FOLDERID_Videos, FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog,
    KF_FLAG_DEFAULT, SHFILEOPSTRUCTW, SHFileOperationW, SHGetKnownFolderPath, SIGDN_FILESYSPATH,
    ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{GUID, HSTRING, PCWSTR, w};

use super::{portable, store};

const LOG_LIMIT: u64 = 1024 * 1024;

/// `DESKREPLAY_HOME`: a test copy keeps everything in this folder instead of the usual
/// places, so it never touches the real settings. A name alone is a folder in the usual one.
pub fn test_home() -> Option<PathBuf> {
    let home = std::env::var_os("DESKREPLAY_HOME").filter(|home| !home.is_empty())?;
    Some(usual_dir().join(home))
}

/// Settings, log and the recording buffer.
pub fn app_dir() -> PathBuf {
    test_home().unwrap_or_else(usual_dir)
}

/// `%LOCALAPPDATA%\DeskReplay`, or the own folder of the Store's or a portable copy.
fn usual_dir() -> PathBuf {
    // Tests never write into the folder of the copy that somebody uses on this PC.
    if cfg!(test) {
        return std::env::temp_dir().join("deskreplay-tests");
    }
    store::folder()
        .or_else(portable::folder)
        .unwrap_or_else(|| local_data().join("DeskReplay"))
}

/// `%LOCALAPPDATA%`: where programs keep things for this person on this PC.
pub fn local_data() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
}

pub const SETTINGS_FILE: &str = "settings.json";
pub const BUFFER_FOLDER: &str = "buffer";
/// A newer version, fetched and not yet in place.
pub const UPDATE_FOLDER: &str = "update";
/// Where a test copy keeps clips, or anybody whose Windows names no such folder.
pub const VIDEOS: &str = "Videos";
const LOG_FILE: &str = "log.txt";
const OLD_LOG_FILE: &str = "log.old.txt";
const RUNNING_FILE: &str = "running";

/// One of Windows' own folders, such as Videos.
pub fn known_folder(id: &GUID) -> Option<PathBuf> {
    let path = unsafe { SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None) }.ok()?;
    // SAFETY: the path is a zero-ended string that is ours to free, once.
    let text = unsafe {
        let text = path.to_string().unwrap_or_default();
        CoTaskMemFree(Some(path.0.cast()));
        text
    };
    (!text.is_empty()).then(|| PathBuf::from(text))
}

/// `Videos\DeskReplay`.
pub fn default_clips_folder() -> PathBuf {
    clips_folder_for(test_home(), || known_folder(&FOLDERID_Videos))
}

/// A test copy has a `Videos` of its own, so it neither shows nor touches the real clips.
fn clips_folder_for(home: Option<PathBuf>, videos: impl Fn() -> Option<PathBuf>) -> PathBuf {
    match home {
        Some(home) => home.join(VIDEOS),
        None => videos().unwrap_or_else(|| usual_dir().join(VIDEOS)),
    }
    .join("DeskReplay")
}

/// Bytes free for this user on the drive that holds `path`.
pub fn free_space(path: &Path) -> Option<u64> {
    let mut free = 0;
    let probe = path.ancestors().find(|p| p.exists()).unwrap_or(path);
    unsafe { GetDiskFreeSpaceExW(&HSTRING::from(probe), Some(&mut free), None, None) }.ok()?;
    Some(free)
}

pub fn local_time() -> LocalTime {
    let t = unsafe { GetLocalTime() };
    LocalTime {
        year: t.wYear,
        month: t.wMonth,
        day: t.wDay,
        hour: t.wHour,
        minute: t.wMinute,
        second: t.wSecond,
    }
}

/// ShellExecute returns a number above this when it worked.
const SHELL_OK_ABOVE: isize = 32;

/// Opens a file or folder the way double-clicking it would; false if Windows could not.
pub fn open(path: &Path) -> bool {
    shell_open(&HSTRING::from(path))
}

/// Opens a web page in the person's browser; false if Windows could not.
pub fn open_page(address: &str) -> bool {
    shell_open(&HSTRING::from(address))
}

fn shell_open(what: &HSTRING) -> bool {
    let result = unsafe { ShellExecuteW(None, w!("open"), what, None, None, SW_SHOWNORMAL) };
    result.0 as isize > SHELL_OK_ABOVE
}

/// Opens Explorer with `path` selected.
pub fn show_in_folder(path: &Path) {
    let args = HSTRING::from(format!("/select,\"{}\"", path.display()));
    unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            w!("explorer.exe"),
            &args,
            None,
            SW_SHOWNORMAL,
        );
    }
}

/// Moves a file to the Recycle Bin, so a mistake can be undone.
pub fn recycle(path: &Path) -> bool {
    // The list of files ends with two zero characters.
    let mut from: Vec<u16> = path.as_os_str().encode_wide_vec();
    from.extend([0, 0]);
    let mut operation = SHFILEOPSTRUCTW {
        wFunc: FO_DELETE,
        pFrom: PCWSTR(from.as_ptr()),
        // Windows asks first if the file cannot go to the Recycle Bin (too big, or a drive
        // without one) instead of deleting it for good without a word.
        fFlags: (FOF_ALLOWUNDO
            | FOF_NOCONFIRMATION
            | FOF_SILENT
            | FOF_NOERRORUI
            | FOF_WANTNUKEWARNING)
            .0 as u16,
        ..Default::default()
    };
    unsafe { SHFileOperationW(&mut operation) == 0 && !operation.fAnyOperationsAborted.as_bool() }
}

trait EncodeWide {
    fn encode_wide_vec(&self) -> Vec<u16>;
}

impl EncodeWide for std::ffi::OsStr {
    fn encode_wide_vec(&self) -> Vec<u16> {
        std::os::windows::ffi::OsStrExt::encode_wide(self).collect()
    }
}

/// Lets the person pick a folder; `None` if they cancel.
pub fn pick_folder(owner: HWND, start: &Path) -> Option<PathBuf> {
    unsafe {
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let options = dialog.GetOptions().ok()?;
        dialog
            .SetOptions(options | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM)
            .ok()?;
        if let Ok(item) = windows::Win32::UI::Shell::SHCreateItemFromParsingName::<
            _,
            _,
            windows::Win32::UI::Shell::IShellItem,
        >(&HSTRING::from(start), None)
        {
            let _ = dialog.SetFolder(&item);
        }
        dialog.Show(Some(owner)).ok()?;
        let name = dialog
            .GetResult()
            .ok()?
            .GetDisplayName(SIGDN_FILESYSPATH)
            .ok()?;
        let path = name.to_string().ok();
        CoTaskMemFree(Some(name.0.cast()));
        path.map(PathBuf::from)
    }
}

/// Present while the app runs; still there at the next start means it did not quit properly.
fn running_marker() -> PathBuf {
    app_dir().join(RUNNING_FILE)
}

/// Marks the app as running, with what the person has switched off for now.
pub fn mark_running(hushed: Hushed) {
    let note = hushed.note(std::process::id());
    let marker = running_marker();
    // Never half written: that would forget a pause.
    let temporary = marker.with_extension("tmp");
    let marked = std::fs::create_dir_all(app_dir())
        .and_then(|()| std::fs::write(&temporary, note))
        .and_then(|()| std::fs::rename(&temporary, &marker));
    if let Err(e) = marked {
        log(&format!("it would not be started again after a crash: {e}"));
    }
}

/// The mark of a run that is still going, or that ended without quitting properly.
pub fn marked_running() -> Option<Hushed> {
    let note = std::fs::read(running_marker()).ok()?;
    Some(Hushed::read(&String::from_utf8_lossy(&note)))
}

pub fn mark_quit() {
    let _ = std::fs::remove_file(running_marker());
}

/// Adds a line to `log.txt`, starting a fresh file when it gets big.
pub fn log(message: &str) {
    let path = app_dir().join(LOG_FILE);
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > LOG_LIMIT) {
        let _ = std::fs::rename(&path, app_dir().join(OLD_LOG_FILE));
    }
    let t = local_time();
    let line = format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}  {message}\r\n",
        t.year, t.month, t.day, t.hour, t.minute, t.second
    );
    let _ = std::fs::create_dir_all(app_dir());
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = file.write_all(line.as_bytes());
    }
}

/// Deletes what the app keeps in `dir`: settings, log, buffer and updates. Anything else in there, such
/// as clips the person chose to keep in it, stays.
pub fn remove_data(dir: &Path) -> std::io::Result<()> {
    for file in [SETTINGS_FILE, LOG_FILE, OLD_LOG_FILE, RUNNING_FILE] {
        fine_if_missing(std::fs::remove_file(dir.join(file)))?;
    }
    for folder in [BUFFER_FOLDER, UPDATE_FOLDER] {
        fine_if_missing(std::fs::remove_dir_all(dir.join(folder)))?;
    }
    // Only goes if it is empty now.
    let _ = std::fs::remove_dir(dir);
    Ok(())
}

pub fn fine_if_missing(result: std::io::Result<()>) -> std::io::Result<()> {
    match result {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tests_write_nothing_into_the_real_folder() {
        let real = local_data().join("DeskReplay");
        assert!(!app_dir().starts_with(real), "{}", app_dir().display());
    }

    #[test]
    fn a_test_copy_never_uses_the_real_clips_folder() {
        let videos = || Some(PathBuf::from(r"C:\Users\Somebody\Videos"));
        let home = Some(PathBuf::from(r"E:\Tests\Home"));
        assert_eq!(
            clips_folder_for(home, videos),
            Path::new(r"E:\Tests\Home\Videos\DeskReplay")
        );
        assert_eq!(
            clips_folder_for(None, videos),
            Path::new(r"C:\Users\Somebody\Videos\DeskReplay")
        );
    }

    #[test]
    fn the_mark_of_a_running_app_lasts_until_it_quits() {
        let hushed = Hushed {
            paused: true,
            mic: false,
        };
        mark_running(Hushed::default());
        mark_running(hushed);
        assert_eq!(marked_running(), Some(hushed));

        mark_quit();
        assert_eq!(marked_running(), None);
    }

    #[test]
    fn removing_the_apps_data_leaves_everything_else() {
        let dir = std::env::temp_dir().join(format!("deskreplay-data-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("buffer").join("run-1")).unwrap();
        std::fs::write(dir.join("buffer").join("run-1").join("0.seg"), "x").unwrap();
        std::fs::create_dir_all(dir.join("update")).unwrap();
        std::fs::write(dir.join("update").join("update.json"), "x").unwrap();
        for file in [
            "settings.json",
            "log.txt",
            "log.old.txt",
            "running",
            "my clip.mp4",
        ] {
            std::fs::write(dir.join(file), "x").unwrap();
        }

        remove_data(&dir).unwrap();

        let left: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        assert_eq!(left, ["my clip.mp4"]);

        std::fs::remove_file(dir.join("my clip.mp4")).unwrap();
        remove_data(&dir).unwrap();
        assert!(!dir.exists());
        // Nothing there at all is fine too.
        remove_data(&dir).unwrap();
    }
}
