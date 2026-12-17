//! Keeps the recording running: starts it, restarts it when something goes wrong, pauses it
//! for sleep or a full disk, and saves clips in the background.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use deskreplay::clip::{SaveError, save_last};
use deskreplay::library::{clip_name, unique_path};
use deskreplay::mixer::Volumes;
use deskreplay::packet::TICKS_PER_SECOND;
use deskreplay::plan::{Method, Plan, choose};
use deskreplay::settings::{CaptureChoice, ChipChoice, Settings};
use deskreplay::win::audio::SoundOptions;
use deskreplay::win::gpu::Gpu;
use deskreplay::win::recorder::{Options, Recorder, SourceKind, Store, lock};
use deskreplay::win::{detect, use_com, verify};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use super::system::{app_dir, default_clips_folder, free_space, local_time, log};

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
/// Extra recording kept beyond the chosen minutes, for the keyframe and sound margins.
const KEEP_MARGIN: i64 = 20 * TICKS_PER_SECOND;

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
}

pub enum Event {
    Started(u64, Result<Box<Started>, String>),
    Saved(PathBuf, Result<SavedClip, String>),
}

pub struct Started {
    recorder: Recorder,
    plan: Plan,
    dir: PathBuf,
}

struct Running {
    recorder: Recorder,
    started: Instant,
    encoded: u64,
    progress_at: Instant,
    /// New pictures counted at the last tick, and how many arrived in the second before it.
    captured: u64,
    rate: u64,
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
    saving: Vec<PathBuf>,
    /// `None` until the first check. (`Instant::now() - 30 s` can fail just after boot.)
    disk_checked: Option<Instant>,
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
            disk_checked: None,
        }
    }

    pub fn buffer_root() -> PathBuf {
        app_dir().join("buffer")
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

    /// Seconds of recording that could be saved right now.
    pub fn kept_seconds(&self) -> u64 {
        let keep = u64::from(self.settings.keep_minutes) * 60;
        self.running
            .as_ref()
            .map_or(0, |r| r.started.elapsed().as_secs().min(keep))
    }

    /// New pictures in the last second: about the frame rate while something moves.
    pub fn pictures_per_second(&self) -> Option<u64> {
        self.running.as_ref().map(|r| r.rate)
    }

    pub fn start(&mut self) {
        if self.paused || self.asleep {
            return;
        }
        self.stop_recording();
        self.generation += 1;
        self.status = Status::Starting;
        self.retry_at = None;
        let (generation, settings, muted) = (
            self.generation,
            self.settings.clone(),
            self.mic_muted.clone(),
        );
        let (sender, wake) = (self.sender.clone(), self.wake);
        std::thread::spawn(move || {
            use_com();
            let result = start_recording(&settings, muted).map(Box::new);
            let _ = sender.send(Event::Started(generation, result));
            post(wake);
        });
    }

    fn stop_recording(&mut self) {
        if let Some(running) = self.running.take() {
            self.last_store = Some(running.recorder.store.clone());
            for error in running.recorder.stop() {
                log(&format!("while stopping: {error}"));
            }
        }
        // A start still under way is now out of date.
        self.generation += 1;
    }

    pub fn toggle_pause(&mut self) {
        if self.paused {
            self.paused = false;
            self.start();
        } else {
            self.paused = true;
            self.stop_recording();
            self.status = Status::Paused;
        }
    }

    pub fn is_paused(&self) -> bool {
        self.paused
    }

    pub fn sleep(&mut self) {
        self.asleep = true;
        self.stop_recording();
        self.status = Status::Asleep;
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

    /// The screens changed (resolution, a screen plugged in): start again on the new layout.
    pub fn screens_changed(&mut self, after: Duration) {
        if !self.paused && !self.asleep {
            self.restart_after(after);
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
            self.start();
        }
    }

    pub fn shutdown(&mut self) {
        self.stop_recording();
        // No retry may start a recording once the app is quitting.
        self.retry_at = None;
        self.last_store = None;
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
            let captured = running.recorder.counters.captured.load(Ordering::Relaxed);
            running.rate = captured - running.captured;
            running.captured = captured;
            if let Some(error) = running.recorder.errors().first() {
                let why = format!("Recording stopped: {error}");
                return Some(self.problem(why));
            }
            let encoded = running.recorder.counters.encoded.load(Ordering::Relaxed);
            if encoded != running.encoded {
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
                Event::Started(generation, result) if generation == self.generation => match result
                {
                    Ok(started) => self.started(*started),
                    Err(why) => notices.push(self.problem(why)),
                },
                Event::Started(_, Ok(stale)) => {
                    stale.recorder.stop();
                }
                Event::Started(_, Err(_)) => {}
                Event::Saved(path, result) => {
                    self.saving.retain(|p| p != &path);
                    notices.push(match result {
                        Ok(clip) => {
                            log(&format!("saved {}", clip.path.display()));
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
        self.plan = Some(started.plan);
        self.last_store = None;
        self.status = Status::Recording;
        let now = Instant::now();
        self.running = Some(Running {
            recorder: started.recorder,
            started: now,
            encoded: 0,
            progress_at: now,
            captured: 0,
            rate: 0,
        });
    }

    /// Saves the last `seconds` as a clip in the background, named after `app` if given.
    pub fn save(&mut self, seconds: u32, app: Option<&str>) -> Result<(), String> {
        let store = self
            .running
            .as_ref()
            .map(|r| r.recorder.store.clone())
            .or_else(|| self.last_store.clone())
            .ok_or("Nothing has been recorded yet.")?;
        let folder = self.clips_folder();
        std::fs::create_dir_all(&folder)
            .map_err(|e| format!("Cannot use {}: {e}", folder.display()))?;
        let app = app.filter(|_| self.settings.name_after_app);
        let name = clip_name(app, local_time());
        let mut path = unique_path(&folder, &name);
        // Two saves within the same second must not pick the same name.
        let mut n = 2;
        while self.saving.contains(&path) {
            path = unique_path(&folder, &name.replace(".mp4", &format!(" ({n}).mp4")));
            n += 1;
        }
        self.saving.push(path.clone());
        let (sender, wake) = (self.sender.clone(), self.wake);
        let expect_sound = self.settings.system_sound || self.settings.mic;
        std::thread::spawn(move || {
            use_com();
            let result = save_clip(&store, seconds, &path, expect_sound);
            let _ = sender.send(Event::Saved(path, result));
            post(wake);
        });
        Ok(())
    }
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
        list.push(Settings {
            chip: ChipChoice::Desktop,
            ..settings.clone()
        });
    }
    if settings.capture == CaptureChoice::Auto {
        list.push(Settings {
            capture: CaptureChoice::Duplication,
            ..settings.clone()
        });
    }
    list
}

fn start_recording(settings: &Settings, muted: Arc<AtomicBool>) -> Result<Started, String> {
    let chips = detect::chips()
        .map_err(|e| format!("Graphics chips could not be listed: {}", e.message()))?;
    let screens =
        detect::screens().map_err(|e| format!("Screens could not be listed: {}", e.message()))?;
    let wgc = detect::wgc_supported();
    let mut tried: Vec<(i64, Method)> = Vec::new();
    let mut errors = Vec::new();
    for attempt in attempts(settings) {
        let plan = choose(&attempt, &screens, &chips, wgc)?;
        if tried.contains(&(plan.chip.id, plan.method)) {
            continue;
        }
        tried.push((plan.chip.id, plan.method));
        match start_plan(&attempt, plan.clone(), muted.clone()) {
            Ok(started) => return Ok(started),
            Err(e) => errors.push(format!("{} with {:?}: {e}", plan.chip.name, plan.method)),
        }
    }
    Err(errors.join("; "))
}

fn start_plan(settings: &Settings, plan: Plan, muted: Arc<AtomicBool>) -> Result<Started, String> {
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
            volumes: Volumes {
                system: percent(settings.system_volume),
                mic: percent(settings.mic_volume),
            },
            mic_muted: muted,
        },
        pictures_in_flight: 4,
        keep: i64::from(settings.keep_minutes) * 60 * TICKS_PER_SECOND + KEEP_MARGIN,
        dir: dir.clone(),
        size: plan.size,
        show_cursor: settings.show_cursor,
    };
    let recorder = Recorder::start(&gpu, monitor, options)?;
    Ok(Started {
        recorder,
        plan,
        dir,
    })
}

fn save_clip(
    store: &Store,
    seconds: u32,
    path: &Path,
    expect_sound: bool,
) -> Result<SavedClip, String> {
    let ticks = i64::from(seconds) * TICKS_PER_SECOND;
    let files = || -> Result<Vec<PathBuf>, String> {
        let mut store = lock(store);
        store
            .flush()
            .map_err(|e| format!("The buffer could not be written: {e}"))?;
        Ok(store.files())
    };
    let saved = match save_last(&files()?, ticks, path) {
        // The recorder may have been replacing a buffer file at that moment; once more.
        Err(SaveError::Io(_)) => {
            std::thread::sleep(Duration::from_millis(500));
            save_last(&files()?, ticks, path)
        }
        other => other,
    }
    .map_err(|e| format!("The clip could not be saved: {e}"))?;
    let warning = match verify::check(path) {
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
    })
}
