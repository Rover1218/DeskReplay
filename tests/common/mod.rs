#![allow(dead_code)]
use std::path::{Path, PathBuf};

use deskreplay::buffer::{BufferWriter, Format};
use deskreplay::packet::{Kind, Packet, TICKS_PER_SECOND as S};

pub struct TempDir(pub PathBuf);

impl TempDir {
    pub fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("deskreplay-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub const FORMAT: Format = Format {
    width: 1920,
    height: 1080,
    fps: 60,
};
/// 1024 samples at 48 kHz.
pub const AAC: i64 = 1024 * S / 48_000;

const SPS: &[u8] = &[0x67, 0x64, 0x00, 0x2a, 0xac];
const PPS: &[u8] = &[0x68, 0xee, 0x3c, 0x80];

/// A picture in Annex B form; `n` is stored in it so it can be recognised later.
pub fn picture(n: u32, key: bool) -> Vec<u8> {
    let mut data = Vec::new();
    if key {
        for nal in [SPS, PPS] {
            data.extend_from_slice(&[0, 0, 0, 1]);
            data.extend_from_slice(nal);
        }
    }
    data.extend_from_slice(&[0, 0, 0, 1, if key { 0x65 } else { 0x41 }]);
    data.extend_from_slice(format!("pic{n:06}").as_bytes());
    data
}

/// Writes `seconds` of 60 FPS video, a keyframe every second, with matching sound.
pub fn record(dir: &Path, start: i64, seconds: i64, keep: i64) -> BufferWriter {
    let mut w = BufferWriter::create(dir, FORMAT, keep).unwrap();
    feed(&mut w, start, 0, seconds);
    w.flush().unwrap();
    w
}

pub fn feed(w: &mut BufferWriter, start: i64, from: i64, to: i64) {
    let mut sound = from * S / AAC;
    for n in from * 60..to * 60 {
        let time = n * S / 60;
        let key = n % 60 == 0;
        w.push(&Packet {
            kind: Kind::Video,
            time: start + time,
            duration: S / 60,
            key,
            data: picture(n as u32, key),
        })
        .unwrap();
        while sound * AAC <= time {
            w.push(&Packet {
                kind: Kind::Audio,
                time: start + sound * AAC,
                duration: AAC,
                key: true,
                data: vec![0x21, 0x10, 0x05],
            })
            .unwrap();
            sound += 1;
        }
    }
}
