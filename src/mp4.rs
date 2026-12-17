//! A small MP4 writer for one H.264 track and one AAC track (48 kHz stereo).
//!
//! Windows' own writer cannot store edit lists, which are what lets the sound start at
//! exactly the right moment relative to the first picture.

use std::fs::{File, OpenOptions};
use std::io::{self, BufWriter, Seek, SeekFrom, Write};
use std::path::Path;

use crate::buffer::Format;
use crate::packet::TICKS_PER_SECOND;

const VIDEO_SCALE: i64 = 90_000;
const AUDIO_SCALE: i64 = 48_000;
const MOVIE_SCALE: i64 = 1_000;
const AAC_FRAME: u32 = 1024;
/// AAC-LC, 48 kHz, stereo.
const AAC_CONFIG: [u8; 2] = [0x11, 0x90];
const IDENTITY: [u32; 9] = [0x10000, 0, 0, 0, 0x10000, 0, 0, 0, 0x4000_0000];

struct Sample {
    offset: u64,
    size: u32,
}

pub struct Mp4Writer {
    file: BufWriter<File>,
    at: u64,
    mdat: u64,
    start: i64,
    format: Format,
    parameters: (Vec<u8>, Vec<u8>),
    video: Vec<Sample>,
    /// Start of each picture in video time units.
    times: Vec<i64>,
    keys: Vec<u32>,
    audio: Vec<Sample>,
    first_audio: Option<i64>,
}

impl Mp4Writer {
    /// `start` is the time of the first picture; `parameters` are its SPS and PPS.
    pub fn create(
        path: &Path,
        format: Format,
        parameters: (Vec<u8>, Vec<u8>),
        start: i64,
    ) -> io::Result<Self> {
        let mut file = BufWriter::with_capacity(
            256 << 10,
            OpenOptions::new().write(true).create_new(true).open(path)?,
        );
        let ftyp = bx(b"ftyp", &[b"isom", &be(&[512]), b"isomiso2avc1mp41"]);
        file.write_all(&ftyp)?;
        let mdat = ftyp.len() as u64;
        // A 64-bit length, filled in at the end.
        file.write_all(&be(&[1]))?;
        file.write_all(b"mdat")?;
        file.write_all(&0u64.to_be_bytes())?;
        Ok(Self {
            file,
            at: mdat + 16,
            mdat,
            start,
            format,
            parameters,
            video: Vec::new(),
            times: Vec::new(),
            keys: Vec::new(),
            audio: Vec::new(),
            first_audio: None,
        })
    }

    pub fn video(&mut self, time: i64, key: bool, data: &[u8]) -> io::Result<()> {
        let sample = self.write(data)?;
        self.video.push(sample);
        self.times.push(scaled(time - self.start, VIDEO_SCALE));
        if key {
            self.keys.push(self.video.len() as u32);
        }
        Ok(())
    }

    pub fn audio(&mut self, time: i64, data: &[u8]) -> io::Result<()> {
        let sample = self.write(data)?;
        self.audio.push(sample);
        self.first_audio.get_or_insert(time);
        Ok(())
    }

    /// Writes the index. `end` is when the last picture stops being shown.
    pub fn finish(mut self, end: i64) -> io::Result<()> {
        let length = scaled(end - self.start, MOVIE_SCALE).max(1);
        let mut tracks = vec![self.video_track(end, length)];
        if let Some(first) = self.first_audio {
            tracks.push(self.audio_track(first, length));
        }
        let mvhd = full(
            b"mvhd",
            0,
            &[
                &be(&[
                    0,
                    0,
                    MOVIE_SCALE as u32,
                    length as u32,
                    0x10000,
                    0x0100_0000,
                    0,
                    0,
                ]),
                &be(&IDENTITY),
                &be(&[0, 0, 0, 0, 0, 0, tracks.len() as u32 + 1]),
            ],
        );
        self.file
            .write_all(&bx(b"moov", &[&mvhd, &tracks.concat()]))?;
        self.file.seek(SeekFrom::Start(self.mdat + 8))?;
        self.file.write_all(&(self.at - self.mdat).to_be_bytes())?;
        self.file.flush()?;
        self.file.get_ref().sync_all()
    }

    fn write(&mut self, data: &[u8]) -> io::Result<Sample> {
        self.file.write_all(data)?;
        let sample = Sample {
            offset: self.at,
            size: data.len() as u32,
        };
        self.at += data.len() as u64;
        Ok(sample)
    }

    fn video_track(&self, end: i64, length: i64) -> Vec<u8> {
        let (width, height) = (self.format.width, self.format.height);
        let end = scaled(end - self.start, VIDEO_SCALE);
        let next = self.times.iter().skip(1).chain(std::iter::once(&end));
        let durations: Vec<u32> = self
            .times
            .iter()
            .zip(next)
            .map(|(a, b)| (b - a).max(1) as u32)
            .collect();
        let total: u64 = durations.iter().map(|d| u64::from(*d)).sum();

        let (sps, pps) = &self.parameters;
        let avcc = bx(
            b"avcC",
            &[
                &[1, sps[1], sps[2], sps[3], 0xFF, 0xE1],
                &(sps.len() as u16).to_be_bytes(),
                sps,
                &[1],
                &(pps.len() as u16).to_be_bytes(),
                pps,
                // High profile also states the colour format: 4:2:0, 8 bits.
                if matches!(sps[1], 100 | 110 | 122 | 144) {
                    &[0xFD, 0xF8, 0xF8, 0]
                } else {
                    &[]
                },
            ],
        );
        let colour = bx(b"colr", &[b"nclx", &[0, 1, 0, 1, 0, 1, 0]]);
        let avc1 = bx(
            b"avc1",
            &[
                &[0, 0, 0, 0, 0, 0, 0, 1],
                &[0; 16],
                &be(&[(width << 16) | height, 0x48_0000, 0x48_0000, 0, 0x0001_0000]),
                &[0; 30],
                &[0, 0x18, 0xFF, 0xFF],
                &avcc,
                &colour,
            ],
        );
        let keys = full(
            b"stss",
            0,
            &[&be(&[self.keys.len() as u32]), &be(&self.keys)],
        );
        let media = Media {
            id: 1,
            scale: VIDEO_SCALE,
            total,
            handler: b"vide",
            length,
        };
        let edit = edits(&[(length, 0)]);
        media.track(
            (width, height),
            &edit,
            &avc1,
            &runs(&durations),
            &keys,
            &self.video,
        )
    }

    fn audio_track(&self, first: i64, length: i64) -> Vec<u8> {
        let descriptor = [
            &[0x03, 25, 0, 2, 0, 0x04, 17, 0x40, 0x15, 0, 0, 0][..],
            &be(&[192_000, 192_000]),
            &[0x05, 2],
            &AAC_CONFIG,
            &[0x06, 1, 2],
        ]
        .concat();
        let esds = full(b"esds", 0, &[&descriptor]);
        let mp4a = bx(
            b"mp4a",
            &[
                &[0, 0, 0, 0, 0, 0, 0, 1],
                &[0; 8],
                &be(&[(2 << 16) | 16, 0, (AUDIO_SCALE as u32) << 16]),
                &esds,
            ],
        );
        let count = self.audio.len() as u32;
        let total = u64::from(count) * u64::from(AAC_FRAME);
        // Sound that began before the first picture is skipped; a late start waits.
        let early = self.start - first;
        let edit = if early >= 0 {
            edits(&[(length, scaled(early, AUDIO_SCALE))])
        } else {
            let wait = scaled(-early, MOVIE_SCALE);
            edits(&[(wait, -1), ((length - wait).max(1), 0)])
        };
        let media = Media {
            id: 2,
            scale: AUDIO_SCALE,
            total,
            handler: b"soun",
            length,
        };
        media.track(
            (0, 0),
            &edit,
            &mp4a,
            &be(&[1, count, AAC_FRAME]),
            &[],
            &self.audio,
        )
    }
}

struct Media {
    id: u32,
    scale: i64,
    total: u64,
    handler: &'static [u8; 4],
    length: i64,
}

impl Media {
    fn track(
        &self,
        size: (u32, u32),
        edit: &[u8],
        entry: &[u8],
        durations: &[u8],
        keys: &[u8],
        samples: &[Sample],
    ) -> Vec<u8> {
        let sound = self.handler == b"soun";
        let volume = if sound { 0x0100_0000 } else { 0 };
        let tkhd = full(
            b"tkhd",
            3,
            &[
                &be(&[0, 0, self.id, 0, self.length as u32, 0, 0, 0, volume]),
                &be(&IDENTITY),
                &be(&[size.0 << 16, size.1 << 16]),
            ],
        );
        let times = [0u64.to_be_bytes(), 0u64.to_be_bytes()].concat();
        let mut mdhd = full(
            b"mdhd",
            0,
            &[
                &times,
                &be(&[self.scale as u32]),
                &self.total.to_be_bytes(),
                &be(&[0x55C4_0000]),
            ],
        );
        mdhd[8] = 1; // Version 1: 64-bit times.
        let name: &[u8] = if sound { b"Sound\0" } else { b"Video\0" };
        let hdlr = full(b"hdlr", 0, &[&be(&[0]), self.handler, &[0; 12], name]);
        let head = if sound {
            full(b"smhd", 0, &[&[0; 4]])
        } else {
            full(b"vmhd", 1, &[&[0; 8]])
        };
        let dinf = bx(
            b"dinf",
            &[&full(b"dref", 0, &[&be(&[1]), &full(b"url ", 1, &[])])],
        );
        let count = samples.len() as u32;
        let sizes: Vec<u32> = samples.iter().map(|s| s.size).collect();
        let offsets: Vec<u8> = samples
            .iter()
            .flat_map(|s| s.offset.to_be_bytes())
            .collect();
        let stbl = bx(
            b"stbl",
            &[
                &full(b"stsd", 0, &[&be(&[1]), entry]),
                &full(b"stts", 0, &[durations]),
                keys,
                &full(b"stsc", 0, &[&be(&[1, 1, 1, 1])]),
                &full(b"stsz", 0, &[&be(&[0, count]), &be(&sizes)]),
                &full(b"co64", 0, &[&be(&[count]), &offsets]),
            ],
        );
        let minf = bx(b"minf", &[&head, &dinf, &stbl]);
        bx(
            b"trak",
            &[&tkhd, edit, &bx(b"mdia", &[&mdhd, &hdlr, &minf])],
        )
    }
}

fn scaled(ticks: i64, scale: i64) -> i64 {
    ((i128::from(ticks) * i128::from(scale) + i128::from(TICKS_PER_SECOND / 2))
        / i128::from(TICKS_PER_SECOND)) as i64
}

fn be(values: &[u32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_be_bytes()).collect()
}

fn bx(kind: &[u8; 4], parts: &[&[u8]]) -> Vec<u8> {
    let size = 8 + parts.iter().map(|p| p.len()).sum::<usize>();
    let mut out = Vec::with_capacity(size);
    out.extend_from_slice(&(size as u32).to_be_bytes());
    out.extend_from_slice(kind);
    parts.iter().for_each(|p| out.extend_from_slice(p));
    out
}

fn full(kind: &[u8; 4], flags: u32, parts: &[&[u8]]) -> Vec<u8> {
    bx(kind, &[&be(&[flags]), &parts.concat()])
}

/// Each edit is its length in movie time and where it starts in the track (-1: nothing).
fn edits(list: &[(i64, i64)]) -> Vec<u8> {
    let entries: Vec<u8> = list
        .iter()
        .flat_map(|(len, from)| be(&[*len as u32, *from as i32 as u32, 0x10000]))
        .collect();
    bx(
        b"edts",
        &[&full(b"elst", 0, &[&be(&[list.len() as u32]), &entries])],
    )
}

/// Sample durations in run-length form, as `stts` wants them.
fn runs(durations: &[u32]) -> Vec<u8> {
    let mut list: Vec<(u32, u32)> = Vec::new();
    for d in durations {
        match list.last_mut() {
            Some((count, value)) if value == d => *count += 1,
            _ => list.push((1, *d)),
        }
    }
    let entries: Vec<u8> = list
        .iter()
        .flat_map(|(count, value)| be(&[*count, *value]))
        .collect();
    [be(&[list.len() as u32]), entries].concat()
}
