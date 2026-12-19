//! Saves the end of the buffer as an MP4, without encoding anything again.

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

use crate::buffer::{Format, Outline, SegmentReader};
use crate::h264;
use crate::mp4::Mp4Writer;
use crate::packet::{Kind, Packet, TICKS_PER_SECOND};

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

/// With less than this recorded since the last clip there is nothing worth another one: the
/// hotkey was pressed twice, or nothing is recorded now.
const LEAST_NEW: i64 = 2 * TICKS_PER_SECOND;

/// Whether a recording that reaches `end` has enough in it that the last clip, which ended
/// at `after`, does not.
pub fn has_news(after: Option<i64>, end: i64) -> bool {
    after.is_none_or(|after| end - after >= LEAST_NEW)
}

/// Where the last clip counts as having ended after one failed: the clip before the failed
/// one ended at `before`. Clips saved since are then saved once more, which is better than
/// losing the part that failed.
pub fn after_failure(saved_until: Option<i64>, before: Option<i64>) -> Option<i64> {
    Some(saved_until?.min(before?))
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
    save_joined(&[files.to_vec()], ticks, None, out)
}

/// Like [`save_last`], over stretches recorded one after another, oldest first, such as
/// before and after recording moved to the other graphics chip. Each stretch is used until
/// the first keyframe of the next one. A stretch with another picture size than the newest
/// is left out, with everything before it.
///
/// Nothing from before `after`, where the last clip ended, is saved again, but for the part
/// of a second back to the keyframe there.
pub fn save_joined(
    stretches: &[Vec<PathBuf>],
    ticks: i64,
    after: Option<i64>,
    out: &Path,
) -> Result<Saved, SaveError> {
    if out.exists() {
        return Err(SaveError::Exists(out.into()));
    }
    let parts = open_parts(stretches)?;
    let cut = choose(&parts, ticks, after).ok_or(SaveError::Empty)?;

    let part = out.with_extension("part");
    let result = export(parts, cut, &part);
    if let Err(e) = result.and_then(|()| Ok(std::fs::rename(&part, out)?)) {
        let _ = std::fs::remove_file(&part);
        return Err(e);
    }
    Ok(cut)
}

/// One stretch of recording, opened.
struct Part {
    readers: Vec<SegmentReader>,
    outlines: Vec<Outline>,
    /// Its first keyframe: what came before belongs to the stretch before.
    from: i64,
    /// The next stretch's first keyframe: what comes after belongs to that one.
    until: i64,
}

impl Part {
    fn holds(&self, time: i64) -> bool {
        (self.from..self.until).contains(&time)
    }
}

fn open_parts(stretches: &[Vec<PathBuf>]) -> io::Result<Vec<Part>> {
    let mut found: Vec<(Format, Part)> = Vec::new();
    for files in stretches {
        // Opened first: an open file stays readable even if the recorder deletes it.
        let mut readers: Vec<SegmentReader> = files
            .iter()
            .filter_map(|f| SegmentReader::open(f).ok())
            .collect();
        let outlines = readers
            .iter_mut()
            .map(SegmentReader::outline)
            .collect::<io::Result<Vec<_>>>()?;
        let first_key = outlines.iter().flat_map(|o| o.keyframes.iter()).min();
        let (Some(&from), Some(reader)) = (first_key, readers.first()) else {
            continue;
        };
        let format = reader.format();
        let part = Part {
            readers,
            outlines,
            from,
            until: i64::MAX,
        };
        found.push((format, part));
    }
    let newest = found.last().map(|(format, _)| *format);
    let other_size = found
        .iter()
        .rposition(|(format, _)| Some(*format) != newest);
    let mut parts: Vec<Part> = found
        .into_iter()
        .skip(other_size.map_or(0, |i| i + 1))
        .map(|(_, part)| part)
        .collect();
    for i in 1..parts.len() {
        parts[i - 1].until = parts[i].from;
    }
    if let Some(first) = parts.first_mut() {
        // Sound stored just before the first keyframe still belongs to the clip.
        first.from = i64::MIN;
    }
    Ok(parts)
}

fn choose(parts: &[Part], ticks: i64, after: Option<i64>) -> Option<Saved> {
    let end = parts
        .iter()
        .flat_map(|p| {
            p.outlines
                .iter()
                .filter_map(|o| o.end.map(|e| e.min(p.until)))
        })
        .max()?;
    let keys = || {
        parts.iter().flat_map(|p| {
            p.outlines
                .iter()
                .flat_map(|o| o.keyframes.iter().copied())
                .filter(|k| p.holds(*k))
        })
    };
    let wanted = after.map_or(end - ticks, |after| after.max(end - ticks));
    let start = keys()
        .filter(|k| *k <= wanted)
        .max()
        .or_else(|| keys().min())?;
    Some(Saved { start, end })
}

fn export(parts: Vec<Part>, cut: Saved, path: &Path) -> Result<(), SaveError> {
    // Each chip's encoder chooses its own settings, so a clip that spans two keeps them in
    // every keyframe.
    let joined = parts.iter().filter(|p| p.until > cut.start).count() > 1;
    let mut clip = ClipWriter::new(path, joined);
    for part in parts {
        for (reader, outline) in part.readers.into_iter().zip(&part.outlines) {
            if outline.end.is_none_or(|end| end <= cut.start - SOUND_LEAD) {
                continue;
            }
            let format = reader.format();
            for packet in reader {
                if packet.end() <= cut.start || packet.time >= cut.end.min(part.until) {
                    continue;
                }
                match packet.kind {
                    Kind::Video if packet.time >= cut.start && packet.time >= part.from => {
                        clip.video(&packet, format)?;
                    }
                    Kind::Video => {}
                    Kind::Audio => clip.audio(packet)?,
                }
            }
        }
    }
    clip.finish(cut.end)
}

/// Puts packets into the MP4 in the order they come, from one stretch after another.
struct ClipWriter<'a> {
    path: &'a Path,
    joined: bool,
    writer: Option<Mp4Writer>,
    /// Sound that overlaps the first picture but was stored just before it.
    waiting: Vec<(i64, Vec<u8>)>,
    picture: Vec<u8>,
    /// Where the sound so far ends.
    sound_end: Option<i64>,
}

impl<'a> ClipWriter<'a> {
    fn new(path: &'a Path, joined: bool) -> Self {
        Self {
            path,
            joined,
            writer: None,
            waiting: Vec::new(),
            picture: Vec::new(),
            sound_end: None,
        }
    }

    fn video(&mut self, packet: &Packet, format: Format) -> Result<(), SaveError> {
        h264::for_mp4(&packet.data, self.joined, &mut self.picture);
        if let Some(writer) = &mut self.writer {
            return Ok(writer.video(packet.time, packet.key, &self.picture)?);
        }
        let parameters = h264::parameters(&packet.data).ok_or(SaveError::Empty)?;
        let mut writer = Mp4Writer::create(self.path, format, parameters, packet.time)?;
        writer.video(packet.time, packet.key, &self.picture)?;
        for (time, data) in self.waiting.drain(..) {
            writer.audio(time, &data)?;
        }
        self.writer = Some(writer);
        Ok(())
    }

    fn audio(&mut self, packet: Packet) -> Result<(), SaveError> {
        // Where two stretches meet, both have sound. Sound packets have a fixed length, so
        // the closest join is within half a packet of where the sound before ends.
        if self
            .sound_end
            .is_some_and(|end| packet.time < end - packet.duration / 2)
        {
            return Ok(());
        }
        self.sound_end = Some(packet.end());
        match &mut self.writer {
            Some(writer) => Ok(writer.audio(packet.time, &packet.data)?),
            None => {
                self.waiting.push((packet.time, packet.data));
                Ok(())
            }
        }
    }

    fn finish(self, end: i64) -> Result<(), SaveError> {
        Ok(self.writer.ok_or(SaveError::Empty)?.finish(end)?)
    }
}
