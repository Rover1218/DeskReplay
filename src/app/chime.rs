//! The soft sound of a saved clip. `scripts/make-sound.py` makes it.

use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT, SND_SYSTEM};
use windows::core::PCWSTR;

static SAVED: &[u8] = include_bytes!("../../res/saved.wav");

/// Plays it without waiting for its end, as loud as Windows' own sounds are set. Whether it
/// can be heard is no reason to bother anybody: the badge says the same.
pub fn play() {
    // SAFETY: with SND_MEMORY the pointer is to a whole wave file, not to a name. It stays
    // there while the sound plays, because it is part of the program.
    let _ = unsafe {
        PlaySoundW(
            PCWSTR(SAVED.as_ptr().cast()),
            None,
            SND_MEMORY | SND_ASYNC | SND_NODEFAULT | SND_SYSTEM,
        )
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    fn number(at: usize) -> u32 {
        u32::from_le_bytes(SAVED[at..at + 4].try_into().unwrap())
    }

    fn samples() -> Vec<i16> {
        SAVED[44..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|two| i16::from_le_bytes(*two))
            .collect()
    }

    #[test]
    fn it_is_a_whole_wave_file() {
        assert_eq!(
            (&SAVED[..4], &SAVED[8..16]),
            (&b"RIFF"[..], &b"WAVEfmt "[..])
        );
        assert_eq!(number(4) as usize + 8, SAVED.len());
        assert_eq!(&SAVED[36..40], b"data");
        assert_eq!(number(40) as usize + 44, SAVED.len());
    }

    #[test]
    fn it_is_soft_and_begins_and_ends_without_a_click() {
        let samples = samples();
        let loudest = samples.iter().map(|s| s.unsigned_abs()).max();
        assert!(
            loudest.is_some_and(|l| (3_000..10_000).contains(&l)),
            "{loudest:?}"
        );
        for edge in [samples[0], samples[samples.len() - 1]] {
            assert!(edge.unsigned_abs() < 500, "{edge}");
        }
    }
}
