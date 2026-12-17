//! Prints what the app detects on this PC.

use deskreplay::plan::choose;
use deskreplay::settings::Settings;
use deskreplay::win::{MediaFoundation, audio, detect, use_com, use_real_pixels};

fn main() -> windows::core::Result<()> {
    use_real_pixels();
    use_com();
    let _mf = MediaFoundation::start()?;
    let chips = detect::chips()?;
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
    let plan = choose(
        &Settings::default(),
        &screens,
        &chips,
        detect::wgc_supported(),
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
            "in front: {} fullscreen={} chips={using:?}",
            app.name, app.fullscreen
        );
    } else {
        println!("in front: the desktop");
    }
    Ok(())
}
