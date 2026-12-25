//! Decides how to record from what the PC has and what the person chose.

use crate::settings::{CaptureChoice, ChipChoice, Settings};

/// A graphics chip as found on the PC.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chip {
    /// Windows' adapter id (LUID).
    pub id: i64,
    pub name: String,
    /// Built into the processor, sharing the PC's RAM.
    pub integrated: bool,
    /// The chip Windows gives games.
    pub game: bool,
    /// Its H.264 hardware encoder, if it has one.
    pub encoder: Option<String>,
}

/// A screen as found on the PC.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Screen {
    /// Windows' name for it, such as `\\.\DISPLAY1`.
    pub device: String,
    /// What people call it, such as "Built-in screen" or "DELL S2721DGF".
    pub name: String,
    pub size: (u32, u32),
    pub refresh: u32,
    pub primary: bool,
    /// The chip that shows the desktop on this screen.
    pub chip: i64,
}

impl Screen {
    /// Whether recording this screen can go on now that `screens` are there: the refresh rate
    /// it has now, or none if anything else about it is different.
    pub fn unchanged_in(&self, screens: &[Screen]) -> Option<u32> {
        let now = screens.iter().find(|s| s.device == self.device)?;
        let what = |s: &Self| (s.size, s.primary, s.chip);
        (what(now) == what(self)).then_some(now.refresh)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    Wgc,
    Duplication,
}

/// The two chips Auto moves recording between.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AutoChips {
    /// Shows the screen being recorded; used while no game runs, so the game chip can sleep.
    pub desktop: i64,
    /// Used while a game keeps it busy anyway.
    pub game: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    pub screen: Screen,
    pub chip: Chip,
    pub method: Method,
    /// Size of the recorded pictures.
    pub size: (u32, u32),
    pub bitrate: u32,
    /// One sentence on why this chip was picked.
    pub why: String,
    /// Set when Auto may move recording to the other chip as games start and end.
    pub auto_chips: Option<AutoChips>,
    /// The chip games run on, which is watched to tell when one is running.
    pub game_chip: i64,
}

/// Screen size shrunk to at most `max_height` lines (0 = no limit), even in both directions.
pub fn output_size((w, h): (u32, u32), max_height: u32) -> (u32, u32) {
    let (w, h) = if max_height > 0 && h > max_height {
        (
            (u64::from(w) * u64::from(max_height) / u64::from(h)) as u32,
            max_height,
        )
    } else {
        (w, h)
    };
    (w & !1, h & !1)
}

/// Picks the screen, chip and capture method. `game_running` says whether a game keeps the
/// game chip busy, which Auto follows.
pub fn choose(
    settings: &Settings,
    screens: &[Screen],
    chips: &[Chip],
    wgc: bool,
    game_running: bool,
) -> Result<Plan, String> {
    let screen = screens
        .iter()
        .find(|s| settings.screen.as_ref() == Some(&s.device))
        .or_else(|| screens.iter().find(|s| s.primary))
        .or_else(|| screens.first())
        .ok_or("No screen was found.")?
        .clone();
    let method = match settings.capture {
        CaptureChoice::Duplication => Method::Duplication,
        CaptureChoice::Auto | CaptureChoice::Wgc if wgc => Method::Wgc,
        _ => Method::Duplication,
    };
    let encodes = |c: &&Chip| c.encoder.is_some();
    let desktop = chips.iter().find(|c| c.id == screen.chip).filter(encodes);
    let game = chips
        .iter()
        .find(|c| c.game && c.id != screen.chip && !c.integrated)
        .filter(encodes);
    let any = || chips.iter().find(encodes);
    let (chip, why) = if method == Method::Duplication {
        // Desktop Duplication only works on the chip that shows the screen.
        (
            desktop,
            "Desktop Duplication only works on the chip that shows the screen.",
        )
    } else {
        match settings.chip {
            ChipChoice::Desktop => (
                desktop.or(game),
                "You chose the chip that shows the desktop.",
            ),
            ChipChoice::Game => (game.or(desktop), "You chose the chip games run on."),
            ChipChoice::Auto => match (desktop, game) {
                (Some(_), Some(_)) if game_running => (
                    game,
                    "A game is running on it, so it is awake anyway, and recording there \
                     uses less RAM. Recording moves back to the desktop chip when the game ends.",
                ),
                (Some(_), Some(_)) => (
                    desktop,
                    "It shows the desktop, so the game chip can sleep and save battery. \
                     Recording moves to the game chip while a game runs on it.",
                ),
                (Some(_), None) => (desktop, "It shows the desktop and has a video encoder."),
                (None, _) => (
                    game,
                    "The chip that shows the desktop has no video encoder.",
                ),
            },
        }
    };
    let auto_chips = match (settings.chip, method, desktop, game) {
        (ChipChoice::Auto, Method::Wgc, Some(desktop), Some(game)) => Some(AutoChips {
            desktop: desktop.id,
            game: game.id,
        }),
        _ => None,
    };
    let chip = chip
        .or_else(any)
        .ok_or("No graphics chip here can encode H.264 video.")?
        .clone();
    let game_chip = chips.iter().find(|c| c.game).map_or(screen.chip, |c| c.id);
    let size = output_size(screen.size, settings.max_height);
    Ok(Plan {
        bitrate: settings.bitrate(size),
        why: why.into(),
        screen,
        chip,
        method,
        size,
        auto_chips,
        game_chip,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_screen_that_only_shows_more_pictures_a_second_can_go_on() {
        let (screens, _) = laptop();
        let screen = &screens[0];
        assert_eq!(screen.unchanged_in(&screens), Some(144));
        let now = |change: fn(&mut Screen)| {
            let mut other = screen.clone();
            change(&mut other);
            screen.unchanged_in(&[other])
        };
        assert_eq!(now(|s| s.refresh = 60), Some(60));
        assert_eq!(now(|s| s.size = (1280, 960)), None);
        assert_eq!(now(|s| s.primary = false), None);
        assert_eq!(now(|s| s.chip = NVIDIA), None);
        assert_eq!(screen.unchanged_in(&[]), None, "unplugged");
    }

    const INTEL: i64 = 1;
    const NVIDIA: i64 = 2;

    fn laptop() -> (Vec<Screen>, Vec<Chip>) {
        let screen = Screen {
            device: r"\\.\DISPLAY1".into(),
            name: "Built-in screen".into(),
            size: (1920, 1080),
            refresh: 144,
            primary: true,
            chip: INTEL,
        };
        let chip = |id, name: &str, integrated, game| Chip {
            id,
            name: name.into(),
            integrated,
            game,
            encoder: Some(format!("{name} encoder")),
        };
        (
            vec![screen],
            vec![
                chip(INTEL, "Intel", true, false),
                chip(NVIDIA, "NVIDIA", false, true),
            ],
        )
    }

    #[test]
    fn auto_records_on_the_desktop_chip_while_no_game_runs() {
        let (screens, chips) = laptop();
        let plan = choose(&Settings::default(), &screens, &chips, true, false).unwrap();
        assert_eq!(
            (plan.chip.id, plan.method, plan.size),
            (INTEL, Method::Wgc, (1920, 1080))
        );
        assert_eq!(
            plan.auto_chips,
            Some(AutoChips {
                desktop: INTEL,
                game: NVIDIA
            })
        );
    }

    #[test]
    fn auto_moves_to_the_game_chip_while_a_game_runs_on_it() {
        let (screens, chips) = laptop();
        let plan = choose(&Settings::default(), &screens, &chips, true, true).unwrap();
        assert_eq!(plan.chip.id, NVIDIA);
        assert!(plan.auto_chips.is_some());
    }

    #[test]
    fn a_chosen_chip_never_moves() {
        let (screens, chips) = laptop();
        for chip in [ChipChoice::Desktop, ChipChoice::Game] {
            let settings = Settings {
                chip,
                ..Settings::default()
            };
            for game in [false, true] {
                let plan = choose(&settings, &screens, &chips, true, game).unwrap();
                assert_eq!(plan.auto_chips, None, "{chip:?}");
                let expected = if chip == ChipChoice::Desktop {
                    INTEL
                } else {
                    NVIDIA
                };
                assert_eq!(plan.chip.id, expected, "{chip:?}");
            }
        }
    }

    #[test]
    fn auto_stays_on_the_game_chip_when_the_desktop_chip_cannot_encode() {
        let (screens, mut chips) = laptop();
        chips[0].encoder = None;
        let plan = choose(&Settings::default(), &screens, &chips, true, false).unwrap();
        assert_eq!((plan.chip.id, plan.auto_chips), (NVIDIA, None));
    }

    #[test]
    fn the_desktop_chip_can_be_chosen_to_save_battery() {
        let (screens, chips) = laptop();
        let settings = Settings {
            chip: ChipChoice::Desktop,
            ..Settings::default()
        };
        assert_eq!(
            choose(&settings, &screens, &chips, true, true)
                .unwrap()
                .chip
                .id,
            INTEL
        );
    }

    #[test]
    fn desktop_duplication_stays_on_the_chip_that_shows_the_screen() {
        let (screens, chips) = laptop();
        let settings = Settings {
            capture: CaptureChoice::Duplication,
            chip: ChipChoice::Game,
            ..Settings::default()
        };
        let plan = choose(&settings, &screens, &chips, true, true).unwrap();
        assert_eq!((plan.chip.id, plan.method), (INTEL, Method::Duplication));
        assert_eq!(plan.auto_chips, None);
    }

    #[test]
    fn without_graphics_capture_falls_back_to_duplication() {
        let (screens, chips) = laptop();
        assert_eq!(
            choose(&Settings::default(), &screens, &chips, false, false)
                .unwrap()
                .method,
            Method::Duplication
        );
    }

    #[test]
    fn a_chip_without_encoder_is_skipped() {
        let (screens, mut chips) = laptop();
        chips[1].encoder = None;
        let plan = choose(&Settings::default(), &screens, &chips, true, true).unwrap();
        assert_eq!((plan.chip.id, plan.auto_chips), (INTEL, None));
        chips[0].encoder = None;
        assert!(choose(&Settings::default(), &screens, &chips, true, true).is_err());
    }

    #[test]
    fn games_are_looked_for_on_the_chip_windows_gives_games() {
        let (screens, chips) = laptop();
        for chip in [ChipChoice::Auto, ChipChoice::Desktop, ChipChoice::Game] {
            let settings = Settings {
                chip,
                ..Settings::default()
            };
            let plan = choose(&settings, &screens, &chips, true, false).unwrap();
            assert_eq!(plan.game_chip, NVIDIA, "{chip:?}");
        }
    }

    #[test]
    fn with_one_chip_games_are_looked_for_on_it() {
        let (screens, mut chips) = laptop();
        chips.truncate(1);
        let plan = choose(&Settings::default(), &screens, &chips, true, false).unwrap();
        assert_eq!(plan.game_chip, INTEL);
    }

    #[test]
    fn a_desktop_pc_with_one_card_uses_that_card() {
        let (mut screens, chips) = laptop();
        screens[0].chip = NVIDIA;
        let plan = choose(&Settings::default(), &screens, &chips[1..], true, true).unwrap();
        assert_eq!((plan.chip.id, plan.auto_chips), (NVIDIA, None));
    }

    #[test]
    fn a_screen_that_was_unplugged_falls_back_to_the_main_one() {
        let (screens, chips) = laptop();
        let settings = Settings {
            screen: Some(r"\\.\DISPLAY7".into()),
            ..Settings::default()
        };
        assert_eq!(
            choose(&settings, &screens, &chips, true, false)
                .unwrap()
                .screen
                .device,
            r"\\.\DISPLAY1"
        );
    }

    #[test]
    fn big_screens_are_shrunk_and_kept_even() {
        assert_eq!(output_size((3840, 2160), 1080), (1920, 1080));
        assert_eq!(output_size((2560, 1600), 1080), (1728, 1080));
        assert_eq!(output_size((1367, 769), 0), (1366, 768));
        assert_eq!(output_size((1280, 720), 1080), (1280, 720));
    }
}
