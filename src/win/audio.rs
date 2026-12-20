//! Records what the PC plays and, if wanted, a microphone, mixed into one gap-free track.
//! A device that disappears is replaced by silence and opened again when it comes back.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Media::Audio::*;
use windows::Win32::Media::Multimedia::WAVE_FORMAT_IEEE_FLOAT;
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree, STGM_READ};
use windows::Win32::System::Threading::{CreateEventW, WaitForMultipleObjects};
use windows::core::{BSTR, HSTRING, Result};

use super::now;
use crate::audio_clock::{AudioClock, CHANNELS, RATE};
use crate::mixer::{Mixer, Volumes};
use crate::packet::TICKS_PER_SECOND;
use crate::voice::Cleaner;

/// How long to wait for late sound before writing silence instead (100 ns units).
const PATIENCE: i64 = 2_000_000;
const DEVICE_BUFFER: i64 = 2_000_000;
const WAKE_AT_LEAST_EVERY_MS: u32 = 50;
/// How often to look for a device that went away, or a new default speaker.
const RECHECK: i64 = 2 * TICKS_PER_SECOND;

#[derive(Clone, Debug)]
pub struct SoundOptions {
    pub system: bool,
    pub mic: bool,
    /// `None` is the Windows default microphone.
    pub mic_device: Option<String>,
    /// Takes the background noise out of the microphone.
    pub mic_clean: bool,
    pub volumes: Volumes,
    /// The microphone stays open but is recorded as silence.
    pub mic_muted: Arc<AtomicBool>,
}

impl SoundOptions {
    pub fn any(&self) -> bool {
        self.system || self.mic
    }
}

/// A sound device Windows knows about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    pub id: String,
    pub name: String,
}

fn enumerator() -> Result<IMMDeviceEnumerator> {
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
}

fn id_of(device: &IMMDevice) -> Result<String> {
    unsafe {
        let id = device.GetId()?;
        let text = id.to_string().unwrap_or_default();
        CoTaskMemFree(Some(id.0.cast()));
        Ok(text)
    }
}

fn name_of(device: &IMMDevice) -> Result<String> {
    unsafe {
        let value = device
            .OpenPropertyStore(STGM_READ)?
            .GetValue(&PKEY_Device_FriendlyName)?;
        Ok(String::from_utf16_lossy(&BSTR::try_from(&value)?))
    }
}

/// The microphones that are plugged in and switched on.
pub fn microphones() -> Result<Vec<Device>> {
    let list = unsafe { enumerator()?.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE)? };
    let count = unsafe { list.GetCount()? };
    (0..count)
        .map(|i| {
            let device = unsafe { list.Item(i)? };
            Ok(Device {
                id: id_of(&device)?,
                name: name_of(&device)?,
            })
        })
        .collect()
}

/// The device Windows plays sound on now, or records from by default.
pub fn default_device(playback: bool) -> Result<Device> {
    let flow = if playback { eRender } else { eCapture };
    let device = unsafe { enumerator()?.GetDefaultAudioEndpoint(flow, eConsole)? };
    Ok(Device {
        id: id_of(&device)?,
        name: name_of(&device)?,
    })
}

struct EventHandle(HANDLE);

impl Drop for EventHandle {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

struct Open {
    client: IAudioClient,
    capture: IAudioCaptureClient,
    ready: EventHandle,
    device: String,
}

impl Drop for Open {
    fn drop(&mut self) {
        let _ = unsafe { self.client.Stop() };
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
    System,
    Mic,
}

/// One device, kept on the shared clock whether it is open or not.
struct Input {
    role: Role,
    chosen: Option<String>,
    open: Option<Open>,
    clock: AudioClock,
    next_check: i64,
}

impl Input {
    fn new(role: Role, chosen: Option<String>, origin: i64) -> Self {
        let mut input = Self {
            role,
            chosen,
            open: None,
            clock: AudioClock::new(origin),
            next_check: 0,
        };
        input.recheck(now());
        input
    }

    fn device(&self) -> Result<IMMDevice> {
        let devices = enumerator()?;
        unsafe {
            match (&self.chosen, self.role) {
                (Some(id), Role::Mic) => devices.GetDevice(&HSTRING::from(id.as_str())),
                (_, Role::Mic) => devices.GetDefaultAudioEndpoint(eCapture, eConsole),
                (_, Role::System) => devices.GetDefaultAudioEndpoint(eRender, eConsole),
            }
        }
    }

    /// Opens the device if it is closed, or if PC sound moved to another speaker.
    fn recheck(&mut self, time: i64) {
        if time < self.next_check {
            return;
        }
        self.next_check = time + RECHECK;
        let Ok(device) = self.device() else {
            self.open = None;
            return;
        };
        let current = id_of(&device).unwrap_or_default();
        if self.open.as_ref().is_some_and(|o| o.device == current) {
            return;
        }
        self.open = None;
        self.open =
            start(&device, self.role == Role::System)
                .ok()
                .map(|(client, capture, ready)| Open {
                    client,
                    capture,
                    ready,
                    device: current,
                });
    }

    /// Moves everything the device has ready into `sound`; closes it if it failed.
    fn drain(&mut self, sound: &mut Vec<f32>) {
        let Some(open) = &self.open else { return };
        if let Err(_gone) = drain(&open.capture, &mut self.clock, sound) {
            self.open = None;
            self.next_check = now() + RECHECK;
        }
    }
}

fn start(
    device: &IMMDevice,
    loopback: bool,
) -> Result<(IAudioClient, IAudioCaptureClient, EventHandle)> {
    let block = CHANNELS as u16 * 4;
    let format = WAVEFORMATEX {
        wFormatTag: WAVE_FORMAT_IEEE_FLOAT as u16,
        nChannels: CHANNELS as u16,
        nSamplesPerSec: RATE as u32,
        nAvgBytesPerSec: RATE as u32 * u32::from(block),
        nBlockAlign: block,
        wBitsPerSample: 32,
        cbSize: 0,
    };
    let mut flags = AUDCLNT_STREAMFLAGS_EVENTCALLBACK
        | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
        | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
    if loopback {
        flags |= AUDCLNT_STREAMFLAGS_LOOPBACK;
    }
    unsafe {
        let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
        client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            flags,
            DEVICE_BUFFER,
            0,
            &format,
            None,
        )?;
        let ready = EventHandle(CreateEventW(None, false, false, None)?);
        client.SetEventHandle(ready.0)?;
        let capture = client.GetService()?;
        client.Start()?;
        Ok((client, capture, ready))
    }
}

fn drain(
    capture: &IAudioCaptureClient,
    clock: &mut AudioClock,
    sound: &mut Vec<f32>,
) -> Result<()> {
    unsafe {
        while capture.GetNextPacketSize()? > 0 {
            let (mut data, mut frames, mut flags, mut time) = (std::ptr::null_mut(), 0, 0, 0);
            capture.GetBuffer(&mut data, &mut frames, &mut flags, None, Some(&mut time))?;
            let count = frames as usize * CHANNELS;
            let has = |flag: i32| flags & flag as u32 != 0;
            let time = if has(AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR.0) {
                clock.time()
            } else {
                clock.heard_at(time as i64, now())
            };
            if has(AUDCLNT_BUFFERFLAGS_SILENT.0) || data.is_null() {
                clock.push(time, &vec![0.0; count], sound);
            } else {
                clock.push(time, std::slice::from_raw_parts(data.cast(), count), sound);
            }
            capture.ReleaseBuffer(frames)?;
        }
    }
    Ok(())
}

/// Calls `heard` with mixed 48 kHz stereo sound, starting at `origin`, until `stop`.
pub fn run(
    origin: i64,
    options: &SoundOptions,
    stop: &AtomicBool,
    mut heard: impl FnMut(&[f32]) -> Result<()>,
) -> Result<()> {
    let mut inputs = Vec::new();
    if options.system {
        inputs.push(Input::new(Role::System, None, origin));
    }
    if options.mic {
        inputs.push(Input::new(Role::Mic, options.mic_device.clone(), origin));
    }
    let mut mixer = Mixer::new(options.system, options.mic);
    let mut cleaner = (options.mic && options.mic_clean).then(Cleaner::new);
    let (mut sound, mut mixed) = (Vec::new(), Vec::new());
    while !stop.load(Ordering::Relaxed) {
        wait(&inputs);
        let time = now();
        for input in &mut inputs {
            input.recheck(time);
            input.drain(&mut sound);
            input.clock.fill_to(time - PATIENCE, &mut sound);
            match input.role {
                Role::System => mixer.push_system(&sound),
                Role::Mic => match &mut cleaner {
                    Some(cleaner) => mixer.push_mic(&cleaner.clean(&sound)),
                    None => mixer.push_mic(&sound),
                },
            }
            sound.clear();
        }
        let muted = options.mic_muted.load(Ordering::Relaxed);
        let volumes = Volumes {
            mic: if muted { 0.0 } else { options.volumes.mic },
            ..options.volumes
        };
        mixer.mix(volumes, &mut mixed);
        heard(&mixed)?;
        mixed.clear();
    }
    Ok(())
}

/// Waits until a device has sound ready, or for a short while.
fn wait(inputs: &[Input]) {
    let handles: Vec<HANDLE> = inputs
        .iter()
        .filter_map(|i| i.open.as_ref().map(|o| o.ready.0))
        .collect();
    unsafe {
        if handles.is_empty() {
            std::thread::sleep(std::time::Duration::from_millis(u64::from(
                WAKE_AT_LEAST_EVERY_MS,
            )));
        } else {
            let _ = WaitForMultipleObjects(&handles, false, WAKE_AT_LEAST_EVERY_MS);
        }
    }
}
