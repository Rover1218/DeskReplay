//! Prints what the app detects on this PC.
//!
//! pc_info [--watch SECONDS]: then also prints, every 2 s, how busy other programs keep the
//! game chip, as the automatic chip choice sees it, and how long each reading took.

use deskreplay::plan::choose;
use deskreplay::settings::Settings;
use deskreplay::win::{MediaFoundation, audio, detect, use_com, use_real_pixels};

fn main() -> windows::core::Result<()> {
    use_real_pixels();
    use_com();
    let _mf = MediaFoundation::start()?;
    let chips = detect::chips()?;
    let watch: Option<u64> = match std::env::args().skip(1).collect::<Vec<_>>().as_slice() {
        [flag, seconds] if flag == "--watch" => seconds.parse().ok(),
        _ => None,
    };
    if let (Some(seconds), Some(game)) = (watch, chips.iter().find(|c| c.game && !c.integrated)) {
        return watch_game_chip(game.id, seconds);
    }
    for c in &chips {
        println!(
            "chip {:#x} {} integrated={} game={} encoder={:?}",
            c.id, c.name, c.integrated, c.game, c.encoder
        );
    }
    let screens = detect::screens()?;
    for s in &screens {
        println!(
            "screen {} '{}' {}x{} @{} Hz primary={} chip={:#x}",
            s.device, s.name, s.size.0, s.size.1, s.refresh, s.primary, s.chip
        );
    }
    println!("wgc supported: {}", detect::wgc_supported());
    println!(
        "programs Windows' Game Bar knows as games: {}",
        detect::windows_games().len()
    );
    let plan = choose(
        &Settings::default(),
        &screens,
        &chips,
        detect::wgc_supported(),
        false,
    );
    println!("plan: {plan:#?}");
    println!(
        "speakers: {:?}",
        audio::default_device(true).map(|d| d.name)
    );
    println!(
        "microphones: {:?}",
        audio::microphones().map(|l| l.into_iter().map(|d| d.name).collect::<Vec<_>>())
    );
    if let Some(pid) = std::env::args().nth(1).and_then(|a| a.parse().ok()) {
        println!(
            "process {pid} chips: {:?}",
            detect::chip_use(pid, std::time::Duration::from_millis(500))
        );
    }
    if let Some(app) = detect::foreground_app() {
        let using = detect::chip_use(app.process, std::time::Duration::from_millis(500));
        println!(
            "in front: {} fullscreen={} known game={} chips={using:?}",
            app.name, app.fullscreen, app.listed_game
        );
    } else {
        println!("in front: the desktop");
    }
    Ok(())
}

fn watch_game_chip(chip: i64, seconds: u64) -> windows::core::Result<()> {
    let mut meter = detect::ChipMeter::new().ok_or(windows::Win32::Foundation::E_FAIL)?;
    for n in 1..=seconds / 2 {
        std::thread::sleep(std::time::Duration::from_secs(2));
        let started = std::time::Instant::now();
        let reading = meter.others_use(chip);
        let took = started.elapsed().as_secs_f64() * 1000.0;
        match reading {
            Some(reading) => println!(
                "{:3} s: others keep the game chip {:5.1}% busy; draws most: {:?} (read in \
                 {took:.1} ms)",
                n * 2,
                reading.percent,
                reading.busiest
            ),
            None => println!("{:3} s: Windows gave no reading", n * 2),
        }
    }
    Ok(())
}
