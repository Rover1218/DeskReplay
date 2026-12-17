//! Picks frames so that the average rate matches the chosen FPS, even when the screen's
//! refresh rate is not a multiple of it (144 Hz down to 60 FPS).

use crate::packet::TICKS_PER_SECOND;

pub struct Pacer {
    interval: i64,
    next: Option<i64>,
}

impl Pacer {
    pub fn new(fps: u32) -> Self {
        Self {
            interval: TICKS_PER_SECOND / i64::from(fps.max(1)),
            next: None,
        }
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
        self.next = Some(if on_grid > time {
            on_grid
        } else {
            time + self.interval
        });
        true
    }
}

/// Moves picture times onto an even grid, so clips play smoothly although a 144 Hz screen
/// gives pictures 14 and 21 ms apart. Times stay strictly increasing.
pub struct Grid {
    fps: i64,
    origin: Option<i64>,
    last: i64,
}

impl Grid {
    pub fn new(fps: u32) -> Self {
        Self {
            fps: i64::from(fps.max(1)),
            origin: None,
            last: -1,
        }
    }

    pub fn snap(&mut self, time: i64) -> i64 {
        let origin = *self.origin.get_or_insert(time);
        let half = TICKS_PER_SECOND / self.fps / 2;
        let slot = ((time - origin + half) * self.fps)
            .div_euclid(TICKS_PER_SECOND)
            .max(self.last + 1);
        self.last = slot;
        origin + slot * TICKS_PER_SECOND / self.fps
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_evens_out_pictures_from_a_144_hz_screen() {
        let (mut pacer, mut grid) = (Pacer::new(60), Grid::new(60));
        let times: Vec<i64> = (0..1440)
            .map(|i| i * TICKS_PER_SECOND / 144)
            .filter(|t| pacer.due(*t))
            .map(|t| grid.snap(t))
            .collect();
        let steps: Vec<i64> = times.windows(2).map(|w| w[1] - w[0]).collect();
        assert!(
            steps.iter().all(|s| (166_666..=166_667).contains(s)),
            "{:?}",
            &steps[..10]
        );
    }

    #[test]
    fn grid_never_repeats_or_goes_back() {
        let mut grid = Grid::new(60);
        let first = grid.snap(1_000_000);
        assert!(grid.snap(1_000_100) > first);
        assert!(grid.snap(900_000) > first);
    }

    #[test]
    fn grid_keeps_real_time_after_a_still_screen() {
        let mut grid = Grid::new(60);
        grid.snap(0);
        let later = grid.snap(5 * TICKS_PER_SECOND + 30_000);
        assert_eq!(later, 5 * TICKS_PER_SECOND);
    }

    #[test]
    fn grid_does_not_drift_over_an_hour() {
        let mut grid = Grid::new(60);
        let hour = 3600 * TICKS_PER_SECOND;
        grid.snap(0);
        assert_eq!(grid.snap(hour), hour);
    }

    fn taken(refresh: i64, fps: u32, seconds: i64) -> usize {
        let mut pacer = Pacer::new(fps);
        (0..refresh * seconds)
            .filter(|i| pacer.due(i * TICKS_PER_SECOND / refresh))
            .count()
    }

    #[test]
    fn averages_60_fps_from_a_144_hz_screen() {
        assert!(
            (599..=601).contains(&taken(144, 60, 10)),
            "{}",
            taken(144, 60, 10)
        );
    }

    #[test]
    fn keeps_every_frame_when_rates_match() {
        assert!(
            (599..=600).contains(&taken(60, 60, 10)),
            "{}",
            taken(60, 60, 10)
        );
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
