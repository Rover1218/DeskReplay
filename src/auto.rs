//! Automatic chip choice on PCs with two graphics chips: decides from how busy other
//! programs keep the game chip whether a game is running on it.
//!
//! While nothing uses the game chip, recording stays on the chip that shows the desktop, so
//! the game chip can sleep and the battery lasts longer. While a game keeps it busy, the
//! game chip is awake anyway and recording moves there, where it uses less RAM.

use std::time::Duration;

/// Other programs keep the game chip at least this busy (percent): something like a game.
pub const BUSY_PERCENT: f64 = 10.0;
/// Below this the game chip counts as unused.
pub const QUIET_PERCENT: f64 = 3.0;
/// How long the game chip must stay busy before recording moves to it, so that a moment of
/// use (a program starting) does not move it.
pub const BUSY_FOR: Duration = Duration::from_secs(5);
/// How long the game chip must stay unused before recording moves back. Long enough for a
/// loading screen or a minute in the game's menu.
pub const QUIET_FOR: Duration = Duration::from_secs(60);

/// Decides from repeated measurements whether a game is running on the game chip.
#[derive(Clone, Debug)]
pub struct GameWatch {
    game: bool,
    busy: Duration,
    quiet: Duration,
    /// Programs that drew hard on the game chip while the game ran: the game, and anything
    /// else that works the chip like one.
    players: Vec<u32>,
}

/// At most this many players are remembered, newest last.
const MOST_PLAYERS: usize = 8;

impl GameWatch {
    pub fn new(game_running: bool) -> Self {
        Self {
            game: game_running,
            busy: Duration::ZERO,
            quiet: Duration::ZERO,
            players: Vec::new(),
        }
    }

    pub fn game_running(&self) -> bool {
        self.game
    }

    /// Whether program `process` drew hard on the game chip during the game now running.
    pub fn is_player(&self, process: u32) -> bool {
        self.game && self.players.contains(&process)
    }

    /// Adds one measurement: other programs kept the game chip `percent` busy over `over`;
    /// `drawer` is the program that drew most (its id and how busy it kept the 3D engine).
    pub fn add_from(&mut self, percent: f64, drawer: Option<(u32, f64)>, over: Duration) {
        self.add(percent, over);
        if !self.game {
            self.players.clear();
            return;
        }
        let Some((process, _)) = drawer.filter(|(_, drawing)| *drawing >= BUSY_PERCENT) else {
            return;
        };
        if !self.players.contains(&process) {
            if self.players.len() == MOST_PLAYERS {
                self.players.remove(0);
            }
            self.players.push(process);
        }
    }

    /// Adds one measurement: other programs kept the game chip `percent` busy over `over`.
    pub fn add(&mut self, percent: f64, over: Duration) {
        if percent >= BUSY_PERCENT {
            self.busy += over;
            self.quiet = Duration::ZERO;
        } else if percent < QUIET_PERCENT {
            self.quiet += over;
            self.busy = Duration::ZERO;
        } else {
            // Light use, such as a video call: not a game, but the chip is not asleep either.
            self.busy = Duration::ZERO;
            self.quiet = Duration::ZERO;
        }
        if !self.game && self.busy >= BUSY_FOR {
            self.game = true;
        } else if self.game && self.quiet >= QUIET_FOR {
            self.game = false;
        }
    }
}

/// What is known about the program in front when a clip is saved.
#[derive(Clone, Copy, Debug)]
pub struct InFront {
    /// Windows' Game Bar knows it as a game.
    pub listed: bool,
    /// It covers its whole screen.
    pub fullscreen: bool,
    /// It drew hard on the game chip while the game now running ran.
    pub busy_on_game_chip: bool,
    /// The game chip also shows the desktop (a PC with one chip, say), so videos and the
    /// like keep it busy too.
    pub game_chip_shows_desktop: bool,
}

/// Whether the program in front is a game, so its clips get a folder of their own.
pub fn is_game(front: &InFront) -> bool {
    front.listed
        || (front.busy_on_game_chip && (front.fullscreen || !front.game_chip_shows_desktop))
}

#[cfg(test)]
mod tests {
    use super::*;

    const TICK: Duration = Duration::from_secs(2);

    fn feed(watch: &mut GameWatch, percent: f64, seconds: u64) {
        for _ in 0..seconds / 2 {
            watch.add(percent, TICK);
        }
    }

    #[test]
    fn a_game_chip_kept_busy_for_five_seconds_means_a_game_is_running() {
        let mut watch = GameWatch::new(false);
        feed(&mut watch, 40.0, 4);
        assert!(!watch.game_running());
        feed(&mut watch, 40.0, 2);
        assert!(watch.game_running());
    }

    #[test]
    fn short_bursts_are_not_a_game() {
        let mut watch = GameWatch::new(false);
        for _ in 0..30 {
            feed(&mut watch, 60.0, 4);
            feed(&mut watch, 0.0, 2);
        }
        assert!(!watch.game_running());
    }

    #[test]
    fn the_game_has_ended_after_a_quiet_minute() {
        let mut watch = GameWatch::new(true);
        feed(&mut watch, 0.5, 58);
        assert!(watch.game_running());
        feed(&mut watch, 0.5, 2);
        assert!(!watch.game_running());
    }

    #[test]
    fn a_moment_of_use_starts_the_quiet_minute_again() {
        let mut watch = GameWatch::new(true);
        feed(&mut watch, 0.0, 50);
        feed(&mut watch, 25.0, 2);
        feed(&mut watch, 0.0, 50);
        assert!(watch.game_running());
    }

    #[test]
    fn light_use_neither_starts_nor_ends_a_game() {
        let mut idle = GameWatch::new(false);
        let mut playing = GameWatch::new(true);
        for watch in [&mut idle, &mut playing] {
            feed(watch, 5.0, 600);
        }
        assert!(!idle.game_running());
        assert!(playing.game_running());
    }

    #[test]
    fn a_long_gap_between_measurements_counts_in_full() {
        let mut watch = GameWatch::new(false);
        watch.add(50.0, Duration::from_secs(6));
        assert!(watch.game_running());
    }

    #[test]
    fn the_program_drawing_hard_on_the_game_chip_is_a_player() {
        let mut watch = GameWatch::new(false);
        watch.add_from(40.0, Some((42, 35.0)), Duration::from_secs(4));
        assert!(!watch.is_player(42), "no game yet");
        watch.add_from(40.0, Some((42, 35.0)), TICK);
        assert!(watch.is_player(42));
        assert!(!watch.is_player(7));
    }

    #[test]
    fn a_program_drawing_little_is_not_a_player_even_while_the_chip_is_busy() {
        // A video: the chip's video engine is busy, but the program hardly draws.
        let mut watch = GameWatch::new(false);
        watch.add_from(30.0, Some((42, 4.0)), Duration::from_secs(10));
        assert!(watch.game_running());
        assert!(!watch.is_player(42));
    }

    #[test]
    fn the_game_stays_a_player_while_another_program_draws_more() {
        let mut watch = GameWatch::new(false);
        watch.add_from(40.0, Some((42, 35.0)), Duration::from_secs(6));
        watch.add_from(30.0, Some((7, 25.0)), TICK);
        assert!(watch.is_player(42), "the game, in its menu");
        assert!(watch.is_player(7));
    }

    #[test]
    fn players_stay_through_a_loading_screen_and_go_when_the_game_ends() {
        let mut watch = GameWatch::new(false);
        watch.add_from(40.0, Some((42, 35.0)), Duration::from_secs(6));
        watch.add_from(0.0, None, Duration::from_secs(20));
        assert!(watch.is_player(42));
        watch.add_from(0.0, None, Duration::from_secs(40));
        assert!(!watch.is_player(42));
    }

    fn front() -> InFront {
        InFront {
            listed: false,
            fullscreen: false,
            busy_on_game_chip: false,
            game_chip_shows_desktop: false,
        }
    }

    #[test]
    fn a_program_windows_knows_as_a_game_is_a_game() {
        assert!(is_game(&InFront {
            listed: true,
            ..front()
        }));
    }

    #[test]
    fn the_program_keeping_a_separate_game_chip_busy_is_a_game_even_in_a_window() {
        assert!(is_game(&InFront {
            busy_on_game_chip: true,
            ..front()
        }));
    }

    #[test]
    fn on_a_pc_with_one_chip_the_busiest_program_is_a_game_only_when_it_fills_the_screen() {
        let video_in_a_window = InFront {
            busy_on_game_chip: true,
            game_chip_shows_desktop: true,
            ..front()
        };
        assert!(!is_game(&video_in_a_window));
        assert!(is_game(&InFront {
            fullscreen: true,
            ..video_in_a_window
        }));
    }

    #[test]
    fn a_full_screen_program_that_does_not_use_the_game_chip_is_not_a_game() {
        assert!(!is_game(&InFront {
            fullscreen: true,
            ..front()
        }));
    }
}
