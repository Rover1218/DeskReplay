//! The rules behind updates: what a release says about its setup file, and whether to believe
//! it. Only with a signature of the project's own key (scripts/sign-update.ps1), so nobody who
//! gets between this PC and the release, or into the place it lies in, can put another program
//! on the PC.

use serde::Deserialize;

use crate::win::signature::{is_signed_by, sha256, unhex};

/// The key's public half: X and Y, in hex.
const KEY: &str = include_str!("../res/update-key.txt");
/// A setup file is about 3 MB; nothing near this is one.
const MAX_SIZE: u64 = 30 * 1024 * 1024;

pub type Version = [u32; 3];

/// "1.2.3"; anything else is not a release's number.
pub fn version_of(text: &str) -> Option<Version> {
    let parts: Vec<u32> = text
        .split('.')
        .map(|part| part.parse().ok())
        .collect::<Option<_>>()?;
    parts.try_into().ok()
}

/// This program's own.
pub fn current() -> Version {
    version_of(env!("CARGO_PKG_VERSION")).unwrap_or_default()
}

/// `update.json`, as it comes.
#[derive(Deserialize)]
struct Raw {
    version: String,
    size: u64,
    sha256: String,
    signature: String,
}

/// A believed offer of a newer version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offer {
    pub version: String,
    pub size: u64,
    sha256: String,
}

/// What `update.json` comes to.
#[derive(Debug, PartialEq, Eq)]
pub enum Found {
    Newer(Offer),
    /// The project's own, of this version or an older one.
    Latest,
    /// Not signed by the project, or not an offer at all.
    Refused,
}

fn signed_text(raw: &Raw) -> String {
    format!(
        "DeskReplay update\n{}\n{}\n{}",
        raw.version, raw.size, raw.sha256
    )
}

fn believed(json: &str) -> Option<Raw> {
    let raw: Raw = serde_json::from_str(json).ok()?;
    let fits = raw.size <= MAX_SIZE;
    (fits && is_signed_by(KEY, signed_text(&raw).as_bytes(), &raw.signature)).then_some(raw)
}

/// Reads an `update.json` for a program of version `now`.
pub fn read(json: &str, now: Version) -> Found {
    let Some(raw) = believed(json) else {
        return Found::Refused;
    };
    match version_of(&raw.version) {
        Some(version) if version > now => Found::Newer(Offer {
            version: raw.version,
            size: raw.size,
            sha256: raw.sha256,
        }),
        Some(_) => Found::Latest,
        None => Found::Refused,
    }
}

impl Offer {
    /// Whether `file` is the very setup file the offer is about.
    pub fn matches(&self, file: &[u8]) -> bool {
        file.len() as u64 == self.size
            && sha256(file).is_some_and(|hash| unhex(&self.sha256).as_deref() == Some(&hash[..]))
    }
}

/// Made by scripts/sign-update.ps1 for a file with the words "not a program".
pub const SIGNED_SAMPLE: &str = r#"{"version":"0.0.1","size":13,"sha256":"677c93aa613cf4ca6ad3b1083a7bbec27e691668a5eecb02e08a93ff55049589","signature":"3ebe4c79d82f720eaef09e3e3565638b1bf3c8c088a530704db78bb0bff45300055bfb55d7ad1e9b80a14f428445362d1d26495418cc4b7a0cf7329526da51a7"}"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_by_number() {
        assert!(version_of("1.10.0") > version_of("1.9.9"));
        for not_one in ["1.0", "1.0.0-beta", "", "1.0.0.0", "1.-1.0"] {
            assert_eq!(version_of(not_one), None, "{not_one}");
        }
        assert_ne!(current(), [0, 0, 0]);
    }

    #[test]
    fn a_signed_offer_is_taken_only_when_it_is_newer() {
        let Found::Newer(offer) = read(SIGNED_SAMPLE, [0, 0, 0]) else {
            panic!("refused");
        };
        assert_eq!(offer.version, "0.0.1");
        assert!(offer.matches(b"not a program"));
        assert!(!offer.matches(b"not a programm"));
        assert!(!offer.matches(b"not a prograM"));
        assert_eq!(read(SIGNED_SAMPLE, [0, 0, 1]), Found::Latest);
        assert_eq!(read(SIGNED_SAMPLE, [1, 0, 0]), Found::Latest);
    }

    #[test]
    fn a_changed_offer_is_refused() {
        for (was, now) in [
            ("0.0.1", "9.0.0"),
            ("\"size\":13", "\"size\":14"),
            ("677c", "677d"),
            ("\"signature\":\"", "\"signature\":\"00"),
        ] {
            let changed = SIGNED_SAMPLE.replace(was, now);
            assert_ne!(changed, SIGNED_SAMPLE);
            assert_eq!(read(&changed, [0, 0, 0]), Found::Refused, "{now}");
        }
        for text in ["", "[]", "{}", "<html>not found</html>"] {
            assert_eq!(read(text, [0, 0, 0]), Found::Refused, "{text}");
        }
    }
}
