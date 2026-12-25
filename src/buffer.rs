//! The rolling buffer: 10-second files of encoded packets on disk.
//!
//! Every file stands on its own and every packet carries a checksum, so whatever was
//! written before a crash or power cut can still be read.

use std::collections::VecDeque;
use std::fs::{File, OpenOptions};
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::packet::{Kind, Packet, TICKS_PER_SECOND};

const MAGIC: &[u8; 8] = b"DRBUF001";
/// Magic, width, height, FPS.
pub const FILE_HEADER: usize = 20;
/// Length, kind, key, padding, time, duration, checksum.
const PACKET_HEADER: usize = 28;
const CHECKED: usize = 24;
const MAX_PACKET: usize = 32 << 20;
const FILE_LENGTH: i64 = 10 * TICKS_PER_SECOND;
const WRITE_BUFFER: usize = 64 << 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Format {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
}

struct Segment {
    path: PathBuf,
    start: i64,
    end: i64,
}

impl Segment {
    fn length(&self) -> i64 {
        self.end - self.start
    }
}

pub struct BufferWriter {
    dir: PathBuf,
    stretch: u128,
    format: Format,
    keep: i64,
    index: u32,
    file: Option<BufWriter<File>>,
    segments: VecDeque<Segment>,
    bytes: u64,
}

impl BufferWriter {
    /// Starts a new stretch of recording in `dir`, keeping at least the last `keep` ticks.
    pub fn create(dir: &Path, format: Format, keep: i64) -> io::Result<Self> {
        std::fs::create_dir_all(dir)?;
        let stretch = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        Ok(Self {
            dir: dir.into(),
            stretch,
            format,
            keep,
            index: 0,
            file: None,
            segments: VecDeque::new(),
            bytes: 0,
        })
    }

    pub fn push(&mut self, packet: &Packet) -> io::Result<()> {
        let key_picture = packet.kind == Kind::Video && packet.key;
        if key_picture
            && self
                .segments
                .back()
                .is_none_or(|s| packet.time - s.start >= FILE_LENGTH)
        {
            self.next_file(packet.time)?;
        }
        // Sound and pictures before the first keyframe cannot be used.
        let (Some(file), Some(segment)) = (&mut self.file, self.segments.back_mut()) else {
            return Ok(());
        };
        if packet.data.len() > MAX_PACKET {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "packet too large",
            ));
        }
        let mut header = [0u8; PACKET_HEADER];
        header[0..4].copy_from_slice(&(packet.data.len() as u32).to_le_bytes());
        header[4] = (packet.kind == Kind::Audio) as u8;
        header[5] = packet.key as u8;
        header[8..16].copy_from_slice(&packet.time.to_le_bytes());
        header[16..24].copy_from_slice(&packet.duration.to_le_bytes());
        let sum = checksum(&header[..CHECKED], &packet.data);
        header[CHECKED..].copy_from_slice(&sum.to_le_bytes());
        // A crash then loses at most the second since the last keyframe.
        if key_picture {
            file.flush()?;
        }
        file.write_all(&header)?;
        file.write_all(&packet.data)?;
        self.bytes += (PACKET_HEADER + packet.data.len()) as u64;
        if packet.kind == Kind::Video {
            segment.end = segment.end.max(packet.end());
            self.prune();
        }
        Ok(())
    }

    /// Makes everything pushed so far readable through [`files`](Self::files).
    pub fn flush(&mut self) -> io::Result<()> {
        self.file.as_mut().map_or(Ok(()), |f| f.flush())
    }

    /// The files in order, oldest first.
    pub fn files(&self) -> Vec<PathBuf> {
        self.segments.iter().map(|s| s.path.clone()).collect()
    }

    /// Where the newest picture ends.
    pub fn end(&self) -> Option<i64> {
        self.segments.back().map(|s| s.end)
    }

    /// Bytes written since the start, for measuring disk use.
    pub fn bytes_written(&self) -> u64 {
        self.bytes
    }

    fn next_file(&mut self, time: i64) -> io::Result<()> {
        self.flush()?;
        let path = self
            .dir
            .join(format!("{}-{:06}.seg", self.stretch, self.index));
        let mut file = BufWriter::with_capacity(
            WRITE_BUFFER,
            OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)?,
        );
        file.write_all(MAGIC)?;
        for value in [self.format.width, self.format.height, self.format.fps] {
            file.write_all(&value.to_le_bytes())?;
        }
        self.index += 1;
        self.file = Some(file);
        self.segments.push_back(Segment {
            path,
            start: time,
            end: time,
        });
        Ok(())
    }

    fn prune(&mut self) {
        let mut total: i64 = self.segments.iter().map(Segment::length).sum();
        while self.segments.len() > 1 && total - self.segments[0].length() >= self.keep {
            let Some(old) = self.segments.pop_front() else {
                return;
            };
            total -= old.length();
            // A save may be reading it; Windows then removes it once that is done.
            let _ = std::fs::remove_file(&old.path);
        }
    }
}

struct Header {
    length: usize,
    kind: Kind,
    key: bool,
    time: i64,
    duration: i64,
    checked: [u8; CHECKED],
    sum: u32,
}

/// What [`SegmentReader::outline`] finds without reading the pictures themselves.
#[derive(Default)]
pub struct Outline {
    pub keyframes: Vec<i64>,
    pub end: Option<i64>,
}

/// Reads the packets of one file, stopping at the first damaged one.
pub struct SegmentReader {
    file: BufReader<File>,
    format: Format,
    left: u64,
}

impl SegmentReader {
    pub fn open(path: &Path) -> io::Result<Self> {
        let file = File::open(path)?;
        let size = file.metadata()?.len();
        let mut file = BufReader::with_capacity(WRITE_BUFFER, file);
        let mut head = [0u8; FILE_HEADER];
        file.read_exact(&mut head)?;
        if &head[..8] != MAGIC {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "not a buffer file",
            ));
        }
        let format = Format {
            width: u32_at(&head, 8),
            height: u32_at(&head, 12),
            fps: u32_at(&head, 16),
        };
        Ok(Self {
            file,
            format,
            left: size - FILE_HEADER as u64,
        })
    }

    pub fn format(&self) -> Format {
        self.format
    }

    /// Finds the keyframes, then goes back to the first packet.
    pub fn outline(&mut self) -> io::Result<Outline> {
        let mut outline = Outline::default();
        let size = self.left;
        while let Some(h) = self.header() {
            if h.kind == Kind::Video {
                if h.key {
                    outline.keyframes.push(h.time);
                }
                outline.end = outline.end.max(Some(h.time + h.duration));
            }
            self.file.seek_relative(h.length as i64)?;
            self.left -= h.length as u64;
        }
        io::Seek::seek(&mut self.file, io::SeekFrom::Start(FILE_HEADER as u64))?;
        self.left = size;
        Ok(outline)
    }

    fn header(&mut self) -> Option<Header> {
        if self.left < PACKET_HEADER as u64 {
            return None;
        }
        let mut raw = [0u8; PACKET_HEADER];
        self.file.read_exact(&mut raw).ok()?;
        self.left -= PACKET_HEADER as u64;
        let length = u32_at(&raw, 0) as usize;
        if length == 0 || length > MAX_PACKET || length as u64 > self.left || raw[4] > 1 {
            self.left = 0;
            return None;
        }
        let mut checked = [0u8; CHECKED];
        checked.copy_from_slice(&raw[..CHECKED]);
        Some(Header {
            length,
            kind: if raw[4] == 1 {
                Kind::Audio
            } else {
                Kind::Video
            },
            key: raw[5] != 0,
            time: i64_at(&raw, 8),
            duration: i64_at(&raw, 16),
            checked,
            sum: u32_at(&raw, CHECKED),
        })
    }
}

impl Iterator for SegmentReader {
    type Item = Packet;

    fn next(&mut self) -> Option<Packet> {
        let h = self.header()?;
        let mut data = vec![0; h.length];
        if self.file.read_exact(&mut data).is_err() || checksum(&h.checked, &data) != h.sum {
            self.left = 0;
            return None;
        }
        self.left -= h.length as u64;
        Some(Packet {
            kind: h.kind,
            time: h.time,
            duration: h.duration,
            key: h.key,
            data,
        })
    }
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().expect("4 bytes"))
}

fn i64_at(bytes: &[u8], at: usize) -> i64 {
    i64::from_le_bytes(bytes[at..at + 8].try_into().expect("8 bytes"))
}

/// `CRC[n][byte]` is what `byte` does to the sum with `n` more bytes after it, so eight bytes
/// can be looked up at once. A clip has hundreds of megabytes to check, while a game needs
/// the processor.
const CRC: [[u32; 256]; 8] = {
    let mut tables = [[0; 256]; 8];
    let mut i = 0;
    while i < 256 {
        let (mut value, mut bit) = (i as u32, 0);
        while bit < 8 {
            value = if value & 1 == 1 {
                0xEDB8_8320 ^ (value >> 1)
            } else {
                value >> 1
            };
            bit += 1;
        }
        tables[0][i] = value;
        i += 1;
    }
    let mut n = 1;
    while n < 8 {
        let mut i = 0;
        while i < 256 {
            let before = tables[n - 1][i];
            tables[n][i] = tables[0][(before & 0xFF) as usize] ^ (before >> 8);
            i += 1;
        }
        n += 1;
    }
    tables
};

fn checksum(head: &[u8], data: &[u8]) -> u32 {
    !add_to_sum(add_to_sum(!0, head), data)
}

fn add_to_sum(sum: u32, bytes: &[u8]) -> u32 {
    let (eights, rest) = bytes.as_chunks::<8>();
    let sum = eights.iter().fold(sum, |sum, eight| {
        let word = u64::from_le_bytes(*eight) ^ u64::from(sum);
        word.to_le_bytes()
            .iter()
            .zip(CRC.iter().rev())
            .fold(0, |sum, (byte, table)| sum ^ table[usize::from(*byte)])
    });
    rest.iter().fold(sum, |sum, byte| {
        CRC[0][((sum ^ u32::from(*byte)) & 0xFF) as usize] ^ (sum >> 8)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_checksum_is_the_usual_crc_32() {
        assert_eq!(checksum(b"", b"123456789"), 0xCBF4_3926);
        assert_eq!(checksum(b"1234", b"56789"), 0xCBF4_3926, "in two parts");
        let text = b"The quick brown fox jumps over the lazy dog";
        assert_eq!(checksum(text, b""), 0x414F_A339);
    }
}
