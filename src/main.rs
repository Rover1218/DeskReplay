//! DeskReplay: keeps the last few minutes of the screen and sound, and saves them as a clip
//! when asked.

#![windows_subsystem = "windows"]

mod app;

fn main() {
    std::process::exit(app::run());
}
