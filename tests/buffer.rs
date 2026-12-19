mod common;
use common::*;
use deskreplay::buffer::{BufferWriter, SegmentReader};
use deskreplay::packet::{Kind, TICKS_PER_SECOND as S};

fn pictures(files: &[std::path::PathBuf]) -> Vec<i64> {
    let mut times = Vec::new();
    for f in files {
        times.extend(
            SegmentReader::open(f)
                .unwrap()
                .filter(|p| p.kind == Kind::Video)
                .map(|p| p.time),
        );
    }
    times
}

#[test]
fn packets_come_back_exactly_as_written() {
    let dir = TempDir::new("roundtrip");
    let w = record(&dir.0, 5 * S, 3, 60 * S);
    let reader = SegmentReader::open(&w.files()[0]).unwrap();
    assert_eq!(reader.format(), FORMAT);
    let first = reader.into_iter().next().unwrap();
    assert_eq!(
        (first.kind, first.time, first.key),
        (Kind::Video, 5 * S, true)
    );
    assert_eq!(first.data, picture(0, true));
}

#[test]
fn every_file_starts_with_a_keyframe_and_lasts_about_ten_seconds() {
    let dir = TempDir::new("rotate");
    let w = record(&dir.0, 0, 35, 600 * S);
    let files = w.files();
    assert_eq!(files.len(), 4);
    for (i, f) in files.iter().enumerate() {
        let first = SegmentReader::open(f)
            .unwrap()
            .find(|p| p.kind == Kind::Video)
            .unwrap();
        assert!(first.key);
        assert_eq!(first.time, i as i64 * 10 * S);
    }
}

#[test]
fn old_files_go_but_the_kept_time_never_falls_short() {
    let dir = TempDir::new("prune");
    let w = record(&dir.0, 0, 95, 30 * S);
    let times = pictures(&w.files());
    assert!(times.last().unwrap() - times[0] >= 30 * S);
    assert!(std::fs::read_dir(&dir.0).unwrap().count() <= 5);
}

#[test]
fn a_power_cut_loses_only_the_damaged_end() {
    let dir = TempDir::new("torn");
    let w = record(&dir.0, 0, 5, 60 * S);
    let file = w.files()[0].clone();
    drop(w);
    let whole = std::fs::read(&file).unwrap();
    std::fs::write(&file, &whole[..whole.len() - 7]).unwrap();
    let cut = SegmentReader::open(&file).unwrap().count();
    std::fs::write(&file, &whole).unwrap();
    assert_eq!(cut, SegmentReader::open(&file).unwrap().count() - 1);
    // Zeros left behind by the file system, as after a real power cut.
    let mut zeros = whole.clone();
    let half = zeros.len() / 2;
    zeros[half..].fill(0);
    std::fs::write(&file, &zeros).unwrap();
    let count = SegmentReader::open(&file).unwrap().count();
    assert!(count > 50, "kept {count}");
}

#[test]
fn a_damaged_length_does_not_ask_for_gigabytes() {
    let dir = TempDir::new("length");
    let w = record(&dir.0, 0, 1, 60 * S);
    let file = w.files()[0].clone();
    drop(w);
    let mut bytes = std::fs::read(&file).unwrap();
    let at = deskreplay::buffer::FILE_HEADER;
    bytes[at..at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
    std::fs::write(&file, &bytes).unwrap();
    assert_eq!(SegmentReader::open(&file).unwrap().count(), 0);
}

#[test]
fn nothing_is_stored_before_the_first_keyframe() {
    let dir = TempDir::new("firstkey");
    let mut w = BufferWriter::create(&dir.0, FORMAT, 60 * S).unwrap();
    let late = deskreplay::packet::Packet {
        kind: Kind::Video,
        time: 0,
        duration: 1,
        key: false,
        data: picture(1, false),
    };
    w.push(&late).unwrap();
    assert!(w.files().is_empty());
}

#[test]
fn the_buffer_knows_where_its_newest_picture_ends() {
    let dir = TempDir::new("end");
    let empty = BufferWriter::create(&dir.0.join("empty"), FORMAT, 300 * S).unwrap();
    assert_eq!(empty.end(), None);
    let w = record(&dir.0.join("full"), 7 * S, 25, 300 * S);
    let end = w.end().unwrap();
    assert!((32 * S - 1..=32 * S).contains(&end), "{end}");
}
