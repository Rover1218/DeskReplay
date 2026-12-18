//! The saved clips: listing them, reading their length and naming new ones.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[derive(Clone, Debug)]
pub struct ClipFile {
    pub path: PathBuf,
    pub name: String,
    /// The folder inside the clips folder it is in, such as a game's; `None` at the top.
    pub folder: Option<String>,
    pub bytes: u64,
    pub modified: SystemTime,
    /// `None` if the file is not a readable MP4.
    pub seconds: Option<f64>,
}

/// The MP4 clips in `folder` and in the folders directly inside it (one per game), newest
/// first. A missing folder has no clips.
pub fn list(folder: &Path) -> io::Result<Vec<ClipFile>> {
    let entries: Vec<PathBuf> = match std::fs::read_dir(folder) {
        Ok(entries) => entries.filter_map(Result::ok).map(|e| e.path()).collect(),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let inside = entries.iter().filter(|p| p.is_dir()).flat_map(|dir| {
        let name = dir.file_name().map(|n| n.to_string_lossy().into_owned());
        std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
            .map(move |e| (e.path(), name.clone()))
    });
    let mut clips: Vec<ClipFile> = entries
        .iter()
        .map(|p| (p.clone(), None))
        .chain(inside)
        .filter(|(p, _)| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("mp4")))
        .filter_map(|(path, folder)| clip_file(path, folder))
        .collect();
    clips.sort_by_key(|c| std::cmp::Reverse(c.modified));
    Ok(clips)
}

fn clip_file(path: PathBuf, folder: Option<String>) -> Option<ClipFile> {
    let meta = std::fs::metadata(&path).ok()?;
    if !meta.is_file() {
        return None;
    }
    Some(ClipFile {
        name: path.file_stem()?.to_string_lossy().into_owned(),
        folder,
        bytes: meta.len(),
        modified: meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
        seconds: duration(&path).ok(),
        path,
    })
}

fn read_u32(file: &mut File) -> io::Result<u32> {
    let mut bytes = [0; 4];
    file.read_exact(&mut bytes)?;
    Ok(u32::from_be_bytes(bytes))
}

fn read_u64(file: &mut File) -> io::Result<u64> {
    let mut bytes = [0; 8];
    file.read_exact(&mut bytes)?;
    Ok(u64::from_be_bytes(bytes))
}

/// Finds the box `kind` among the boxes from `start` to `end`; returns where its content is.
fn find(file: &mut File, kind: &[u8; 4], start: u64, end: u64) -> io::Result<(u64, u64)> {
    let mut at = start;
    while at + 8 <= end {
        file.seek(SeekFrom::Start(at))?;
        let size = u64::from(read_u32(file)?);
        let mut name = [0; 4];
        file.read_exact(&mut name)?;
        let (header, size) = match size {
            0 => (8, end - at),
            1 => (16, read_u64(file)?),
            n => (8, n),
        };
        if size < header {
            break;
        }
        if &name == kind {
            return Ok((at + header, (at + size).min(end)));
        }
        at += size;
    }
    Err(io::Error::new(io::ErrorKind::InvalidData, "box not found"))
}

/// The clip's length in seconds, read from its header without reading the video.
pub fn duration(path: &Path) -> io::Result<f64> {
    let mut file = File::open(path)?;
    let end = file.metadata()?.len();
    let (moov, moov_end) = find(&mut file, b"moov", 0, end)?;
    let (mvhd, _) = find(&mut file, b"mvhd", moov, moov_end)?;
    file.seek(SeekFrom::Start(mvhd))?;
    let version = read_u32(&mut file)? >> 24;
    let (scale, length) = if version == 1 {
        file.seek(SeekFrom::Current(16))?;
        (read_u32(&mut file)?, read_u64(&mut file)?)
    } else {
        file.seek(SeekFrom::Current(8))?;
        (read_u32(&mut file)?, u64::from(read_u32(&mut file)?))
    };
    if scale == 0 {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "no time scale"));
    }
    Ok(length as f64 / f64::from(scale))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LocalTime {
    pub year: u16,
    pub month: u16,
    pub day: u16,
    pub hour: u16,
    pub minute: u16,
    pub second: u16,
}

const LONGEST_APP_NAME: usize = 40;
/// Where clips go when no game was in front, and the name of clips with no program named.
pub const DESKTOP: &str = "Desktop";
/// Names Windows keeps for devices. No file or folder name may be one of them, alone or
/// before a dot.
const DEVICES: [&str; 6] = ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"];

/// Whether `base`, the part of a name before its first dot, names a device.
fn is_device(base: &str) -> bool {
    let upper = base.trim_end().to_uppercase();
    let chars: Vec<char> = upper.chars().collect();
    let numbered = chars.len() == 4
        && (upper.starts_with("COM") || upper.starts_with("LPT"))
        && (chars[3].is_ascii_digit() || "¹²³".contains(chars[3]));
    numbered || DEVICES.contains(&upper.as_str())
}

/// A program's name made fit for a file name, or `None` if nothing usable is left.
fn usable_name(app: Option<&str>) -> Option<String> {
    let app: String = app?
        .chars()
        .filter(|c| !c.is_control() && !r#"<>:"/\|?*"#.contains(*c))
        .take(LONGEST_APP_NAME)
        .collect();
    let app = app.trim().trim_end_matches(['.', ' ']);
    if app.is_empty() {
        return None;
    }
    let base_end = app.find('.').unwrap_or(app.len());
    if !is_device(&app[..base_end]) {
        return Some(app.to_string());
    }
    let (base, rest) = app.split_at(base_end);
    Some(format!("{} (app){rest}", base.trim_end()))
}

/// "Valorant 2026-12-18 03-05-11.mp4"; "Desktop …" when no program is named.
pub fn clip_name(app: Option<&str>, t: LocalTime) -> String {
    let app = usable_name(app).unwrap_or_else(|| DESKTOP.to_string());
    format!(
        "{app} {:04}-{:02}-{:02} {:02}-{:02}-{:02}.mp4",
        t.year, t.month, t.day, t.hour, t.minute, t.second
    )
}

/// The folder for a game's clips, named after it; "Desktop" for clips of anything else.
pub fn folder_name(game: Option<&str>) -> String {
    usable_name(game).unwrap_or_else(|| DESKTOP.to_string())
}

/// `folder/name`, or `folder/name (2)` and so on if that is taken.
pub fn unique_path(folder: &Path, name: &str) -> PathBuf {
    let first = folder.join(name);
    if !first.exists() {
        return first;
    }
    let (stem, extension) = name.rsplit_once('.').unwrap_or((name, "mp4"));
    (2..)
        .map(|n| folder.join(format!("{stem} ({n}).{extension}")))
        .find(|p| !p.exists())
        .unwrap_or(first)
}

/// "0:30", "1:05", "1:02:03".
pub fn length_text(seconds: f64) -> String {
    let total = seconds.round() as u64;
    let (h, m, s) = (total / 3600, total / 60 % 60, total % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// "850 KB", "71.9 MB", "1.2 GB".
pub fn size_text(bytes: u64) -> String {
    let b = bytes as f64;
    if b >= 1e9 {
        format!("{:.1} GB", b / 1_073_741_824.0)
    } else if b >= 1e6 {
        format!("{:.1} MB", b / 1_048_576.0)
    } else {
        format!("{:.0} KB", (b / 1024.0).max(1.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NIGHT: LocalTime = LocalTime {
        year: 2026,
        month: 12,
        day: 18,
        hour: 3,
        minute: 5,
        second: 9,
    };

    #[test]
    fn clips_are_named_after_the_app_and_time() {
        assert_eq!(
            clip_name(Some("VALORANT"), NIGHT),
            "VALORANT 2026-12-18 03-05-09.mp4"
        );
        assert_eq!(clip_name(None, NIGHT), "Desktop 2026-12-18 03-05-09.mp4");
    }

    #[test]
    fn characters_windows_forbids_are_removed() {
        assert_eq!(
            clip_name(Some("a<b>:c/d?.. "), NIGHT),
            "abcd 2026-12-18 03-05-09.mp4"
        );
        assert_eq!(
            clip_name(Some("???"), NIGHT),
            "Desktop 2026-12-18 03-05-09.mp4"
        );
    }

    #[test]
    fn lengths_and_sizes_read_naturally() {
        assert_eq!(length_text(30.08), "0:30");
        assert_eq!(length_text(65.0), "1:05");
        assert_eq!(length_text(3723.0), "1:02:03");
        assert_eq!(size_text(75_400_000), "71.9 MB");
        assert_eq!(size_text(900), "1 KB");
    }

    fn temp(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("deskreplay-lib-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_taken_name_gets_a_number() {
        let dir = temp("unique");
        std::fs::write(dir.join("a.mp4"), b"").unwrap();
        std::fs::write(dir.join("a (2).mp4"), b"").unwrap();
        assert_eq!(unique_path(&dir, "a.mp4"), dir.join("a (3).mp4"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn boxed(kind: &[u8; 4], content: &[u8]) -> Vec<u8> {
        let mut out = ((content.len() + 8) as u32).to_be_bytes().to_vec();
        out.extend_from_slice(kind);
        out.extend_from_slice(content);
        out
    }

    #[test]
    fn length_is_read_from_the_header() {
        let dir = temp("length");
        let mut mvhd = vec![0; 12];
        mvhd.extend_from_slice(&1000u32.to_be_bytes());
        mvhd.extend_from_slice(&30_080u32.to_be_bytes());
        let mut file = boxed(b"ftyp", b"isom");
        file.extend(boxed(b"mdat", &[7; 100]));
        file.extend(boxed(b"moov", &boxed(b"mvhd", &mvhd)));
        std::fs::write(dir.join("clip.mp4"), &file).unwrap();
        std::fs::write(dir.join("broken.mp4"), b"not a clip").unwrap();
        std::fs::write(dir.join("notes.txt"), b"").unwrap();
        let clips = list(&dir).unwrap();
        assert_eq!(clips.len(), 2);
        let clip = clips.iter().find(|c| c.name == "clip").unwrap();
        assert!((clip.seconds.unwrap() - 30.08).abs() < 1e-9);
        assert!(
            clips
                .iter()
                .find(|c| c.name == "broken")
                .unwrap()
                .seconds
                .is_none()
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn each_game_gets_a_folder_and_everything_else_goes_to_desktop() {
        assert_eq!(folder_name(Some("VALORANT")), "VALORANT");
        assert_eq!(folder_name(None), "Desktop");
        assert_eq!(folder_name(Some("Bad:Name?. ")), "BadName");
        assert_eq!(folder_name(Some(" ?? ")), "Desktop");
        // Names Windows keeps for devices cannot start a folder or file name.
        assert_eq!(folder_name(Some("con")), "con (app)");
        assert_eq!(folder_name(Some("LPT1")), "LPT1 (app)");
        assert_eq!(folder_name(Some("Aux.Client")), "Aux (app).Client");
        assert_eq!(folder_name(Some("CONIN$")), "CONIN$ (app)");
        assert_eq!(folder_name(Some("com¹")), "com¹ (app)");
        assert_eq!(folder_name(Some("Console")), "Console");
        assert_eq!(folder_name(Some("COM10")), "COM10");
    }

    #[test]
    fn a_clip_named_after_a_program_with_a_device_name_can_still_be_saved() {
        assert_eq!(
            clip_name(Some("nul.exe helper"), NIGHT),
            "nul (app).exe helper 2026-12-18 03-05-09.mp4"
        );
    }

    #[test]
    fn clips_in_folders_inside_are_listed_with_their_folder() {
        let dir = temp("folders");
        std::fs::create_dir_all(dir.join("VALORANT").join("deeper")).unwrap();
        std::fs::write(dir.join("old.mp4"), b"").unwrap();
        std::fs::write(dir.join("VALORANT").join("ace.mp4"), b"").unwrap();
        std::fs::write(dir.join("VALORANT").join("deeper").join("no.mp4"), b"").unwrap();
        let clips = list(&dir).unwrap();
        let mut found: Vec<(&str, Option<&str>)> = clips
            .iter()
            .map(|c| (c.name.as_str(), c.folder.as_deref()))
            .collect();
        found.sort();
        assert_eq!(found, [("ace", Some("VALORANT")), ("old", None)]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_missing_folder_has_no_clips() {
        assert!(list(Path::new(r"Z:\no\such\folder")).unwrap().is_empty());
    }
}
