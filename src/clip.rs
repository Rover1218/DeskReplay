//! Saves the end of the buffer as an MP4, without encoding anything again.

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

use crate::buffer::{Outline, SegmentReader};
use crate::h264;
use crate::mp4::Mp4Writer;
use crate::packet::{Kind, TICKS_PER_SECOND};

/// Pictures take longer to encode than sound, so sound can sit in the file before the one
/// with its picture.
const SOUND_LEAD: i64 = 2 * TICKS_PER_SECOND;

#[derive(Debug)]
pub enum SaveError {
    /// Nothing usable has been recorded yet.
    Empty,
    /// A file with that name is already there.
    Exists(PathBuf),
    Io(io::Error),
}

impl fmt::Display for SaveError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Self::Empty => write!(f, "nothing has been recorded yet"),
            Self::Exists(path) => write!(f, "{} already exists", path.display()),
            Self::Io(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for SaveError {}

impl From<io::Error> for SaveError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

/// The recorded time a clip covers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Saved {
    pub start: i64,
    pub end: i64,
}

/// Saves the last `ticks` of one stretch of recording as `out`. The clip starts at a
/// keyframe, so it can be up to a second longer.
pub fn save_last(files: &[PathBuf], ticks: i64, out: &Path) -> Result<Saved, SaveError> {
    if out.exists() {
        return Err(SaveError::Exists(out.into()));
    }
    // Opened first: an open file stays readable even if the recorder deletes it.
    let mut readers: Vec<SegmentReader> = files
        .iter()
        .filter_map(|f| SegmentReader::open(f).ok())
        .collect();
    let outlines = readers
        .iter_mut()
        .map(SegmentReader::outline)
        .collect::<io::Result<Vec<_>>>()?;
    let cut = choose(&outlines, ticks).ok_or(SaveError::Empty)?;

    let part = out.with_extension("part");
    let result = export(readers, &outlines, cut, &part);
    if let Err(e) = result.and_then(|()| Ok(std::fs::rename(&part, out)?)) {
        let _ = std::fs::remove_file(&part);
        return Err(e);
    }
    Ok(cut)
}

fn choose(outlines: &[Outline], ticks: i64) -> Option<Saved> {
    let end = outlines.iter().filter_map(|o| o.end).max()?;
    let keys = || outlines.iter().flat_map(|o| o.keyframes.iter().copied());
    let start = keys()
        .filter(|k| *k <= end - ticks)
        .max()
        .or_else(|| keys().min())?;
    Some(Saved { start, end })
}

fn export(
    readers: Vec<SegmentReader>,
    outlines: &[Outline],
    cut: Saved,
    path: &Path,
) -> Result<(), SaveError> {
    let mut writer: Option<Mp4Writer> = None;
    // Sound that overlaps the first picture but was stored just before it.
    let mut waiting: Vec<(i64, Vec<u8>)> = Vec::new();
    let mut picture = Vec::new();
    for (reader, outline) in readers.into_iter().zip(outlines) {
        if outline.end.is_none_or(|end| end <= cut.start - SOUND_LEAD) {
            continue;
        }
        let format = reader.format();
        for packet in reader {
            if packet.end() <= cut.start || packet.time >= cut.end {
                continue;
            }
            match (packet.kind, &mut writer) {
                (Kind::Video, None) => {
                    if packet.time < cut.start {
                        continue;
                    }
                    let parameters = h264::parameters(&packet.data).ok_or(SaveError::Empty)?;
                    let mut new = Mp4Writer::create(path, format, parameters, packet.time)?;
                    h264::for_mp4(&packet.data, &mut picture);
                    new.video(packet.time, packet.key, &picture)?;
                    for (time, data) in waiting.drain(..) {
                        new.audio(time, &data)?;
                    }
                    writer = Some(new);
                }
                (Kind::Video, Some(w)) => {
                    h264::for_mp4(&packet.data, &mut picture);
                    w.video(packet.time, packet.key, &picture)?;
                }
                (Kind::Audio, None) => waiting.push((packet.time, packet.data)),
                (Kind::Audio, Some(w)) => w.audio(packet.time, &packet.data)?,
            }
        }
    }
    Ok(writer.ok_or(SaveError::Empty)?.finish(cut.end)?)
}
