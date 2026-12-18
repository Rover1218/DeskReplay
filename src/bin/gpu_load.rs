//! Keeps the game chip busy the way a game would, to test DeskReplay's automatic chip
//! choice. Draws nothing on screen: it makes the chip shrink a large picture again and again.
//!
//! gpu_load [--seconds 30] [--percent 50]

use std::process::ExitCode;
use std::time::{Duration, Instant};

use deskreplay::win::gpu::Gpu;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::core::Result;

const SIDE: u32 = 4096;
const BATCH: u32 = 8;

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let (mut seconds, mut percent) = (30u64, 50u64);
    while let Some(arg) = args.next() {
        let value = args.next().and_then(|v| v.parse().ok());
        match (arg.as_str(), value) {
            ("--seconds", Some(v)) => seconds = v,
            ("--percent", Some(v)) => percent = v.clamp(1, 100),
            _ => {
                eprintln!("usage: gpu_load [--seconds 30] [--percent 50]");
                return ExitCode::FAILURE;
            }
        }
    }
    match run(Duration::from_secs(seconds), percent) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("gpu_load: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run(length: Duration, percent: u64) -> Result<()> {
    let gpu = Gpu::for_adapter(Gpu::game_adapter()?, (SIDE, SIDE))?;
    println!("keeping {} about {percent}% busy for {length:?}", gpu.name);
    let desc = D3D11_TEXTURE2D_DESC {
        Width: SIDE,
        Height: SIDE,
        MipLevels: 0,
        ArraySize: 1,
        Format: DXGI_FORMAT_R8G8B8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: (D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE).0 as u32,
        MiscFlags: D3D11_RESOURCE_MISC_GENERATE_MIPS.0 as u32,
        ..Default::default()
    };
    let (mut texture, mut view, mut done) = (None, None, None);
    unsafe {
        gpu.device
            .CreateTexture2D(&desc, None, Some(&mut texture))?;
        let texture = texture.ok_or(windows::Win32::Foundation::E_FAIL)?;
        gpu.device
            .CreateShaderResourceView(&texture, None, Some(&mut view))?;
        let query = D3D11_QUERY_DESC {
            Query: D3D11_QUERY_EVENT,
            MiscFlags: 0,
        };
        gpu.device.CreateQuery(&query, Some(&mut done))?;
    }
    let (view, done) = (
        view.ok_or(windows::Win32::Foundation::E_FAIL)?,
        done.ok_or(windows::Win32::Foundation::E_FAIL)?,
    );
    let started = Instant::now();
    while started.elapsed() < length {
        let batch = Instant::now();
        unsafe {
            for _ in 0..BATCH {
                gpu.context.GenerateMips(&view);
            }
            gpu.context.End(&done);
            gpu.context.Flush();
            // "Not finished yet" also counts as success, so the answer is in `finished`.
            let mut finished = windows::core::BOOL(0);
            while !finished.as_bool() {
                std::thread::sleep(Duration::from_millis(1));
                gpu.context.GetData(
                    &done,
                    Some((&raw mut finished).cast()),
                    size_of::<windows::core::BOOL>() as u32,
                    0,
                )?;
            }
        }
        // Rest in proportion, so the chip is busy about `percent` of the time.
        let busy = batch.elapsed();
        std::thread::sleep(busy * (100 - percent) as u32 / percent as u32);
    }
    Ok(())
}
