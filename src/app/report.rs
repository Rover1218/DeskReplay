//! The "This PC" page: what is recorded and why, the chips and what they are for, which
//! programs use each chip right now, the screens and the sound devices. It is cards of rows,
//! like the settings, so it reads at a glance.

use std::time::Duration;

use deskreplay::plan::{Chip, Method, Plan, Screen};
use deskreplay::win::{audio, detect};

use super::store;
use super::ui::plain_name;

/// How long chip use is measured for.
const MEASURE: Duration = Duration::from_secs(1);
/// Programs below this share of a chip are left out.
const SHOW_FROM: f64 = 0.5;
const MOST_PROGRAMS: usize = 4;
/// Between the parts of a note.
const DOT: &str = "  ·  ";

/// One thing, and what there is to say about it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub title: String,
    pub note: String,
}

impl Line {
    fn new(title: impl Into<String>, note: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            note: note.into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Section {
    pub heading: String,
    pub lines: Vec<Line>,
}

impl Section {
    fn new(heading: &str, lines: Vec<Line>) -> Self {
        Self {
            heading: heading.into(),
            lines,
        }
    }
}

/// Looks at the PC; takes about a second. Call with COM started on this thread. `state`
/// describes the recording when there is no plan, such as "Starting…".
pub fn build(plan: Option<&Plan>, state: &str) -> Vec<Section> {
    let chips = detect::chips().unwrap_or_default();
    let screens = detect::screens().unwrap_or_default();
    let users: Vec<(i64, String, f64)> = detect::chip_users(MEASURE)
        .into_iter()
        .filter(|u| u.percent >= SHOW_FROM)
        .map(|u| (u.chip, program(u.process), u.percent))
        .collect();
    let front = detect::foreground_app().map(|app| {
        let full = if app.fullscreen { ", full screen" } else { "" };
        format!("{}{full}", app.name)
    });
    let speakers = audio::default_device(true).ok().map(|d| d.name);
    let default_mic = audio::default_device(false).ok();
    let mics: Vec<(String, bool)> = audio::microphones()
        .unwrap_or_default()
        .into_iter()
        .map(|mic| {
            let default = default_mic.as_ref() == Some(&mic);
            (mic.name, default)
        })
        .collect();
    vec![
        recording(plan, state),
        chips_now(&chips, &users, front.as_deref()),
        chips_found(&chips, &screens),
        screens_found(&screens, &chips, detect::wgc_supported()),
        sound(speakers.as_deref(), &mics),
        about(store::is_store_copy()),
    ]
}

fn program(process: u32) -> String {
    if process == std::process::id() {
        return "DeskReplay".into();
    }
    detect::program_name(process).unwrap_or_else(|| format!("program {process}"))
}

fn recording(plan: Option<&Plan>, state: &str) -> Section {
    let lines = match plan {
        Some(plan) => {
            let chip = plain_name(&plan.chip.name);
            let title = format!("{} at {}×{}", plan.screen.name, plan.size.0, plan.size.1);
            let mut about = vec![
                format!("video made by {chip}"),
                format!("{:.0} Mbit/s", f64::from(plan.bitrate) / 1e6),
            ];
            // Only the unusual way of capturing is worth a word.
            if plan.method == Method::Duplication {
                about.push("Desktop Duplication".into());
            }
            vec![
                Line::new(title, about.join(DOT)),
                Line::new(format!("Why {chip}"), plan.why.clone()),
            ]
        }
        None => vec![Line::new(state, "")],
    };
    Section::new("Recording", lines)
}

/// `users` are programs using a chip: its id, the program's name and its share.
fn chips_now(chips: &[Chip], users: &[(i64, String, f64)], front: Option<&str>) -> Section {
    let mut lines: Vec<Line> = chips
        .iter()
        .map(|chip| {
            let busy: Vec<String> = users
                .iter()
                .filter(|(id, _, _)| *id == chip.id)
                .take(MOST_PROGRAMS)
                .map(|(_, name, percent)| format!("{name} {percent:.0}%"))
                .collect();
            let note = if busy.is_empty() {
                "Nothing busy".to_string()
            } else {
                busy.join(DOT)
            };
            Line::new(plain_name(&chip.name), note)
        })
        .collect();
    lines.push(Line::new("In front", front.unwrap_or("The desktop")));
    Section::new("Right now, measured over 1 second", lines)
}

fn chips_found(chips: &[Chip], screens: &[Screen]) -> Section {
    let mut lines: Vec<Line> = chips
        .iter()
        .map(|chip| {
            let kind = if chip.integrated {
                "Built into the processor"
            } else {
                "Separate graphics card"
            };
            let mut parts = vec![kind.to_string()];
            let shown: Vec<&str> = screens
                .iter()
                .filter(|s| s.chip == chip.id)
                .map(|s| s.name.as_str())
                .collect();
            match shown.as_slice() {
                [] => {}
                _ if screens.len() == 1 => parts.push("shows the desktop".into()),
                _ => parts.push(format!("shows {}", shown.join(", "))),
            }
            if chip.game {
                parts.push("runs games".into());
            }
            parts.push(match chip.encoder {
                Some(_) => "can record".into(),
                None => "has no video encoder, so it cannot record".into(),
            });
            Line::new(plain_name(&chip.name), parts.join(DOT))
        })
        .collect();
    if lines.is_empty() {
        lines.push(Line::new("None found", ""));
    }
    Section::new("Graphics chips", lines)
}

fn screens_found(screens: &[Screen], chips: &[Chip], wgc: bool) -> Section {
    let mut lines: Vec<Line> = screens
        .iter()
        .map(|s| {
            let chip = chips
                .iter()
                .find(|c| c.id == s.chip)
                .map_or_else(|| "an unknown chip".into(), |c| plain_name(&c.name));
            let mut parts = vec![format!("{}×{} at {} Hz", s.size.0, s.size.1, s.refresh)];
            if s.primary {
                parts.push("main screen".into());
            }
            parts.push(format!("shown by {chip}"));
            Line::new(s.name.clone(), parts.join(DOT))
        })
        .collect();
    if lines.is_empty() {
        lines.push(Line::new("None found", ""));
    }
    if !wgc {
        lines.push(Line::new(
            "Windows Graphics Capture",
            "Not available on this Windows, so screens are recorded another way",
        ));
    }
    Section::new("Screens", lines)
}

/// `mics` are the microphones' names, and whether each is Windows' default.
fn sound(speakers: Option<&str>, mics: &[(String, bool)]) -> Section {
    let mut lines = vec![Line::new(
        "PC sound plays on",
        speakers.unwrap_or("No speakers or headphones found"),
    )];
    if mics.is_empty() {
        lines.push(Line::new("Microphone", "None plugged in"));
    }
    for (name, default) in mics {
        let default = if *default { " (Windows' default)" } else { "" };
        lines.push(Line::new("Microphone", format!("{name}{default}")));
    }
    Section::new("Sound", lines)
}

/// The version, which people are asked for when they report a problem.
fn about(from_store: bool) -> Section {
    let title = concat!("DeskReplay ", env!("CARGO_PKG_VERSION"));
    let source = env!("CARGO_PKG_REPOSITORY").trim_start_matches("https://");
    let mut parts = vec!["Open source, MIT licence", source];
    if from_store {
        parts.insert(0, "From the Microsoft Store");
    }
    Section::new("About", vec![Line::new(title, parts.join(DOT))])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chips() -> Vec<Chip> {
        vec![
            Chip {
                id: 1,
                name: "Intel(R) UHD Graphics".into(),
                integrated: true,
                game: false,
                encoder: Some("Intel® Quick Sync Video H.264 Encoder MFT".into()),
            },
            Chip {
                id: 2,
                name: "NVIDIA GeForce RTX 3060 Laptop GPU".into(),
                integrated: false,
                game: true,
                encoder: None,
            },
        ]
    }

    fn screens() -> Vec<Screen> {
        vec![Screen {
            device: r"\\.\DISPLAY1".into(),
            name: "Built-in screen".into(),
            size: (1920, 1080),
            refresh: 144,
            primary: true,
            chip: 1,
        }]
    }

    #[test]
    fn each_chip_says_what_it_is_for() {
        let section = chips_found(&chips(), &screens());
        assert_eq!(section.lines[0].title, "Intel UHD Graphics");
        assert_eq!(
            section.lines[0].note,
            "Built into the processor  ·  shows the desktop  ·  can record"
        );
        assert!(section.lines[1].note.contains("runs games"));
        assert!(section.lines[1].note.contains("cannot record"));
    }

    #[test]
    fn busy_programs_are_listed_under_their_chip() {
        let users = vec![
            (1, "DeskReplay".to_string(), 20.4),
            (1, "Desktop Window Manager".to_string(), 12.0),
        ];
        let section = chips_now(&chips(), &users, None);
        assert_eq!(
            section.lines[0].note,
            "DeskReplay 20%  ·  Desktop Window Manager 12%"
        );
        assert_eq!(section.lines[1].note, "Nothing busy");
        assert_eq!(section.lines[2], Line::new("In front", "The desktop"));
    }

    #[test]
    fn screens_name_their_size_and_chip() {
        let section = screens_found(&screens(), &chips(), true);
        assert_eq!(
            section.lines[0].note,
            "1920×1080 at 144 Hz  ·  main screen  ·  shown by Intel UHD Graphics"
        );
        assert_eq!(section.lines.len(), 1, "what works needs no line");
        let old = screens_found(&screens(), &chips(), false);
        assert!(old.lines[1].note.starts_with("Not available"));
    }

    #[test]
    fn the_version_and_where_it_came_from_are_shown() {
        let line = &about(false).lines[0];
        assert_eq!(
            line.title,
            concat!("DeskReplay ", env!("CARGO_PKG_VERSION"))
        );
        assert!(line.note.contains("MIT licence"), "{}", line.note);
        assert!(
            line.note.ends_with("github.com/Rover1218/DeskReplay"),
            "{}",
            line.note
        );
        let store = &about(true).lines[0];
        assert!(store.note.starts_with("From the Microsoft Store"));
    }

    #[test]
    fn no_plan_shows_the_state_and_no_microphone_is_said() {
        assert_eq!(recording(None, "Paused.").lines, [Line::new("Paused.", "")]);
        let section = sound(None, &[]);
        assert_eq!(section.lines[1].note, "None plugged in");
    }
}
