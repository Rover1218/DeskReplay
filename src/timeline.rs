//! Which programs were in front while the replay was recorded. A clip saved just after
//! leaving a game still belongs to the game, because most of it shows the game.

use std::collections::VecDeque;
use std::time::Duration;

/// A program in front.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Front<'a> {
    pub name: &'a str,
    pub game: bool,
}

/// One program in front without a break, all of it as a game or none of it.
#[derive(Clone, Debug)]
struct Stretch {
    /// `None` is the desktop.
    name: Option<String>,
    game: bool,
    time: Duration,
}

/// A program's time in front, and how much of it the program was taken for a game.
///
/// It counts as a game if that was at least half. Not all of it, because it takes some
/// seconds to tell that a game runs; and not any of it, because a browser showing a video
/// full screen can pass for a game for a while.
struct Program<'a> {
    name: &'a str,
    time: Duration,
    as_game: Duration,
}

/// What was in front, oldest first, counted only while recording.
#[derive(Clone, Debug, Default)]
pub struct Timeline {
    stretches: VecDeque<Stretch>,
}

impl Timeline {
    /// A new recording has begun: nothing from before is in it.
    pub fn clear(&mut self) {
        self.stretches.clear();
    }

    /// Puts back what was taken away, from just before what is here now.
    pub fn put_before(&mut self, mut older: Timeline) {
        older.stretches.append(&mut self.stretches);
        *self = older;
    }

    /// `front` was in front for `time`. Only the newest `keep` is remembered.
    pub fn add(&mut self, front: Option<Front>, time: Duration, keep: Duration) {
        let (name, game) = (front.map(|f| f.name), front.is_some_and(|f| f.game));
        match self.stretches.back_mut() {
            Some(last) if last.name.as_deref() == name && last.game == game => last.time += time,
            _ => self.stretches.push_back(Stretch {
                name: name.map(str::to_string),
                game,
                time,
            }),
        }
        self.forget_before(keep);
    }

    fn forget_before(&mut self, keep: Duration) {
        let total: Duration = self.stretches.iter().map(|s| s.time).sum();
        let mut extra = total.saturating_sub(keep);
        while let Some(first) = self.stretches.front_mut() {
            if first.time > extra {
                first.time -= extra;
                break;
            }
            extra -= first.time;
            self.stretches.pop_front();
        }
    }

    /// The game that was in front longest, if games were in front for at least half of what
    /// is remembered.
    pub fn main_game(&self) -> Option<&str> {
        let total: Duration = self.stretches.iter().map(|s| s.time).sum();
        let games: Vec<(&str, Duration)> = self
            .programs()
            .into_iter()
            .filter(|p| p.as_game * 2 >= p.time)
            .map(|p| (p.name, p.time))
            .collect();
        let played: Duration = games.iter().map(|(_, time)| *time).sum();
        games
            .into_iter()
            .max_by_key(|(_, time)| *time)
            .filter(|_| played * 2 >= total)
            .map(|(name, _)| name)
    }

    /// Each program's time in front, added up.
    fn programs(&self) -> Vec<Program<'_>> {
        let mut programs: Vec<Program> = Vec::new();
        for stretch in &self.stretches {
            let Some(name) = stretch.name.as_deref() else {
                continue;
            };
            let as_game = if stretch.game {
                stretch.time
            } else {
                Duration::ZERO
            };
            match programs.iter_mut().find(|p| p.name == name) {
                Some(program) => {
                    program.time += stretch.time;
                    program.as_game += as_game;
                }
                None => programs.push(Program {
                    name,
                    time: stretch.time,
                    as_game,
                }),
            }
        }
        programs
    }

    /// What a clip of the replay is about, when `front` is in front as it is saved: the game
    /// most of it shows, or else the program in front.
    pub fn subject<'a>(&'a self, front: Option<Front<'a>>) -> Option<Front<'a>> {
        self.main_game()
            .map(|name| Front { name, game: true })
            .or(front)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEEP: Duration = Duration::from_secs(120);
    const VALORANT: Option<Front> = Some(Front {
        name: "VALORANT",
        game: true,
    });
    const OTHER_GAME: Option<Front> = Some(Front {
        name: "Forza",
        game: true,
    });
    const DISCORD: Option<Front> = Some(Front {
        name: "Discord",
        game: false,
    });

    /// Adds each program second by second, as the app does.
    fn timeline(parts: &[(Option<Front>, u64)]) -> Timeline {
        let mut timeline = Timeline::default();
        for (front, seconds) in parts {
            for _ in 0..*seconds {
                timeline.add(*front, Duration::from_secs(1), KEEP);
            }
        }
        timeline
    }

    #[test]
    fn a_clip_saved_after_leaving_the_game_belongs_to_the_game() {
        let timeline = timeline(&[(VALORANT, 600), (DISCORD, 30)]);
        assert_eq!(timeline.subject(DISCORD), VALORANT);
        assert_eq!(timeline.subject(None), VALORANT);
    }

    #[test]
    fn a_clip_that_mostly_shows_something_else_does_not() {
        let timeline = timeline(&[(VALORANT, 600), (DISCORD, 61)]);
        assert_eq!(timeline.subject(DISCORD), DISCORD);
        assert_eq!(timeline.subject(None), None);
    }

    #[test]
    fn a_clip_saved_in_a_game_just_begun_belongs_to_that_game() {
        let timeline = timeline(&[(DISCORD, 100), (VALORANT, 20)]);
        assert_eq!(timeline.subject(VALORANT), VALORANT);
    }

    #[test]
    fn of_two_games_the_one_shown_longest_counts() {
        let timeline = timeline(&[(VALORANT, 100), (OTHER_GAME, 20)]);
        assert_eq!(timeline.subject(OTHER_GAME), VALORANT);
    }

    #[test]
    fn going_back_and_forth_adds_up() {
        let timeline = timeline(&[(VALORANT, 35), (DISCORD, 25), (VALORANT, 35), (None, 25)]);
        assert_eq!(timeline.main_game(), Some("VALORANT"));
    }

    #[test]
    fn time_before_a_program_was_known_to_be_a_game_counts_too() {
        let not_yet = Some(Front {
            name: "VALORANT",
            game: false,
        });
        let timeline = timeline(&[(not_yet, 15), (VALORANT, 40), (DISCORD, 50)]);
        assert_eq!(timeline.main_game(), Some("VALORANT"));
    }

    #[test]
    fn a_browser_is_no_game_for_showing_a_video_full_screen_for_a_while() {
        let browser = |game| {
            Some(Front {
                name: "Browser",
                game,
            })
        };
        let timeline = timeline(&[(browser(false), 80), (browser(true), 40)]);
        assert_eq!(timeline.subject(browser(false)), browser(false));
    }

    #[test]
    fn only_the_newest_part_is_remembered() {
        let timeline = timeline(&[(VALORANT, 5000), (DISCORD, 119)]);
        let total: Duration = timeline.stretches.iter().map(|s| s.time).sum();
        assert_eq!(total, KEEP);
        assert_eq!(timeline.stretches.len(), 2);
    }

    #[test]
    fn a_shorter_replay_forgets_the_rest_at_once() {
        let mut timeline = timeline(&[(VALORANT, 100), (DISCORD, 19)]);
        timeline.add(DISCORD, Duration::from_secs(1), Duration::from_secs(20));
        assert_eq!(timeline.main_game(), None);
    }

    #[test]
    fn what_a_failed_clip_showed_counts_again() {
        let mut now = timeline(&[(DISCORD, 5)]);
        now.put_before(timeline(&[(VALORANT, 60)]));
        assert_eq!(now.subject(DISCORD), VALORANT);
    }

    #[test]
    fn a_new_recording_starts_with_nothing() {
        let mut timeline = timeline(&[(VALORANT, 100)]);
        timeline.clear();
        assert_eq!(timeline.subject(DISCORD), DISCORD);
        assert_eq!(timeline.subject(None), None);
    }
}
