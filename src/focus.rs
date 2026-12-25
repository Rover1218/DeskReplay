//! Staying on the game: which game clips are about, and what recording shows while another
//! program is in front.
//!
//! While the game can't be seen at all, because it is minimised, recording waits. That time
//! is cut out, so everything on the tape follows on without a gap: a clip still holds the
//! last minutes of the game, however long the person was away.

use std::collections::VecDeque;
use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::packet::TICKS_PER_SECOND;

/// Sound that is still on its way when recording goes on is a moment old, so older waits only
/// count with their length.
const MOST_GAPS: usize = 16;

/// A stretch of time that is not on the tape.
#[derive(Clone, Copy, Debug)]
struct Gap {
    from: i64,
    to: i64,
}

/// Turns the time something was seen or heard into its time on the tape.
#[derive(Debug, Default)]
pub struct Tape {
    gaps: VecDeque<Gap>,
    /// The length of gaps no longer in `gaps`.
    forgotten: i64,
    /// Since when recording waits.
    waiting: Option<i64>,
}

impl Tape {
    pub fn is_waiting(&self) -> bool {
        self.waiting.is_some()
    }

    fn wait(&mut self, from: i64) {
        let after = self.gaps.back().map_or(from, |gap| gap.to);
        self.waiting.get_or_insert(from.max(after));
    }

    fn go_on(&mut self, at: i64) {
        let Some(from) = self.waiting.take() else {
            return;
        };
        let to = at.max(from);
        self.gaps.push_back(Gap { from, to });
        if self.gaps.len() > MOST_GAPS
            && let Some(gap) = self.gaps.pop_front()
        {
            self.forgotten += gap.to - gap.from;
        }
    }

    /// The time on the tape, and whether `time` was in a gap; that whole gap is one moment.
    fn find(&self, time: i64) -> (i64, bool) {
        let mut removed = self.forgotten;
        for gap in &self.gaps {
            if time < gap.from {
                return (time - removed, false);
            }
            if time < gap.to {
                return (gap.from - removed, true);
            }
            removed += gap.to - gap.from;
        }
        match self.waiting {
            Some(from) if time >= from => (from - removed, true),
            _ => (time - removed, false),
        }
    }

    /// Where sound heard from `time` on goes; none if recording waited then. The piece of
    /// `length` that a wait ended in counts as just before what comes after it.
    fn sound(&self, time: i64, length: i64) -> Option<i64> {
        let (place, in_gap) = self.find(time);
        if !in_gap {
            return Some(place);
        }
        let gap = self.gaps.iter().find(|gap| time < gap.to)?;
        let early = gap.to - time;
        (time >= gap.from && early < length).then_some(place - early)
    }

    /// Where a picture from `time` goes, after the one at `last`. Never none: the pictures
    /// that follow build on it.
    pub fn picture(&self, time: i64, last: Option<i64>) -> i64 {
        /// Times on the tape must go up.
        const LEAST_STEP: i64 = 10_000;
        let (time, _) = self.find(time);
        last.map_or(time, |last| time.max(last + LEAST_STEP))
    }
}

/// Sound comes in pieces of one length that players put end to end, whatever their times say.
/// So a wait can only cut out whole pieces, and this picks them such that sound never is
/// further from its picture than half a piece (11 ms), however many waits there were.
#[derive(Debug, Default)]
pub struct SoundTrack {
    end: Option<i64>,
    /// How much later than it was heard sound is put on the tape.
    shift: i64,
}

impl SoundTrack {
    /// Where the piece heard from `time` on goes, if it is wanted.
    pub fn place(&mut self, tape: &Tape, time: i64, length: i64) -> Option<i64> {
        /// Times are rounded, so pieces that follow each other can be this far apart.
        const ROUNDING: u64 = 100;
        let heard = tape.sound(time, length)?;
        if let Some(end) = self.end
            && end.abs_diff(heard + self.shift) > ROUNDING
        {
            self.shift = match end - heard {
                late if late > length / 2 => return None,
                late if late >= -length => late,
                // A real gap in the sound.
                _ => 0,
            };
        }
        let place = heard + self.shift;
        self.end = Some(place + length);
        Some(place)
    }
}

/// The game that clips stay on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Target {
    /// Windows' handle of its window.
    pub window: isize,
    pub process: u32,
}

/// What is being recorded.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Scene {
    /// Everything on the screen.
    #[default]
    Screen,
    /// Only the game's own window, behind what is in front.
    GameBehind,
    /// Nothing: the game can't be seen.
    Waiting,
}

#[derive(Debug, Default)]
struct State {
    target: Option<Target>,
    /// Another program is in front of the game.
    away: bool,
    scene: Scene,
    tape: Tape,
    /// The recording that decides about the tape.
    driver: u64,
    /// Why the game's window can't be recorded, until the app has noted it.
    trouble: Option<String>,
}

/// Shared by the app, which knows the game, and the recording.
#[derive(Debug, Default)]
pub struct Focus {
    state: Mutex<State>,
}

impl Focus {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn follow(&self, target: Option<Target>) {
        self.state().target = target;
    }

    pub fn target(&self) -> Option<Target> {
        self.state().target
    }

    pub fn scene(&self) -> Scene {
        self.state().scene
    }

    /// While recording moves to the other chip, two recordings run. Only one of them, the
    /// one whose pictures count, decides when the tape waits.
    pub fn let_drive(&self, driver: u64) {
        self.state().driver = driver;
    }

    /// Nothing is recorded from `now` until the next picture. `away` says whether that is
    /// because the person left the game.
    pub fn wait(&self, driver: u64, away: bool, now: i64) {
        let mut state = self.state();
        if state.driver == driver {
            state.away = away;
            state.scene = Scene::Waiting;
            state.tape.wait(now);
        }
    }

    /// A picture of `scene` from `time` comes next.
    pub fn show(&self, driver: u64, scene: Scene, time: i64) {
        let mut state = self.state();
        if state.driver == driver {
            state.away = scene == Scene::GameBehind;
            state.scene = scene;
            state.tape.go_on(time);
        }
    }

    pub fn note_trouble(&self, why: String) {
        self.state().trouble = Some(why);
    }

    pub fn take_trouble(&self) -> Option<String> {
        self.state().trouble.take()
    }

    pub fn is_waiting(&self) -> bool {
        self.state().tape.is_waiting()
    }

    /// Whether there are no pictures only because the game can't be seen. Back in the game
    /// there must be some again soon, or something is wrong.
    pub fn has_reason_to_wait(&self) -> bool {
        let state = self.state();
        state.away && state.tape.is_waiting()
    }

    pub fn sound(&self, track: &mut SoundTrack, time: i64, length: i64) -> Option<i64> {
        track.place(&self.state().tape, time, length)
    }

    pub fn picture(&self, time: i64, last: Option<i64>) -> i64 {
        self.state().tape.picture(time, last)
    }
}

/// Back in the game, the whole screen is recorded only after this long: Windows lets the game
/// grow over the other programs, which must not be in the clip.
const SETTLE: i64 = TICKS_PER_SECOND * 2 / 5;

/// Follows whether the person is away from the game, so another program is in front of it.
#[derive(Debug, Default)]
pub struct Presence {
    away: bool,
    /// Since when the game is in front again.
    back: Option<i64>,
}

impl Presence {
    /// `front` is the program in front; for a moment there is none, and then nothing changes.
    pub fn is_away(
        &mut self,
        target: Option<Target>,
        front: Option<u32>,
        is_minimised: bool,
        now: i64,
    ) -> bool {
        self.away = match (target, front) {
            (None, _) => false,
            (Some(_), None) => self.away,
            (Some(target), Some(front)) if front != target.process => {
                self.back = None;
                true
            }
            (Some(_), Some(_)) => self.away && !self.has_settled(is_minimised, now),
        };
        if !self.away {
            self.back = None;
        }
        self.away
    }

    fn has_settled(&mut self, is_minimised: bool, now: i64) -> bool {
        if is_minimised {
            self.back = None;
            return false;
        }
        now - *self.back.get_or_insert(now) >= SETTLE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GAME: Target = Target {
        window: 7,
        process: 42,
    };

    const DRIVER: u64 = 3;
    /// Shorter than any time between two sounds here.
    const SHORT: i64 = 1;

    #[test]
    fn without_a_wait_times_stay_as_they_are() {
        let tape = Tape::default();
        assert_eq!(tape.sound(1_000, SHORT), Some(1_000));
        assert_eq!(tape.picture(1_000, None), 1_000);
    }

    #[test]
    fn the_time_spent_waiting_is_cut_out() {
        let mut tape = Tape::default();
        tape.wait(1_000);
        assert!(tape.is_waiting());
        assert_eq!(tape.sound(900, SHORT), Some(900), "handed over late");
        assert_eq!(tape.sound(1_500, SHORT), None);
        tape.go_on(5_000);
        assert!(!tape.is_waiting());
        assert_eq!(tape.sound(4_999, SHORT), None, "still not wanted");
        assert_eq!(tape.sound(5_000, SHORT), Some(1_000), "where it stopped");
        assert_eq!(tape.sound(5_600, SHORT), Some(1_600));
    }

    #[test]
    fn several_waits_add_up() {
        let mut tape = Tape::default();
        for i in 0..100 {
            tape.wait(i * 10_000 + 1_000);
            tape.go_on(i * 10_000 + 6_000);
        }
        assert_eq!(tape.sound(1_000_000, SHORT), Some(500_000));
        assert_eq!(tape.gaps.len(), MOST_GAPS);
    }

    #[test]
    fn waiting_twice_or_going_on_twice_changes_nothing() {
        let mut tape = Tape::default();
        tape.go_on(500);
        tape.wait(1_000);
        tape.wait(2_000);
        tape.go_on(3_000);
        tape.go_on(4_000);
        assert_eq!(tape.sound(4_000, SHORT), Some(2_000));
    }

    #[test]
    fn a_wait_can_neither_begin_nor_end_before_the_last_one() {
        let mut tape = Tape::default();
        tape.wait(1_000);
        tape.go_on(3_000);
        tape.wait(2_000);
        tape.go_on(2_500);
        assert_eq!(tape.sound(3_500, SHORT), Some(1_500));
    }

    #[test]
    fn no_picture_is_left_out_and_their_times_go_up() {
        let mut tape = Tape::default();
        // One that was still on its way through the encoder.
        tape.wait(1_000_000);
        let late = tape.picture(1_005_000, Some(990_000));
        assert_eq!(late, 1_000_000);
        tape.go_on(9_000_000);
        let next = tape.picture(9_000_000, Some(late));
        assert!(next > late);
        assert_eq!(tape.picture(9_166_667, Some(next)), 1_166_667);
    }

    #[test]
    fn sound_stays_with_its_picture_however_often_recording_waits() {
        /// An AAC packet: 1024 samples at 48 kHz.
        const PIECE: i64 = 213_333;
        let (mut tape, mut track) = (Tape::default(), SoundTrack::default());
        let (mut time, mut end, mut seed) = (0, 0, 1i64);
        let mut worst = 0;
        for _ in 0..500 {
            seed = seed * 48_271 % 2_147_483_647;
            let until = time + 5 * PIECE + seed % 1_000_000;
            tape.wait(until);
            let back = until + 3 * PIECE + seed % 3_000_000;
            tape.go_on(back);
            while time < back + 4 * PIECE {
                if let Some(place) = track.place(&tape, time, PIECE) {
                    assert_eq!(place, end, "end to end");
                    end = place + PIECE;
                    // Where a picture from the same moment goes. In the wait there is none.
                    if !(until - PIECE..back).contains(&time) {
                        worst = worst.max((place - tape.picture(time, None)).abs());
                    }
                }
                time += PIECE;
            }
        }
        assert!(worst <= PIECE / 2 + 1, "{worst}");
    }

    #[test]
    fn rounded_times_do_not_add_up_over_a_day() {
        let (tape, mut track) = (Tape::default(), SoundTrack::default());
        // 1024 samples take 213,333 and a third.
        for i in (0..4_000_000).map(|i| i * 640_000 / 3) {
            assert_eq!(track.place(&tape, i, 213_333), Some(i));
        }
    }

    #[test]
    fn a_picture_ends_the_wait_and_says_what_is_shown() {
        let focus = Focus::default();
        focus.let_drive(DRIVER);
        assert_eq!(focus.scene(), Scene::Screen);
        focus.wait(DRIVER, true, 1_000);
        assert_eq!((focus.scene(), focus.is_waiting()), (Scene::Waiting, true));
        focus.show(DRIVER, Scene::GameBehind, 1_500);
        assert_eq!(
            (focus.scene(), focus.is_waiting()),
            (Scene::GameBehind, false)
        );
        focus.show(DRIVER, Scene::Screen, 2_000);
        assert_eq!(focus.picture(2_000, None), 1_500);
    }

    #[test]
    fn waiting_is_only_right_while_the_person_is_away() {
        let focus = Focus::default();
        focus.let_drive(DRIVER);
        assert!(!focus.has_reason_to_wait());
        focus.wait(DRIVER, true, 1_000);
        assert!(focus.has_reason_to_wait());
        focus.show(DRIVER, Scene::GameBehind, 1_100);
        assert!(!focus.has_reason_to_wait(), "pictures come");
        focus.wait(DRIVER, false, 2_000);
        assert!(focus.is_waiting() && !focus.has_reason_to_wait());
    }

    #[test]
    fn a_recording_that_is_only_starting_leaves_the_tape_alone() {
        let focus = Focus::default();
        focus.let_drive(DRIVER);
        focus.show(DRIVER, Scene::Screen, 0);
        focus.wait(DRIVER + 1, true, 1_000);
        assert!(!focus.is_waiting());
        focus.wait(DRIVER, true, 2_000);
        focus.show(DRIVER + 1, Scene::GameBehind, 3_000);
        assert!(focus.is_waiting());
        focus.let_drive(DRIVER + 1);
        focus.show(DRIVER + 1, Scene::GameBehind, 4_000);
        assert!(!focus.is_waiting());
    }

    fn seen(presence: &mut Presence, front: Option<u32>, now: i64) -> bool {
        presence.is_away(Some(GAME), front, false, now)
    }

    #[test]
    fn away_is_when_another_program_is_in_front_of_the_game() {
        let mut presence = Presence::default();
        assert!(!presence.is_away(None, Some(1), false, 0), "no game");
        assert!(!seen(&mut presence, Some(42), 0));
        assert!(!seen(&mut presence, None, 1), "between two windows");
        assert!(seen(&mut presence, Some(1), 2), "at once");
        assert!(seen(&mut presence, None, 3));
        assert!(!presence.is_away(None, Some(1), false, 4), "the game ended");
    }

    #[test]
    fn back_in_the_game_the_other_programs_get_time_to_go_out_of_sight() {
        let mut presence = Presence::default();
        assert!(seen(&mut presence, Some(1), 0));
        assert!(seen(&mut presence, Some(42), 1_000));
        assert!(seen(&mut presence, Some(42), 999 + SETTLE));
        assert!(!seen(&mut presence, Some(42), 1_000 + SETTLE));
        assert!(!seen(&mut presence, Some(42), 1_001 + SETTLE));

        // Only a glance at the game in between does not count.
        assert!(seen(&mut presence, Some(1), 10 * SETTLE));
        assert!(seen(&mut presence, Some(42), 11 * SETTLE));
        assert!(seen(&mut presence, Some(1), 11 * SETTLE + 5));
        assert!(seen(&mut presence, Some(42), 20 * SETTLE));

        // Nor does time in which its window still is minimised.
        assert!(presence.is_away(Some(GAME), Some(42), true, 30 * SETTLE));
        assert!(seen(&mut presence, Some(42), 31 * SETTLE));
        assert!(!seen(&mut presence, Some(42), 32 * SETTLE));
    }
}
