//! A clock whose period is a ratio of ticks, and whose ratio can change while it runs.
use serde::{Deserialize, Serialize};

/// Counts `counts` periods in `ticks` ticks. All arithmetic is exact: a change of the ratio
/// keeps the elapsed part of the current period.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DerivedClock {
    since: u64,
    base: u64,
    /// Elapsed part of the current period at `since`, in units of `1 / ticks`.
    phase: u64,
    ticks: u64,
    /// Zero while the clock stands still.
    counts: u64,
}

/// Bounds a saved ratio. Frequencies and their dividers stay far below it.
const MAX_RATIO: u64 = 1 << 48;

fn reduce(ticks: u64, counts: u64) -> (u64, u64) {
    let (mut a, mut b) = (ticks, counts);
    while b != 0 {
        (a, b) = (b, a % b);
    }
    (ticks / a, counts / a)
}

impl DerivedClock {
    /// Starts at tick 0 with count 0. `ticks` must not be zero.
    pub fn new(ticks: u64, counts: u64) -> Self {
        let (ticks, counts) = reduce(ticks, counts);
        Self {
            since: 0,
            base: 0,
            phase: 0,
            ticks,
            counts,
        }
    }

    /// Periods completed at `tick`.
    #[inline]
    pub fn at(&self, tick: u64) -> u64 {
        let elapsed = tick.saturating_sub(self.since);
        if self.ticks == 1 && self.counts == 1 {
            return self.base.wrapping_add(elapsed);
        }
        self.base.wrapping_add(self.position(elapsed).0)
    }

    /// Completed periods and the phase, `elapsed` ticks after `since`.
    #[inline]
    fn position(&self, elapsed: u64) -> (u64, u64) {
        match elapsed
            .checked_mul(self.counts)
            .and_then(|v| v.checked_add(self.phase))
        {
            Some(v) => (v / self.ticks, v % self.ticks),
            None => {
                let v = u128::from(elapsed) * u128::from(self.counts) + u128::from(self.phase);
                let ticks = u128::from(self.ticks);
                ((v / ticks) as u64, (v % ticks) as u64)
            }
        }
    }

    /// First tick at which the count has reached `count`, or `u64::MAX`. Counts that lie
    /// before the last change of the ratio give the tick of that change.
    #[inline]
    pub fn tick_of(&self, count: u64) -> u64 {
        let periods = count.saturating_sub(self.base);
        if periods == 0 {
            return self.since;
        }
        if self.counts == 0 || count == u64::MAX {
            return u64::MAX;
        }
        if self.ticks == 1 && self.counts == 1 {
            return self.since.saturating_add(periods);
        }
        let ticks = match periods.checked_mul(self.ticks) {
            Some(v) => (v - self.phase).div_ceil(self.counts),
            None => {
                let v = u128::from(periods) * u128::from(self.ticks) - u128::from(self.phase);
                u64::try_from(v.div_ceil(u128::from(self.counts))).unwrap_or(u64::MAX)
            }
        };
        self.since.saturating_add(ticks)
    }

    /// First tick after `tick` at which the count changes.
    #[inline]
    pub fn next_change(&self, tick: u64) -> u64 {
        self.period(tick).1
    }

    /// The count at `tick` and the first tick after it at which the count changes.
    #[inline]
    pub fn period(&self, tick: u64) -> (u64, u64) {
        let (periods, phase) = self.position(tick.saturating_sub(self.since));
        let count = self.base.wrapping_add(periods);
        if self.counts == 0 {
            return (count, u64::MAX);
        }
        let rest = self.ticks - phase;
        let wait = if self.counts == 1 {
            rest
        } else {
            rest.div_ceil(self.counts)
        };
        (count, tick.max(self.since).saturating_add(wait))
    }

    /// Changes the ratio at `tick`.
    pub fn set_ratio(&mut self, tick: u64, ticks: u64, counts: u64) {
        let (ticks, counts) = reduce(ticks, counts);
        if (ticks, counts) == (self.ticks, self.counts) {
            return;
        }
        self.settle(tick);
        self.phase = (u128::from(self.phase) * u128::from(ticks) / u128::from(self.ticks)) as u64;
        self.ticks = ticks;
        self.counts = counts;
    }

    /// Starts a new period at `tick`.
    pub fn restart(&mut self, tick: u64) {
        self.settle(tick);
        self.phase = 0;
    }

    /// The clock stands still for `ticks` from `start` on.
    pub fn defer(&mut self, start: u64, ticks: u64) {
        self.settle(start);
        self.since = start.saturating_add(ticks);
    }

    fn settle(&mut self, tick: u64) {
        let (periods, phase) = self.position(tick.saturating_sub(self.since));
        self.base = self.base.wrapping_add(periods);
        self.phase = phase;
        self.since = self.since.max(tick);
    }

    /// Elapsed part of the period at `tick`, scaled to `0..scale`.
    pub fn phase_of(&self, tick: u64, scale: u64) -> u64 {
        let phase = self.position(tick.saturating_sub(self.since)).1;
        (u128::from(phase) * u128::from(scale) / u128::from(self.ticks)) as u64
    }

    /// Ticks and counts in lowest terms.
    pub fn ratio(&self) -> (u64, u64) {
        (self.ticks, self.counts)
    }

    pub fn running(&self) -> bool {
        self.counts != 0
    }

    /// Checks a saved clock before its first use.
    pub fn valid(&self) -> bool {
        (1..=MAX_RATIO).contains(&self.ticks) && self.counts <= MAX_RATIO && self.phase < self.ticks
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn the_ratio_changes_without_losing_the_phase() {
        // 125 MHz to 250 MHz in the middle of a microsecond.
        let mut c = DerivedClock::new(125, 1);
        assert_eq!((c.at(124), c.at(125), c.next_change(0)), (0, 1, 125));
        c.set_ratio(1050, 250, 1);
        assert_eq!((c.at(1050), c.next_change(1050)), (8, 1200));
        c.set_ratio(1100, 12, 1);
        assert_eq!(c.next_change(1100), 1105);
        c.defer(1100, 500);
        assert_eq!((c.at(1600), c.next_change(1600)), (8, 1605));
        c.set_ratio(1600, 12, 0);
        assert_eq!((c.at(u64::MAX), c.next_change(1600)), (8, u64::MAX));
    }

    proptest! {
        #[test]
        fn deadlines_are_the_first_tick_of_a_count(
            ratios in proptest::collection::vec((1u64..1000, 1u64..1000, 0u64..5000), 1..6),
            counts in 0u64..5000,
        ) {
            let mut c = DerivedClock::new(125, 1);
            let mut now = 0;
            for (ticks, per, wait) in ratios {
                now += wait;
                let before = c.at(now);
                c.set_ratio(now, ticks, per);
                prop_assert_eq!(c.at(now), before);
                prop_assert!(c.valid());
            }
            let target = c.at(now) + counts;
            let due = c.tick_of(target);
            prop_assert!(c.at(due) >= target);
            prop_assert!(counts == 0 || due > now && c.at(due - 1) < target);
            prop_assert_eq!(c.period(now), (c.at(now), c.tick_of(c.at(now) + 1)));
        }

        #[test]
        fn wide_products_match_the_exact_value(
            ticks in 1u64..MAX_RATIO, counts in 1u64..MAX_RATIO, t in any::<u64>(),
        ) {
            let c = DerivedClock::new(ticks, counts);
            let exact = u128::from(t) * u128::from(counts) / u128::from(ticks);
            prop_assert_eq!(c.at(t), exact as u64);
        }
    }
}
