//! Shows how much memory each start-up step costs. Records nothing.

use std::time::Duration;

use deskreplay::plan::output_size;
use deskreplay::win::capture::Source;
use deskreplay::win::encoder::{Encoder, Event, Settings, next_event};
use deskreplay::win::gpu::{Converter, Gpu, primary_monitor};
use deskreplay::win::metrics::Memory;
use deskreplay::win::synthetic::Synthetic;
use deskreplay::win::{MediaFoundation, use_com, use_real_pixels};

fn show(step: &str, gpu: Option<&Gpu>) {
    let mb = |b: u64| b as f64 / 1_048_576.0;
    match gpu.map(Memory::now) {
        Some(Ok(m)) => println!(
            "{step:<34} private {:>6.1} MB  in RAM {:>6.1} MB  graphics {:>6.1} MB",
            mb(m.private),
            mb(m.in_ram),
            mb(m.graphics)
        ),
        _ => {
            let m = process_only();
            println!(
                "{step:<34} private {:>6.1} MB  in RAM {:>6.1} MB",
                mb(m.0),
                mb(m.1)
            );
        }
    }
}

fn process_only() -> (u64, u64) {
    use windows::Win32::System::ProcessStatus::{
        GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX2,
    };
    use windows::Win32::System::Threading::GetCurrentProcess;
    let mut c = PROCESS_MEMORY_COUNTERS_EX2::default();
    let _ = unsafe {
        GetProcessMemoryInfo(
            GetCurrentProcess(),
            (&raw mut c).cast(),
            size_of_val(&c) as u32,
        )
    };
    (c.PrivateUsage as u64, c.PrivateWorkingSetSize as u64)
}

fn main() -> windows::core::Result<()> {
    let low_delay = std::env::args().any(|a| a == "--low-delay");
    let frames: usize = std::env::var("DR_FRAMES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(300);
    show("start", None);
    use_real_pixels();
    use_com();
    let _mf = MediaFoundation::start()?;
    show("Media Foundation", None);
    let gpu = Gpu::for_monitor(primary_monitor())?;
    let gpu = if std::env::var("DR_GAME_GPU").is_ok() {
        use windows::Win32::Graphics::Dxgi::*;
        let size = gpu.size;
        drop(gpu);
        let factory: IDXGIFactory6 = unsafe { CreateDXGIFactory1()? };
        let adapter: IDXGIAdapter1 =
            unsafe { factory.EnumAdapterByGpuPreference(0, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE)? };
        Gpu::for_adapter(adapter, size)?
    } else if std::env::var("DR_DESKTOP_CHIP").is_ok() {
        // The chip that really shows the screen, which Windows may not report as such.
        use deskreplay::win::detect;
        let size = gpu.size;
        drop(gpu);
        let screens = detect::screens()?;
        let screen = screens
            .iter()
            .find(|s| s.primary)
            .ok_or(windows::Win32::Foundation::E_FAIL)?;
        Gpu::for_adapter(detect::adapter(screen.chip)?, size)?
    } else {
        gpu
    };
    println!("chip: {}", gpu.name);
    show("graphics device", Some(&gpu));
    let size = output_size(gpu.size, 1080);
    let converter = Converter::new(&gpu, gpu.size, size)?;
    show("colour converter", Some(&gpu));
    let slots: Vec<_> = (0..4).map(|_| gpu.nv12(size)).collect::<Result<_, _>>()?;
    let latest = gpu.nv12(size)?;
    show("5 encoder pictures", Some(&gpu));
    let mut source = Synthetic::start(&gpu, false)?;
    show("made-up picture source", Some(&gpu));
    let settings = Settings {
        size,
        fps: 60,
        bitrate: 20_000_000,
        low_delay,
    };
    let encoder = Encoder::new(&gpu, settings)?;
    show("encoder created", Some(&gpu));
    let events = encoder.events()?;
    let (mut sent, mut got) = (0, 0);
    let mut inside = std::collections::VecDeque::new();
    while got < frames {
        match next_event(&events)? {
            Event::NeedInput => {
                source.poll(Duration::ZERO)?;
                source.take(&mut |p| converter.convert(p, &latest))?;
                let slot = &slots[sent % slots.len()];
                unsafe { gpu.context.CopyResource(slot, &latest) };
                encoder.push(slot, sent as i64 * 166_666, sent % 60 == 0)?;
                inside.push_back(sent);
                sent += 1;
            }
            Event::HaveOutput => {
                if encoder.pull()?.is_some() {
                    got += 1;
                    inside.pop_front();
                }
            }
            Event::Finished | Event::Other => {}
        }
        if matches!(got, 1 | 300 | 1200 | 2400) && inside.len() < 99 {
            show(&format!("{got} pictures encoded"), Some(&gpu));
            inside.push_back(999);
            inside.push_back(999);
        }
    }
    show("end", Some(&gpu));
    drop(encoder);
    show("encoder closed", Some(&gpu));
    Ok(())
}
