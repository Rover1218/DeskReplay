//! Runs capture, encoding and sound on their own threads and fills the disk buffer.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, SyncSender, channel, sync_channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{CloseHandle, E_FAIL};
use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;
use windows::Win32::Graphics::Gdi::HMONITOR;
use windows::Win32::System::Threading::{
    CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, CreateWaitableTimerExW, SetWaitableTimer,
    TIMER_ALL_ACCESS, WaitForSingleObject,
};

use super::aac::Aac;
use super::audio::{self, SoundOptions};
use super::capture::Source;
use super::duplication::Duplication;
use super::encoder::{self, Encoder, Event, Settings};
use super::gpu::{Converter, Gpu};
use super::synthetic::Synthetic;
use super::wgc::Wgc;
use super::{AnyThread, FastClock, now, use_com};
use crate::buffer::{BufferWriter, Format};
use crate::h264::SettingsKeeper;
use crate::pacer::{Grid, Pacer};
use crate::packet::TICKS_PER_SECOND;

const POLL: Duration = Duration::from_millis(50);
/// A still screen gets its last picture repeated this often.
const REPEAT_AFTER: i64 = TICKS_PER_SECOND;
/// Slightly under a second, so that a picture that is a little early still counts.
const KEYFRAME_EVERY: i64 = TICKS_PER_SECOND - TICKS_PER_SECOND / 120;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceKind {
    Wgc,
    Duplication,
    Synthetic { still: bool },
}

#[derive(Clone, Debug)]
pub struct Options {
    pub source: SourceKind,
    pub fps: u32,
    pub refresh: u32,
    pub bitrate: u32,
    pub low_delay: bool,
    pub sound: SoundOptions,
    pub pictures_in_flight: usize,
    /// Size of the recorded pictures.
    pub size: (u32, u32),
    pub show_cursor: bool,
    pub keep: i64,
    pub dir: PathBuf,
}

#[derive(Default)]
pub struct Counters {
    pub captured: AtomicU64,
    pub repeated: AtomicU64,
    /// No free picture because the encoder was behind.
    pub missed: AtomicU64,
    pub encoded: AtomicU64,
    /// Longest time a picture spent in the encoder, in 100 ns units.
    pub slowest: AtomicU64,
}

enum Message {
    Picture { slot: usize, time: i64 },
    Encoder(Event),
    CaptureEnded,
    Stop,
}

pub type Store = Arc<Mutex<BufferWriter>>;
type Slots = Arc<Vec<AnyThread<ID3D11Texture2D>>>;
type Outcome<T = ()> = Result<T, String>;

/// A thread that panicked leaves the data usable, so keep going with it.
pub fn lock<T>(shared: &Mutex<T>) -> MutexGuard<'_, T> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

fn because<E: std::fmt::Display>(what: &'static str) -> impl Fn(E) -> String {
    move |e| format!("{what}: {e}")
}

pub struct Recorder {
    stop: Arc<AtomicBool>,
    messages: Sender<Message>,
    /// Capture and sound: stopped first, so nothing is sent to a finished encoder.
    producers: Vec<JoinHandle<()>>,
    threads: Vec<JoinHandle<()>>,
    errors: Arc<Mutex<Vec<String>>>,
    pub store: Store,
    pub counters: Arc<Counters>,
    pub encoder: String,
    /// What Windows said about the yellow border, when it applies.
    pub border: Arc<Mutex<String>>,
    /// Keeps the encoder up at 60 FPS.
    _clock: Option<FastClock>,
}

impl Recorder {
    pub fn start(gpu: &Gpu, monitor: HMONITOR, options: Options) -> Outcome<Self> {
        let size = options.size;
        let settings = Settings {
            size,
            fps: options.fps,
            bitrate: options.bitrate,
            low_delay: options.low_delay,
        };
        let encoder = Encoder::new(gpu, settings).map_err(because("starting the encoder"))?;
        let events = AnyThread(encoder.events().map_err(because("starting the encoder"))?);
        let format = Format {
            width: size.0,
            height: size.1,
            fps: options.fps,
        };
        let store = BufferWriter::create(&options.dir, format, options.keep)
            .map_err(because("creating the buffer"))?;
        let slots = (0..options.pictures_in_flight).map(|_| gpu.nv12(size).map(AnyThread));
        let slots: Slots = Arc::new(
            slots
                .collect::<windows::core::Result<_>>()
                .map_err(because("making pictures"))?,
        );
        let (messages, inbox) = channel();
        let (free, available) = channel();
        for slot in 0..slots.len() {
            free.send(slot).map_err(because("making pictures"))?;
        }
        let mut recorder = Self {
            stop: Arc::default(),
            messages,
            producers: Vec::new(),
            threads: Vec::new(),
            errors: Arc::default(),
            store: Arc::new(Mutex::new(store)),
            counters: Arc::default(),
            encoder: encoder.name.clone(),
            border: Arc::default(),
            _clock: FastClock::for_fps(options.fps),
        };
        recorder.listen_to_encoder(events);
        let (store, counters) = (recorder.store.clone(), recorder.counters.clone());
        let job = AnyThread(EncodeJob {
            encoder,
            slots: slots.clone(),
            inbox,
            free,
            store,
            counters,
        });
        recorder.run("encoding", false, move || job.into_inner().run());
        let (opened, ready) = sync_channel(1);
        let job = AnyThread(CaptureJob {
            gpu: gpu.clone(),
            monitor,
            size,
            slots,
            available,
            messages: recorder.messages.clone(),
            stop: recorder.stop.clone(),
            counters: recorder.counters.clone(),
            border: recorder.border.clone(),
            options: options.clone(),
            opened,
        });
        let to = recorder.messages.clone();
        recorder.run("capture", true, move || {
            // The encoder has nothing left to do without pictures.
            job.into_inner()
                .run()
                .inspect_err(|_| drop(to.send(Message::CaptureEnded)))
        });
        // A screen that cannot be captured fails the start, so the next way can be tried.
        match ready.recv_timeout(OPEN_TIMEOUT) {
            Ok(Ok(())) => {}
            Ok(Err(why)) => {
                recorder.stop();
                return Err(format!("starting the capture: {why}"));
            }
            Err(_) => {
                recorder.stop();
                return Err("starting the capture: it did not answer".into());
            }
        }
        if options.sound.any() {
            let (stop, store, sound) = (
                recorder.stop.clone(),
                recorder.store.clone(),
                options.sound.clone(),
            );
            recorder.run("sound", true, move || record_sound(&sound, &stop, &store));
        }
        Ok(recorder)
    }

    fn run<E: std::fmt::Display>(
        &mut self,
        what: &'static str,
        producer: bool,
        job: impl FnOnce() -> Result<(), E> + Send + 'static,
    ) {
        let (errors, stop) = (self.errors.clone(), self.stop.clone());
        let thread = std::thread::spawn(move || {
            use_com();
            // Failing while stopping is part of stopping.
            if let Err(e) = job()
                && !stop.load(Ordering::Relaxed)
            {
                lock(&errors).push(format!("{what}: {e}"));
            }
        });
        if producer {
            self.producers.push(thread)
        } else {
            self.threads.push(thread)
        }
    }

    /// Ends by itself when the encoder is shut down.
    fn listen_to_encoder(
        &mut self,
        events: AnyThread<windows::Win32::Media::MediaFoundation::IMFMediaEventGenerator>,
    ) {
        let to = self.messages.clone();
        self.threads.push(std::thread::spawn(move || {
            use_com();
            let events = events.into_inner();
            while let Ok(event) = encoder::next_event(&events) {
                if to.send(Message::Encoder(event)).is_err() {
                    break;
                }
            }
        }));
    }

    pub fn errors(&self) -> Vec<String> {
        lock(&self.errors).clone()
    }

    fn join(&self, threads: Vec<JoinHandle<()>>) {
        for thread in threads {
            if thread.join().is_err() {
                lock(&self.errors).push("a thread crashed".into());
            }
        }
    }

    /// Stops all threads and returns everything that went wrong.
    pub fn stop(mut self) -> Vec<String> {
        self.stop.store(true, Ordering::Relaxed);
        // Capture and sound first, so the last pictures still get encoded.
        let producers: Vec<_> = std::mem::take(&mut self.producers);
        self.join(producers);
        let _ = self.messages.send(Message::Stop);
        let rest: Vec<_> = std::mem::take(&mut self.threads);
        self.join(rest);
        self.errors()
    }
}

/// The longest wait for the encoder's last pictures. They take about 30 ms.
const FINISH_TIMEOUT: Duration = Duration::from_secs(1);
/// The longest wait for the capture to start before giving up.
const OPEN_TIMEOUT: Duration = Duration::from_secs(10);

fn record_sound(
    options: &SoundOptions,
    stop: &AtomicBool,
    store: &Store,
) -> windows::core::Result<()> {
    let origin = now();
    let mut aac = Aac::new(origin)?;
    let mut packets = Vec::new();
    audio::run(origin, options, stop, |samples| {
        aac.push(samples, &mut packets)?;
        let mut store = lock(store);
        for packet in packets.drain(..) {
            store.push(&packet)?;
        }
        Ok(())
    })
}

struct EncodeJob {
    encoder: Encoder,
    slots: Slots,
    inbox: Receiver<Message>,
    free: Sender<usize>,
    store: Store,
    counters: Arc<Counters>,
}

impl EncodeJob {
    fn run(self) -> Outcome {
        let mut waiting = VecDeque::new();
        let mut inside = VecDeque::new();
        let mut wanted = 0u32;
        let mut last_key: Option<i64> = None;
        let mut settings = SettingsKeeper::default();
        while let Ok(message) = self.inbox.recv() {
            match message {
                Message::Stop | Message::CaptureEnded => break,
                Message::Picture { slot, time } => waiting.push_back((slot, time)),
                Message::Encoder(Event::NeedInput) => wanted += 1,
                Message::Encoder(Event::HaveOutput) => {
                    self.store_output(&mut inside, &mut settings)?
                }
                Message::Encoder(Event::Finished | Event::Other) => {}
            }
            while wanted > 0 {
                let Some((slot, time)) = waiting.pop_front() else {
                    break;
                };
                let key = last_key.is_none_or(|last| time - last >= KEYFRAME_EVERY);
                if key {
                    last_key = Some(time);
                }
                let picture = &self.slots[slot].0;
                self.encoder
                    .push(picture, time, key)
                    .map_err(because("sending a picture"))?;
                inside.push_back((slot, now()));
                wanted -= 1;
            }
        }
        if last_key.is_none() {
            // It was never given a picture.
            return Ok(());
        }
        self.finish(&mut inside, &mut settings)
    }

    /// Takes out the pictures still in the encoder and waits until it says it has finished.
    /// NVIDIA's crashed the whole program about one time in five when it was shut down with a
    /// picture inside, and one time in a hundred when only the last picture was waited for.
    fn finish(
        &self,
        inside: &mut VecDeque<(usize, i64)>,
        settings: &mut SettingsKeeper,
    ) -> Outcome {
        self.encoder
            .no_more()
            .map_err(because("finishing the video"))?;
        let until = Instant::now() + FINISH_TIMEOUT;
        loop {
            let left = until.saturating_duration_since(Instant::now());
            match self.inbox.recv_timeout(left) {
                Ok(Message::Encoder(Event::HaveOutput)) => self.store_output(inside, settings)?,
                Ok(Message::Encoder(Event::Finished)) => break,
                Ok(_) => {}
                Err(_) => return Err("the encoder did not finish in time".into()),
            }
        }
        self.encoder.end().map_err(because("finishing the video"))
    }

    fn store_output(
        &self,
        inside: &mut VecDeque<(usize, i64)>,
        settings: &mut SettingsKeeper,
    ) -> Outcome {
        let Some(mut packet) = self.encoder.pull().map_err(because("receiving video"))? else {
            return Ok(());
        };
        if let Some((slot, sent)) = inside.pop_front() {
            self.counters
                .slowest
                .fetch_max((now() - sent) as u64, Ordering::Relaxed);
            // Fails only when capture has already ended.
            let _ = self.free.send(slot);
        }
        self.counters.encoded.fetch_add(1, Ordering::Relaxed);
        if packet.key {
            packet.data = settings.complete(packet.data, || self.encoder.announced_settings());
        }
        lock(&self.store)
            .push(&packet)
            .map_err(because("writing the buffer"))
    }
}

struct CaptureJob {
    gpu: Gpu,
    monitor: HMONITOR,
    options: Options,
    size: (u32, u32),
    slots: Slots,
    available: Receiver<usize>,
    messages: Sender<Message>,
    stop: Arc<AtomicBool>,
    counters: Arc<Counters>,
    border: Arc<Mutex<String>>,
    /// Told once whether capture could start.
    opened: SyncSender<Result<(), String>>,
}

impl CaptureJob {
    fn open(&self) -> windows::core::Result<Box<dyn Source>> {
        let o = &self.options;
        Ok(match o.source {
            SourceKind::Wgc => {
                let wgc = Wgc::start(&self.gpu, self.monitor, o.fps, o.refresh, o.show_cursor)?;
                *lock(&self.border) = wgc.border.clone();
                Box::new(wgc)
            }
            SourceKind::Duplication => Box::new(Duplication::start(&self.gpu)?),
            SourceKind::Synthetic { still } => Box::new(Synthetic::start(&self.gpu, still)?),
        })
    }

    fn run(self) -> windows::core::Result<()> {
        let started = self.open().and_then(|source| {
            let converter = Converter::new(&self.gpu, self.gpu.size, self.size)?;
            // Kept so that a still screen can be repeated.
            let latest = self.gpu.nv12(self.size)?;
            Ok((source, converter, latest))
        });
        let _ = self
            .opened
            .send(started.as_ref().map(|_| ()).map_err(|e| e.message()));
        let (mut source, converter, latest) = started?;
        let mut pacer = Pacer::new(self.options.fps);
        let mut grid = Grid::new(self.options.fps);
        let mut last_time: Option<i64> = None;
        while !self.stop.load(Ordering::Relaxed) {
            if source.wants_pacing() {
                sleep_until(pacer.next_due().unwrap_or(0));
            }
            let newest = source.poll(POLL)?.filter(|time| is_due(&mut pacer, *time));
            let time = if let Some(time) = newest {
                source.take(&mut |picture| converter.convert(picture, &latest))?;
                self.counters.captured.fetch_add(1, Ordering::Relaxed);
                time
            } else if last_time.is_some_and(|last| now() - last >= REPEAT_AFTER) {
                self.counters.repeated.fetch_add(1, Ordering::Relaxed);
                now()
            } else {
                continue;
            };
            let time = grid.snap(time);
            if self.send(&latest, time)? {
                last_time = Some(time);
            }
        }
        Ok(())
    }

    /// False if the encoder is too far behind to take another picture.
    fn send(&self, picture: &ID3D11Texture2D, time: i64) -> windows::core::Result<bool> {
        let Ok(slot) = self.available.recv_timeout(Duration::from_millis(10)) else {
            self.counters.missed.fetch_add(1, Ordering::Relaxed);
            return Ok(false);
        };
        unsafe { self.gpu.context.CopyResource(&self.slots[slot].0, picture) };
        self.messages
            .send(Message::Picture { slot, time })
            .map_err(|_| E_FAIL)?;
        Ok(true)
    }
}

/// A picture that came too early is used once its turn comes, unless a newer one
/// replaced it. Dropping it would leave a stale picture when the screen goes still.
fn is_due(pacer: &mut Pacer, time: i64) -> bool {
    let now = now();
    pacer.due(time) || (pacer.next_due().is_some_and(|due| now >= due) && pacer.due(now))
}

/// Windows' normal sleep is only good to about 15 ms, so ask for a precise one.
fn sleep_until(time: i64) {
    let ticks = time - now();
    if ticks <= 0 {
        return;
    }
    unsafe {
        let timer = CreateWaitableTimerExW(
            None,
            None,
            CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
            TIMER_ALL_ACCESS.0,
        );
        let Ok(timer) = timer else {
            return std::thread::sleep(Duration::from_nanos(ticks as u64 * 100));
        };
        if SetWaitableTimer(timer, &-ticks, 0, None, None, false).is_ok() {
            WaitForSingleObject(timer, 100);
        }
        let _ = CloseHandle(timer);
    }
}
