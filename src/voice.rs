//! Takes background noise (fans, hum, hiss, typing) out of the microphone with RNNoise, a
//! small neural network that tells voices from noise. It listens to 10 ms at a time.

use nnnoiseless::DenoiseState;

use crate::audio_clock::CHANNELS;

/// Frames cleaned at a time: 10 ms.
const FRAMES: usize = DenoiseState::FRAME_SIZE;
/// RNNoise wants samples as large as 16-bit numbers.
const FULL: f32 = i16::MAX as f32;

pub struct Cleaner {
    state: Box<DenoiseState<'static>>,
    /// One channel, waiting until there are enough for the next 10 ms.
    waiting: Vec<f32>,
    /// What comes out is 10 ms late, so the first piece out, from before the start, is
    /// dropped; the rest then lines up with what went in.
    started: bool,
}

impl Default for Cleaner {
    fn default() -> Self {
        Self::new()
    }
}

impl Cleaner {
    pub fn new() -> Self {
        Self {
            state: DenoiseState::new(),
            waiting: Vec::new(),
            started: false,
        }
    }

    /// Takes stereo sound and gives back all that is clean so far, also stereo and in step
    /// with what went in, up to 20 ms behind. A voice has no left or right, so both sides get
    /// the same.
    pub fn clean(&mut self, stereo: &[f32]) -> Vec<f32> {
        let one_channel = stereo
            .as_chunks::<CHANNELS>()
            .0
            .iter()
            .map(|frame| frame.iter().sum::<f32>() / CHANNELS as f32 * FULL);
        self.waiting.extend(one_channel);
        let ready = self.waiting.len() / FRAMES * FRAMES;
        let mut out = Vec::with_capacity(ready * CHANNELS);
        let mut clean = [0.0; FRAMES];
        for piece in self.waiting[..ready].as_chunks::<FRAMES>().0 {
            self.state.process_frame(&mut clean, piece);
            if self.started {
                out.extend(clean.iter().flat_map(|v| [v / FULL; CHANNELS]));
            }
            self.started = true;
        }
        self.waiting.drain(..ready);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio_clock::RATE;

    const SECOND: usize = RATE as usize;

    /// Hiss between -`loud` and `loud`, always the same.
    fn hiss(frames: usize, loud: f32) -> Vec<f32> {
        let mut seed = 1u32;
        (0..frames)
            .flat_map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                [((seed >> 16) as f32 / 32768.0 - 1.0) * loud; CHANNELS]
            })
            .collect()
    }

    /// A low rumble as from a fan or a room: hiss with the high tones taken off.
    fn rumble(frames: usize, loud: f32) -> Vec<f32> {
        let mut level = 0.0;
        hiss(frames, loud)
            .as_chunks::<CHANNELS>()
            .0
            .iter()
            .flat_map(|frame| {
                level += (frame[0] - level) * 0.05;
                [level * 5.0; CHANNELS]
            })
            .collect()
    }

    fn loudness(sound: &[f32]) -> f32 {
        (sound.iter().map(|v| v * v).sum::<f32>() / sound.len() as f32).sqrt()
    }

    #[test]
    fn the_rumble_of_a_fan_becomes_much_quieter() {
        let noise = rumble(3 * SECOND, 0.02);
        let clean = Cleaner::new().clean(&noise);
        let late = 2 * SECOND * CHANNELS;
        let (before, after) = (loudness(&noise[late..]), loudness(&clean[late..]));
        assert!(after < before / 10.0, "{before} became {after}");
    }

    #[test]
    fn silence_stays_silent() {
        let clean = Cleaner::new().clean(&vec![0.0; SECOND * CHANNELS]);
        assert!(clean.iter().all(|v| v.abs() < 1e-4));
    }

    #[test]
    fn small_pieces_give_the_same_sound_as_one_large_one() {
        let noise = hiss(SECOND / 4, 0.1);
        let whole = Cleaner::new().clean(&noise);
        let mut cleaner = Cleaner::new();
        let pieces: Vec<f32> = noise
            .chunks(7 * CHANNELS)
            .flat_map(|piece| cleaner.clean(piece))
            .collect();
        assert_eq!(pieces, whole);
    }

    #[test]
    fn what_comes_out_is_stereo_and_at_most_20_ms_behind() {
        let mut cleaner = Cleaner::new();
        let (mut given, mut got) = (0, 0);
        for frames in [100, 480, 1, 959, 4800, 333] {
            let clean = cleaner.clean(&hiss(frames, 0.1));
            assert!(clean.as_chunks::<CHANNELS>().0.iter().all(|f| f[0] == f[1]));
            given += frames;
            got += clean.len() / CHANNELS;
            assert!(got <= given && given - got < 2 * FRAMES, "{got} of {given}");
        }
    }

    #[test]
    fn a_sound_stays_at_its_moment() {
        // A click so loud that some of it gets through, half a second in.
        let mut sound = vec![0.0; SECOND * CHANNELS];
        let at = SECOND / 2;
        for frame in 0..48 {
            let value = if frame % 8 < 4 { 0.9 } else { -0.9 };
            sound[(at + frame) * CHANNELS..][..CHANNELS].fill(value);
        }
        let clean = Cleaner::new().clean(&sound);
        let loudest = (0..clean.len())
            .max_by(|a, b| clean[*a].abs().total_cmp(&clean[*b].abs()))
            .unwrap()
            / CHANNELS;
        assert!(loudest.abs_diff(at) < FRAMES, "at {loudest}, not {at}");
    }
}
