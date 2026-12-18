//! Starts the app again after a crash, so that recording does not just stop. The watcher is
//! this same program, started by the app with `--watch` and the app's process id. It sleeps
//! until the app ends. If the app crashed, it starts it again and goes on watching; if the app
//! quit, or somebody ended it, the watcher ends too. The rules are in `deskreplay::comeback`.
//!
//! Windows can restart crashed programs itself, but only through its error reporting, which
//! does nothing when memory has run out: just when it is needed.

use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use deskreplay::comeback;
use windows::Win32::Foundation::{CloseHandle, ERROR_ACCESS_DENIED, HANDLE, HWND, WAIT_OBJECT_0};
use windows::Win32::System::ProcessStatus::EmptyWorkingSet;
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetExitCodeProcess, INFINITE, OpenMutexW, OpenProcess,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, SYNCHRONIZATION_SYNCHRONIZE,
    WaitForSingleObject,
};

use super::{Names, install, system, ui};

/// Starts the watcher; the app's process id comes after it.
const WATCH: &str = "--watch";
/// Tells the app that the watcher started it again.
pub const AGAIN: &str = "--after-crash";
/// How often it looks, while it waits to start the app again, whether it still should.
const LOOK_EVERY: Duration = Duration::from_secs(1);
const GIVES_UP: &str = "DeskReplay keeps closing unexpectedly, so it stays off now and records \
     nothing. Open it to try again. If it goes on, please tell us on its GitHub page.";

/// Has a watcher look after this copy of the app.
pub fn begin() {
    let started = std::env::current_exe().and_then(|program| {
        let mut command = Command::new(program);
        command.args([WATCH, &std::process::id().to_string()]);
        // A folder that some program works in cannot be deleted.
        if let Some(windows) = std::env::var_os("SystemRoot") {
            command.current_dir(windows);
        }
        command.spawn()
    });
    if let Err(e) = started {
        system::log(&format!("it would not be started again after a crash: {e}"));
    }
}

/// The process id of the app, if this run is its watcher.
pub fn to_watch(args: &[String]) -> Option<u32> {
    let at = args.iter().position(|a| a == WATCH)?;
    args.get(at + 1)?.parse().ok()
}

/// Watches the app with this process id until it ends for good; returns the exit code.
pub fn watch(id: u32) -> i32 {
    let mut app = match open(id) {
        Ok(app) => app,
        Err(e) => {
            system::log(&format!("the app could not be watched: {e}"));
            return 1;
        }
    };
    // What starting took is not needed for waiting. If Windows keeps it in RAM, so be it.
    let _ = unsafe { EmptyWorkingSet(GetCurrentProcess()) };
    let mut crashes = 0;
    loop {
        let began = Instant::now();
        match end_of(&app) {
            Ok(code) if comeback::is_crash(code) => {
                system::log(&format!("the app crashed, with code {code:08X}"));
                // Parts of Windows or a driver can fail when the app quits. It stays off then.
                if system::marked_running().is_none() {
                    return 0;
                }
            }
            Ok(_) => return 0,
            Err(e) => {
                system::log(&format!("the app could not be watched any more: {e}"));
                return 1;
            }
        }
        crashes = comeback::in_a_row(crashes, began.elapsed());
        match again(&mut crashes) {
            Some(started) => app = started,
            None => return 0,
        }
    }
}

/// Starts the app again after the wait that so many crashes ask for; none if it stays off.
fn again(crashes: &mut u32) -> Option<OwnedHandle> {
    loop {
        let Some(wait) = comeback::wait(*crashes) else {
            give_up();
            return None;
        };
        if !still_wanted_after(wait) {
            return None;
        }
        let started = std::env::current_exe().and_then(|program| start(&program));
        match started {
            Ok(app) => return Some(app),
            Err(e) => {
                system::log(&format!("the app could not be started again: {e}"));
                *crashes = crashes.saturating_add(1);
            }
        }
    }
}

fn start(program: &Path) -> io::Result<OwnedHandle> {
    let mut command = Command::new(program);
    command.args(["--background", AGAIN]);
    if let Some(folder) = program.parent() {
        command.current_dir(folder);
    }
    command.spawn().map(OwnedHandle::from)
}

/// Waits, and says whether the app should still be started then. Not if it was removed, or
/// if its setup is open: that cannot replace the program while the watcher runs.
fn still_wanted_after(wait: Duration) -> bool {
    let until = Instant::now() + wait;
    loop {
        if setup_is_open() || system::marked_running().is_none() {
            return false;
        }
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return true;
        }
        std::thread::sleep(left.min(LOOK_EVERY));
    }
}

fn setup_is_open() -> bool {
    let name = Names::of_this_copy().setup_running;
    // SAFETY: the name is a constant.
    match unsafe { OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, name) } {
        Ok(lock) => {
            // SAFETY: the handle is ours to close, once.
            let _ = unsafe { CloseHandle(lock) };
            true
        }
        // One that runs as administrator does not let others look at its lock.
        Err(e) => e.code() == ERROR_ACCESS_DENIED.to_hresult(),
    }
}

/// Says that the app stays off. The message goes when setup opens, which cannot replace the
/// program while the watcher runs.
fn give_up() {
    system::log("it crashed too often and stays off");
    // Tests show nothing to the person at this PC.
    if system::test_home().is_some() {
        return;
    }
    let message =
        std::thread::spawn(|| ui::tell(HWND(std::ptr::null_mut()), "DeskReplay", GIVES_UP));
    while !message.is_finished() && !setup_is_open() {
        std::thread::sleep(LOOK_EVERY);
    }
}

/// The app with this process id. Windows gives ids to others again, so it must be one of this
/// program.
fn open(id: u32) -> io::Result<OwnedHandle> {
    let access = PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION;
    // SAFETY: the handle is new, and nothing else closes it.
    let process = unsafe {
        let process = OpenProcess(access, false, id)?;
        OwnedHandle::from_raw_handle(process.0)
    };
    let this = std::env::current_exe()?;
    let program = install::program_of(handle(&process));
    if program.is_some_and(|program| install::same_file(&program, &this)) {
        Ok(process)
    } else {
        Err(io::Error::other("the process is another program"))
    }
}

/// Waits until `process` ends; returns its exit code.
fn end_of(process: &OwnedHandle) -> io::Result<u32> {
    let process = handle(process);
    let mut code = 0;
    // SAFETY: the process is open for as long as it is borrowed here.
    unsafe {
        if WaitForSingleObject(process, INFINITE) != WAIT_OBJECT_0 {
            return Err(io::Error::last_os_error());
        }
        GetExitCodeProcess(process, &mut code)?;
    }
    Ok(code)
}

fn handle(process: &OwnedHandle) -> HANDLE {
    HANDLE(process.as_raw_handle())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(words: &[&str]) -> Vec<String> {
        words.iter().map(|w| w.to_string()).collect()
    }

    #[test]
    fn only_a_start_with_a_process_to_watch_is_a_watcher() {
        assert_eq!(to_watch(&args(&["--watch", "4711"])), Some(4711));
        for other in [
            &["--watch"][..],
            &["--watch", "app"],
            &["--background"],
            &["4711"],
            &[],
        ] {
            assert_eq!(to_watch(&args(other)), None, "{other:?}");
        }
    }

    #[test]
    fn another_program_is_not_watched() {
        // Process 4 is Windows itself; this one is the test program, which is "this program".
        assert!(open(4).is_err());
        assert!(open(std::process::id()).is_ok());
    }

    #[test]
    fn it_learns_how_a_program_ended() {
        use std::os::windows::process::CommandExt;
        use windows::Win32::System::Threading::CREATE_NO_WINDOW;

        let ended = Command::new("cmd")
            .args(["/c", "exit 7"])
            .creation_flags(CREATE_NO_WINDOW.0)
            .spawn()
            .unwrap();

        assert_eq!(end_of(&OwnedHandle::from(ended)).unwrap(), 7);
    }
}
