//! Updates of the copy from GitHub: looked for soon after the start and then every hour,
//! fetched, and put in place when the person says so. Nothing is started that is not signed
//! with the project's own key (`deskreplay::update`).
//!
//! The looking is done by a helper: this same program, started with `--look-for-update`,
//! which leaves what it found in a folder and ends. So recording never carries the weight of
//! Windows' network parts. The Store's copy does none of this: the Store updates it.

use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::io::{ErrorKind, Read};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::{Duration, Instant, SystemTime};

use deskreplay::update::{self, Found, Offer, Version};
use deskreplay::win::net::Net;
use deskreplay::win::use_com;
use windows::Win32::Storage::FileSystem::FILE_SHARE_READ;
use windows::Win32::System::Threading::BELOW_NORMAL_PRIORITY_CLASS;

use super::{portable, store, system, when};

/// Starts the helper's work.
pub const LOOK: &str = "--look-for-update";
/// Set while building, to try updates without GitHub.
const TEST_FEED: Option<&str> = option_env!("DESKREPLAY_FEED");
/// Where the newest release keeps its files.
const FEED: &str = match TEST_FEED {
    Some(feed) => feed,
    None => concat!(env!("CARGO_PKG_REPOSITORY"), "/releases/latest/download/"),
};
/// As scripts/release.ps1 names them. The offer says what the setup file is.
const OFFER_FILE: &str = "update.json";
const SETUP_FILE: &str = "DeskReplay-Setup.exe";
/// The version that an update started from, for the next start.
const FROM_FILE: &str = "from.txt";
const MOST_OFFER: u32 = 4 * 1024;
const MOST_SETUP: u32 = 30 * 1024 * 1024;

/// After signing in, the network takes a moment.
const FIRST: Duration = Duration::from_secs(30);
const EVERY: Duration = Duration::from_secs(60 * 60);
/// After a look that did not work, once: the network may just not have been up yet.
const AGAIN: Duration = Duration::from_secs(5 * 60);
/// How long to wait while a game is played, before thinking of it again.
const AFTER_GAME: Duration = Duration::from_secs(60);
const LONGEST_LOOK: Duration = Duration::from_secs(5 * 60);
/// The setup waits up to a minute and a half for this copy to quit.
const LONGEST_INSTALL: Duration = Duration::from_secs(3 * 60);
/// The setup that started this copy is still ending.
const LONGEST_TIDY: Duration = Duration::from_secs(20);

/// Whether this copy updates itself. A test copy does only with a feed of its own.
fn is_possible() -> bool {
    !store::is_store_copy() && (system::test_home().is_none() || TEST_FEED.is_some())
}

fn folder() -> PathBuf {
    system::app_dir().join(system::UPDATE_FOLDER)
}

// ---- The helper ----

/// Looks for a newer version and fetches it; returns the process exit code.
pub fn look() -> i32 {
    if !is_possible() {
        return 1;
    }
    // Should the app be gone by then, nobody else would end a look that hangs.
    std::thread::spawn(|| {
        std::thread::sleep(LONGEST_LOOK);
        std::process::exit(1);
    });
    use_com();
    let found = Net::new().map_err(|e| e.message()).and_then(|net| {
        bring(&folder(), update::current(), |file, most| {
            get(&net, file, most)
        })
    });
    match found {
        Ok(()) => 0,
        Err(why) => {
            system::log(&format!("no look for updates: {why}"));
            1
        }
    }
}

fn get(net: &Net, file: &str, most: u32) -> Result<Vec<u8>, String> {
    net.get(&format!("{FEED}{file}"), most)
        .map_err(|why| format!("{file}: {why}"))
}

/// Puts a version newer than `now` in `folder`, with the offer that came with it; empties the
/// folder if there is none. `get` fetches a file of the newest release.
fn bring(
    folder: &Path,
    now: Version,
    get: impl Fn(&str, u32) -> Result<Vec<u8>, String>,
) -> Result<(), String> {
    let json = String::from_utf8(get(OFFER_FILE, MOST_OFFER)?).map_err(|e| e.to_string())?;
    let offer = match update::read(&json, now) {
        Found::Newer(offer) => offer,
        Found::Latest => return empty(folder).map_err(|e| e.to_string()),
        Found::Refused => return Err("the release is not signed by the project".into()),
    };
    if ready_in(folder, now).as_ref() == Some(&offer) {
        return Ok(());
    }
    let setup = get(SETUP_FILE, MOST_SETUP)?;
    if !offer.matches(&setup) {
        return Err("the setup file is not the one the release speaks of".into());
    }
    empty(folder)
        .and_then(|()| std::fs::create_dir_all(folder))
        .and_then(|()| std::fs::write(folder.join(SETUP_FILE), setup))
        .and_then(|()| std::fs::write(folder.join(OFFER_FILE), json))
        .map_err(|e| format!("it could not be kept: {e}"))
}

fn empty(folder: &Path) -> std::io::Result<()> {
    system::fine_if_missing(std::fs::remove_dir_all(folder))
}

// ---- What lies in the folder ----

/// The newer version that lies in `folder`, whole and signed.
fn ready_in(folder: &Path, now: Version) -> Option<Offer> {
    let json = std::fs::read_to_string(folder.join(OFFER_FILE)).ok()?;
    let Found::Newer(offer) = update::read(&json, now) else {
        return None;
    };
    hold(folder, &offer).ok()??;
    Some(offer)
}

/// Opens the setup file so that nothing can change it while it stays open, and returns it if
/// it is the one of `offer`.
fn hold(folder: &Path, offer: &Offer) -> std::io::Result<Option<File>> {
    let mut file = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ.0)
        .open(folder.join(SETUP_FILE))?;
    if file.metadata()?.len() != offer.size {
        return Ok(None);
    }
    let mut data = Vec::new();
    file.read_to_end(&mut data)?;
    Ok(offer.matches(&data).then_some(file))
}

/// How an update went, seen from the start after it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Finished {
    /// This is the new version.
    New,
    /// The version before had to be started again.
    Not,
}

/// None: there was no update.
fn finished(folder: &Path, now: &str) -> Option<Finished> {
    let note = folder.join(FROM_FILE);
    let from = std::fs::read_to_string(&note).ok()?;
    if let Err(e) = std::fs::remove_file(&note) {
        system::log(&format!("the note about the update stays: {e}"));
    }
    Some(if from.trim() == now {
        Finished::Not
    } else {
        Finished::New
    })
}

// ---- Putting it in place ----

/// The portable program whose place the update takes; none for an installed copy.
fn renewed_program() -> std::io::Result<Option<PathBuf>> {
    portable::is_portable()
        .then(std::env::current_exe)
        .transpose()
}

fn setup_args(portable: Option<&Path>) -> Vec<OsString> {
    match portable {
        Some(program) => vec![portable::RENEW.into(), program.into()],
        None => vec!["--silent".into()],
    }
}

// ---- Where things stand ----

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    NotLooked,
    Looking,
    /// This is the newest version, as seen at that time.
    Latest(SystemTime),
    Trouble,
    /// This version is fetched and can be put in place.
    Ready(String),
    Installing,
}

impl Status {
    /// For the row on the About page.
    pub fn words(&self, now: SystemTime) -> String {
        match self {
            Self::NotLooked => "Not looked yet.".into(),
            Self::Looking => "Looking…".into(),
            Self::Latest(at) => format!("You have it. Last look: {}.", when::saved(*at, now)),
            Self::Trouble => "The last look did not work. Is this PC online?".into(),
            Self::Ready(version) => {
                format!("DeskReplay {version} is ready. It takes a few seconds.")
            }
            Self::Installing => "DeskReplay closes now and comes back by itself.".into(),
        }
    }
}

/// Something to tell the person.
#[derive(Debug, PartialEq, Eq)]
pub enum News {
    /// This version has just been fetched.
    Ready(String),
    /// The setup gave up, and this copy still runs.
    NotInstalled,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Work {
    Looking,
    Installing,
}

impl Work {
    fn longest(self) -> Duration {
        match self {
            Self::Looking => LONGEST_LOOK,
            Self::Installing => LONGEST_INSTALL,
        }
    }
}

struct Running {
    child: Child,
    work: Work,
    since: Instant,
}

/// The app's side: when to look, what came of it, and putting it in place.
pub struct Updates {
    folder: PathBuf,
    /// This program's version.
    now: Version,
    ready: Option<Offer>,
    /// How the last look went, when nothing is ready.
    last: Status,
    due: Instant,
    running: Option<Running>,
    tidy_until: Option<Instant>,
}

impl Updates {
    /// Also tells how an update went, if one has just been made.
    pub fn begin() -> (Self, Option<Finished>) {
        let folder = folder();
        let possible = is_possible();
        let how = finished(&folder, env!("CARGO_PKG_VERSION")).filter(|_| possible);
        let mut updates = Self::of(folder, update::current());
        if possible {
            updates.ready = ready_in(&updates.folder, updates.now);
        }
        if updates.ready.is_none() && updates.folder.exists() {
            updates.tidy_until = Some(Instant::now() + LONGEST_TIDY);
        }
        (updates, how)
    }

    fn of(folder: PathBuf, now: Version) -> Self {
        Self {
            folder,
            now,
            ready: None,
            last: Status::NotLooked,
            due: Instant::now() + FIRST,
            running: None,
            tidy_until: None,
        }
    }

    pub fn status(&self) -> Status {
        match (&self.running, &self.ready) {
            (Some(Running { work, .. }), _) if *work == Work::Installing => Status::Installing,
            (_, Some(offer)) => Status::Ready(offer.version.clone()),
            (Some(_), None) => Status::Looking,
            (None, None) => self.last.clone(),
        }
    }

    /// Once a second. It looks when it is time to, if `by_itself`, but not while a game is
    /// `played`.
    pub fn tick(&mut self, by_itself: bool, played: impl FnOnce() -> bool) -> Option<News> {
        if self.running.is_some() {
            return self.follow();
        }
        self.tidy();
        if by_itself && is_possible() && Instant::now() >= self.due {
            if played() {
                self.due = Instant::now() + AFTER_GAME;
            } else {
                self.look_now();
            }
        }
        None
    }

    /// Starts the helper, unless it runs already.
    pub fn look_now(&mut self) {
        if self.running.is_some() || !is_possible() {
            return;
        }
        self.due = Instant::now() + EVERY;
        let started = std::env::current_exe().and_then(|program| {
            Command::new(program)
                .arg(LOOK)
                .creation_flags(BELOW_NORMAL_PRIORITY_CLASS.0)
                .spawn()
        });
        match started {
            Ok(child) => self.running = Some(Running::new(child, Work::Looking)),
            Err(e) => {
                system::log(&format!("the look for updates did not start: {e}"));
                self.last = Status::Trouble;
            }
        }
    }

    /// Sees whether what was started has ended.
    fn follow(&mut self) -> Option<News> {
        let running = self.running.as_mut()?;
        let worked = match running.child.try_wait() {
            Ok(Some(code)) => code.success(),
            Ok(None) if running.since.elapsed() < running.work.longest() => return None,
            Ok(None) | Err(_) => {
                // A setup is never ended by force: it may be putting files in place.
                if running.work == Work::Looking {
                    running.stop();
                }
                false
            }
        };
        let work = running.work;
        self.running = None;
        match work {
            Work::Looking => self.looked(worked),
            Work::Installing => {
                // It would have closed this copy first.
                let _ = std::fs::remove_file(self.folder.join(FROM_FILE));
                Some(News::NotInstalled)
            }
        }
    }

    fn looked(&mut self, worked: bool) -> Option<News> {
        if !worked && self.last != Status::Trouble {
            self.due = Instant::now() + AGAIN;
        }
        self.last = if worked {
            Status::Latest(SystemTime::now())
        } else {
            Status::Trouble
        };
        // Without a network, one fetched before is still there.
        let before = std::mem::replace(&mut self.ready, ready_in(&self.folder, self.now));
        let offer = self.ready.as_ref()?;
        self.tidy_until = None;
        let is_new = before.as_ref() != Some(offer);
        is_new.then(|| {
            system::log(&format!("version {} is ready", offer.version));
            News::Ready(offer.version.clone())
        })
    }

    /// Starts the fetched setup. It asks this copy to quit, takes its place and starts it
    /// again. The error is in words for the person.
    pub fn install(&mut self) -> Result<(), String> {
        if self.status() == Status::Installing {
            return Err("The update is on its way already.".into());
        }
        let offer = self.ready.clone().ok_or("There is no update.")?;
        self.stop();
        // Once more: it has been lying there.
        let held = match hold(&self.folder, &offer) {
            Ok(Some(file)) => file,
            // A virus scanner can have it open for a moment.
            Err(e) if e.kind() != ErrorKind::NotFound => {
                return Err(format!(
                    "The update could not be opened. Try it again. ({e})"
                ));
            }
            Ok(None) | Err(_) => {
                self.ready = None;
                self.look_now();
                return Err("The update has to be fetched again. Try it in a minute.".into());
            }
        };
        let note = self.folder.join(FROM_FILE);
        std::fs::write(&note, env!("CARGO_PKG_VERSION"))
            .map_err(|e| format!("The update could not start: {e}"))?;
        let started = renewed_program().and_then(|program| {
            Command::new(self.folder.join(SETUP_FILE))
                .args(setup_args(program.as_deref()))
                .spawn()
        });
        drop(held);
        match started {
            Ok(child) => {
                system::log(&format!("updating to version {}", offer.version));
                self.running = Some(Running::new(child, Work::Installing));
                Ok(())
            }
            Err(e) => {
                // Nothing was tried, so the next start has nothing to tell.
                let _ = std::fs::remove_file(&note);
                Err(format!("The update could not start: {e}"))
            }
        }
    }

    /// Ends a look that goes on; a setup keeps going.
    pub fn stop(&mut self) {
        if let Some(running) = self.running.as_mut().filter(|r| r.work == Work::Looking) {
            running.stop();
            self.running = None;
        }
    }

    /// Deletes what an update left, once the setup that did it has ended.
    fn tidy(&mut self) {
        let Some(until) = self.tidy_until else { return };
        match empty(&self.folder) {
            Ok(()) => self.tidy_until = None,
            Err(e) if Instant::now() >= until => {
                system::log(&format!("files of an update stay for now: {e}"));
                self.tidy_until = None;
            }
            Err(_) => {}
        }
    }
}

impl Running {
    fn new(child: Child, work: Work) -> Self {
        Self {
            child,
            work,
            since: Instant::now(),
        }
    }

    fn stop(&mut self) {
        if let Err(e) = self.child.kill().and_then(|()| self.child.wait().map(drop)) {
            system::log(&format!("the look for updates did not stop: {e}"));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use deskreplay::update::SIGNED_SAMPLE;
    use windows::Win32::System::Threading::CREATE_NO_WINDOW;

    use super::*;

    const OLDER: Version = [0, 0, 0];
    const SETUP: &[u8] = b"not a program";

    /// A folder of a test's own, deleted with it.
    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let id = std::process::id();
            let path = std::env::temp_dir().join(format!("deskreplay-update-{name}-{id}"));
            let _ = std::fs::remove_dir_all(&path);
            Self(path)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A release with this offer and setup file; notes what was fetched.
    struct Release<'a>(&'a str, &'a [u8], RefCell<Vec<String>>);

    impl<'a> Release<'a> {
        fn new(offer: &'a str, setup: &'a [u8]) -> Self {
            Self(offer, setup, RefCell::default())
        }

        fn bring(&self, folder: &Folder, now: Version) -> Result<(), String> {
            bring(&folder.0, now, |file, _| {
                self.2.borrow_mut().push(file.to_string());
                let setup = file == SETUP_FILE;
                Ok(if setup { self.1 } else { self.0.as_bytes() }.to_vec())
            })
        }
    }

    #[test]
    fn a_newer_version_is_fetched_once_and_then_ready() {
        let folder = Folder::new("newer");
        let release = Release::new(SIGNED_SAMPLE, SETUP);
        release.bring(&folder, OLDER).unwrap();
        release.bring(&folder, OLDER).unwrap();
        let version = ready_in(&folder.0, OLDER).map(|offer| offer.version);
        assert_eq!(version.as_deref(), Some("0.0.1"));
        assert_eq!(*release.2.borrow(), [OFFER_FILE, SETUP_FILE, OFFER_FILE]);
    }

    #[test]
    fn an_update_installs_the_app_or_renews_the_portable_copy() {
        assert_eq!(setup_args(None), ["--silent"]);
        let program = Path::new(r"D:\My tools\DeskReplay.exe");
        let expected = ["--renew-portable", r"D:\My tools\DeskReplay.exe"];
        assert_eq!(setup_args(Some(program)), expected);
    }

    #[test]
    fn the_newest_version_needs_nothing_and_leaves_nothing() {
        let folder = Folder::new("latest");
        let release = Release::new(SIGNED_SAMPLE, SETUP);
        release.bring(&folder, OLDER).unwrap();
        release.bring(&folder, [0, 0, 1]).unwrap();
        assert!(!folder.0.exists());
        assert_eq!(*release.2.borrow(), [OFFER_FILE, SETUP_FILE, OFFER_FILE]);
    }

    #[test]
    fn what_the_project_did_not_sign_is_never_kept() {
        let folder = Folder::new("refused");
        let higher = SIGNED_SAMPLE.replace("0.0.1", "9.0.0");
        for release in [
            Release::new(&higher, SETUP),
            Release::new("not an offer", SETUP),
            Release::new(SIGNED_SAMPLE, b"another program"),
        ] {
            assert!(release.bring(&folder, OLDER).is_err());
            assert!(!folder.0.exists());
        }
    }

    #[test]
    fn a_release_that_cannot_be_reached_leaves_the_one_fetched_before() {
        let folder = Folder::new("offline");
        Release::new(SIGNED_SAMPLE, SETUP)
            .bring(&folder, OLDER)
            .unwrap();
        let offline = |_: &str, _: u32| Err("no network".to_string());
        assert!(bring(&folder.0, OLDER, offline).is_err());
        assert!(ready_in(&folder.0, OLDER).is_some());
    }

    #[test]
    fn a_setup_file_changed_on_the_disk_is_not_started() {
        let folder = Folder::new("changed");
        Release::new(SIGNED_SAMPLE, SETUP)
            .bring(&folder, OLDER)
            .unwrap();
        let offer = ready_in(&folder.0, OLDER).unwrap();
        let held = hold(&folder.0, &offer).unwrap();
        assert!(held.is_some());
        let setup = folder.0.join(SETUP_FILE);
        assert!(std::fs::write(&setup, "x").is_err(), "it can be changed");
        drop(held);
        std::fs::write(&setup, "not a prograM").unwrap();
        assert!(hold(&folder.0, &offer).unwrap().is_none());
        assert_eq!(ready_in(&folder.0, OLDER), None);
    }

    #[test]
    fn the_next_start_tells_once_how_it_went() {
        let folder = Folder::new("finished");
        assert_eq!(finished(&folder.0, "1.0.1"), None);
        std::fs::create_dir_all(&folder.0).unwrap();
        for (from, how) in [("1.0.0", Finished::New), ("1.0.1\r\n", Finished::Not)] {
            std::fs::write(folder.0.join(FROM_FILE), from).unwrap();
            assert_eq!(finished(&folder.0, "1.0.1"), Some(how));
            assert_eq!(finished(&folder.0, "1.0.1"), None);
        }
    }

    /// Something else in the place of the helper or the setup, which ends with `code`. Without
    /// the flag every one opens a terminal window, as this program has no console.
    fn ends_with(code: u8) -> Child {
        Command::new("cmd")
            .args(["/c", &format!("exit {code}")])
            .creation_flags(CREATE_NO_WINDOW.0)
            .spawn()
            .unwrap()
    }

    fn run(updates: &mut Updates, work: Work, code: u8) -> Option<News> {
        updates.running = Some(Running::new(ends_with(code), work));
        let until = Instant::now() + Duration::from_secs(20);
        while updates.running.is_some() && Instant::now() < until {
            if let Some(news) = updates.follow() {
                return Some(news);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        None
    }

    #[test]
    fn a_version_just_fetched_is_news_once() {
        let folder = Folder::new("news");
        let mut updates = Updates::of(folder.0.clone(), OLDER);
        assert_eq!(updates.status(), Status::NotLooked);
        assert_eq!(run(&mut updates, Work::Looking, 0), None);
        assert!(matches!(updates.status(), Status::Latest(_)));

        Release::new(SIGNED_SAMPLE, SETUP)
            .bring(&folder, OLDER)
            .unwrap();
        let ready = Some(News::Ready("0.0.1".into()));
        assert_eq!(run(&mut updates, Work::Looking, 0), ready);
        assert_eq!(updates.status(), Status::Ready("0.0.1".into()));
        // Also when a later look does not work.
        assert_eq!(run(&mut updates, Work::Looking, 1), None);
        assert_eq!(updates.status(), Status::Ready("0.0.1".into()));
    }

    #[test]
    fn a_look_that_did_not_work_is_tried_again_soon_but_only_once() {
        let folder = Folder::new("again");
        let mut updates = Updates::of(folder.0.clone(), OLDER);
        for soon in [true, false, false] {
            updates.due = Instant::now() + EVERY;
            assert_eq!(run(&mut updates, Work::Looking, 1), None);
            assert_eq!(updates.status(), Status::Trouble);
            assert_eq!(updates.due <= Instant::now() + AGAIN, soon);
        }
    }

    #[test]
    fn a_setup_that_gives_up_is_told_and_can_be_tried_again() {
        let folder = Folder::new("gives-up");
        Release::new(SIGNED_SAMPLE, SETUP)
            .bring(&folder, OLDER)
            .unwrap();
        let mut updates = Updates::of(folder.0.clone(), OLDER);
        updates.ready = ready_in(&folder.0, OLDER);
        let note = folder.0.join(FROM_FILE);
        std::fs::write(&note, "0.0.0").unwrap();

        let news = run(&mut updates, Work::Installing, 1);
        assert_eq!(news, Some(News::NotInstalled));
        assert!(!note.exists(), "the next start has nothing to tell");
        assert_eq!(updates.status(), Status::Ready("0.0.1".into()));
    }

    #[test]
    fn only_one_update_is_put_in_place_at_a_time() {
        let mut updates = Updates::of(PathBuf::new(), OLDER);
        assert!(updates.install().is_err(), "there is none");
        updates.running = Some(Running::new(ends_with(0), Work::Installing));
        assert_eq!(updates.status(), Status::Installing);
        assert!(updates.install().unwrap_err().contains("already"));
        updates.stop();
        assert_eq!(updates.status(), Status::Installing, "a setup keeps going");
    }

    #[test]
    fn what_an_update_left_is_deleted_once_it_is_free() {
        let folder = Folder::new("tidy");
        std::fs::create_dir_all(&folder.0).unwrap();
        let setup = folder.0.join(SETUP_FILE);
        std::fs::write(&setup, "the setup that still ends").unwrap();
        let mut updates = Updates::of(folder.0.clone(), OLDER);
        updates.tidy_until = Some(Instant::now() + LONGEST_TIDY);

        let held = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ.0)
            .open(&setup)
            .unwrap();
        updates.tidy();
        assert!(updates.tidy_until.is_some(), "it is tried again");
        drop(held);
        updates.tidy();
        assert!(updates.tidy_until.is_none() && !folder.0.exists());
    }

    #[test]
    fn updates_come_from_the_projects_own_page() {
        if TEST_FEED.is_none() {
            let page = "https://github.com/Rover1218/DeskReplay/releases/latest/download/";
            assert_eq!(FEED, page);
        }
    }
}
