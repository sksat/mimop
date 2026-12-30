use mimop::record::time::Timeline;
use std::time::Duration;

#[derive(Clone, Copy, Debug)]
pub enum Speed {
    Max,
    Factor(f64),
}

impl std::str::FromStr for Speed {
    type Err = &'static str;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        if value == "max" {
            return Ok(Self::Max);
        }
        value
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite() && *v > 0.)
            .map(Self::Factor)
            .ok_or("use a positive finite number or max")
    }
}

pub struct Pacer {
    factor: f64,
    timeline: Timeline,
    origin: u128,
    wall_origin: Duration,
    pub slipped: Duration,
}

impl Pacer {
    pub fn new(factor: f64, tick: u64, hz: u64, wall: Duration) -> Self {
        let timeline = Timeline::new(tick, hz);
        Self {
            factor,
            origin: timeline.time_at(tick),
            timeline,
            wall_origin: wall,
            slipped: Duration::ZERO,
        }
    }

    pub fn slice(&self, hz: u64) -> u64 {
        ((hz as f64 * self.factor.min(1.) / 1000.) as u64).max(1)
    }

    pub fn delay(&mut self, tick: u64, hz: u64, wall: Duration) -> Duration {
        self.timeline.note(tick, hz);
        let elapsed = self.timeline.time_at(tick) - self.origin;
        let target = Duration::try_from_secs_f64(elapsed as f64 / 1e18 / self.factor)
            .unwrap_or(Duration::MAX);
        let deadline = self.wall_origin.saturating_add(target);
        let lag = wall.saturating_sub(deadline);
        if lag > Duration::from_millis(100) {
            self.wall_origin += lag;
            self.slipped += lag;
        }
        deadline.saturating_sub(wall)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Duration as D;

    #[test]
    fn factors_and_restored_origin() {
        for (factor, ms) in [(1., 1000), (10., 100), (0.5, 2000)] {
            let mut p = Pacer::new(factor, 99_000, 1000, D::from_secs(5));
            assert_eq!(p.delay(100_000, 1000, D::from_secs(5)), D::from_millis(ms));
        }
    }

    #[test]
    fn clock_change_preserves_elapsed_time() {
        let mut p = Pacer::new(1., 0, 16_000_000, D::ZERO);
        assert_eq!(p.delay(16_000, 480_000_000, D::ZERO), D::from_millis(1));
        assert_eq!(p.delay(496_000, 480_000_000, D::ZERO), D::from_millis(2));
    }

    #[test]
    fn only_long_stalls_shift_deadlines() {
        let mut p = Pacer::new(1., 0, 1000, D::ZERO);
        assert_eq!(p.delay(10, 1000, D::from_millis(110)), D::ZERO);
        assert_eq!(p.slipped, D::ZERO);
        assert_eq!(p.delay(120, 1000, D::from_millis(110)), D::from_millis(10));
        assert_eq!(p.delay(130, 1000, D::from_millis(240)), D::ZERO);
        assert_eq!(p.slipped, D::from_millis(110));
        assert_eq!(p.delay(140, 1000, D::from_millis(240)), D::from_millis(10));
    }
}
