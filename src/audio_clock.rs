//! Puts captured sound on the QPC clock without gaps: silence where nothing played, and a
//! tiny stretch or squeeze when the sound card's clock runs slightly fast or slow.

use crate::packet::TICKS_PER_SECOND;

pub const RATE: i64 = 48_000;
pub const CHANNELS: usize = 2;
/// Bigger errors than this are real gaps, not clock drift.
const GAP: i64 = RATE / 50;
/// Drift is corrected once its average passes this many samples (1 ms).
const DRIFT: f64 = 48.0;
/// A device hands over sound within moments of hearing it. A time further from now than this
/// (100 ns units) is the device's mistake.
const FAR_OFF: u64 = TICKS_PER_SECOND as u64;

pub struct AudioClock {
    origin: i64,
    written: i64,
    drift: f64,
}

impl AudioClock {
    pub fn new(origin: i64) -> Self {
        Self {
            origin,
            written: 0,
            drift: 0.0,
        }
    }

    /// QPC time of the next sample to be returned.
    pub fn time(&self) -> i64 {
        self.origin + self.written * TICKS_PER_SECOND / RATE
    }

    /// When sound that a device hands over `now` was heard. Devices can be wildly wrong when
    /// they are being set up again; then the sound goes on where the last one ended.
    pub fn heard_at(&self, reported: i64, now: i64) -> i64 {
        if reported.abs_diff(now) > FAR_OFF {
            self.time()
        } else {
            reported
        }
    }

    /// Adds interleaved stereo samples whose first frame was heard at `time`.
    pub fn push(&mut self, time: i64, samples: &[f32], out: &mut Vec<f32>) {
        let frames = (samples.len() / CHANNELS) as i64;
        let off = self.sample_at(time) - self.written;
        if off > GAP {
            self.fill_to(time, out);
            self.drift = 0.0;
        } else if off < -GAP {
            let skip = (-off).min(frames);
            out.extend_from_slice(&samples[skip as usize * CHANNELS..]);
            self.written += frames - skip;
            self.drift = 0.0;
            return;
        } else {
            self.drift = self.drift * 0.98 + off as f64 * 0.02;
        }
        let change = if self.drift > DRIFT {
            1
        } else if self.drift < -DRIFT {
            -1
        } else {
            0
        };
        if change == 0 || frames < 16 {
            out.extend_from_slice(samples);
            self.written += frames;
        } else {
            stretch(samples, (frames + change) as usize, out);
            self.written += frames + change;
            self.drift -= change as f64;
        }
    }

    /// Adds silence up to `time`, for when nothing is playing.
    pub fn fill_to(&mut self, time: i64, out: &mut Vec<f32>) {
        let missing = self.sample_at(time) - self.written;
        if missing > 0 {
            out.resize(out.len() + missing as usize * CHANNELS, 0.0);
            self.written += missing;
        }
    }

    fn sample_at(&self, time: i64) -> i64 {
        ((time - self.origin) * RATE + TICKS_PER_SECOND / 2).div_euclid(TICKS_PER_SECOND)
    }
}

/// Resamples `samples` to exactly `frames` frames with straight lines between samples.
fn stretch(samples: &[f32], frames: usize, out: &mut Vec<f32>) {
    let last = samples.len() / CHANNELS - 1;
    for i in 0..frames {
        let at = i as f64 * last as f64 / (frames - 1) as f64;
        let (low, part) = (at as usize, at.fract() as f32);
        let high = (low + 1).min(last);
        for c in 0..CHANNELS {
            let (a, b) = (samples[low * CHANNELS + c], samples[high * CHANNELS + c]);
            out.push(a + (b - a) * part);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHUNK: i64 = 480;

    fn ticks(samples: i64) -> i64 {
        samples * TICKS_PER_SECOND / RATE
    }

    #[test]
    fn steady_sound_passes_through_unchanged() {
        let mut clock = AudioClock::new(0);
        let mut out = Vec::new();
        for i in 0..100 {
            clock.push(ticks(i * CHUNK), &[0.5; 960], &mut out);
        }
        assert_eq!(out.len(), 96_000);
        assert!(out.iter().all(|s| *s == 0.5));
    }

    #[test]
    fn sound_after_silence_lands_at_its_own_time() {
        let mut clock = AudioClock::new(0);
        let mut out = Vec::new();
        clock.fill_to(ticks(24_000), &mut out);
        clock.push(ticks(48_000), &[1.0; 960], &mut out);
        let first = out.iter().position(|s| *s != 0.0).unwrap() / CHANNELS;
        assert_eq!(first, 48_000);
    }

    #[test]
    fn a_fast_sound_card_stays_in_sync_for_two_hours() {
        let mut clock = AudioClock::new(0);
        let mut out = Vec::new();
        // 100 parts per million fast: 0.72 s off after two hours if left alone.
        let chunks = 2 * 3600 * 100;
        for i in 0..chunks {
            let time = (ticks(i * CHUNK) as f64 * (1.0 - 100e-6)) as i64;
            out.clear();
            clock.push(time, &[0.0; 960], &mut out);
        }
        let real = (ticks(chunks * CHUNK) as f64 * (1.0 - 100e-6)) as i64;
        let off_ms = (clock.time() - real).abs() / 10_000;
        assert!(off_ms <= 5, "{off_ms} ms off");
    }

    #[test]
    fn jitter_in_the_times_does_not_change_the_sound() {
        let mut clock = AudioClock::new(0);
        let mut out = Vec::new();
        for i in 0..1000 {
            let jitter = if i % 2 == 0 { 3_000 } else { -3_000 };
            clock.push(ticks(i * CHUNK) + jitter, &[0.5; 960], &mut out);
        }
        assert_eq!(out.len(), 960_000);
    }

    /// Seen on a real PC when a game opened the sound devices: the right time plus 2^32
    /// periods of 10 ms. Filling that gap with silence asked Windows for 1.7 TB of memory.
    #[test]
    fn a_time_far_from_now_is_not_believed() {
        let now = ticks(480_000);
        let mut clock = AudioClock::new(0);
        let mut out = Vec::new();
        clock.fill_to(now, &mut out);
        let wrapped = now + (1 << 32) * 100_000;
        for wrong in [wrapped, 2 * now - wrapped, i64::MAX, i64::MIN, 0] {
            assert_eq!(clock.heard_at(wrong, now), clock.time(), "{wrong}");
        }
        clock.push(clock.heard_at(wrapped, now), &[0.5; 960], &mut out);
        assert_eq!(
            out.len() / CHANNELS,
            480_480,
            "it goes on where the last sound ended"
        );
    }

    #[test]
    fn a_time_near_now_is_believed() {
        let clock = AudioClock::new(0);
        let now = ticks(48_000);
        for right in [now, now - ticks(9_600), now + ticks(480)] {
            assert_eq!(clock.heard_at(right, now), right);
        }
    }

    #[test]
    fn overlapping_sound_is_dropped_not_played_twice() {
        let mut clock = AudioClock::new(0);
        let mut out = Vec::new();
        clock.fill_to(ticks(48_000), &mut out);
        clock.push(ticks(46_000), &[1.0; 2 * 4_000], &mut out);
        assert_eq!(out.len() / CHANNELS, 50_000);
    }
}
