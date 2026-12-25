//! The little H.264 parsing needed to put the encoder's output into an MP4.

const SPS: u8 = 7;
const PPS: u8 = 8;
const DELIMITER: u8 = 9;

/// Splits Annex B data (pieces divided by 00 00 01) into its pieces.
pub fn split(data: &[u8]) -> Vec<&[u8]> {
    let mut starts = Vec::new();
    let mut i = 0;
    while let Some(three) = data.get(i..i + 3) {
        // Mostly the third byte says that no start code begins at any of the three.
        i += match three {
            [_, _, 0] => 1,
            [0, 0, 1] => {
                starts.push(i);
                3
            }
            _ => 3,
        };
    }
    starts
        .iter()
        .enumerate()
        .filter_map(|(n, start)| {
            let end = starts.get(n + 1).copied().unwrap_or(data.len());
            let piece = &data[start + 3..end];
            // Zeros before the next start code are padding.
            let len = piece.iter().rposition(|b| *b != 0)? + 1;
            Some(&piece[..len])
        })
        .collect()
}

/// The stream settings (SPS and PPS) carried by a keyframe.
pub fn parameters(data: &[u8]) -> Option<(Vec<u8>, Vec<u8>)> {
    let pieces = split(data);
    let find = |kind| {
        pieces
            .iter()
            .find(|p| p[0] & 0x1F == kind && p.len() >= 4)
            .map(|p| p.to_vec())
    };
    Some((find(SPS)?, find(PPS)?))
}

/// Gives every keyframe the stream settings (SPS and PPS). An encoder may send them only with
/// its first picture, but a clip can start at any keyframe and needs them there.
#[derive(Default)]
pub struct SettingsKeeper {
    last: Option<Vec<u8>>,
}

impl SettingsKeeper {
    /// `announced` is asked only if no keyframe so far carried the settings. They go before
    /// everything, even a delimiter, which `for_mp4` leaves out anyway.
    pub fn complete(
        &mut self,
        keyframe: Vec<u8>,
        announced: impl FnOnce() -> Option<Vec<u8>>,
    ) -> Vec<u8> {
        if let Some(found) = settings_only(&keyframe) {
            self.last = Some(found);
            return keyframe;
        }
        if self.last.is_none() {
            self.last = announced().as_deref().and_then(settings_only);
        }
        match &self.last {
            Some(settings) => [settings.as_slice(), &keyframe].concat(),
            None => keyframe,
        }
    }
}

/// Just the SPS and PPS of `data`, each after a start code.
fn settings_only(data: &[u8]) -> Option<Vec<u8>> {
    const START: &[u8] = &[0, 0, 0, 1];
    let (sps, pps) = parameters(data)?;
    Some([START, &sps, START, &pps].concat())
}

/// The picture as MP4 stores it: each piece after its length. The settings (SPS and PPS)
/// are left out unless `with_settings`: a clip that joins the output of two encoders needs
/// them in every keyframe, because each encoder chooses its own.
pub fn for_mp4(data: &[u8], with_settings: bool, out: &mut Vec<u8>) {
    out.clear();
    for piece in split(data) {
        let kind = piece[0] & 0x1F;
        if kind != DELIMITER && (with_settings || !matches!(kind, SPS | PPS)) {
            out.extend_from_slice(&(piece.len() as u32).to_be_bytes());
            out.extend_from_slice(piece);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &[u8] = &[
        0, 0, 0, 1, 9, 0x10, 0, 0, 0, 1, 0x67, 100, 0, 42, 0, 0, 1, 0x68, 1, 2, 3, 0, 0, 1, 0x65,
        7, 8,
    ];

    #[test]
    fn finds_every_start_code_wherever_it_is() {
        // Only the bytes that matter, in an order without a pattern.
        let mut seed = 7u32;
        let data: Vec<u8> = std::iter::repeat_with(|| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            [0, 0, 0, 1, 1, 2, 9][(seed >> 16) as usize % 7]
        })
        .take(10_000)
        .collect();
        let pieces = split(&data);
        let starts = (0..data.len() - 2).filter(|i| data[*i..*i + 3] == [0, 0, 1]);
        let places: Vec<usize> = pieces
            .iter()
            .map(|p| p.as_ptr() as usize - data.as_ptr() as usize - 3)
            .collect();
        assert!(places.len() > 200);
        // Pieces of nothing but padding are left out.
        let starts: Vec<usize> = starts.collect();
        assert!(places.iter().all(|p| starts.contains(p)));
        let empty = |start: &usize| {
            let next = starts.iter().find(|s| *s > start).copied();
            data[start + 3..next.unwrap_or(data.len())]
                .iter()
                .all(|b| *b == 0)
        };
        assert_eq!(
            places.len(),
            starts.iter().filter(|s| !empty(s)).count(),
            "none was missed"
        );
    }

    #[test]
    fn finds_the_settings_with_both_kinds_of_start_code() {
        assert_eq!(
            parameters(KEY),
            Some((vec![0x67, 100, 0, 42], vec![0x68, 1, 2, 3]))
        );
    }

    #[test]
    fn mp4_form_has_lengths_and_only_the_picture() {
        let mut out = vec![1];
        for_mp4(KEY, false, &mut out);
        assert_eq!(out, [0, 0, 0, 3, 0x65, 7, 8]);
    }

    #[test]
    fn mp4_form_can_keep_the_settings_with_the_picture() {
        let mut out = Vec::new();
        for_mp4(KEY, true, &mut out);
        assert_eq!(
            out,
            [
                0, 0, 0, 4, 0x67, 100, 0, 42, 0, 0, 0, 4, 0x68, 1, 2, 3, 0, 0, 0, 3, 0x65, 7, 8
            ]
        );
    }

    const BARE_KEY: &[u8] = &[0, 0, 0, 1, 0x65, 9, 9];

    #[test]
    fn a_keyframe_with_its_settings_stays_as_it_is() {
        let mut keeper = SettingsKeeper::default();
        assert_eq!(keeper.complete(KEY.to_vec(), || panic!("not needed")), KEY);
    }

    #[test]
    fn later_keyframes_get_the_settings_of_the_first() {
        let mut keeper = SettingsKeeper::default();
        keeper.complete(KEY.to_vec(), || None);
        let later = keeper.complete(BARE_KEY.to_vec(), || panic!("not needed"));
        assert_eq!(parameters(&later), parameters(KEY));
        assert!(later.ends_with(BARE_KEY));
    }

    #[test]
    fn newer_settings_replace_the_ones_before() {
        let newer = [
            0, 0, 0, 1, 0x67, 9, 9, 9, 0, 0, 0, 1, 0x68, 8, 8, 8, 0, 0, 1, 0x65, 1,
        ];
        let mut keeper = SettingsKeeper::default();
        keeper.complete(KEY.to_vec(), || None);
        keeper.complete(newer.to_vec(), || None);
        let later = keeper.complete(BARE_KEY.to_vec(), || None);
        assert_eq!(parameters(&later), parameters(&newer));
    }

    #[test]
    fn settings_the_encoder_only_announces_are_used() {
        let mut keeper = SettingsKeeper::default();
        let announced = [0, 0, 0, 1, 0x67, 1, 2, 3, 0, 0, 0, 1, 0x68, 4, 5, 6];
        let first = keeper.complete(BARE_KEY.to_vec(), || Some(announced.to_vec()));
        assert_eq!(first, [&announced[..], BARE_KEY].concat());
    }

    #[test]
    fn a_keyframe_stays_as_it_is_when_the_settings_are_unknown() {
        let mut keeper = SettingsKeeper::default();
        assert_eq!(keeper.complete(BARE_KEY.to_vec(), || None), BARE_KEY);
        let rubbish = || Some(vec![1, 2, 3]);
        assert_eq!(keeper.complete(BARE_KEY.to_vec(), rubbish), BARE_KEY);
    }

    #[test]
    fn rubbish_gives_nothing() {
        assert!(split(&[]).is_empty());
        assert!(split(&[0, 0, 1]).is_empty());
        assert_eq!(parameters(&[1, 2, 3]), None);
    }
}
