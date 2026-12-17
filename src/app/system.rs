//! Small things the app asks Windows for: folders, free space, time, opening files,
//! the Recycle Bin, starting with Windows, and a short log.

use std::io::Write;
use std::path::{Path, PathBuf};

use deskreplay::library::LocalTime;
use windows::Win32::Foundation::HWND;
use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW,
};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::UI::Shell::{
    FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, FOF_WANTNUKEWARNING,
    FOLDERID_Videos, FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog,
    KF_FLAG_DEFAULT, SHFILEOPSTRUCTW, SHFileOperationW, SHGetKnownFolderPath, SIGDN_FILESYSPATH,
    ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{HSTRING, PCWSTR, w};

const RUN_KEY: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
const RUN_VALUE: PCWSTR = w!("DeskReplay");
const LOG_LIMIT: u64 = 1024 * 1024;

/// `%LOCALAPPDATA%\DeskReplay`: settings, log and the recording buffer.
/// `DESKREPLAY_HOME` replaces it, so tests never touch the real settings.
pub fn app_dir() -> PathBuf {
    if let Some(home) = std::env::var_os("DESKREPLAY_HOME") {
        return PathBuf::from(home);
    }
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("DeskReplay")
}

/// `Videos\DeskReplay`.
pub fn default_clips_folder() -> PathBuf {
    let videos = unsafe { SHGetKnownFolderPath(&FOLDERID_Videos, KF_FLAG_DEFAULT, None) }
        .ok()
        .map(|p| unsafe {
            let path = p.to_string().unwrap_or_default();
            CoTaskMemFree(Some(p.0.cast()));
            PathBuf::from(path)
        })
        .filter(|p| !p.as_os_str().is_empty());
    videos
        .unwrap_or_else(|| app_dir().join("Videos"))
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
    let result = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            &HSTRING::from(path),
            None,
            None,
            SW_SHOWNORMAL,
        )
    };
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

fn start_command() -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    Some(format!("\"{}\" --background", exe.display()))
}

/// Starts the app quietly in the tray when the person signs in.
pub fn set_start_with_windows(on: bool) -> Result<(), String> {
    unsafe {
        if !on {
            let result = RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN_KEY, RUN_VALUE);
            return if result.is_ok() || result.0 == 2 {
                Ok(())
            } else {
                Err(format!("error {}", result.0))
            };
        }
        let command = start_command().ok_or("the app's own path is unknown")?;
        let wide: Vec<u16> = command.encode_utf16().chain([0]).collect();
        let bytes = std::slice::from_raw_parts(wide.as_ptr().cast::<u8>(), wide.len() * 2);
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            RUN_KEY,
            RUN_VALUE,
            REG_SZ.0,
            Some(bytes.as_ptr().cast()),
            bytes.len() as u32,
        )
        .ok()
        .map_err(|e| e.message())
    }
}

/// Whether Windows will start this copy of the app at sign-in.
pub fn starts_with_windows() -> bool {
    let mut buffer = [0u16; 1024];
    let mut size = (buffer.len() * 2) as u32;
    let read = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            RUN_KEY,
            RUN_VALUE,
            RRF_RT_REG_SZ,
            None,
            Some(buffer.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    let stored = String::from_utf16_lossy(&buffer[..(size as usize / 2).saturating_sub(1)]);
    read.is_ok() && Some(stored) == start_command()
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
    app_dir().join("running")
}

/// Marks the app as running; true if the last run ended without quitting properly.
pub fn mark_running() -> bool {
    let marker = running_marker();
    let crashed = marker.exists();
    let _ = std::fs::create_dir_all(app_dir());
    let _ = std::fs::write(&marker, std::process::id().to_string());
    crashed
}

pub fn mark_quit() {
    let _ = std::fs::remove_file(running_marker());
}

/// Adds a line to `log.txt`, starting a fresh file when it gets big.
pub fn log(message: &str) {
    let path = app_dir().join("log.txt");
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > LOG_LIMIT) {
        let _ = std::fs::rename(&path, path.with_extension("old.txt"));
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
