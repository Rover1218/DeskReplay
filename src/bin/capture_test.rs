//! Records for a while, saves the end as an MP4 and reports memory, processor use and timing.
//!
//! capture_test --source synthetic|still|wgc|dda [--seconds 60] [--save 30] [--out clip.mp4]
//!              [--fps 60] [--mbps 20] [--queued] [--no-sound] [--mic] [--game-gpu]
//!              [--height 1080] [--quality low|medium|high] [--screen 2560x1440] [--no-clip]
//!              [--follow WINDOW:PROCESS]
//!
//! `--quality` uses the app's own bitrate for that setting in place of `--mbps`. `--screen`
//! pretends the screen has that size (synthetic pictures only). `--no-clip` only measures:
//! the recording is deleted and no clip is written. `--follow` stays on a window, given by
//! its handle and its program's id, the way the app stays on a game.

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use deskreplay::clip::save_last;
use deskreplay::focus::{Focus, Target};
use deskreplay::mixer::Volumes;
use deskreplay::packet::TICKS_PER_SECOND;
use deskreplay::plan::output_size;
use deskreplay::settings::{Quality, Settings};
use deskreplay::win::audio::SoundOptions;
use deskreplay::win::gpu::{Gpu, primary_monitor};
use deskreplay::win::metrics::{Memory, processor_time};
use deskreplay::win::recorder::{Options, Recorder, SourceKind, lock};
use deskreplay::win::{MediaFoundation, keep_full_speed, use_com, use_real_pixels, verify};

struct Args {
    options: Options,
    game_gpu: bool,
    /// Pick the screen, chip and monitor exactly as the app does.
    auto: bool,
    seconds: u64,
    save: i64,
    /// Highest picture height, as in the settings; 0 keeps the screen's own size.
    height: u32,
    /// Records at the app's bitrate for this setting.
    quality: Option<Quality>,
    /// A made-up screen size, for synthetic pictures.
    screen: Option<(u32, u32)>,
    clip: bool,
    out: PathBuf,
}

fn quality(name: &str) -> Result<Quality, String> {
    match name {
        "low" => Ok(Quality::Low),
        "medium" => Ok(Quality::Medium),
        "high" => Ok(Quality::High),
        other => Err(format!("unknown quality {other}")),
    }
}

fn screen_size(text: &str) -> Result<(u32, u32), String> {
    text.split_once('x')
        .and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)))
        .filter(|(w, h)| (64..=7680).contains(w) && (64..=4320).contains(h))
        .ok_or(format!("{text} is not a size such as 2560x1440"))
}

fn game(text: &str) -> Result<Target, String> {
    text.split_once(':')
        .and_then(|(window, process)| {
            Some(Target {
                window: window.parse().ok()?,
                process: process.parse().ok()?,
            })
        })
        .ok_or(format!("{text} is not a window and a program"))
}

fn parse() -> Result<Args, String> {
    let focus = Focus::default();
    let mut source = SourceKind::Synthetic { still: false };
    let (mut seconds, mut save, mut fps, mut mbps) = (60, 30, 60, 20);
    let (mut low_delay, mut sound, mut mic, mut game_gpu) = (true, true, false, false);
    let (mut auto, mut clip) = (false, true);
    let (mut height, mut wanted_quality, mut screen) = (1080, None, None);
    let mut out = PathBuf::from("capture_test.mp4");
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or(format!("{arg} needs a value"));
        let number = |v: String| v.parse::<u32>().map_err(|_| format!("{v} is not a number"));
        match arg.as_str() {
            "--source" => {
                source = match value()?.as_str() {
                    "synthetic" => SourceKind::Synthetic { still: false },
                    "still" => SourceKind::Synthetic { still: true },
                    "wgc" => SourceKind::Wgc,
                    "dda" => SourceKind::Duplication,
                    other => return Err(format!("unknown source {other}")),
                }
            }
            "--seconds" => seconds = number(value()?)?,
            "--save" => save = number(value()?)?,
            "--fps" => fps = number(value()?)?,
            "--mbps" => mbps = number(value()?)?,
            "--height" => height = number(value()?)?,
            "--quality" => wanted_quality = Some(quality(&value()?)?),
            "--screen" => screen = Some(screen_size(&value()?)?),
            "--no-clip" => clip = false,
            "--out" => out = value()?.into(),
            "--queued" => low_delay = false,
            "--game-gpu" => game_gpu = true,
            "--auto" => auto = true,
            "--no-sound" => sound = false,
            "--mic" => mic = true,
            "--follow" => focus.follow(Some(game(&value()?)?)),
            other => return Err(format!("unknown option {other}")),
        }
    }
    if !(1..=144).contains(&fps) || save == 0 || seconds == 0 {
        return Err("fps must be 1-144, and seconds and save above 0".into());
    }
    if screen.is_some() && !matches!(source, SourceKind::Synthetic { .. }) {
        return Err("--screen needs --source synthetic or still".into());
    }
    let dir = std::env::temp_dir().join(format!("deskreplay-test-{}", std::process::id()));
    let options = Options {
        source,
        fps,
        refresh: 144,
        bitrate: mbps * 1_000_000,
        low_delay,
        sound: SoundOptions {
            system: sound,
            mic,
            mic_device: None,
            mic_clean: true,
            volumes: Volumes {
                system: 1.0,
                mic: 1.0,
            },
            mic_muted: Arc::default(),
        },
        pictures_in_flight: 4,
        size: (0, 0),
        show_cursor: true,
        keep: i64::from(save + 20) * TICKS_PER_SECOND,
        dir,
        focus: Arc::new(focus),
        driver: 0,
    };
    Ok(Args {
        options,
        game_gpu,
        auto,
        seconds: u64::from(seconds),
        save: i64::from(save) * TICKS_PER_SECOND,
        height,
        quality: wanted_quality,
        screen,
        clip,
        out,
    })
}

fn mb(bytes: u64) -> f64 {
    bytes as f64 / 1_048_576.0
}

/// Deletes the recording however the test ends: it may show the desktop.
struct DeleteRecording(PathBuf);

impl Drop for DeleteRecording {
    fn drop(&mut self) {
        if let Err(e) = std::fs::remove_dir_all(&self.0)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            eprintln!("delete {} yourself: {e}", self.0.display());
        }
    }
}

/// Starting up costs more than recording, so it is left out of the steady figures.
const WARM_UP: Duration = Duration::from_secs(5);

/// What recording costs once it is under way, without starting, saving or checking a clip.
struct Steady {
    from: Instant,
    processor: i64,
    written: u64,
    captured: u64,
    encoded: u64,
}

impl Steady {
    fn now(recorder: &Recorder) -> Result<Self, String> {
        Ok(Self {
            from: Instant::now(),
            processor: processor_time().map_err(|e| e.to_string())?,
            written: lock(&recorder.store).bytes_written(),
            captured: recorder.counters.captured.load(Ordering::Relaxed),
            encoded: recorder.counters.encoded.load(Ordering::Relaxed),
        })
    }

    fn print_until(&self, end: &Self, memory: Memory) {
        let seconds = (end.from - self.from).as_secs_f64();
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get()) as f64;
        let processor = (end.processor - self.processor) as f64 / TICKS_PER_SECOND as f64;
        println!(
            "steady: processor {:.2}% | in RAM {:.1} MB | private {:.1} MB | graphics {:.1} MB \
             | disk {:.2} MB/s | new pictures {:.1}/s | encoded {:.1}/s",
            processor / seconds / threads * 100.0,
            mb(memory.in_ram),
            mb(memory.private),
            mb(memory.graphics),
            mb(end.written - self.written) / seconds,
            (end.captured - self.captured) as f64 / seconds,
            (end.encoded - self.encoded) as f64 / seconds,
        );
    }
}

/// The screen and chip the app would record with its default settings.
fn app_choice() -> Result<(windows::Win32::Graphics::Gdi::HMONITOR, Gpu), String> {
    use deskreplay::win::detect;
    let chips = detect::chips().map_err(|e| e.to_string())?;
    let screens = detect::screens().map_err(|e| e.to_string())?;
    let plan = deskreplay::plan::choose(
        &deskreplay::settings::Settings::default(),
        &screens,
        &chips,
        detect::wgc_supported(),
        false,
    )?;
    let monitor = detect::monitor(&plan.screen.device).ok_or("screen not found")?;
    println!(
        "app's choice: {} on {}, monitor {:?} (primary {:?})",
        plan.screen.device,
        plan.chip.name,
        monitor,
        primary_monitor()
    );
    let adapter = detect::adapter(plan.chip.id).map_err(|e| e.to_string())?;
    let gpu = Gpu::for_chip(adapter, monitor, plan.screen.size).map_err(|e| e.to_string())?;
    Ok((monitor, gpu))
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("FAILED: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), String> {
    let args = parse()?;
    use_real_pixels();
    // As the app does, so this measures what the app would do.
    keep_full_speed().map_err(|e| format!("asking for full speed: {e}"))?;
    use_com();
    let _mf = MediaFoundation::start().map_err(|e| format!("Media Foundation: {e}"))?;
    let (monitor, gpu) = if args.auto {
        app_choice()?
    } else {
        let monitor = primary_monitor();
        (
            monitor,
            Gpu::for_monitor(monitor).map_err(|e| format!("graphics: {e}"))?,
        )
    };
    let gpu = if args.game_gpu {
        let adapter = Gpu::game_adapter().map_err(|e| format!("game graphics chip: {e}"))?;
        Gpu::for_adapter(adapter, gpu.size).map_err(|e| format!("game graphics chip: {e}"))?
    } else {
        gpu
    };
    let gpu = match args.screen {
        Some(size) => Gpu::for_adapter(gpu.adapter.clone(), size)
            .map_err(|e| format!("made-up screen: {e}"))?,
        None => gpu,
    };
    println!(
        "graphics chip: {} ({}x{})",
        gpu.name, gpu.size.0, gpu.size.1
    );
    let before = Memory::now(&gpu).map_err(|e| e.to_string())?;
    let cpu_start = processor_time().map_err(|e| e.to_string())?;
    let started = Instant::now();
    let size = output_size(gpu.size, args.height);
    let bitrate = args.quality.map_or(args.options.bitrate, |quality| {
        let settings = Settings {
            quality,
            fps: args.options.fps,
            ..Settings::default()
        };
        settings.bitrate(size)
    });
    println!(
        "recording {}x{} at {} FPS, {:.1} Mbit/s",
        size.0,
        size.1,
        args.options.fps,
        f64::from(bitrate) / 1e6
    );
    let options = Options {
        size,
        bitrate,
        ..args.options.clone()
    };
    // Made before the recorder, so it is dropped after it.
    let _recording = DeleteRecording(args.options.dir.clone());
    let recorder = Recorder::start(&gpu, monitor, options)?;
    println!("encoder: {}", recorder.encoder);

    let mut peak = before;
    let mut last_report = Instant::now();
    let mut steady = None;
    while started.elapsed() < Duration::from_secs(args.seconds) {
        std::thread::sleep(Duration::from_millis(250));
        peak = peak.max(Memory::now(&gpu).map_err(|e| e.to_string())?);
        if let Some(e) = recorder.errors().first() {
            return Err(e.clone());
        }
        if steady.is_none() && started.elapsed() >= WARM_UP {
            steady = Some(Steady::now(&recorder)?);
        }
        if last_report.elapsed() >= Duration::from_secs(10) {
            last_report = Instant::now();
            let c = &recorder.counters;
            println!(
                "{:>3} s: {} pictures encoded, peak private {:.1} MB",
                started.elapsed().as_secs(),
                c.encoded.load(Ordering::Relaxed),
                mb(peak.private)
            );
        }
    }
    if let Some(steady) = steady {
        let memory = Memory::now(&gpu).map_err(|e| e.to_string())?;
        steady.print_until(&Steady::now(&recorder)?, memory);
    }
    if !args.clip {
        let missed = recorder.counters.missed.load(Ordering::Relaxed);
        let stopping = Instant::now();
        let errors = recorder.stop();
        println!(
            "missed pictures: {missed}; stopped in {} ms",
            stopping.elapsed().as_millis()
        );
        return if errors.is_empty() {
            Ok(())
        } else {
            Err(errors.join("; "))
        };
    }
    let border = lock(&recorder.border).clone();
    let saving = Instant::now();
    let files = {
        let mut store = lock(&recorder.store);
        store.flush().map_err(|e| e.to_string())?;
        store.files()
    };
    let _ = std::fs::remove_file(&args.out);
    let saved = save_last(&files, args.save, &args.out).map_err(|e| format!("saving: {e}"))?;
    let save_time = saving.elapsed();
    peak = peak.max(Memory::now(&gpu).map_err(|e| e.to_string())?);
    let checked = verify::check(&args.out).map_err(|e| format!("checking the clip: {e}"))?;
    peak = peak.max(Memory::now(&gpu).map_err(|e| e.to_string())?);
    let wall = started.elapsed().as_secs_f64();
    let cpu =
        (processor_time().map_err(|e| e.to_string())? - cpu_start) as f64 / TICKS_PER_SECOND as f64;
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get()) as f64;
    let c = &recorder.counters;
    let (captured, repeated, missed, encoded, slowest) = (
        c.captured.load(Ordering::Relaxed),
        c.repeated.load(Ordering::Relaxed),
        c.missed.load(Ordering::Relaxed),
        c.encoded.load(Ordering::Relaxed),
        c.slowest.load(Ordering::Relaxed),
    );
    let written = lock(&recorder.store).bytes_written();
    let errors = recorder.stop();

    println!("--- result ---");
    println!(
        "source {:?}, {} FPS, low delay {}",
        args.options.source, args.options.fps, args.options.low_delay
    );
    if !border.is_empty() {
        println!("yellow border: {border}");
    }
    println!(
        "pictures: {captured} captured, {repeated} repeated, {missed} missed, {encoded} encoded"
    );
    println!(
        "average rate: {:.1} FPS",
        encoded as f64 / args.seconds as f64
    );
    println!(
        "slowest picture in the encoder: {:.1} ms",
        slowest as f64 / 10_000.0
    );
    println!("buffer written: {:.1} MB", mb(written));
    println!(
        "memory before start: private {:.1} MB, in RAM {:.1} MB, graphics {:.1} MB",
        mb(before.private),
        mb(before.in_ram),
        mb(before.graphics)
    );
    println!(
        "memory peak: private {:.1} MB, in RAM {:.1} MB, graphics {:.1} MB",
        mb(peak.private),
        mb(peak.in_ram),
        mb(peak.graphics)
    );
    println!(
        "processor: {:.2} s over {wall:.1} s = {:.2}% of the whole PC",
        cpu,
        cpu / wall / threads * 100.0
    );
    println!(
        "clip: asked {} s, covers {:.2} s, saved in {} ms, {:.1} MB",
        args.save / TICKS_PER_SECOND,
        (saved.end - saved.start) as f64 / TICKS_PER_SECOND as f64,
        save_time.as_millis(),
        mb(std::fs::metadata(&args.out).map_or(0, |m| m.len()))
    );
    println!(
        "player check: length {:.2} s, first picture {}, last picture {}, sound {}",
        checked.length as f64 / TICKS_PER_SECOND as f64,
        checked.first_picture,
        checked.last_picture,
        checked.sound
    );
    if !errors.is_empty() {
        return Err(errors.join("; "));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_screen_size() {
        assert_eq!(screen_size("2560x1440"), Ok((2560, 1440)));
        for bad in ["2560", "x", "2560x", "0x1440", "99999x1440", "2560×1440"] {
            assert!(screen_size(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn reads_a_quality() {
        assert_eq!(quality("medium"), Ok(Quality::Medium));
        assert!(quality("best").is_err());
    }
}
