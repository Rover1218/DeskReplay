//! Keeps the recording running: starts it, restarts it when something goes wrong, pauses it
//! for sleep or a full disk, and saves clips in the background.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use deskreplay::auto::{GameWatch, InFront, is_game};
use deskreplay::clip::{SaveError, after_failure, has_news, save_joined};
use deskreplay::focus::{Focus, Scene, Target};
use deskreplay::library::{clip_name, folder_name, unique_path};
use deskreplay::mixer::Volumes;
use deskreplay::packet::TICKS_PER_SECOND;
use deskreplay::picture::Picture;
use deskreplay::plan::{Chip, Method, Plan, Screen, choose};
use deskreplay::settings::{CaptureChoice, ChipChoice, Settings};
use deskreplay::timeline::{Front, Timeline};
use deskreplay::win::audio::SoundOptions;
use deskreplay::win::detect::ChipMeter;
use deskreplay::win::gpu::Gpu;
use deskreplay::win::recorder::{Options, Recorder, SourceKind, Store, lock};
use deskreplay::win::{detect, use_com, verify};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use super::system::{
    BUFFER_FOLDER, app_dir, default_clips_folder, fine_if_missing, free_space, local_time, log,
};

/// Posted to the app's window when a background job has finished.
pub const WM_ENGINE: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 3;

/// Recording stops below this much free disk space.
const MIN_FREE: u64 = 3 * 1024 * 1024 * 1024;
const DISK_CHECK_EVERY: Duration = Duration::from_secs(30);
/// No new picture for this long means capture is stuck.
const STALLED_AFTER: Duration = Duration::from_secs(5);
/// Recording this long without trouble resets the wait between retries.
const HEALTHY_AFTER: Duration = Duration::from_secs(60);
const LONGEST_RETRY_WAIT: u64 = 60;
/// How long to wait before starting again when recording broke off while the screens change.
const SETTLE_AFTER_ERROR: Duration = Duration::from_secs(2);
/// Extra recording kept beyond the chosen minutes, for the keyframe and sound margins.
const KEEP_MARGIN: i64 = 20 * TICKS_PER_SECOND;
/// How often Auto measures whether a game keeps the game chip busy.
const WATCH_EVERY: Duration = Duration::from_secs(2);
/// After a move to the other chip failed, recording stays where it is this long.
const SWITCH_RETRY: Duration = Duration::from_secs(300);
/// The recording on the chip being left stops once the new one has its first picture. With
/// no picture by then, the move is undone (before [`STALLED_AFTER`] would restart it all).
const HANDOVER_LONGEST: Duration = Duration::from_secs(4);
/// A game without a window for this long is over, although its program still runs: many open
/// their window again when they come back to the front.
const GAME_GONE_AFTER: Duration = Duration::from_secs(10);
/// A move to the other chip that has not started by then is given up.
const SWITCH_HUNG: Duration = Duration::from_secs(30);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    Starting,
    Recording,
    /// Paused by the person.
    Paused,
    /// The PC is going to sleep.
    Asleep,
    Problem(String),
}

#[derive(Clone, Debug)]
pub struct SavedClip {
    pub path: PathBuf,
    pub seconds: f64,
    pub bytes: u64,
    /// Saved, but the playback check found something wrong.
    pub warning: Option<String>,
    /// How its last moment looks, small.
    pub picture: Option<Picture>,
}

pub enum Event {
    Started(u64, Result<Box<Started>, String>),
    Saved(PathBuf, Result<SavedClip, String>),
}

pub struct Started {
    /// Tells `focus` which recording it is.
    driver: u64,
    recorder: Recorder,
    plan: Plan,
    dir: PathBuf,
}

struct Running {
    driver: u64,
    recorder: Recorder,
    dir: PathBuf,
    started: Instant,
    encoded: u64,
    progress_at: Instant,
}

impl Running {
    fn new(started: Started) -> Self {
        let now = Instant::now();
        Self {
            driver: started.driver,
            recorder: started.recorder,
            dir: started.dir,
            started: now,
            encoded: 0,
            progress_at: now,
        }
    }

    fn has_picture(&self) -> bool {
        self.recorder.counters.encoded.load(Ordering::Relaxed) > 0
    }
}

/// Recording from before a move to the other chip, which clips can still reach back into.
struct Earlier {
    store: Store,
    dir: PathBuf,
    /// When it stopped; `None` while it still runs during the handover.
    ended: Option<Instant>,
}

/// A buffer no longer needed, deleted once no clip being saved still reads it.
struct Leftover {
    /// Dropped just before the folder is deleted.
    store: Option<Store>,
    dir: PathBuf,
    /// A failed delete was logged already; it is tried again each second.
    logged: bool,
}

impl Leftover {
    fn new(store: Store, dir: PathBuf) -> Self {
        Self {
            store: Some(store),
            dir,
            logged: false,
        }
    }

    /// Deletes the buffer unless a clip being saved still reads it; whether it is gone.
    fn try_delete(&mut self) -> bool {
        if self
            .store
            .as_ref()
            .is_some_and(|s| Arc::strong_count(s) > 1)
        {
            return false;
        }
        // Its files close with the last hold on them.
        self.store = None;
        match std::fs::remove_dir_all(&self.dir) {
            Ok(()) => true,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => true,
            Err(e) => {
                if !self.logged {
                    log(&format!("could not delete {} yet: {e}", self.dir.display()));
                    self.logged = true;
                }
                false
            }
        }
    }
}

/// A clip being saved in the background.
struct Saving {
    path: PathBuf,
    /// Where the clip before it ended.
    before: Option<i64>,
    /// What was in front during it.
    timeline: Timeline,
}

/// The game that clips stay on while another program is in front of it.
struct Game {
    app: detect::App,
    /// Since when it has no window.
    gone: Option<Instant>,
}

/// Why no clip is being saved.
#[derive(Debug)]
pub enum NotSaved {
    /// The last clip has everything there is.
    NothingNew,
    Failed(String),
}

impl From<String> for NotSaved {
    fn from(why: String) -> Self {
        Self::Failed(why)
    }
}

/// What the app should tell the person after an event.
pub enum Notice {
    Saved(SavedClip),
    SaveFailed(String),
    Problem(String),
}

pub struct Engine {
    pub settings: Settings,
    pub status: Status,
    pub plan: Option<Plan>,
    pub mic_muted: Arc<AtomicBool>,
    running: Option<Running>,
    /// The last stretch of recording, kept for saving while paused.
    last_store: Option<Store>,
    sender: Sender<Event>,
    receiver: Receiver<Event>,
    wake: isize,
    generation: u64,
    retry_at: Option<Instant>,
    failures: u32,
    paused: bool,
    asleep: bool,
    saving: Vec<Saving>,
    /// Where the last clip of this recording ended: the next one goes on from there.
    saved_until: Option<i64>,
    /// `None` until the first check. (`Instant::now() - 30 s` can fail just after boot.)
    disk_checked: Option<Instant>,
    /// Recording from before moves to the other chip, oldest first.
    earlier: Vec<Earlier>,
    /// The recording on the chip being left and its plan, until the new one has its first
    /// picture.
    outgoing: Option<(Running, Option<Plan>)>,
    /// When a move to the other chip began starting, while it does.
    switching: Option<Instant>,
    /// No move to the other chip is tried before this, after one failed.
    no_switch_until: Option<Instant>,
    /// Moves that failed in a row; each one doubles the wait before the next try.
    switch_failures: u32,
    game_watch: GameWatch,
    /// What was in front during the replay, to tell which game a clip is about.
    timeline: Timeline,
    /// When the timeline was last added to, while recording.
    front_seen: Option<Instant>,
    meter: Option<ChipMeter>,
    watched_at: Option<Instant>,
    /// Windows' counters could not be read; not tried again before this.
    no_meter_until: Option<Instant>,
    leftovers: Vec<Leftover>,
    game: Option<Game>,
    /// Tells the recording which game to stay on.
    focus: Arc<Focus>,
    /// When to look at how the screens changed.
    look_at_screens: Option<Instant>,
    noted_scene: Scene,
    ticked: Option<Instant>,
}

impl Engine {
    pub fn new(settings: Settings, wake: HWND) -> Self {
        let (sender, receiver) = channel();
        Self {
            settings,
            status: Status::Starting,
            plan: None,
            mic_muted: Arc::default(),
            running: None,
            last_store: None,
            sender,
            receiver,
            wake: wake.0 as isize,
            generation: 0,
            retry_at: None,
            failures: 0,
            paused: false,
            asleep: false,
            saving: Vec::new(),
            saved_until: None,
            disk_checked: None,
            earlier: Vec::new(),
            outgoing: None,
            switching: None,
            no_switch_until: None,
            switch_failures: 0,
            game_watch: GameWatch::new(false),
            timeline: Timeline::default(),
            front_seen: None,
            meter: None,
            watched_at: None,
            no_meter_until: None,
            leftovers: Vec::new(),
            game: None,
            focus: Arc::default(),
            look_at_screens: None,
            noted_scene: Scene::Screen,
            ticked: None,
        }
    }

    pub fn buffer_root() -> PathBuf {
        app_dir().join(BUFFER_FOLDER)
    }

    /// Deletes the replay of a run that did not end properly. Also when nothing is recorded
    /// now, such as while paused.
    pub fn forget_last_run() {
        if let Err(e) = fine_if_missing(std::fs::remove_dir_all(Self::buffer_root())) {
            log(&format!("the replay of the last run stays for now: {e}"));
        }
    }

    pub fn clips_folder(&self) -> PathBuf {
        self.settings
            .clips_folder
            .clone()
            .unwrap_or_else(default_clips_folder)
    }

    pub fn is_saving(&self) -> bool {
        !self.saving.is_empty()
    }

    pub fn start(&mut self) {
        if self.paused || self.asleep {
            return;
        }
        self.stop_recording();
        self.status = Status::Starting;
        self.retry_at = None;
        self.look_at_screens = None;
        self.spawn_start(start_recording);
        // Nothing else is recorded now.
        self.focus.let_drive(self.generation);
    }

    /// Starts recording on the other chip while the current recording goes on; see
    /// [`switched`](Self::switched).
    fn switch_chip(&mut self) {
        self.switching = Some(Instant::now());
        self.spawn_start(start_switch);
    }

    fn spawn_start(&mut self, start: fn(&Settings, bool, Shared) -> StartResult) {
        self.generation += 1;
        let (generation, settings) = (self.generation, self.settings.clone());
        let shared = Shared {
            muted: self.mic_muted.clone(),
            focus: self.focus.clone(),
            driver: generation,
        };
        let game_running = self.is_game_running();
        let (sender, wake) = (self.sender.clone(), self.wake);
        std::thread::spawn(move || {
            use_com();
            let result = start(&settings, game_running, shared).map(Box::new);
            let _ = sender.send(Event::Started(generation, result));
            post(wake);
        });
    }

    fn stop_recording(&mut self) {
        self.end_handover();
        if let Some(running) = self.running.take() {
            self.last_store = Some(running.recorder.store.clone());
            for error in running.recorder.stop() {
                log(&format!("while stopping: {error}"));
            }
        }
        // A start still under way is now out of date.
        self.generation += 1;
        self.switching = None;
    }

    /// Stops the recording on the chip being left; what it recorded stays for clips.
    fn end_handover(&mut self) {
        let Some((old, _)) = self.outgoing.take() else {
            return;
        };
        if let Some(new) = &self.running {
            self.focus.let_drive(new.driver);
        }
        for error in old.recorder.stop() {
            log(&format!("while stopping on the chip left: {error}"));
        }
        let now = Instant::now();
        for earlier in self.earlier.iter_mut().filter(|e| e.dir == old.dir) {
            earlier.ended = Some(now);
        }
    }

    pub fn toggle_pause(&mut self) {
        if self.paused {
            self.paused = false;
            self.start();
        } else {
            self.paused = true;
            self.stop_recording();
            self.forget_game();
            self.status = Status::Paused;
        }
    }

    pub fn is_paused(&self) -> bool {
        self.paused
    }

    pub fn sleep(&mut self) {
        self.asleep = true;
        self.stop_recording();
        self.forget_game();
        self.status = Status::Asleep;
    }

    /// After a pause or sleep, whether a game runs is found out afresh.
    fn forget_game(&mut self) {
        self.game_watch = GameWatch::new(false);
        self.meter = None;
        self.watched_at = None;
        self.no_meter_until = None;
    }

    /// After sleep, give Windows a moment before starting again.
    pub fn wake_up(&mut self, after: Duration) {
        self.asleep = false;
        if self.paused {
            self.status = Status::Paused;
        } else {
            self.restart_after(after);
        }
    }

    /// The screens changed (resolution, a screen plugged in). Looked at once they settle.
    pub fn screens_changed(&mut self, after: Duration) {
        if self.paused || self.asleep {
            return;
        }
        if self.running.is_some() {
            self.look_at_screens = Some(Instant::now() + after);
        } else {
            self.restart_after(after);
        }
    }

    /// Goes on with the recording if its screen is as it was, which it mostly is: a game in
    /// full screen says that the screens changed each time the person leaves it or comes
    /// back. Else starts again on the new layout, and what was recorded is lost.
    fn follow_screens(&mut self, now: Instant) {
        // The screen may be another one only until the person is back in the game.
        let is_due = self.look_at_screens.is_some_and(|at| now >= at)
            && !self.is_away()
            && self.switching.is_none()
            && self.outgoing.is_none();
        if !is_due {
            return;
        }
        self.look_at_screens = None;
        let screens = detect::screens().unwrap_or_default();
        let (Some(plan), Some(running)) = (&self.plan, &self.running) else {
            return;
        };
        let refresh = plan.screen.unchanged_in(&screens);
        match refresh.zip(detect::monitor(&plan.screen.device)) {
            Some((refresh, monitor)) => {
                log("the screen is as it was, so recording goes on");
                running.recorder.reopen(monitor, refresh);
            }
            None => self.start(),
        }
    }

    fn restart_after(&mut self, after: Duration) {
        self.stop_recording();
        self.status = Status::Starting;
        self.retry_at = Some(Instant::now() + after);
    }

    pub fn apply(&mut self, settings: Settings) {
        let restart = settings.needs_restart(&self.settings);
        self.settings = settings;
        if restart {
            self.failures = 0;
            self.no_switch_until = None;
            self.switch_failures = 0;
            self.start();
        }
    }

    pub fn shutdown(&mut self) {
        self.stop_recording();
        // No retry may start a recording once the app is quitting.
        self.retry_at = None;
        self.last_store = None;
        self.earlier.clear();
        self.leftovers.clear();
        let _ = std::fs::remove_dir_all(Self::buffer_root());
    }

    fn problem(&mut self, why: String) -> Notice {
        log(&format!("problem: {why}"));
        self.stop_recording();
        self.failures += 1;
        let wait = (1u64 << self.failures.min(6)).min(LONGEST_RETRY_WAIT);
        self.retry_at = Some(Instant::now() + Duration::from_secs(wait));
        self.status = Status::Problem(why.clone());
        Notice::Problem(why)
    }

    /// Why recording cannot go on for lack of disk space, if that is the case.
    fn disk_too_full() -> Option<String> {
        let root = Self::buffer_root();
        if free_space(&root).is_none_or(|free| free >= MIN_FREE) {
            return None;
        }
        let drive = root
            .components()
            .next()
            .map(|c| c.as_os_str().to_string_lossy().into_owned());
        Some(format!(
            "Less than 3 GB is free on {}. Recording waits until there is room.",
            drive.unwrap_or_default()
        ))
    }

    /// Runs once a second: restarts a stuck recording and watches the disk.
    pub fn tick(&mut self) -> Option<Notice> {
        let now = Instant::now();
        if self.switching.is_some_and(|at| now - at > SWITCH_HUNG) {
            // Whatever that start sends back now is out of date.
            self.generation += 1;
            self.switch_failed("the other chip took too long to start");
        }
        self.finish_handover(now);
        self.note_scene();
        self.keep_while_waiting(now);
        self.forget_old_recording(now);
        self.delete_leftovers();
        self.follow_screens(now);
        let check_disk = self
            .disk_checked
            .is_none_or(|at| now.duration_since(at) >= DISK_CHECK_EVERY);
        if check_disk && self.running.is_some() {
            self.disk_checked = Some(now);
            if let Some(why) = Self::disk_too_full() {
                return Some(self.problem(why));
            }
        }
        if let Some(running) = &mut self.running {
            if let Some(error) = running.recorder.errors().first() {
                let changing = |at: Instant| now < at + SETTLE_AFTER_ERROR;
                if self.look_at_screens.is_some_and(changing) {
                    // No wonder while the screens change.
                    log(&format!("starting again, as the screens change: {error}"));
                    self.restart_after(SETTLE_AFTER_ERROR);
                    return None;
                }
                let why = format!("Recording stopped: {error}");
                return Some(self.problem(why));
            }
            let encoded = running.recorder.counters.encoded.load(Ordering::Relaxed);
            if encoded != running.encoded || self.focus.has_reason_to_wait() {
                running.encoded = encoded;
                running.progress_at = now;
            } else if now - running.progress_at > STALLED_AFTER {
                return Some(
                    self.problem("Recording stopped getting pictures; starting it again.".into()),
                );
            }
            if now - running.started > HEALTHY_AFTER {
                self.failures = 0;
            }
        }
        self.watch_game_chip(now);
        if self.retry_at.is_some_and(|at| now >= at) {
            // Starting while the disk is still full would only throw away what is kept.
            if Self::disk_too_full().is_some() {
                self.retry_at = Some(now + DISK_CHECK_EVERY);
            } else {
                self.start();
            }
        }
        None
    }

    /// Handles what background jobs have sent back.
    pub fn events(&mut self) -> Vec<Notice> {
        let mut notices = Vec::new();
        while let Ok(event) = self.receiver.try_recv() {
            match event {
                Event::Started(generation, result) if generation == self.generation => {
                    match (result, self.switching.is_some()) {
                        (Ok(started), false) => self.started(*started),
                        (Ok(started), true) => self.switched(*started),
                        (Err(why), false) => notices.push(self.problem(why)),
                        (Err(why), true) => self.switch_failed(&why),
                    }
                }
                Event::Started(_, Ok(stale)) => {
                    stale.recorder.stop();
                    let _ = std::fs::remove_dir_all(&stale.dir);
                }
                Event::Started(_, Err(_)) => {}
                Event::Saved(path, result) => {
                    self.finish_saving(&path, result.is_ok());
                    notices.push(match result {
                        Ok(clip) => {
                            let warning = clip.warning.as_deref().unwrap_or("it plays");
                            log(&format!("saved {}: {warning}", clip.path.display()));
                            Notice::Saved(clip)
                        }
                        Err(why) => {
                            log(&format!("saving failed: {why}"));
                            Notice::SaveFailed(why)
                        }
                    });
                }
            }
        }
        notices
    }

    /// What a clip that failed should have had is free for the next one again.
    fn finish_saving(&mut self, path: &Path, worked: bool) {
        let Some(i) = self.saving.iter().position(|s| s.path == path) else {
            return;
        };
        let saving = self.saving.remove(i);
        if !worked {
            self.saved_until = after_failure(self.saved_until, saving.before);
            self.timeline.put_before(saving.timeline);
        }
    }

    fn started(&mut self, started: Started) {
        clean_buffer(&started.dir);
        log(&format!(
            "recording {} on {} ({:?}, {}x{})",
            started.plan.screen.name,
            started.plan.chip.name,
            started.plan.method,
            started.plan.size.0,
            started.plan.size.1
        ));
        self.plan = Some(started.plan.clone());
        self.last_store = None;
        self.earlier.clear();
        self.saved_until = None;
        self.timeline.clear();
        self.front_seen = None;
        self.status = Status::Recording;
        self.running = Some(Running::new(started));
    }

    /// The other chip is recording now. The recording on the chip being left goes on until
    /// the new one has its first picture, so clips can join the two without a gap.
    fn switched(&mut self, started: Started) {
        self.switching = None;
        let Some(old) = self.running.take() else {
            return self.started(started);
        };
        log(&format!(
            "moved recording to {} ({})",
            started.plan.chip.name,
            if self.game_watch.game_running() {
                "a game keeps it busy"
            } else {
                "the game chip is free to sleep"
            }
        ));
        self.earlier.push(Earlier {
            store: old.recorder.store.clone(),
            dir: old.dir.clone(),
            ended: None,
        });
        let old_plan = self.plan.replace(started.plan.clone());
        self.outgoing = Some((old, old_plan));
        self.status = Status::Recording;
        self.running = Some(Running::new(started));
    }

    /// Recording stays where it is. Each failure in a row doubles the wait before the next
    /// try (5, 10, 20, 40, then 80 minutes), since each try wakes the other chip.
    fn switch_failed(&mut self, why: &str) {
        self.switching = None;
        let wait = SWITCH_RETRY * (1 << self.switch_failures.min(4));
        self.switch_failures += 1;
        self.no_switch_until = Some(Instant::now() + wait);
        log(&format!(
            "could not move recording to the other chip, so it stays where it is for {} \
             minutes: {why}",
            wait.as_secs() / 60
        ));
    }

    /// Ends the handover once the new chip has its first picture, or undoes the move if the
    /// new chip fails or gives no picture in time.
    fn finish_handover(&mut self, now: Instant) {
        if self.outgoing.is_none() {
            return;
        }
        let Some(new) = &self.running else {
            return self.end_handover();
        };
        let is_waiting = self.focus.has_reason_to_wait();
        let failed = new.recorder.errors().into_iter().next().or_else(|| {
            (!new.has_picture() && !is_waiting && now - new.started > HANDOVER_LONGEST)
                .then(|| "it gave no picture".to_string())
        });
        match failed {
            Some(why) => self.undo_switch(&why),
            // It has none to give while it waits for the game.
            None if new.has_picture() || is_waiting => {
                self.switch_failures = 0;
                self.end_handover();
            }
            None => {}
        }
    }

    /// Goes back to recording on the chip being left, which never stopped.
    fn undo_switch(&mut self, why: &str) {
        let Some((mut old, old_plan)) = self.outgoing.take() else {
            return;
        };
        if let Some(new) = self.running.take() {
            // A clip being saved may be reading it.
            let store = new.recorder.store.clone();
            for error in new.recorder.stop() {
                log(&format!("while stopping on the chip given up: {error}"));
            }
            self.leftovers.push(Leftover::new(store, new.dir));
        }
        self.earlier.retain(|e| e.dir != old.dir);
        // It was not checked while the other chip started: count from now.
        old.encoded = old.recorder.counters.encoded.load(Ordering::Relaxed);
        old.progress_at = Instant::now();
        self.plan = old_plan;
        self.running = Some(old);
        self.switch_failed(why);
    }

    /// Deletes buffers no longer needed; one still read or not deletable yet waits for the
    /// next tick.
    fn delete_leftovers(&mut self) {
        self.leftovers.retain_mut(|leftover| !leftover.try_delete());
    }

    /// Notes when recording stays on the game, or waits for it, and why it can't be seen.
    fn note_scene(&mut self) {
        if let Some(why) = self.focus.take_trouble() {
            log(&format!("the game's window can't be recorded: {why}"));
        }
        let scene = match (&self.running, self.is_away()) {
            (Some(_), true) => self.focus.scene(),
            _ => Scene::Screen,
        };
        if scene != std::mem::replace(&mut self.noted_scene, scene) {
            log(match scene {
                Scene::Screen => "recording the whole screen again",
                Scene::GameBehind => "recording only the game, behind other programs",
                Scene::Waiting => "recording waits, as the game can't be seen",
            });
        }
    }

    /// Time spent waiting for the game does not make what was recorded before any older.
    fn keep_while_waiting(&mut self, now: Instant) {
        let since = now - self.ticked.replace(now).unwrap_or(now);
        if !self.focus.is_waiting() {
            return;
        }
        for ended in self.earlier.iter_mut().filter_map(|e| e.ended.as_mut()) {
            *ended += since;
        }
    }

    /// Drops recording from before a move to the other chip once it is older than the
    /// longest clip that can be saved.
    fn forget_old_recording(&mut self, now: Instant) {
        let keep = Duration::from_secs(u64::from(self.settings.keep_minutes) * 60)
            + Duration::from_secs((KEEP_MARGIN / TICKS_PER_SECOND) as u64);
        let (old, kept): (Vec<Earlier>, Vec<Earlier>) = std::mem::take(&mut self.earlier)
            .into_iter()
            .partition(|e| e.ended.is_some_and(|ended| now - ended > keep));
        self.earlier = kept;
        self.leftovers.extend(
            old.into_iter()
                .map(|Earlier { store, dir, .. }| Leftover::new(store, dir)),
        );
    }

    /// Measures how busy other programs keep the game chip, to tell when a game runs: for
    /// Auto, which moves recording to the chip that fits, and for the game folders.
    fn watch_game_chip(&mut self, now: Instant) {
        let Some(plan) = &self.plan else {
            return;
        };
        let (auto, game_chip) = (plan.auto_chips, plan.game_chip);
        if auto.is_none() && !self.settings.folder_per_game {
            return self.forget_game();
        }
        let due = self.watched_at.is_none_or(|at| now - at >= WATCH_EVERY);
        if self.running.is_none() || !due {
            return;
        }
        let over = self.watched_at.map_or(WATCH_EVERY, |at| now - at);
        self.watched_at = Some(now);
        let Some(meter) = &mut self.meter else {
            return self.open_meter(now);
        };
        let Some(reading) = meter.others_use(game_chip) else {
            return;
        };
        self.game_watch
            .add_from(reading.percent, reading.busiest, over);
        if let Some(auto) = auto {
            self.follow_game(auto.game, auto.desktop, now);
        }
    }

    /// Starts measuring; the first reading only sets the starting point for the next.
    fn open_meter(&mut self, now: Instant) {
        if self.no_meter_until.is_some_and(|until| now < until) {
            return;
        }
        self.meter = ChipMeter::new();
        if self.meter.is_none() {
            log("Windows' graphics counters could not be read; trying again in 5 minutes");
            self.no_meter_until = Some(now + SWITCH_RETRY);
        }
    }

    /// Moves recording to the game chip while a game runs, and back when it has ended.
    fn follow_game(&mut self, game: i64, desktop: i64, now: Instant) {
        let wanted = if self.is_game_running() {
            game
        } else {
            desktop
        };
        let on = self.plan.as_ref().map(|p| p.chip.id);
        let moving = self.switching.is_some() || self.outgoing.is_some() || self.is_away();
        let allowed = self.no_switch_until.is_none_or(|until| now >= until);
        if on != Some(wanted) && !moving && allowed {
            self.switch_chip();
        }
    }

    /// Adds what is in front now to the timeline; `None` is the desktop or this app.
    pub fn note_front(&mut self, app: Option<&detect::App>) {
        self.follow_game_in_front(app);
        if self.running.is_none() || self.focus.is_waiting() {
            self.front_seen = None;
            return;
        }
        let now = Instant::now();
        let before = self.front_seen.replace(now).unwrap_or(now);
        let shown = self.shown_game().or_else(|| app.map(|a| self.front(a)));
        let shown = shown.map(|front| (front.name.to_string(), front.game));
        let front = shown
            .as_ref()
            .map(|(name, game)| Front { name, game: *game });
        let keep = Duration::from_secs(self.settings.replay_seconds().into());
        self.timeline.add(front, now - before, keep);
    }

    /// Stays on the game in front from now on, and lets go of one that has ended.
    fn follow_game_in_front(&mut self, app: Option<&detect::App>) {
        #[cfg(debug_assertions)]
        let made_up = made_up_game();
        #[cfg(debug_assertions)]
        let app = made_up.as_ref().or(app);
        let game = app.filter(|app| self.settings.stay_on_game && self.can_stay_on(app));
        if let Some(app) = game {
            self.game = Some(Game {
                app: app.clone(),
                gone: None,
            });
        } else if !self.settings.stay_on_game {
            self.game = None;
        } else if let Some(game) = &mut self.game {
            if detect::window_exists(game.app.window) {
                game.gone = None;
            } else {
                let gone = game.gone.get_or_insert_with(Instant::now);
                if gone.elapsed() >= GAME_GONE_AFTER || !detect::is_running(game.app.process) {
                    self.game = None;
                }
            }
        }
        self.focus.follow(self.game.as_ref().map(|game| Target {
            window: game.app.window,
            process: game.app.process,
        }));
    }

    fn can_stay_on(&self, app: &detect::App) -> bool {
        app.fullscreen
            && !app.browser
            && self.is_game(app)
            && self
                .plan
                .as_ref()
                .is_some_and(|plan| detect::is_on_screen(app.window, &plan.screen.device))
    }

    /// Also true for a game that has been behind others for a while, so does little work.
    fn is_game_running(&self) -> bool {
        self.game_watch.game_running() || self.game.is_some()
    }

    /// Whether another program is in front of the game that clips stay on.
    fn is_away(&self) -> bool {
        self.game.is_some() && self.focus.scene() != Scene::Screen
    }

    /// The game that is recorded although another program is in front.
    fn shown_game(&self) -> Option<Front<'_>> {
        let game = self.game.as_ref().filter(|_| self.is_away())?;
        Some(Front {
            name: &game.app.name,
            game: true,
        })
    }

    /// The game recording stays on while another program is in front, and whether it can be
    /// seen; if not, recording waits.
    pub fn staying_on(&self) -> Option<(&str, bool)> {
        let name = self.shown_game()?.name;
        Some((name, self.focus.scene() == Scene::GameBehind))
    }

    /// `app` as the timeline wants it.
    pub fn front<'a>(&self, app: &'a detect::App) -> Front<'a> {
        Front {
            name: &app.name,
            game: self.is_game(app),
        }
    }

    /// Whether `app` is a game, so its clips go in a folder named after it.
    fn is_game(&self, app: &detect::App) -> bool {
        is_game(&InFront {
            listed: app.listed_game,
            fullscreen: app.fullscreen,
            busy_on_game_chip: self.game_watch.is_player(app.process),
            game_chip_shows_desktop: self
                .plan
                .as_ref()
                .is_some_and(|p| p.game_chip == p.screen.chip),
        })
    }

    /// The folder a clip goes in: the game's own, "Desktop" for everything else, or the
    /// clips folder itself when the person turned game folders off.
    fn folder_for(&self, game: Option<&str>) -> PathBuf {
        let root = self.clips_folder();
        if self.settings.folder_per_game {
            root.join(folder_name(game))
        } else {
            root
        }
    }

    /// Saves the last `seconds` as a clip in the background, but nothing that the clip before
    /// has already. It goes in the folder of the game most of it shows, or else of `front`,
    /// the program in front, if that is a game. The same program names the clip if the person
    /// wants that. Gives where the clip will be.
    pub fn save(&mut self, seconds: u32, front: Option<Front>) -> Result<PathBuf, NotSaved> {
        let current = self
            .running
            .as_ref()
            .map(|r| r.recorder.store.clone())
            .or_else(|| self.last_store.clone())
            .ok_or_else(|| "Nothing has been recorded yet.".to_string())?;
        // Recording from before a move to the other chip comes first.
        let stores: Vec<Store> = self
            .earlier
            .iter()
            .map(|e| e.store.clone())
            .chain(std::iter::once(current))
            .collect();
        let before = self.saved_until;
        let until = stores.iter().filter_map(|s| lock(s).end()).max();
        if until.is_some_and(|until| !has_news(before, until)) {
            return Err(NotSaved::NothingNew);
        }
        let away = self.shown_game().map(|game| game.name.to_string());
        let front = away
            .as_deref()
            .map(|name| Front { name, game: true })
            .or(front);
        let subject = self.timeline.subject(front);
        let folder = self.folder_for(subject.filter(|s| s.game).map(|s| s.name));
        std::fs::create_dir_all(&folder)
            .map_err(|e| format!("Cannot use {}: {e}", folder.display()))?;
        let program = subject.filter(|_| self.settings.name_after_app);
        let name = clip_name(program.map(|s| s.name), local_time());
        let mut path = unique_path(&folder, &name);
        // Two saves within the same second must not pick the same name.
        let mut n = 2;
        while self.saving.iter().any(|s| s.path == path) {
            path = unique_path(&folder, &name.replace(".mp4", &format!(" ({n}).mp4")));
            n += 1;
        }
        self.saving.push(Saving {
            path: path.clone(),
            before,
            // The next clip does not show what this one does.
            timeline: std::mem::take(&mut self.timeline),
        });
        self.saved_until = until;
        let (sender, wake) = (self.sender.clone(), self.wake);
        let expect_sound = self.settings.system_sound || self.settings.mic;
        let saved_as = path.clone();
        std::thread::spawn(move || {
            use_com();
            let result = save_clip(&stores, seconds, before, &path, expect_sound);
            let _ = sender.send(Event::Saved(path, result));
            post(wake);
        });
        Ok(saved_as)
    }
}

/// For tests of a debug build: a window that counts as a game in front, whatever is in front.
/// `DESKREPLAY_GAME` has its handle and its program's id.
#[cfg(debug_assertions)]
fn made_up_game() -> Option<detect::App> {
    super::system::test_home()?;
    let text = std::env::var("DESKREPLAY_GAME").ok()?;
    let (window, process) = text.split_once(':')?;
    let window = window.parse().ok()?;
    detect::window_exists(window).then_some(detect::App {
        name: "Made-up game".into(),
        process: process.parse().ok()?,
        fullscreen: true,
        listed_game: true,
        window,
        browser: false,
    })
}

fn post(wake: isize) {
    let _ = unsafe { PostMessageW(Some(HWND(wake as *mut _)), WM_ENGINE, WPARAM(0), LPARAM(0)) };
}

/// Removes buffers of earlier recordings; a file still being saved stays readable.
fn clean_buffer(current: &Path) {
    let Ok(entries) = std::fs::read_dir(Engine::buffer_root()) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        if entry.path() != current {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

/// The settings to try in turn: what was chosen, then safer choices.
fn attempts(settings: &Settings) -> Vec<Settings> {
    let mut list = vec![settings.clone()];
    if settings.chip == ChipChoice::Auto {
        for chip in [ChipChoice::Desktop, ChipChoice::Game] {
            list.push(Settings {
                chip,
                ..settings.clone()
            });
        }
    }
    if settings.capture == CaptureChoice::Auto {
        list.push(Settings {
            capture: CaptureChoice::Duplication,
            ..settings.clone()
        });
    }
    list
}

/// A recording that started, or why it could not.
type StartResult = Result<Started, String>;

/// The chips and screens there are now, and whether Windows Graphics Capture works.
fn find_hardware() -> Result<(Vec<Chip>, Vec<Screen>, bool), String> {
    let chips = detect::chips()
        .map_err(|e| format!("Graphics chips could not be listed: {}", e.message()))?;
    let screens =
        detect::screens().map_err(|e| format!("Screens could not be listed: {}", e.message()))?;
    Ok((chips, screens, detect::wgc_supported()))
}

/// What the app can change while a recording runs.
#[derive(Clone)]
struct Shared {
    muted: Arc<AtomicBool>,
    focus: Arc<Focus>,
    driver: u64,
}

fn start_recording(settings: &Settings, game_running: bool, shared: Shared) -> StartResult {
    let (chips, screens, wgc) = find_hardware()?;
    let auto_chips = choose(settings, &screens, &chips, wgc, game_running)?.auto_chips;
    let mut tried: Vec<(i64, Method)> = Vec::new();
    let mut errors = Vec::new();
    for attempt in attempts(settings) {
        let mut plan = choose(&attempt, &screens, &chips, wgc, game_running)?;
        if tried.contains(&(plan.chip.id, plan.method)) {
            continue;
        }
        if plan.method == Method::Wgc && plan.auto_chips.is_none() && auto_chips.is_some() {
            // Auto's first choice could not record: keep watching, so recording can move
            // back to it later.
            plan.auto_chips = auto_chips;
            plan.why = "Auto's first choice could not record, so this chip does for now.".into();
        }
        tried.push((plan.chip.id, plan.method));
        match start_plan(&attempt, plan.clone(), shared.clone()) {
            Ok(started) => return Ok(started),
            Err(e) => errors.push(format!("{} with {:?}: {e}", plan.chip.name, plan.method)),
        }
    }
    Err(errors.join("; "))
}

/// Starts recording on the chip Auto wants now, without trying other choices: if that
/// fails, recording simply stays where it is.
fn start_switch(settings: &Settings, game_running: bool, shared: Shared) -> StartResult {
    let (chips, screens, wgc) = find_hardware()?;
    let plan = choose(settings, &screens, &chips, wgc, game_running)?;
    start_plan(settings, plan, shared)
}

fn start_plan(settings: &Settings, plan: Plan, shared: Shared) -> StartResult {
    let monitor = detect::monitor(&plan.screen.device).ok_or("the screen is no longer there")?;
    let adapter = detect::adapter(plan.chip.id).map_err(|e| e.message())?;
    let gpu = Gpu::for_chip(adapter, monitor, plan.screen.size).map_err(|e| e.message())?;
    if plan.method == Method::Duplication && gpu.output.is_none() {
        // On laptops where the game chip encodes, Windows hides the screen from this chip.
        return Err("Desktop Duplication cannot reach this screen on this PC".into());
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    let dir = Engine::buffer_root().join(stamp.to_string());
    let percent = |v: u32| v as f32 / 100.0;
    let options = Options {
        source: match plan.method {
            Method::Wgc => SourceKind::Wgc,
            Method::Duplication => SourceKind::Duplication,
        },
        fps: settings.fps,
        refresh: plan.screen.refresh,
        bitrate: plan.bitrate,
        low_delay: true,
        sound: SoundOptions {
            system: settings.system_sound,
            mic: settings.mic,
            mic_device: settings.mic_device.clone(),
            mic_clean: settings.mic_clean,
            volumes: Volumes {
                system: percent(settings.system_volume),
                mic: percent(settings.mic_volume),
            },
            mic_muted: shared.muted,
        },
        pictures_in_flight: 4,
        keep: i64::from(settings.keep_minutes) * 60 * TICKS_PER_SECOND + KEEP_MARGIN,
        dir: dir.clone(),
        size: plan.size,
        show_cursor: settings.show_cursor,
        focus: shared.focus,
        driver: shared.driver,
    };
    let recorder = Recorder::start(&gpu, monitor, options)?;
    Ok(Started {
        driver: shared.driver,
        recorder,
        plan,
        dir,
    })
}

/// Saves from `stores`, stretches of recording one after another, oldest first; nothing from
/// before `after`.
fn save_clip(
    stores: &[Store],
    seconds: u32,
    after: Option<i64>,
    path: &Path,
    expect_sound: bool,
) -> Result<SavedClip, String> {
    let ticks = i64::from(seconds) * TICKS_PER_SECOND;
    let stretches = || -> Result<Vec<Vec<PathBuf>>, String> {
        stores
            .iter()
            .map(|store| {
                let mut store = lock(store);
                store
                    .flush()
                    .map_err(|e| format!("The buffer could not be written: {e}"))?;
                Ok(store.files())
            })
            .collect()
    };
    let saved = match save_joined(&stretches()?, ticks, after, path) {
        // The recorder may have been replacing a buffer file at that moment; once more.
        Err(SaveError::Io(_)) => {
            std::thread::sleep(Duration::from_millis(500));
            save_joined(&stretches()?, ticks, after, path)
        }
        other => other,
    }
    .map_err(|e| format!("The clip could not be saved: {e}"))?;
    let checked = verify::check(path);
    let warning = match &checked {
        Ok(c) if !(c.first_picture && c.last_picture) => {
            Some("Some pictures in it could not be decoded.".to_string())
        }
        Ok(c) if expect_sound && !c.sound => Some("It has no sound.".to_string()),
        Ok(_) => None,
        Err(e) => Some(format!("Windows could not play it back: {}", e.message())),
    };
    Ok(SavedClip {
        path: path.to_path_buf(),
        seconds: (saved.end - saved.start) as f64 / TICKS_PER_SECOND as f64,
        bytes: std::fs::metadata(path).map_or(0, |m| m.len()),
        warning,
        picture: checked.ok().and_then(|c| c.picture),
    })
}
