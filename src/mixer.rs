//! Mixes PC sound and microphone into one track. Both arrive gap-free on the same clock
//! (see `audio_clock`), so mixing is adding sample by sample.

use crate::audio_clock::CHANNELS;

/// Volumes as factors: 1.0 is unchanged.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Volumes {
    pub system: f32,
    pub mic: f32,
}

pub struct Mixer {
    system: Option<Vec<f32>>,
    mic: Option<Vec<f32>>,
}

impl Mixer {
    /// A source that is switched off never holds the other one back.
    pub fn new(system: bool, mic: bool) -> Self {
        Self {
            system: system.then(Vec::new),
            mic: mic.then(Vec::new),
        }
    }

    pub fn push_system(&mut self, samples: &[f32]) {
        if let Some(waiting) = &mut self.system {
            waiting.extend_from_slice(samples);
        }
    }

    pub fn push_mic(&mut self, samples: &[f32]) {
        if let Some(waiting) = &mut self.mic {
            waiting.extend_from_slice(samples);
        }
    }

    /// Adds to `out` every frame that both sources have delivered.
    pub fn mix(&mut self, volumes: Volumes, out: &mut Vec<f32>) {
        let ready = match (&self.system, &self.mic) {
            (Some(s), Some(m)) => s.len().min(m.len()),
            (Some(s), None) => s.len(),
            (None, Some(m)) => m.len(),
            (None, None) => 0,
        };
        let ready = ready / CHANNELS * CHANNELS;
        let at = |source: &Option<Vec<f32>>, i: usize| source.as_ref().map_or(0.0, |s| s[i]);
        out.extend((0..ready).map(|i| {
            let mixed = at(&self.system, i) * volumes.system + at(&self.mic, i) * volumes.mic;
            mixed.clamp(-1.0, 1.0)
        }));
        for source in [&mut self.system, &mut self.mic].into_iter().flatten() {
            source.drain(..ready);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAME: Volumes = Volumes {
        system: 1.0,
        mic: 1.0,
    };

    #[test]
    fn adds_both_sources_with_their_volumes() {
        let mut mixer = Mixer::new(true, true);
        mixer.push_system(&[0.2, 0.2]);
        mixer.push_mic(&[0.1, -0.1]);
        let mut out = Vec::new();
        mixer.mix(
            Volumes {
                system: 1.0,
                mic: 2.0,
            },
            &mut out,
        );
        assert!(
            (out[0] - 0.4).abs() < 1e-6 && out[1].abs() < 1e-6,
            "{out:?}"
        );
    }

    #[test]
    fn waits_for_the_slower_source() {
        let mut mixer = Mixer::new(true, true);
        mixer.push_system(&[0.1; 8]);
        mixer.push_mic(&[0.1; 4]);
        let mut out = Vec::new();
        mixer.mix(SAME, &mut out);
        assert_eq!(out.len(), 4);
        mixer.push_mic(&[0.0; 4]);
        mixer.mix(SAME, &mut out);
        assert_eq!(out.len(), 8);
        assert!((out[5] - 0.1).abs() < 1e-6);
    }

    #[test]
    fn a_switched_off_source_does_not_hold_back_the_other() {
        let mut mixer = Mixer::new(false, true);
        mixer.push_system(&[0.9; 4]);
        mixer.push_mic(&[0.25; 4]);
        let mut out = Vec::new();
        mixer.mix(SAME, &mut out);
        assert_eq!(out, vec![0.25; 4]);
    }

    #[test]
    fn loud_sound_is_limited_instead_of_wrapping() {
        let mut mixer = Mixer::new(true, true);
        mixer.push_system(&[0.9, -0.9]);
        mixer.push_mic(&[0.9, -0.9]);
        let mut out = Vec::new();
        mixer.mix(SAME, &mut out);
        assert_eq!(out, vec![1.0, -1.0]);
    }

    #[test]
    fn only_whole_stereo_frames_come_out() {
        let mut mixer = Mixer::new(true, false);
        mixer.push_system(&[0.1; 3]);
        let mut out = Vec::new();
        mixer.mix(SAME, &mut out);
        assert_eq!(out.len(), 2);
    }
}
