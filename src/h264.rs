//! The little H.264 parsing needed to put the encoder's output into an MP4.

const SPS: u8 = 7;
const PPS: u8 = 8;
const DELIMITER: u8 = 9;

/// Splits Annex B data (pieces divided by 00 00 01) into its pieces.
pub fn split(data: &[u8]) -> Vec<&[u8]> {
    let mut starts = Vec::new();
    let mut i = 0;
    while i + 3 <= data.len() {
        if data[i..i + 3] == [0, 0, 1] {
            starts.push(i);
            i += 3;
        } else {
            i += 1;
        }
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

    #[test]
    fn rubbish_gives_nothing() {
        assert!(split(&[]).is_empty());
        assert!(split(&[0, 0, 1]).is_empty());
        assert_eq!(parameters(&[1, 2, 3]), None);
    }
}
