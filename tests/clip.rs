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
