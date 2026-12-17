//! Windows' AAC encoder: 48 kHz stereo in, 192 kbit/s AAC-LC out.
//! Based on SlimFrames' `Aac` (MIT, Copyright (c) 2026 AgentNoobff).

use windows::Win32::Foundation::E_NOTIMPL;
use windows::Win32::Media::MediaFoundation::*;
use windows::core::{GUID, Result};

use super::encoder::{Activated, pull, take};
use crate::audio_clock::{CHANNELS, RATE};
use crate::packet::{Kind, Packet, TICKS_PER_SECOND};

/// Samples per packet.
pub const FRAME: usize = 1024;
/// How many samples late the decoded sound comes out, because of the encoder. Measured 0
/// with a click (`aac_delay`): Windows holds two packets back but adds no padding.
pub const DELAY: i64 = 0;
const BYTES_PER_SECOND: u32 = 192_000 / 8;

pub struct Aac {
    mft: IMFTransform,
    origin: i64,
    waiting: Vec<i16>,
    packets: i64,
    _activated: Activated,
}

impl Aac {
    /// `origin` is the time of the first sample that will be pushed.
    pub fn new(origin: i64) -> Result<Self> {
        let input = MFT_REGISTER_TYPE_INFO {
            guidMajorType: MFMediaType_Audio,
            guidSubtype: MFAudioFormat_PCM,
        };
        let output = MFT_REGISTER_TYPE_INFO {
            guidMajorType: MFMediaType_Audio,
            guidSubtype: MFAudioFormat_AAC,
        };
        unsafe {
            let (mut array, mut count) = (std::ptr::null_mut(), 0);
            let flags = MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_SORTANDFILTER;
            MFTEnumEx(
                MFT_CATEGORY_AUDIO_ENCODER,
                flags,
                Some(&input),
                Some(&output),
                &mut array,
                &mut count,
            )?;
            let activate = take(array, count).into_iter().next().ok_or(E_NOTIMPL)?;
            let mft: IMFTransform = activate.ActivateObject()?;
            let activated = Activated(activate);

            let aac = media_type(&MFAudioFormat_AAC)?;
            aac.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, BYTES_PER_SECOND)?;
            aac.SetUINT32(&MF_MT_AAC_PAYLOAD_TYPE, 0)?;
            mft.SetOutputType(0, &aac, 0)?;
            let pcm = media_type(&MFAudioFormat_PCM)?;
            pcm.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, CHANNELS as u32 * 2)?;
            pcm.SetUINT32(
                &MF_MT_AUDIO_AVG_BYTES_PER_SECOND,
                RATE as u32 * CHANNELS as u32 * 2,
            )?;
            mft.SetInputType(0, &pcm, 0)?;
            mft.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
            mft.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
            Ok(Self {
                mft,
                origin,
                waiting: Vec::new(),
                packets: 0,
                _activated: activated,
            })
        }
    }

    pub fn push(&mut self, samples: &[f32], out: &mut Vec<Packet>) -> Result<()> {
        self.waiting.extend(
            samples
                .iter()
                .map(|s| (s.clamp(-1.0, 1.0) * 32767.0) as i16),
        );
        let block = FRAME * CHANNELS;
        let whole = self.waiting.len() / block * block;
        for chunk in self.waiting[..whole].chunks(block) {
            feed(&self.mft, chunk)?;
            while let Some(packet) = pull(&self.mft, false, Kind::Audio)? {
                // Times come from the count, so rounding errors never add up.
                let time = self.origin + ticks(self.packets * FRAME as i64 - DELAY);
                let next = self.origin + ticks((self.packets + 1) * FRAME as i64 - DELAY);
                out.push(Packet {
                    time,
                    duration: next - time,
                    ..packet
                });
                self.packets += 1;
            }
        }
        self.waiting.drain(..whole);
        Ok(())
    }
}

fn ticks(samples: i64) -> i64 {
    samples * TICKS_PER_SECOND / RATE
}

fn feed(mft: &IMFTransform, chunk: &[i16]) -> Result<()> {
    let bytes = size_of_val(chunk);
    unsafe {
        let buffer = MFCreateMemoryBuffer(bytes as u32)?;
        let mut data = std::ptr::null_mut();
        buffer.Lock(&mut data, None, None)?;
        std::ptr::copy_nonoverlapping(chunk.as_ptr().cast(), data, bytes);
        buffer.Unlock()?;
        buffer.SetCurrentLength(bytes as u32)?;
        let sample = MFCreateSample()?;
        sample.AddBuffer(&buffer)?;
        sample.SetSampleTime(0)?;
        mft.ProcessInput(0, &sample, 0)
    }
}

fn media_type(subtype: &GUID) -> Result<IMFMediaType> {
    unsafe {
        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
        t.SetGUID(&MF_MT_SUBTYPE, subtype)?;
        t.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
        t.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, RATE as u32)?;
        t.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, CHANNELS as u32)?;
        Ok(t)
    }
}
