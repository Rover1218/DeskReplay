//! The "This PC" page: which chip shows the desktop, which runs games, the screens, the
//! sound devices and which programs are using each chip right now.

use std::fmt::Write;
use std::time::Duration;

use deskreplay::plan::{Chip, Method, Plan, Screen};
use deskreplay::win::{audio, detect};

/// How long chip use is measured for.
const MEASURE: Duration = Duration::from_secs(1);
/// Programs below this share of a chip are left out.
const SHOW_FROM: f64 = 0.5;
const MOST_PROGRAMS: usize = 6;

/// Builds the report; takes about a second. Call with COM started on this thread.
/// `state` describes the recording when there is no plan, such as "Starting…".
pub fn build(plan: Option<&Plan>, state: &str) -> String {
    let mut out = String::new();
    let chips = detect::chips().unwrap_or_default();
    let screens = detect::screens().unwrap_or_default();
    chips_section(&mut out, &chips, &screens);
    screens_section(&mut out, &chips, &screens);
    recording_section(&mut out, plan, state);
    users_section(&mut out, &chips);
    sound_section(&mut out);
    out.replace('\n', "\r\n")
}

fn chip_name(chips: &[Chip], id: i64) -> String {
    chips
        .iter()
        .find(|c| c.id == id)
        .map_or_else(|| format!("chip {id:#x}"), |c| c.name.clone())
}

fn chips_section(out: &mut String, chips: &[Chip], screens: &[Screen]) {
    let _ = writeln!(out, "GRAPHICS CHIPS");
    if chips.is_empty() {
        let _ = writeln!(out, "  None found.");
    }
    for chip in chips {
        let mut roles = Vec::new();
        let shown: Vec<&str> = screens
            .iter()
            .filter(|s| s.chip == chip.id)
            .map(|s| s.name.as_str())
            .collect();
        if !shown.is_empty() {
            roles.push(format!("shows the desktop on {}", shown.join(", ")));
        }
        if chip.game {
            roles.push("Windows runs games on it".into());
        }
        let kind = if chip.integrated {
            "built into the processor"
        } else {
            "separate graphics card"
        };
        let _ = writeln!(out, "  {} ({kind})", chip.name);
        if !roles.is_empty() {
            let _ = writeln!(out, "    {}", roles.join("; "));
        }
        let encoder = chip
            .encoder
            .as_deref()
            .unwrap_or("none, so it cannot record");
        let _ = writeln!(out, "    Video encoder: {encoder}");
    }
    let _ = writeln!(out);
}

fn screens_section(out: &mut String, chips: &[Chip], screens: &[Screen]) {
    let _ = writeln!(out, "SCREENS");
    if screens.is_empty() {
        let _ = writeln!(out, "  None found.");
    }
    for s in screens {
        let main = if s.primary { ", main screen" } else { "" };
        let _ = writeln!(
            out,
            "  {}: {}×{} at {} Hz{main}, shown by {}",
            s.name,
            s.size.0,
            s.size.1,
            s.refresh,
            chip_name(chips, s.chip)
        );
    }
    let wgc = if detect::wgc_supported() {
        "available"
    } else {
        "not available on this Windows"
    };
    let _ = writeln!(out, "  Windows Graphics Capture: {wgc}");
    let _ = writeln!(out);
}

fn recording_section(out: &mut String, plan: Option<&Plan>, state: &str) {
    let _ = writeln!(out, "RECORDING");
    match plan {
        Some(plan) => {
            let method = match plan.method {
                Method::Wgc => "Windows Graphics Capture",
                Method::Duplication => "Desktop Duplication",
            };
            let _ = writeln!(
                out,
                "  {} at {}×{}, {:.0} Mbit/s, captured with {method}, encoded on {}",
                plan.screen.name,
                plan.size.0,
                plan.size.1,
                f64::from(plan.bitrate) / 1e6,
                plan.chip.name
            );
            let _ = writeln!(out, "  Why: {}", plan.why);
        }
        None => {
            let _ = writeln!(out, "  {state}");
        }
    }
    let _ = writeln!(out);
}

fn users_section(out: &mut String, chips: &[Chip]) {
    let _ = writeln!(out, "USING EACH CHIP RIGHT NOW (measured over 1 second)");
    let users = detect::chip_users(MEASURE);
    for chip in chips {
        let busy: Vec<String> = users
            .iter()
            .filter(|u| u.chip == chip.id && u.percent >= SHOW_FROM)
            .take(MOST_PROGRAMS)
            .map(|u| {
                let name = if u.process == std::process::id() {
                    "DeskReplay (this app)".to_string()
                } else {
                    detect::program_name(u.process)
                        .unwrap_or_else(|| format!("program {}", u.process))
                };
                format!("{name} {:.0}%", u.percent)
            })
            .collect();
        let list = if busy.is_empty() {
            "nothing busy".to_string()
        } else {
            busy.join(", ")
        };
        let _ = writeln!(out, "  {}: {list}", chip.name);
    }
    match detect::foreground_app() {
        Some(app) => {
            let full = if app.fullscreen { ", full screen" } else { "" };
            let _ = writeln!(out, "  In front: {}{full}", app.name);
        }
        None => {
            let _ = writeln!(out, "  In front: the desktop");
        }
    }
    let _ = writeln!(out);
}

fn sound_section(out: &mut String) {
    let _ = writeln!(out, "SOUND");
    match audio::default_device(true) {
        Ok(d) => {
            let _ = writeln!(out, "  PC sound plays on: {}", d.name);
        }
        Err(_) => {
            let _ = writeln!(out, "  PC sound plays on: no speakers or headphones found");
        }
    }
    let default_mic = audio::default_device(false).ok();
    match audio::microphones() {
        Ok(mics) if !mics.is_empty() => {
            for mic in mics {
                let default = if default_mic.as_ref() == Some(&mic) {
                    " (Windows default)"
                } else {
                    ""
                };
                let _ = writeln!(out, "  Microphone: {}{default}", mic.name);
            }
        }
        _ => {
            let _ = writeln!(out, "  Microphone: none plugged in");
        }
    }
}
