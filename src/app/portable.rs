//! What is different in the portable copy, from the zip. It is the same program file, which
//! finds `portable.txt` beside it. It has no setup, so it asks setup's questions on its first
//! start; it keeps its files in a `data` folder beside the program; and an update takes the
//! program's place where it lies, instead of installing the app.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use deskreplay::setup::Job;

/// As scripts/portable.ps1 names them.
const MARKER: &str = "portable.txt";
const DATA_FOLDER: &str = "data";
/// Given to an update's setup, with the portable program whose place it takes.
pub const RENEW: &str = "--renew-portable";

pub fn is_portable() -> bool {
    program().is_some()
}

/// Where this copy keeps its files. None: in the usual place.
pub fn folder() -> Option<PathBuf> {
    program().map(|program| program.with_file_name(DATA_FOLDER))
}

/// The portable program that this run is about: itself, or the one to update.
fn program() -> Option<&'static Path> {
    static FOUND: OnceLock<Option<PathBuf>> = OnceLock::new();
    let look = || {
        let args: Vec<String> = std::env::args().skip(1).collect();
        find(&std::env::current_exe().ok()?, &args)
    };
    FOUND.get_or_init(look).as_deref()
}

fn find(this: &Path, args: &[String]) -> Option<PathBuf> {
    let program = match to_update(args) {
        Some(program) if is_a_program(&program) => program,
        Some(_) => return None,
        // A setup that somebody keeps in that folder is still the setup.
        None if Job::of(this, args) != Job::App => return None,
        None => this.to_path_buf(),
    };
    program.with_file_name(MARKER).is_file().then_some(program)
}

/// Whether it can only mean a program that is there: an update writes over it.
fn is_a_program(path: &Path) -> bool {
    let named_so = path
        .extension()
        .is_some_and(|end| end.eq_ignore_ascii_case("exe"));
    named_so && path.is_absolute() && path.is_file()
}

/// The program that this run has to update, if that is what it is for.
pub fn to_update(args: &[String]) -> Option<PathBuf> {
    let at = args.iter().position(|a| a == RENEW)?;
    args.get(at + 1).map(PathBuf::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder of a test's own, deleted with it.
    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str, with_marker: bool) -> Self {
            let id = std::process::id();
            let path = std::env::temp_dir().join(format!("deskreplay-portable-{name}-{id}"));
            std::fs::create_dir_all(&path).unwrap();
            if with_marker {
                std::fs::write(path.join(MARKER), "").unwrap();
            }
            Self(path)
        }

        fn find(&self, program: &str, args: &[&str]) -> Option<PathBuf> {
            let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
            find(&self.0.join(program), &args)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn the_file_beside_it_makes_a_copy_portable() {
        let folder = Folder::new("marked", true);
        let program = Some(folder.0.join("DeskReplay.exe"));
        assert_eq!(folder.find("DeskReplay.exe", &[]), program);
        assert_eq!(folder.find("DeskReplay.exe", &["--background"]), program);
        // The helper must put what it fetches in the same folder.
        assert_eq!(
            folder.find("DeskReplay.exe", &["--look-for-update"]),
            program
        );
        let plain = Folder::new("plain", false);
        assert_eq!(plain.find("DeskReplay.exe", &[]), None);
    }

    #[test]
    fn a_setup_in_the_same_folder_still_installs() {
        let folder = Folder::new("setup", true);
        assert_eq!(folder.find("DeskReplay-Setup.exe", &[]), None);
        assert_eq!(folder.find("DeskReplay.exe", &["--setup"]), None);
        assert_eq!(folder.find("DeskReplay.exe", &["--uninstall"]), None);
    }

    #[test]
    fn an_updates_setup_works_for_the_copy_it_is_told() {
        let (folder, elsewhere) = (Folder::new("told", true), Folder::new("from", false));
        let program = folder.0.join("DeskReplay.exe");
        std::fs::write(&program, "program").unwrap();
        let told = [RENEW, program.to_str().unwrap()];
        assert_eq!(elsewhere.find("DeskReplay-Setup.exe", &told), Some(program));
        // Not portable: never to be replaced like this.
        let other = elsewhere.0.join("DeskReplay.exe");
        std::fs::write(&other, "program").unwrap();
        let told = [RENEW, other.to_str().unwrap()];
        assert_eq!(folder.find("DeskReplay-Setup.exe", &told), None);
    }

    #[test]
    fn an_update_writes_over_nothing_but_a_program() {
        let folder = Folder::new("only", true);
        let (notes, gone) = (folder.0.join("notes.txt"), folder.0.join("gone.exe"));
        std::fs::write(&notes, "mine").unwrap();
        for path in [notes.to_str().unwrap(), gone.to_str().unwrap(), "", "a.exe"] {
            let told = [RENEW, path];
            assert_eq!(folder.find("DeskReplay-Setup.exe", &told), None, "{path}");
        }
        assert_eq!(folder.find("DeskReplay-Setup.exe", &[RENEW]), None);
    }
}
