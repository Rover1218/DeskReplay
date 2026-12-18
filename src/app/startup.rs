//! Starting with Windows: the entry that makes Windows start the app at sign-in. The Store's
//! copy has no such entry, but a line in Windows' own list.

use std::path::{Path, PathBuf};

use deskreplay::setup::{startup_command, turned_off_in_windows};

use super::registry::{self, Keys, keys};
use super::store;

const VALUE: &str = "DeskReplay";

/// Whether Windows starts any copy of the app at sign-in.
pub fn on_for_any_copy() -> bool {
    on_in(keys(), None)
}

/// Whether Windows starts this copy of the app at sign-in.
pub fn on_for_this_copy() -> bool {
    if store::is_store_copy() {
        return store::starts_with_windows();
    }
    this_program().is_ok_and(|this| on_in(keys(), Some(&this)))
}

/// Starts this copy quietly in the tray when the person signs in, or no longer.
pub fn set_for_this_copy(on: bool) -> Result<(), String> {
    if store::is_store_copy() {
        return store::start_with_windows(on);
    }
    choose_in(keys(), &this_program()?, on)
}

/// Only for a choice the person made: there is one entry for all copies, and an "off" from
/// Task Manager is cleared.
pub fn set(program: &Path, on: bool) -> Result<(), String> {
    set_in(keys(), program, on)
}

/// Takes `program`'s entry away; another copy's stays.
pub fn forget(program: &Path) -> Result<(), String> {
    forget_in(keys(), program)
}

/// An entry the person turned off in Task Manager counts as off.
fn on_in(keys: &Keys, program: Option<&Path>) -> bool {
    !turned_off_in_windows(&registry::bytes(keys.turned_off, VALUE))
        && registry::text(keys.startup, VALUE)
            .is_some_and(|entry| program.is_none_or(|program| starts(&entry, program)))
}

fn set_in(keys: &Keys, program: &Path, on: bool) -> Result<(), String> {
    if on {
        registry::set_text(keys.startup, VALUE, &startup_command(program))?;
    } else {
        registry::delete(keys.startup, VALUE)?;
    }
    registry::delete(keys.turned_off, VALUE)
}

/// A copy that does not want to start says nothing about the others.
fn choose_in(keys: &Keys, program: &Path, on: bool) -> Result<(), String> {
    if on {
        set_in(keys, program, true)
    } else {
        forget_in(keys, program)
    }
}

fn forget_in(keys: &Keys, program: &Path) -> Result<(), String> {
    match registry::text(keys.startup, VALUE) {
        Some(entry) if starts(&entry, program) => set_in(keys, program, false),
        _ => Ok(()),
    }
}

/// Windows does not mind capital letters in paths.
fn starts(entry: &str, program: &Path) -> bool {
    entry.eq_ignore_ascii_case(&startup_command(program))
}

fn this_program() -> Result<PathBuf, String> {
    std::env::current_exe().map_err(|e| format!("the app's own path is unknown: {e}"))
}

#[cfg(test)]
mod tests {
    use super::super::registry::tests::{Key, set_bytes};
    use super::*;

    const INSTALLED: &str = r"C:\Programs\DeskReplay\DeskReplay.exe";
    const OTHER: &str = r"D:\Old\deskreplay.exe";

    /// Runs `test` on registry keys of its own.
    fn with_keys(name: &str, test: impl FnOnce(&Keys)) {
        let (startup, turned_off) = (Key::new(name), Key::new(&format!("{name}.off")));
        test(&Keys {
            startup: &startup.0,
            turned_off: &turned_off.0,
            installed: "",
        });
    }

    fn turn_off_in_task_manager(keys: &Keys) {
        set_bytes(keys.turned_off, VALUE, &[3, 0, 0, 0, 1, 2, 3, 4]);
    }

    #[test]
    fn the_entry_is_for_one_copy() {
        with_keys("one-copy", |keys| {
            assert!(!on_in(keys, None));
            set_in(keys, Path::new(INSTALLED), true).unwrap();
            assert!(on_in(keys, None));
            assert!(on_in(keys, Some(Path::new(INSTALLED))));
            assert!(on_in(keys, Some(Path::new(&INSTALLED.to_lowercase()))));
            assert!(!on_in(keys, Some(Path::new(OTHER))));
            set_in(keys, Path::new(INSTALLED), false).unwrap();
            assert!(!on_in(keys, None));
        });
    }

    #[test]
    fn off_in_task_manager_counts_until_the_person_turns_it_on_again() {
        with_keys("task-manager", |keys| {
            let program = Path::new(INSTALLED);
            set_in(keys, program, true).unwrap();
            turn_off_in_task_manager(keys);
            assert!(!on_in(keys, None));
            assert!(!on_in(keys, Some(program)));
            set_in(keys, program, true).unwrap();
            assert!(on_in(keys, Some(program)));
        });
    }

    #[test]
    fn a_copy_that_does_not_want_to_start_leaves_the_entry_of_another() {
        with_keys("choose", |keys| {
            let (installed, other) = (Path::new(INSTALLED), Path::new(OTHER));
            choose_in(keys, installed, true).unwrap();
            choose_in(keys, other, false).unwrap();
            assert!(on_in(keys, Some(installed)));
            choose_in(keys, installed, false).unwrap();
            assert!(!on_in(keys, None));
        });
    }

    #[test]
    fn removing_a_copy_leaves_the_entry_of_another() {
        with_keys("forget", |keys| {
            set_in(keys, Path::new(OTHER), true).unwrap();
            forget_in(keys, Path::new(INSTALLED)).unwrap();
            assert!(on_in(keys, Some(Path::new(OTHER))));
            forget_in(keys, Path::new(OTHER)).unwrap();
            assert!(!on_in(keys, None));
            forget_in(keys, Path::new(OTHER)).unwrap();
        });
    }
}
