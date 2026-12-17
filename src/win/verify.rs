//! Opens a saved clip the way a player would and checks that it can be played.

use std::path::Path;

use windows::Win32::Foundation::E_FAIL;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::core::{GUID, HSTRING, Result};

use crate::packet::TICKS_PER_SECOND;

#[derive(Debug)]
pub struct Checked {
    /// Length of the clip in 100 ns units.
    pub length: i64,
    pub first_picture: bool,
    pub last_picture: bool,
    pub sound: bool,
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
        let first_picture = read(&reader, VIDEO)?;
        // A clip recorded without sound has no sound stream at all.
        let sound = reader.GetCurrentMediaType(AUDIO).is_ok() && read(&reader, AUDIO)?;
        let near_end = (length - TICKS_PER_SECOND / 2).max(0);
        reader.SetCurrentPosition(&GUID::zeroed(), &PROPVARIANT::from(near_end))?;
        let mut last_picture = false;
        while read(&reader, VIDEO)? {
            last_picture = true;
        }
        Ok(Checked {
            length,
            first_picture,
            last_picture,
            sound,
        })
    }
}

/// Reads one piece; false at the end of the clip.
fn read(reader: &IMFSourceReader, stream: u32) -> Result<bool> {
    loop {
        let (mut flags, mut sample) = (0, None);
        unsafe { reader.ReadSample(stream, 0, None, Some(&mut flags), None, Some(&mut sample))? };
        if flags & MF_SOURCE_READERF_ERROR.0 as u32 != 0 {
            return Err(E_FAIL.into());
        }
        if sample.is_some() {
            return Ok(true);
        }
        if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
            return Ok(false);
        }
    }
}
