//! The drop-downs that both the settings and setup show: their choices, in the order shown,
//! and the notes that follow from them.

use deskreplay::plan::{Screen, output_size};
use deskreplay::settings::{HEIGHT_CHOICES, Quality, Settings};
use windows::Win32::Foundation::HWND;

use super::combo;

pub struct Choices<T: 'static> {
    values: &'static [T],
    name: fn(T) -> String,
}

pub const RESOLUTION: Choices<u32> = Choices {
    values: &HEIGHT_CHOICES,
    name: |height| match height {
        0 => "Full (same as screen)".into(),
        _ => format!("{height}p"),
    },
};

pub const FRAME_RATE: Choices<u32> = Choices {
    values: &[60, 30],
    name: |rate| format!("{rate} FPS"),
};

pub const QUALITY: Choices<Quality> = Choices {
    values: &[Quality::High, Quality::Medium, Quality::Low],
    name: |quality| {
        let name = match quality {
            Quality::High => "High",
            Quality::Medium => "Medium",
            Quality::Low => "Low",
        };
        name.into()
    },
};

impl<T: Copy + PartialEq> Choices<T> {
    /// Gives a drop-down these choices, with `value` chosen.
    pub fn show(&self, control: HWND, value: T) {
        let names: Vec<String> = self.values.iter().map(|v| (self.name)(*v)).collect();
        let chosen = self.values.iter().position(|v| *v == value).unwrap_or(0);
        combo::fill(control, &names, chosen);
    }

    pub fn read(&self, control: HWND) -> T {
        self.values[combo::index(control).min(self.values.len() - 1)]
    }
}

/// The size of the screen that is recorded.
pub fn screen_size(screens: &[Screen], s: &Settings) -> (u32, u32) {
    screens
        .iter()
        .find(|x| s.screen.as_ref() == Some(&x.device))
        .or_else(|| screens.iter().find(|x| x.primary))
        .map_or((1920, 1080), |x| x.size)
}

/// The size of a clip by the name that was chosen, such as 720p, wherever the app tells it.
pub fn size_name(size: (u32, u32), max_height: u32) -> String {
    match size {
        (_, height) if height == max_height => format!("{height}p"),
        (width, height) => format!("{width}×{height}"),
    }
}

/// Names the screen's own size, so a smaller clip does not look like a fault.
pub fn resolution_note(screen: (u32, u32), s: &Settings) -> String {
    let (width, height) = screen;
    let clip = output_size(screen, s.max_height);
    if clip.1 < height {
        format!(
            "Clips are {}×{}. Your screen is {width}×{height}.",
            clip.0, clip.1
        )
    } else {
        format!("Your screen's full {width}×{height}.")
    }
}

#[cfg(test)]
mod tests {
    use deskreplay::settings::FPS_CHOICES;

    use super::*;

    #[test]
    fn every_frame_rate_the_app_supports_can_be_chosen() {
        let mut shown = FRAME_RATE.values.to_vec();
        shown.sort_unstable();
        assert_eq!(shown, FPS_CHOICES);
    }

    #[test]
    fn choices_read_back_as_they_were_shown() {
        let control = HWND(1234 as *mut _);
        for quality in [Quality::Low, Quality::Medium, Quality::High] {
            QUALITY.show(control, quality);
            assert_eq!(QUALITY.read(control), quality);
        }
        RESOLUTION.show(control, 0);
        assert_eq!(RESOLUTION.read(control), 0);
        combo::forget(control);
    }

    #[test]
    fn a_clips_size_has_the_name_that_was_chosen() {
        assert_eq!(size_name((1280, 720), 720), "720p");
        assert_eq!(size_name((1920, 1080), 1080), "1080p");
        assert_eq!(size_name((1920, 1080), 0), "1920×1080");
        // More was chosen than the screen has.
        assert_eq!(size_name((1920, 1080), 1440), "1920×1080");
    }

    #[test]
    fn a_resolution_below_the_screens_says_so() {
        let note = |max_height| {
            let s = Settings {
                max_height,
                ..Settings::default()
            };
            resolution_note((1920, 1080), &s)
        };
        assert_eq!(note(720), "Clips are 1280×720. Your screen is 1920×1080.");
        for most in [0, 1080, 1440] {
            assert_eq!(note(most), "Your screen's full 1920×1080.");
        }
    }
}
