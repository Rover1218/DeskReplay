//! The rules behind starting the app again after a crash, apart from Windows: what counts as
//! a crash, how long to wait before each try, and what the next start needs to know. The
//! watching itself is in `app/watcher.rs`.

use std::time::Duration;

/// An app that ran this long was fine, so its crash is not one more in a row.
const STEADY: Duration = Duration::from_secs(10 * 60);
/// How long to wait before each start, for crashes in a row. After the last one it stays off:
/// something is wrong that starting again does not cure.
const WAITS: [Duration; 4] = [
    Duration::from_secs(1),
    Duration::from_secs(10),
    Duration::from_secs(60),
    Duration::from_secs(5 * 60),
];

/// Windows' fault codes begin here; programs end themselves with small numbers, and so does
/// Task Manager when somebody ends one there.
const FAULTS: u32 = 0x8000_0000;
/// What PowerShell's Stop-Process and Ctrl+C in a terminal leave: somebody's wish too.
const STOPPED: [u32; 2] = [u32::MAX, 0xC000_013A];

/// Whether a program that ended with `code` crashed. If not, it ended by itself or somebody
/// ended it, and it should stay that way.
pub fn is_crash(code: u32) -> bool {
    code >= FAULTS && !STOPPED.contains(&code)
}

/// Crashes in a row, with the one of an app that ran for `ran`.
pub fn in_a_row(before: u32, ran: Duration) -> u32 {
    if ran >= STEADY {
        1
    } else {
        before.saturating_add(1)
    }
}

/// How long to wait after that many crashes in a row; none to leave it.
pub fn wait(in_a_row: u32) -> Option<Duration> {
    WAITS.get(in_a_row.saturating_sub(1) as usize).copied()
}

const PAUSED: &str = "paused";
const MIC: &str = "microphone muted";

/// What the person had switched off for now. It is not in the settings, because quitting
/// forgets it, but a crash must not: they may have had a reason not to be recorded.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Hushed {
    pub paused: bool,
    pub mic: bool,
}

impl Hushed {
    /// As the app notes it down while it runs, with its process id.
    pub fn note(self, id: u32) -> String {
        let mut note = id.to_string();
        for (on, word) in [(self.paused, PAUSED), (self.mic, MIC)] {
            if on {
                note.push('\n');
                note.push_str(word);
            }
        }
        note
    }

    pub fn read(note: &str) -> Self {
        let has = |word| note.lines().any(|line| line.trim() == word);
        Self {
            paused: has(PAUSED),
            mic: has(MIC),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINUTE: Duration = Duration::from_secs(60);

    #[test]
    fn windows_own_fault_codes_are_crashes() {
        // Access violation, abort (also Rust's, when memory runs out), stack overflow, no
        // memory for a program part, a C++ exception and a breakpoint.
        for code in [
            0xC000_0005,
            0xC000_0409,
            0xC000_00FD,
            0xC000_0017,
            0xE06D_7363,
            0x8000_0003,
        ] {
            assert!(is_crash(code), "{code:08X}");
        }
    }

    #[test]
    fn an_app_that_quit_or_was_ended_by_somebody_stays_off() {
        // Quit, Task Manager, PowerShell's Stop-Process, Ctrl+C, and a debugger's end.
        for code in [0, 1, u32::MAX, 0xC000_013A, 0x4001_0004] {
            assert!(!is_crash(code), "{code:08X}");
        }
    }

    #[test]
    fn it_waits_longer_after_each_crash_and_then_gives_up() {
        let crashes = |n| (0..n).fold(0, |before, _| in_a_row(before, MINUTE));

        let waits: Vec<_> = (1..=4).map(|n| wait(crashes(n)).unwrap()).collect();

        assert!(waits.is_sorted() && waits[0] <= Duration::from_secs(2));
        assert_eq!(wait(crashes(5)), None);
        assert_eq!(wait(crashes(50)), None);
    }

    #[test]
    fn a_crash_after_a_long_good_run_counts_as_the_first() {
        assert_eq!(in_a_row(4, 10 * MINUTE), 1);
        assert_eq!(in_a_row(4, 9 * MINUTE), 5);
        assert_eq!(in_a_row(u32::MAX, MINUTE), u32::MAX);
    }

    #[test]
    fn a_pause_and_a_muted_microphone_are_known_after_a_crash() {
        for paused in [false, true] {
            for mic in [false, true] {
                let hushed = Hushed { paused, mic };
                assert_eq!(Hushed::read(&hushed.note(4711)), hushed);
            }
        }
    }

    #[test]
    fn a_note_of_an_older_version_says_nothing_was_switched_off() {
        assert_eq!(Hushed::read("147988"), Hushed::default());
        assert_eq!(Hushed::read(""), Hushed::default());
    }
}
