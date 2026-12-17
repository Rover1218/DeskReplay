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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    Wgc,
    Duplication,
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

pub fn choose(
    settings: &Settings,
    screens: &[Screen],
    chips: &[Chip],
    wgc: bool,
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
            ChipChoice::Auto if game.is_some() => (
                game,
                "Its memory is on the graphics card, so recording uses very little RAM.",
            ),
            ChipChoice::Auto => (desktop, "It shows the desktop and has a video encoder."),
        }
    };
    let chip = chip
        .or_else(any)
        .ok_or("No graphics chip here can encode H.264 video.")?
        .clone();
    let size = output_size(screen.size, settings.max_height);
    Ok(Plan {
        bitrate: settings.bitrate(size),
        why: why.into(),
        screen,
        chip,
        method,
        size,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn auto_records_on_the_game_chip_of_a_laptop() {
        let (screens, chips) = laptop();
        let plan = choose(&Settings::default(), &screens, &chips, true).unwrap();
        assert_eq!(
            (plan.chip.id, plan.method, plan.size),
            (NVIDIA, Method::Wgc, (1920, 1080))
        );
    }

    #[test]
    fn the_desktop_chip_can_be_chosen_to_save_battery() {
        let (screens, chips) = laptop();
        let settings = Settings {
            chip: ChipChoice::Desktop,
            ..Settings::default()
        };
        assert_eq!(
            choose(&settings, &screens, &chips, true).unwrap().chip.id,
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
        let plan = choose(&settings, &screens, &chips, true).unwrap();
        assert_eq!((plan.chip.id, plan.method), (INTEL, Method::Duplication));
    }

    #[test]
    fn without_graphics_capture_falls_back_to_duplication() {
        let (screens, chips) = laptop();
        assert_eq!(
            choose(&Settings::default(), &screens, &chips, false)
                .unwrap()
                .method,
            Method::Duplication
        );
    }

    #[test]
    fn a_chip_without_encoder_is_skipped() {
        let (screens, mut chips) = laptop();
        chips[1].encoder = None;
        assert_eq!(
            choose(&Settings::default(), &screens, &chips, true)
                .unwrap()
                .chip
                .id,
            INTEL
        );
        chips[0].encoder = None;
        assert!(choose(&Settings::default(), &screens, &chips, true).is_err());
    }

    #[test]
    fn a_desktop_pc_with_one_card_uses_that_card() {
        let (mut screens, chips) = laptop();
        screens[0].chip = NVIDIA;
        let plan = choose(&Settings::default(), &screens, &chips[1..], true).unwrap();
        assert_eq!(plan.chip.id, NVIDIA);
    }

    #[test]
    fn a_screen_that_was_unplugged_falls_back_to_the_main_one() {
        let (screens, chips) = laptop();
        let settings = Settings {
            screen: Some(r"\\.\DISPLAY7".into()),
            ..Settings::default()
        };
        assert_eq!(
            choose(&settings, &screens, &chips, true)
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
