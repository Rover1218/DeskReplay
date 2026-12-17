//! Measures how late Windows' AAC encoder puts sound: encodes a click and writes ADTS.

use std::io::Write;

use deskreplay::audio_clock::CHANNELS;
use deskreplay::win::aac::Aac;
use deskreplay::win::{MediaFoundation, use_com};

fn adts(len: usize) -> [u8; 7] {
    let full = len + 7;
    // AAC-LC, 48 kHz (index 3), 2 channels.
    [
        0xFF,
        0xF1,
        (1 << 6) | (3 << 2),
        (2 << 6) | ((full >> 11) as u8 & 3),
        (full >> 3) as u8,
        ((full as u8 & 7) << 5) | 0x1F,
        0xFC,
    ]
}

fn main() -> windows::core::Result<()> {
    use_com();
    let _mf = MediaFoundation::start()?;
    let mut aac = Aac::new(0)?;
    let mut sound = vec![0.0f32; 96_000 * CHANNELS];
    for i in 0..48 {
        sound[(24_000 + i) * CHANNELS] = 0.9;
        sound[(24_000 + i) * CHANNELS + 1] = 0.9;
    }
    let mut packets = Vec::new();
    aac.push(&sound, &mut packets)?;
    let out = std::env::args().nth(1).unwrap_or("click.aac".into());
    let mut file = std::fs::File::create(out).expect("create");
    for p in &packets {
        file.write_all(&adts(p.data.len())).expect("write");
        file.write_all(&p.data).expect("write");
    }
    println!("{} packets, first time {}", packets.len(), packets[0].time);
    Ok(())
}
