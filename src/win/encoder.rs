//! H.264 on the graphics chip, through Media Foundation.
//! Parts are based on SlimFrames' `mf.rs` (MIT, Copyright (c) 2026 AgentNoobff).

use std::mem::ManuallyDrop;

use windows::Win32::Foundation::{E_FAIL, E_NOTIMPL, LUID};
use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Variant::VARIANT;
use windows::core::{Error, GUID, Interface, PWSTR, Result};

use super::gpu::Gpu;
use crate::packet::{Kind, Packet, TICKS_PER_SECOND};

#[derive(Clone, Copy, Debug)]
pub struct Settings {
    pub size: (u32, u32),
    pub fps: u32,
    pub bitrate: u32,
    /// Give each picture back at once. Some Intel drivers are slower this way.
    pub low_delay: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    NeedInput,
    HaveOutput,
    /// The answer to [`Encoder::no_more`]: nothing is left inside.
    Finished,
    Other,
}

/// Shuts the encoder down when dropped; otherwise it keeps its graphics memory.
pub(super) struct Activated(pub IMFActivate);

impl Drop for Activated {
    fn drop(&mut self) {
        let _ = unsafe { self.0.ShutdownObject() };
    }
}

pub struct Encoder {
    mft: IMFTransform,
    control: ICodecAPI,
    provides_samples: bool,
    frame: i64,
    pub name: String,
    _manager: IMFDXGIDeviceManager,
    _activated: Activated,
}

fn pair(high: u32, low: u32) -> u64 {
    (u64::from(high) << 32) | u64::from(low)
}

impl Encoder {
    pub fn new(gpu: &Gpu, settings: Settings) -> Result<Self> {
        let mut last = E_NOTIMPL.into();
        for activate in hardware_encoders(gpu)? {
            match Self::open(gpu, activate, settings) {
                Ok(encoder) => return Ok(encoder),
                Err(e) => last = e,
            }
        }
        Err(last)
    }

    fn open(gpu: &Gpu, activate: IMFActivate, settings: Settings) -> Result<Self> {
        let name = friendly_name(&activate);
        let at = |step: &'static str| {
            let name = name.clone();
            move |e: Error| Error::new(e.code(), format!("{name}, {step}: {}", e.message()))
        };
        unsafe {
            let mft: IMFTransform = activate.ActivateObject().map_err(at("starting"))?;
            let activated = Activated(activate);
            mft.GetAttributes()?
                .SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1)
                .map_err(at("unlocking"))?;

            let (mut token, mut manager) = (0, None);
            MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
            let manager: IMFDXGIDeviceManager = manager.ok_or(E_FAIL)?;
            manager.ResetDevice(&gpu.device, token)?;
            let raw = manager.as_raw() as usize;
            mft.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, raw)
                .map_err(at("graphics device"))?;

            let control: ICodecAPI = mft.cast()?;
            set_types(&mft, settings).map_err(at("formats"))?;
            tune(&control, settings);

            let flags = mft.GetOutputStreamInfo(0)?.dwFlags;
            mft.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)
                .map_err(at("begin"))?;
            mft.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)
                .map_err(at("start"))?;
            Ok(Self {
                mft,
                control,
                provides_samples: flags & MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32 != 0,
                frame: TICKS_PER_SECOND / i64::from(settings.fps),
                name,
                _manager: manager,
                _activated: activated,
            })
        }
    }

    pub fn events(&self) -> Result<IMFMediaEventGenerator> {
        self.mft.cast()
    }

    /// Only after an [`Event::NeedInput`].
    pub fn push(&self, picture: &ID3D11Texture2D, time: i64, key: bool) -> Result<()> {
        unsafe {
            if key {
                self.control
                    .SetValue(&CODECAPI_AVEncVideoForceKeyFrame, &VARIANT::from(1u32))?;
            }
            let buffer = MFCreateDXGISurfaceBuffer(&ID3D11Texture2D::IID, picture, 0, false)?;
            buffer.SetCurrentLength(buffer.cast::<IMF2DBuffer>()?.GetContiguousLength()?)?;
            let sample = MFCreateSample()?;
            sample.AddBuffer(&buffer)?;
            sample.SetSampleTime(time)?;
            sample.SetSampleDuration(self.frame)?;
            self.mft.ProcessInput(0, &sample, 0)
        }
    }

    /// The stream settings (SPS and PPS) as the encoder announces them, beside the video.
    pub fn announced_settings(&self) -> Option<Vec<u8>> {
        unsafe {
            let output = self.mft.GetOutputCurrentType(0).ok()?;
            let size = output.GetBlobSize(&MF_MT_MPEG_SEQUENCE_HEADER).ok()?;
            let mut settings = vec![0; size as usize];
            output
                .GetBlob(&MF_MT_MPEG_SEQUENCE_HEADER, &mut settings, None)
                .ok()?;
            Some(settings)
        }
    }

    /// Tells the encoder that no more pictures come. It gives back the ones it holds, then
    /// sends [`Event::Finished`].
    pub fn no_more(&self) -> Result<()> {
        unsafe {
            self.mft
                .ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0)?;
            self.mft.ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN, 0)
        }
    }

    /// Only after [`Event::Finished`]: lets go of what it needed for encoding.
    pub fn end(&self) -> Result<()> {
        unsafe { self.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_END_STREAMING, 0) }
    }

    /// Only after an [`Event::HaveOutput`].
    pub fn pull(&self) -> Result<Option<Packet>> {
        pull(&self.mft, self.provides_samples, Kind::Video)
    }
}

/// An encoder may refuse a setting it does not know; its default then stays.
fn tune(control: &ICodecAPI, s: Settings) {
    let set = |key: &GUID, value: VARIANT| {
        let _ = unsafe { control.SetValue(key, &value) };
    };
    let variable_rate = eAVEncCommonRateControlMode_UnconstrainedVBR.0 as u32;
    set(
        &CODECAPI_AVEncCommonRateControlMode,
        VARIANT::from(variable_rate),
    );
    set(&CODECAPI_AVEncCommonMeanBitRate, VARIANT::from(s.bitrate));
    set(&CODECAPI_AVEncMPVDefaultBPictureCount, VARIANT::from(0u32));
    // Keyframes are forced by time, so the encoder's own count must not interfere.
    set(&CODECAPI_AVEncMPVGOPSize, VARIANT::from(s.fps * 10));
    set(&CODECAPI_AVLowLatencyMode, VARIANT::from(s.low_delay));
}

fn set_types(mft: &IMFTransform, s: Settings) -> Result<()> {
    unsafe {
        let out = MFCreateMediaType()?;
        out.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        out.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264)?;
        out.SetUINT32(&MF_MT_AVG_BITRATE, s.bitrate)?;
        out.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_High.0 as u32)?;
        describe(&out, s)?;
        mft.SetOutputType(0, &out, 0)?;

        let input = (0..)
            .map_while(|i| mft.GetInputAvailableType(0, i).ok())
            .find(|t| {
                t.GetGUID(&MF_MT_SUBTYPE)
                    .is_ok_and(|g| g == MFVideoFormat_NV12)
            })
            .ok_or(E_NOTIMPL)?;
        describe(&input, s)?;
        mft.SetInputType(0, &input, 0)
    }
}

fn describe(t: &IMFMediaType, s: Settings) -> Result<()> {
    unsafe {
        t.SetUINT64(&MF_MT_FRAME_SIZE, pair(s.size.0, s.size.1))?;
        t.SetUINT64(&MF_MT_FRAME_RATE, pair(s.fps, 1))?;
        t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pair(1, 1))?;
        t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        t.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32)?;
        t.SetUINT32(&MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0 as u32)?;
        t.SetUINT32(&MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709.0 as u32)?;
        t.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32)
    }
}

/// Waits for the encoder's next event. Fails once the encoder is shut down.
pub fn next_event(events: &IMFMediaEventGenerator) -> Result<Event> {
    let kind = unsafe {
        let event = events.GetEvent(MF_EVENT_FLAG_NONE)?;
        event.GetStatus()?.ok()?;
        event.GetType()? as i32
    };
    if kind == METransformNeedInput.0 {
        Ok(Event::NeedInput)
    } else if kind == METransformHaveOutput.0 {
        Ok(Event::HaveOutput)
    } else if kind == METransformDrainComplete.0 {
        Ok(Event::Finished)
    } else if kind == MEError.0 {
        Err(E_FAIL.into())
    } else {
        Ok(Event::Other)
    }
}

fn hardware_encoders(gpu: &Gpu) -> Result<Vec<IMFActivate>> {
    let luid = unsafe { gpu.adapter.GetDesc1()?.AdapterLuid };
    encoders_on(luid)
}

/// The names of the H.264 hardware encoders of one graphics chip.
pub fn hardware_encoder_names(luid: LUID) -> Vec<String> {
    encoders_on(luid)
        .unwrap_or_default()
        .iter()
        .map(friendly_name)
        .collect()
}

fn encoders_on(luid: LUID) -> Result<Vec<IMFActivate>> {
    let input = MFT_REGISTER_TYPE_INFO {
        guidMajorType: MFMediaType_Video,
        guidSubtype: MFVideoFormat_NV12,
    };
    let output = MFT_REGISTER_TYPE_INFO {
        guidMajorType: MFMediaType_Video,
        guidSubtype: MFVideoFormat_H264,
    };
    unsafe {
        let mut attributes = None;
        MFCreateAttributes(&mut attributes, 1)?;
        let attributes: IMFAttributes = attributes.ok_or(E_FAIL)?;
        let bytes = std::slice::from_raw_parts((&raw const luid).cast(), size_of_val(&luid));
        attributes.SetBlob(&MFT_ENUM_ADAPTER_LUID, bytes)?;
        let (mut array, mut count) = (std::ptr::null_mut(), 0);
        MFTEnum2(
            MFT_CATEGORY_VIDEO_ENCODER,
            MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER,
            Some(&input),
            Some(&output),
            &attributes,
            &mut array,
            &mut count,
        )?;
        Ok(take(array, count))
    }
}

/// Takes over a list that Windows allocated.
///
/// # Safety
/// `array` and `count` must come straight from a Media Foundation listing call.
pub(super) unsafe fn take(array: *mut Option<IMFActivate>, count: u32) -> Vec<IMFActivate> {
    if array.is_null() {
        return Vec::new();
    }
    unsafe {
        let items = std::slice::from_raw_parts_mut(array, count as usize);
        let list = items.iter_mut().filter_map(Option::take).collect();
        CoTaskMemFree(Some(array.cast()));
        list
    }
}

fn friendly_name(activate: &IMFActivate) -> String {
    unsafe {
        let (mut text, mut len) = (PWSTR::null(), 0);
        if activate
            .GetAllocatedString(&MFT_FRIENDLY_NAME_Attribute, &mut text, &mut len)
            .is_err()
        {
            return "unnamed encoder".into();
        }
        let name = text.to_string().unwrap_or_default();
        CoTaskMemFree(Some(text.0.cast()));
        name
    }
}

/// Takes one finished packet out of an encoder, if there is one.
pub(super) fn pull(
    mft: &IMFTransform,
    provides_samples: bool,
    kind: Kind,
) -> Result<Option<Packet>> {
    unsafe {
        let sample = if provides_samples {
            None
        } else {
            let sample = MFCreateSample()?;
            sample.AddBuffer(&MFCreateMemoryBuffer(
                mft.GetOutputStreamInfo(0)?.cbSize.max(1),
            )?)?;
            Some(sample)
        };
        let mut output = [MFT_OUTPUT_DATA_BUFFER {
            pSample: ManuallyDrop::new(sample),
            ..Default::default()
        }];
        let mut status = 0;
        let result = mft.ProcessOutput(0, &mut output, &mut status);
        let sample = ManuallyDrop::take(&mut output[0].pSample);
        ManuallyDrop::drop(&mut output[0].pEvents);
        match result {
            Ok(()) => sample.map(|s| to_packet(&s, kind)).transpose(),
            Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => Ok(None),
            Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
                mft.SetOutputType(0, &mft.GetOutputAvailableType(0, 0)?, 0)?;
                Ok(None)
            }
            Err(e) => Err(e),
        }
    }
}

fn to_packet(sample: &IMFSample, kind: Kind) -> Result<Packet> {
    unsafe {
        let buffer = sample.ConvertToContiguousBuffer()?;
        let (mut start, mut len) = (std::ptr::null_mut(), 0);
        buffer.Lock(&mut start, None, Some(&mut len))?;
        let data = std::slice::from_raw_parts(start, len as usize).to_vec();
        buffer.Unlock()?;
        Ok(Packet {
            kind,
            time: sample.GetSampleTime()?,
            duration: sample.GetSampleDuration().unwrap_or(0),
            key: kind == Kind::Audio
                || sample.GetUINT32(&MFSampleExtension_CleanPoint).unwrap_or(0) != 0,
            data,
        })
    }
}
