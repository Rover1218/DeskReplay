//! What is different in the copy from the Microsoft Store. It is the same program file, which
//! notices that it came in a package. Windows installs, updates and removes that copy, so it
//! has no setup: it asks setup's questions on its first start. Its folder is read-only, so it
//! keeps its files in another one, which Windows made for it and deletes together with it.

use std::path::PathBuf;
use std::sync::OnceLock;

use deskreplay::win::use_com;
use deskreplay::win::wgc::{self, Border};
use windows::ApplicationModel::Activation::ActivationKind;
use windows::ApplicationModel::{AppInstance, StartupTask, StartupTaskState};
use windows::Storage::ApplicationData;
use windows::Win32::Foundation::{APPMODEL_ERROR_NO_PACKAGE, HWND, LPARAM, WPARAM};
use windows::Win32::Storage::Packaging::Appx::GetCurrentPackageFullName;
use windows::Win32::System::Recovery::{
    RESTART_NO_CRASH, RESTART_NO_HANG, RESTART_NO_REBOOT, RegisterApplicationRestart,
};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
use windows::core::{HSTRING, Result, w};

use super::system;

/// As in package/store/AppxManifest.xml.
const TASK: &str = "DeskReplay";
const MANIFEST: &str = "AppxManifest.xml";

/// Whether this program file came in the Store's package. Windows also says so for a program
/// that some other packaged app has started, so the package's manifest must lie beside it.
pub fn is_store_copy() -> bool {
    static FOUND: OnceLock<bool> = OnceLock::new();
    let look = || {
        let mut length = 0;
        // SAFETY: with no place for the name, Windows only writes its length.
        let found = unsafe { GetCurrentPackageFullName(&mut length, None) };
        let beside = || Some(std::env::current_exe().ok()?.parent()?.join(MANIFEST));
        found != APPMODEL_ERROR_NO_PACKAGE && beside().is_some_and(|manifest| manifest.is_file())
    };
    *FOUND.get_or_init(look)
}

/// Where this copy keeps its files. None: in the usual place.
pub fn folder() -> Option<PathBuf> {
    static FOUND: OnceLock<Option<PathBuf>> = OnceLock::new();
    let look = || {
        let folder = ApplicationData::Current().ok()?.LocalFolder().ok()?;
        Some(PathBuf::from(folder.Path().ok()?.to_os_string()))
    };
    FOUND
        .get_or_init(|| is_store_copy().then(look).flatten())
        .clone()
}

/// Whether Windows started this copy by itself, at sign-in.
pub fn started_at_sign_in() -> bool {
    is_store_copy()
        && AppInstance::GetActivatedEventArgs()
            .and_then(|start| start.Kind())
            .is_ok_and(|kind| kind == ActivationKind::StartupTask)
}

/// The Store closes the app to update it; this opens it again afterwards, in the tray.
pub fn come_back_after_updates() {
    if !is_store_copy() {
        return;
    }
    let only_updates = RESTART_NO_CRASH | RESTART_NO_HANG | RESTART_NO_REBOOT;
    // SAFETY: the text is a constant, and Windows copies it.
    if let Err(e) = unsafe { RegisterApplicationRestart(w!("--background"), only_updates) } {
        let why = e.message();
        system::log(&format!("it will not come back after an update: {why}"));
    }
}

/// Windows draws a yellow border around a screen that is recorded, and asks the person before
/// a Store app may hide it. Recording does not wait for the answer; after a yes, `host` is
/// told, so that it starts again without the border. Test copies do not ask.
pub fn ask_to_hide_border(host: HWND) {
    if !is_store_copy() || system::test_home().is_some() {
        return;
    }
    let host = host.0 as isize;
    std::thread::spawn(move || {
        use_com();
        if wgc::border() != Border::MustAsk || !wgc::ask_to_hide_border() {
            return;
        }
        let host = HWND(host as *mut _);
        let _ = unsafe { PostMessageW(Some(host), super::WM_BORDER, WPARAM(0), LPARAM(0)) };
    });
}

// ---- Starting with Windows ----

/// Windows' list of what starts at sign-in, also in Task Manager and Settings.
pub fn starts_with_windows() -> bool {
    on_a_thread(|| StartupTask::GetAsync(&HSTRING::from(TASK))?.join()?.State()).is_ok_and(is_on)
}

pub fn start_with_windows(on: bool) -> std::result::Result<(), String> {
    let state = on_a_thread(move || set(on)).map_err(|e| e.message())?;
    refusal(state, on).map_or(Ok(()), |why| Err(why.into()))
}

/// What comes of it; Windows leaves alone what the person or their workplace decided.
fn set(on: bool) -> Result<StartupTaskState> {
    let task = StartupTask::GetAsync(&HSTRING::from(TASK))?.join()?;
    let state = task.State()?;
    if is_on(state) == on {
        return Ok(state);
    }
    if on {
        return task.RequestEnableAsync()?.join();
    }
    task.Disable()?;
    task.State()
}

fn is_on(state: StartupTaskState) -> bool {
    matches!(
        state,
        StartupTaskState::Enabled | StartupTaskState::EnabledByPolicy
    )
}

/// Why Windows did not turn it `on`, or off.
fn refusal(state: StartupTaskState, on: bool) -> Option<&'static str> {
    use StartupTaskState as S;
    if is_on(state) == on {
        return None;
    }
    Some(match state {
        S::DisabledByUser => {
            "it was turned off in Windows, so only you can turn it on again there: in \
             Settings > Apps > Startup."
        }
        S::DisabledByPolicy | S::EnabledByPolicy => "this PC's administrator decides it.",
        _ => "Windows did not accept it.",
    })
}

/// Waits for `ask` on a thread of its own: a thread with windows must not wait for an answer
/// that may need its messages.
fn on_a_thread<T: Send + 'static>(ask: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    let asking = std::thread::spawn(|| {
        use_com();
        ask()
    });
    asking
        .join()
        .unwrap_or_else(|_| Err(windows::Win32::Foundation::E_UNEXPECTED.into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const STORE_MANIFEST: &str = include_str!("../../package/store/AppxManifest.xml");

    #[test]
    fn the_manifest_names_the_same_startup_task_and_leaves_it_off() {
        // Off until the person has been asked, on the first start.
        let task = format!("TaskId=\"{TASK}\" Enabled=\"false\"");
        assert!(STORE_MANIFEST.contains(&task));
    }

    #[test]
    fn this_test_is_no_store_copy() {
        assert!(!is_store_copy());
        assert_eq!(folder(), None);
        assert!(!started_at_sign_in());
    }

    #[test]
    fn what_the_person_turned_off_in_windows_is_explained() {
        use StartupTaskState as S;
        assert_eq!(refusal(S::Enabled, true), None);
        assert_eq!(refusal(S::EnabledByPolicy, true), None);
        assert_eq!(refusal(S::Disabled, false), None);
        assert_eq!(refusal(S::DisabledByUser, false), None);
        let why = refusal(S::DisabledByUser, true).unwrap();
        assert!(why.contains("Settings > Apps > Startup"), "{why}");
        for (state, on) in [(S::DisabledByPolicy, true), (S::EnabledByPolicy, false)] {
            assert!(refusal(state, on).unwrap().contains("administrator"));
        }
    }
}
