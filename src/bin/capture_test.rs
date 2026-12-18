//! Records for a while, saves the end as an MP4 and reports memory, processor use and timing.
//!
//! capture_test --source synthetic|still|wgc|dda [--seconds 60] [--save 30] [--out clip.mp4]
//!              [--fps 60] [--mbps 20] [--queued] [--no-sound] [--mic] [--game-gpu]

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use deskreplay::clip::save_last;
use deskreplay::mixer::Volumes;
use deskreplay::packet::TICKS_PER_SECOND;
use deskreplay::plan::output_size;
use deskreplay::win::audio::SoundOptions;
use deskreplay::win::gpu::{Gpu, primary_monitor};
use deskreplay::win::metrics::{Memory, processor_time};
use deskreplay::win::recorder::{Options, Recorder, SourceKind, lock};
use deskreplay::win::{MediaFoundation, use_com, use_real_pixels, verify};

struct Args {
    options: Options,
    game_gpu: bool,
    /// Pick the screen, chip and monitor exactly as the app does.
    auto: bool,
    seconds: u64,
    save: i64,
    out: PathBuf,
}

fn parse() -> Result<Args, String> {
    let mut source = SourceKind::Synthetic { still: false };
    let (mut seconds, mut save, mut fps, mut mbps) = (60, 30, 60, 20);
    let (mut low_delay, mut sound, mut mic, mut game_gpu) = (true, true, false, false);
    let mut auto = false;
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
            "--out" => out = value()?.into(),
            "--queued" => low_delay = false,
            "--game-gpu" => game_gpu = true,
            "--auto" => auto = true,
            "--no-sound" => sound = false,
            "--mic" => mic = true,
            other => return Err(format!("unknown option {other}")),
        }
    }
    if !(1..=144).contains(&fps) || save == 0 || seconds == 0 {
        return Err("fps must be 1-144, and seconds and save above 0".into());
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
    };
    Ok(Args {
        options,
        game_gpu,
        auto,
        seconds: u64::from(seconds),
        save: i64::from(save) * TICKS_PER_SECOND,
        out,
    })
}

fn mb(bytes: u64) -> f64 {
    bytes as f64 / 1_048_576.0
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
    println!(
        "graphics chip: {} ({}x{})",
        gpu.name, gpu.size.0, gpu.size.1
    );
    let before = Memory::now(&gpu).map_err(|e| e.to_string())?;
    let cpu_start = processor_time().map_err(|e| e.to_string())?;
    let started = Instant::now();
    let options = Options {
        size: output_size(gpu.size, 1080),
        ..args.options.clone()
    };
    let recorder = Recorder::start(&gpu, monitor, options)?;
    println!("encoder: {}", recorder.encoder);

    let mut peak = before;
    let mut last_report = Instant::now();
    while started.elapsed() < Duration::from_secs(args.seconds) {
        std::thread::sleep(Duration::from_millis(250));
        peak = peak.max(Memory::now(&gpu).map_err(|e| e.to_string())?);
        if let Some(e) = recorder.errors().first() {
            return Err(e.clone());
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
    let _ = std::fs::remove_dir_all(&args.options.dir);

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
