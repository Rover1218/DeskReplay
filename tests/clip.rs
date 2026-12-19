mod common;
use common::*;
use deskreplay::clip::save_last;
use deskreplay::packet::TICKS_PER_SECOND as S;

fn contains(hay: &[u8], needle: &str) -> bool {
    hay.windows(needle.len()).any(|w| w == needle.as_bytes())
}

#[test]
fn the_clip_holds_the_last_30_seconds_and_nothing_older() {
    let dir = TempDir::new("last30");
    let w = record(&dir.0, 7 * S, 60, 300 * S);
    let out = dir.0.join("clip.mp4");
    let saved = save_last(&w.files(), 30 * S, &out).unwrap();
    let length = saved.end - saved.start;
    assert!((30 * S..=31 * S).contains(&length), "{length}");
    let bytes = std::fs::read(&out).unwrap();
    assert!(contains(&bytes, "pic003599"), "newest picture");
    assert!(
        contains(&bytes, &format!("pic{:06}", (saved.start - 7 * S) * 60 / S)),
        "first picture"
    );
    assert!(!contains(&bytes, "pic001700"), "older than asked for");
    assert!(!dir.0.join("clip.part").exists());
}

#[test]
fn asking_for_more_than_there_is_saves_everything() {
    let dir = TempDir::new("short");
    let w = record(&dir.0, 0, 5, 300 * S);
    let out = dir.0.join("clip.mp4");
    let saved = save_last(&w.files(), 300 * S, &out).unwrap();
    assert_eq!(saved.start, 0);
    assert!(contains(&std::fs::read(&out).unwrap(), "pic000000"));
}

#[test]
fn an_empty_buffer_is_an_error_and_leaves_no_file() {
    let dir = TempDir::new("empty");
    let out = dir.0.join("clip.mp4");
    assert!(save_last(&[], 30 * S, &out).is_err());
    assert_eq!(std::fs::read_dir(&dir.0).unwrap().count(), 0);
}

#[test]
fn a_file_deleted_before_the_save_reads_it_is_skipped() {
    let dir = TempDir::new("gone");
    let w = record(&dir.0, 0, 35, 300 * S);
    let files = w.files();
    std::fs::remove_file(&files[0]).unwrap();
    let saved = save_last(&files, 300 * S, &dir.0.join("clip.mp4")).unwrap();
    assert_eq!(saved.start, 10 * S);
}

#[test]
fn an_existing_clip_is_never_overwritten() {
    let dir = TempDir::new("exists");
    let w = record(&dir.0, 0, 3, 300 * S);
    let out = dir.0.join("clip.mp4");
    std::fs::write(&out, b"mine").unwrap();
    assert!(save_last(&w.files(), 30 * S, &out).is_err());
    assert_eq!(std::fs::read(&out).unwrap(), b"mine");
}

#[test]
fn sound_stored_in_the_file_before_its_picture_is_kept() {
    use deskreplay::buffer::BufferWriter;
    use deskreplay::packet::{Kind, Packet};
    let dir = TempDir::new("lead");
    let mut w = BufferWriter::create(&dir.0, FORMAT, 300 * S).unwrap();
    // Every sound packet is written 300 ms before the picture it belongs to.
    for n in 0..20 * 60 {
        let time = n * S / 60;
        let key = n % 60 == 0;
        w.push(&Packet {
            kind: Kind::Video,
            time,
            duration: S / 60,
            key,
            data: picture(n as u32, key),
        })
        .unwrap();
        w.push(&Packet {
            kind: Kind::Audio,
            time: time + 3 * S / 10,
            duration: S / 60,
            key: true,
            data: format!("snd{n:06}").into_bytes(),
        })
        .unwrap();
    }
    w.flush().unwrap();
    let out = dir.0.join("clip.mp4");
    let saved = save_last(&w.files(), 99 * S / 10, &out).unwrap();
    assert_eq!(saved.start, 10 * S);
    assert!(
        contains(&std::fs::read(&out).unwrap(), "snd000582"),
        "the sound at 10.0 s"
    );
}

#[test]
fn a_saved_clip_reports_its_length_from_the_header() {
    let dir = TempDir::new("length");
    let w = record(&dir.0, 0, 40, 300 * S);
    let out = dir.0.join("clip.mp4");
    let saved = save_last(&w.files(), 30 * S, &out).unwrap();
    let seconds = deskreplay::library::duration(&out).unwrap();
    let expected = (saved.end - saved.start) as f64 / S as f64;
    assert!((seconds - expected).abs() < 0.01, "{seconds} vs {expected}");
}

mod joined {
    use super::*;
    use deskreplay::buffer::{BufferWriter, Format};
    use deskreplay::clip::save_joined;
    use deskreplay::packet::{Kind, Packet};

    /// Each chip's encoder gives its stream its own settings.
    const INTEL_SPS: &[u8] = &[0x67, 0x64, 0x00, 0x28, 0x11];
    const NVIDIA_SPS: &[u8] = &[0x67, 0x64, 0x00, 0x33, 0x22];
    const PPS: &[u8] = &[0x68, 0xee, 0x3c, 0x80];

    struct Chip {
        tag: &'static str,
        sps: &'static [u8],
    }
    const INTEL: Chip = Chip {
        tag: "int",
        sps: INTEL_SPS,
    };
    const NVIDIA: Chip = Chip {
        tag: "nvd",
        sps: NVIDIA_SPS,
    };

    fn picture(chip: &Chip, n: i64, key: bool) -> Vec<u8> {
        let mut data = Vec::new();
        if key {
            for nal in [chip.sps, PPS] {
                data.extend_from_slice(&[0, 0, 0, 1]);
                data.extend_from_slice(nal);
            }
        }
        data.extend_from_slice(&[0, 0, 0, 1, if key { 0x65 } else { 0x41 }]);
        data.extend_from_slice(format!("{}{n:06}", chip.tag).as_bytes());
        data
    }

    /// Records 60 FPS from `start` to `end` seconds on `chip`, a keyframe each second from
    /// `start`, and sound every 1024 samples from `sound_from`. Picture `n` is at n/60 s.
    fn record(
        dir: &std::path::Path,
        chip: &Chip,
        format: Format,
        (start, end): (i64, i64),
        sound_from: i64,
    ) -> BufferWriter {
        let mut w = BufferWriter::create(dir, format, 300 * S).unwrap();
        let mut sound = 0;
        for n in start * 60 / S..end * 60 / S {
            let time = n * S / 60;
            let key = (time - start) % S == 0;
            w.push(&Packet {
                kind: Kind::Video,
                time,
                duration: S / 60,
                key,
                data: picture(chip, n, key),
            })
            .unwrap();
            while sound_from + sound * AAC <= time {
                let at = sound_from + sound * AAC;
                w.push(&Packet {
                    kind: Kind::Audio,
                    time: at,
                    duration: AAC,
                    key: true,
                    data: format!("s{}{at:012}", chip.tag).into_bytes(),
                })
                .unwrap();
                sound += 1;
            }
        }
        w.flush().unwrap();
        w
    }

    /// Reaches back to the keyframe at 10 s from the end at 40 s.
    const LAST_29_5: i64 = 59 * S / 2;

    fn count(hay: &[u8], needle: &[u8]) -> usize {
        hay.windows(needle.len()).filter(|w| *w == needle).count()
    }

    /// Intel records 0-20 s; NVIDIA starts at 19.5 s and records on to 40 s.
    fn switched(name: &str, intel: Format) -> (TempDir, BufferWriter, BufferWriter) {
        let dir = TempDir::new(name);
        let (a, b) = (dir.0.join("intel"), dir.0.join("nvidia"));
        let intel = record(&a, &INTEL, intel, (0, 20 * S), 0);
        // Its sound starts 7 ms off the Intel sound's rhythm.
        let nvidia = record(
            &b,
            &NVIDIA,
            FORMAT,
            (39 * S / 2, 40 * S),
            19 * S + 7 * S / 1000,
        );
        (dir, intel, nvidia)
    }

    #[test]
    fn a_clip_joins_the_recordings_from_both_chips() {
        let (dir, intel, nvidia) = switched("join", FORMAT);
        let out = dir.0.join("clip.mp4");
        let saved = save_joined(&[intel.files(), nvidia.files()], LAST_29_5, None, &out).unwrap();
        // Picture times are rounded down to whole ticks.
        assert_eq!(saved.start, 10 * S);
        assert!(40 * S - saved.end <= 1, "{}", saved.end);
        let bytes = std::fs::read(&out).unwrap();
        assert_eq!(count(&bytes, b"int000600"), 1, "first picture, at 10 s");
        assert_eq!(
            count(&bytes, b"int001169"),
            1,
            "last Intel picture before the switch"
        );
        assert_eq!(count(&bytes, b"int001170"), 0, "NVIDIA has this moment");
        assert_eq!(count(&bytes, b"nvd001170"), 1, "NVIDIA's first picture");
        assert_eq!(count(&bytes, b"nvd002399"), 1, "newest picture");
        assert_eq!(count(&bytes, b"nvd001169"), 0);
    }

    #[test]
    fn every_keyframe_of_a_joined_clip_carries_its_chips_settings() {
        let (dir, intel, nvidia) = switched("settings", FORMAT);
        let out = dir.0.join("clip.mp4");
        let saved = save_joined(&[intel.files(), nvidia.files()], LAST_29_5, None, &out).unwrap();
        assert_eq!(saved.start, 10 * S);
        let bytes = std::fs::read(&out).unwrap();
        // Intel keyframes at 10..=19 s, plus the copy in the header.
        assert_eq!(count(&bytes, INTEL_SPS), 10 + 1);
        // NVIDIA keyframes at 19.5..=39.5 s.
        assert_eq!(count(&bytes, NVIDIA_SPS), 21);
    }

    #[test]
    fn a_clip_from_one_chip_only_keeps_its_settings_in_the_header() {
        let (dir, intel, nvidia) = switched("one", FORMAT);
        let out = dir.0.join("clip.mp4");
        let saved = save_joined(&[intel.files(), nvidia.files()], 10 * S, None, &out).unwrap();
        assert_eq!(saved.start, 59 * S / 2);
        let bytes = std::fs::read(&out).unwrap();
        assert_eq!(count(&bytes, NVIDIA_SPS), 1);
        assert_eq!(count(&bytes, INTEL_SPS), 0);
    }

    #[test]
    fn sound_carries_on_across_the_switch_without_a_gap_or_overlap() {
        let (dir, intel, nvidia) = switched("sound", FORMAT);
        let out = dir.0.join("clip.mp4");
        let saved = save_joined(&[intel.files(), nvidia.files()], 30 * S, None, &out).unwrap();
        let bytes = std::fs::read(&out).unwrap();
        let sounds = count(&bytes, b"sint") + count(&bytes, b"snvd");
        // One sound packet per 1024 samples from the cut to the end, give or take one.
        let expected = (saved.end - saved.start) / AAC;
        assert!(
            (sounds as i64 - expected).abs() <= 2,
            "{sounds} vs {expected}"
        );
        // The Intel sound runs until the first NVIDIA picture at 19.5 s.
        let last_intel = (0..)
            .map(|n| n * AAC)
            .take_while(|t| *t < 39 * S / 2)
            .last()
            .unwrap();
        assert_eq!(count(&bytes, format!("sint{last_intel:012}").as_bytes()), 1);
        assert_eq!(
            count(&bytes, format!("sint{:012}", last_intel + AAC).as_bytes()),
            0
        );
    }

    #[test]
    fn a_recording_of_another_size_is_left_out() {
        let small = Format {
            width: 1280,
            height: 720,
            fps: 60,
        };
        let (dir, intel, nvidia) = switched("size", small);
        let out = dir.0.join("clip.mp4");
        let saved = save_joined(&[intel.files(), nvidia.files()], 30 * S, None, &out).unwrap();
        assert_eq!(saved.start, 39 * S / 2);
        assert_eq!(count(&std::fs::read(&out).unwrap(), b"int0"), 0);
    }

    #[test]
    fn a_new_recording_without_a_picture_yet_is_ignored() {
        let dir = TempDir::new("nopicture");
        let intel = record(&dir.0.join("intel"), &INTEL, FORMAT, (0, 20 * S), 0);
        let empty = BufferWriter::create(&dir.0.join("nvidia"), FORMAT, 300 * S).unwrap();
        let out = dir.0.join("clip.mp4");
        let saved = save_joined(&[intel.files(), empty.files()], 30 * S, None, &out).unwrap();
        assert_eq!(saved.start, 0);
        assert!(20 * S - saved.end <= 1, "{}", saved.end);
    }

    #[test]
    fn a_second_clip_starts_where_the_first_one_ended() {
        let (dir, intel, nvidia) = switched("second", FORMAT);
        let out = dir.0.join("clip.mp4");
        let stretches = [intel.files(), nvidia.files()];
        // The first clip ended at 25.2 s; the keyframe before that is at 24.5 s.
        let after = Some(252 * S / 10);
        let saved = save_joined(&stretches, 30 * S, after, &out).unwrap();
        assert_eq!(saved.start, 49 * S / 2);
        let bytes = std::fs::read(&out).unwrap();
        assert_eq!(count(&bytes, b"nvd001469"), 0, "already in the first clip");
        assert_eq!(count(&bytes, b"nvd002399"), 1, "newest picture");
    }

    #[test]
    fn a_second_clip_still_goes_back_over_a_move_to_the_other_chip() {
        let (dir, intel, nvidia) = switched("secondjoin", FORMAT);
        let out = dir.0.join("clip.mp4");
        let stretches = [intel.files(), nvidia.files()];
        let saved = save_joined(&stretches, 30 * S, Some(15 * S), &out).unwrap();
        assert_eq!(saved.start, 15 * S);
    }

    #[test]
    fn long_after_the_last_clip_a_clip_has_its_full_length() {
        let (dir, intel, nvidia) = switched("longago", FORMAT);
        let out = dir.0.join("clip.mp4");
        let stretches = [intel.files(), nvidia.files()];
        let saved = save_joined(&stretches, 10 * S, Some(5 * S), &out).unwrap();
        assert_eq!(saved.start, 59 * S / 2);
    }
}

#[test]
fn right_after_a_clip_there_is_nothing_new_to_save() {
    use deskreplay::clip::has_news;
    assert!(has_news(None, 0), "no clip yet");
    assert!(!has_news(Some(60 * S), 60 * S));
    assert!(!has_news(Some(60 * S), 61 * S));
    assert!(has_news(Some(60 * S), 62 * S));
}

#[test]
fn the_part_of_a_failed_clip_can_be_saved_again() {
    use deskreplay::clip::after_failure;
    assert_eq!(after_failure(Some(100), None), None, "the first clip");
    assert_eq!(after_failure(Some(200), Some(100)), Some(100));
    // The one before the last failed while the last was already being saved.
    assert_eq!(after_failure(Some(300), Some(100)), Some(100));
    assert_eq!(after_failure(None, Some(100)), None, "a new recording");
}
