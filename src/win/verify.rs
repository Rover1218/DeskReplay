//! Opens a saved clip the way a player would and checks that it can be played.

use std::path::Path;

use windows::Win32::Foundation::E_FAIL;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::core::{GUID, HSTRING, Result};

use crate::packet::TICKS_PER_SECOND;
use crate::picture::{Nv12, Picture};

/// Wide enough for the badge at the largest text size, yet under 1 MB.
const PICTURE_WIDTH: usize = 320;

#[derive(Debug)]
pub struct Checked {
    /// Length of the clip in 100 ns units.
    pub length: i64,
    pub first_picture: bool,
    pub last_picture: bool,
    pub sound: bool,
    /// The last picture, small.
    pub picture: Option<Picture>,
}

const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
const AUDIO: u32 = MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32;
const FILE: u32 = MF_SOURCE_READER_MEDIASOURCE.0 as u32;

pub fn check(path: &Path) -> Result<Checked> {
    unsafe {
        let reader = MFCreateSourceReaderFromURL(&HSTRING::from(path), None)?;
        let decoded = MFCreateMediaType()?;
        decoded.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        decoded.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)?;
        reader.SetCurrentMediaType(VIDEO, None, &decoded)?;
        let length =
            u64::try_from(&reader.GetPresentationAttribute(FILE, &MF_PD_DURATION)?)? as i64;
        let first_picture = read(&reader, VIDEO)?.is_some();
        // A clip recorded without sound has no sound stream at all.
        let sound = reader.GetCurrentMediaType(AUDIO).is_ok() && read(&reader, AUDIO)?.is_some();
        let near_end = (length - TICKS_PER_SECOND / 2).max(0);
        reader.SetCurrentPosition(&GUID::zeroed(), &PROPVARIANT::from(near_end))?;
        let mut last = None;
        while let Some(sample) = read(&reader, VIDEO)? {
            last = Some(sample);
        }
        Ok(Checked {
            length,
            first_picture,
            last_picture: last.is_some(),
            sound,
            // Only for show, so a clip without one is still a good clip.
            picture: last.and_then(|sample| small(&reader, &sample).ok().flatten()),
        })
    }
}

/// A small copy of a decoded picture.
fn small(reader: &IMFSourceReader, sample: &IMFSample) -> Result<Option<Picture>> {
    unsafe {
        let kind = reader.GetCurrentMediaType(VIDEO)?;
        let packed = kind.GetUINT64(&MF_MT_FRAME_SIZE)?;
        let (width, rows) = ((packed >> 32) as usize, (packed & 0xFFFF_FFFF) as usize);
        let stride = kind
            .GetUINT32(&MF_MT_DEFAULT_STRIDE)
            .map_or(width, |s| s as usize);
        let buffer = sample.ConvertToContiguousBuffer()?;
        let (mut data, mut length) = (std::ptr::null_mut(), 0);
        buffer.Lock(&mut data, None, Some(&mut length))?;
        // SAFETY: Lock gave `length` readable bytes at `data`, until Unlock below.
        let data = std::slice::from_raw_parts(data, length as usize);
        let picture = Picture::from_video(
            &Nv12 {
                data,
                stride,
                rows,
                size: shown(&kind).unwrap_or((width, rows)),
            },
            PICTURE_WIDTH,
        );
        buffer.Unlock()?;
        Ok(picture)
    }
}

/// The part of the decoder's pictures that is meant to be seen: it makes 1088 rows for 1080.
fn shown(kind: &IMFMediaType) -> Option<(usize, usize)> {
    let mut area = [0u8; size_of::<MFVideoArea>()];
    unsafe { kind.GetBlob(&MF_MT_MINIMUM_DISPLAY_APERTURE, &mut area, None) }.ok()?;
    // Two offsets of 4 bytes each, then the width and the height.
    let number = |at: usize| {
        let bytes = area.get(at..at + 4)?.try_into().ok()?;
        usize::try_from(i32::from_le_bytes(bytes)).ok()
    };
    Some((number(8)?, number(12)?))
}

/// Reads one piece; none at the end of the clip.
fn read(reader: &IMFSourceReader, stream: u32) -> Result<Option<IMFSample>> {
    loop {
        let (mut flags, mut sample) = (0, None);
        unsafe { reader.ReadSample(stream, 0, None, Some(&mut flags), None, Some(&mut sample))? };
        if flags & MF_SOURCE_READERF_ERROR.0 as u32 != 0 {
            return Err(E_FAIL.into());
        }
        if sample.is_some() {
            return Ok(sample);
        }
        if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
            return Ok(None);
        }
    }
}
