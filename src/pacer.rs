//! Picks frames so that the average rate matches the chosen FPS, even when the screen's
//! refresh rate is not a multiple of it (144 Hz down to 60 FPS).

use crate::packet::TICKS_PER_SECOND;

pub struct Pacer {
    interval: i64,
    next: Option<i64>,
}

impl Pacer {
    pub fn new(fps: u32) -> Self {
        Self { interval: TICKS_PER_SECOND / i64::from(fps.max(1)), next: None }
    }

    /// When the next frame may be taken; `None` before the first one.
    pub fn next_due(&self) -> Option<i64> {
        self.next
    }

    /// True if a frame at `time` should be recorded.
    pub fn due(&mut self, time: i64) -> bool {
        let Some(next) = self.next else {
            self.next = Some(time + self.interval);
            return true;
        };
        // Frame times wobble a little; do not skip a frame for being slightly early.
        if time + self.interval / 8 < next {
            return false;
        }
        // Keep to the grid, unless the screen was still and the grid is long past.
        let on_grid = next + self.interval;
        self.next = Some(if on_grid > time { on_grid } else { time + self.interval });
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn taken(refresh: i64, fps: u32, seconds: i64) -> usize {
        let mut pacer = Pacer::new(fps);
        (0..refresh * seconds).filter(|i| pacer.due(i * TICKS_PER_SECOND / refresh)).count()
    }

    #[test]
    fn averages_60_fps_from_a_144_hz_screen() {
        assert!((599..=601).contains(&taken(144, 60, 10)), "{}", taken(144, 60, 10));
    }

    #[test]
    fn keeps_every_frame_when_rates_match() {
        assert!((599..=600).contains(&taken(60, 60, 10)), "{}", taken(60, 60, 10));
    }

    #[test]
    fn does_not_burst_after_a_still_screen() {
        let mut pacer = Pacer::new(60);
        assert!(pacer.due(0));
        let later = 5 * TICKS_PER_SECOND;
        assert!(pacer.due(later));
        assert!(!pacer.due(later + 10_000), "1 ms later is too soon");
    }
}
