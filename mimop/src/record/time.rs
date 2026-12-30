const FS: u128 = 1_000_000_000_000_000;
const ATTO: u128 = FS * 1000;
/// Absolute time in attoseconds. Each completed segment rounds up by less
/// than one attosecond (under 1 ns even after a billion changes). Rounding
/// due ticks up absorbs this error while it stays below the next tick gap.
#[derive(Clone)]
pub struct Timeline {
    tick: u64,
    hz: u64,
    start: u128,
    deadline: u128,
    deadline_tick: u64,
}
impl Timeline {
    pub fn new(tick: u64, hz: u64) -> Self {
        assert_ne!(hz, 0);
        Self {
            tick,
            hz,
            start: (u128::from(tick) * ATTO).div_ceil(u128::from(hz)),
            deadline: u128::MAX,
            deadline_tick: u64::MAX,
        }
    }
    pub fn hz(&self) -> u64 {
        self.hz
    }
    fn elapsed(&self, tick: u64) -> u128 {
        u128::from(tick - self.tick) * ATTO
    }
    pub fn note(&mut self, tick: u64, hz: u64) {
        assert!(tick >= self.tick && hz != 0);
        if self.hz != hz {
            self.start += self.elapsed(tick).div_ceil(u128::from(self.hz));
            self.tick = tick;
            self.hz = hz;
            self.deadline_tick = self.due_tick(self.deadline);
        }
    }
    /// Bring the deadline forward to `atto` if it is later.
    pub(crate) fn cap_deadline(&mut self, atto: u128) {
        self.deadline = self.deadline.min(atto);
        self.deadline_tick = self.due_tick(self.deadline);
    }
    pub(crate) fn clear_deadline(&mut self) {
        self.deadline = u128::MAX;
        self.deadline_tick = u64::MAX;
    }
    /// Whether a deadline was set, even one past the last representable tick.
    pub(crate) fn has_deadline(&self) -> bool {
        self.deadline != u128::MAX
    }

    /// The tick of the deadline at the current clock, or u64::MAX without one.
    pub(crate) fn deadline_tick(&self) -> u64 {
        self.deadline_tick
    }
    /// Absolute attoseconds for a tick in the current segment.
    pub fn time_at(&self, tick: u64) -> u128 {
        self.start + self.elapsed(tick) / u128::from(self.hz)
    }
    /// First tick in the current segment at or after atto, saturating at u64::MAX.
    pub fn due_tick(&self, atto: u128) -> u64 {
        let delta = atto.saturating_sub(self.start);
        let hz = u128::from(self.hz);
        let ticks = (delta / ATTO)
            .saturating_mul(hz)
            .saturating_add(((delta % ATTO) * hz).div_ceil(ATTO));
        self.tick
            .saturating_add(u64::try_from(ticks).unwrap_or(u64::MAX))
    }
}
pub fn parse_time_fs(s: &str) -> Result<u128, String> {
    let s = s.trim();
    let split = s
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .ok_or("missing unit")?;
    let (number, unit) = s.split_at(split);
    let scale = match unit.trim() {
        "s" => FS,
        "ms" => FS / 1_000,
        "us" | "µs" => FS / 1_000_000,
        "ns" => FS / 1_000_000_000,
        "ps" => FS / 1_000_000_000_000,
        "fs" => 1,
        _ => return Err("invalid time unit".into()),
    };
    let (whole, frac) = number.split_once('.').unwrap_or((number, ""));
    if whole.is_empty()
        || !whole.bytes().all(|b| b.is_ascii_digit())
        || !frac.bytes().all(|b| b.is_ascii_digit())
    {
        return Err("invalid decimal time".into());
    }
    let w: u128 = whole.parse().map_err(|_| "time overflow")?;
    let denom = 10u128
        .checked_pow(frac.len().try_into().map_err(|_| "time overflow")?)
        .ok_or("time overflow")?;
    let f: u128 = if frac.is_empty() {
        0
    } else {
        frac.parse().map_err(|_| "time overflow")?
    };
    let fraction = f.checked_mul(scale).ok_or("time overflow")?;
    if fraction % denom != 0 {
        return Err("time is more precise than one femtosecond".into());
    }
    w.checked_mul(scale)
        .and_then(|v| v.checked_add(fraction / denom))
        .ok_or("time overflow".into())
}
pub fn fs_to_tick_ceil(fs: u128, hz: u64) -> Result<u64, String> {
    if hz == 0 {
        return Err("zero clock".into());
    }
    let n = fs.checked_mul(u128::from(hz)).ok_or("time overflow")?;
    u64::try_from(n / FS + u128::from(n % FS != 0)).map_err(|_| "tick overflow".into())
}
pub fn tick_to_fs(tick: u64, hz: u64) -> Result<u128, String> {
    let (numerator, denominator) = tick_to_fs_ratio(tick, hz)?;
    let denominator = u128::from(denominator);
    if numerator % denominator != 0 {
        return Err("tick is a fractional femtosecond; use tick_to_fs_ratio".into());
    }
    Ok(numerator / denominator)
}
pub fn tick_to_fs_ratio(tick: u64, hz: u64) -> Result<(u128, u64), String> {
    if hz == 0 {
        return Err("zero clock".into());
    }
    Ok((u128::from(tick).checked_mul(FS).ok_or("time overflow")?, hz))
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    #[test]
    fn deadline_follows_the_clock() {
        let mut t = Timeline::new(0, 1000);
        assert_eq!(t.deadline_tick(), u64::MAX);
        t.cap_deadline(2 * ATTO);
        t.cap_deadline(3 * ATTO);
        assert_eq!(t.deadline_tick(), 2000);
        t.note(1000, 4000);
        assert_eq!(t.deadline_tick(), 5000);
        t.note(3000, 100);
        assert_eq!(t.deadline_tick(), 3050);

        let mut t = Timeline::new(0, 1000);
        assert!(!t.has_deadline());
        t.cap_deadline(u128::from(u64::MAX) * ATTO);
        assert_eq!(t.deadline_tick(), u64::MAX);
        assert!(t.has_deadline());
    }
    #[test]
    fn decimal_units_are_exact() {
        assert_eq!(parse_time_fs("1.5ms").unwrap(), 1_500_000_000_000);
        assert_eq!(parse_time_fs("250 us").unwrap(), 250_000_000_000);
        assert_eq!(parse_time_fs("0.000001s").unwrap(), 1_000_000_000);
        assert!(parse_time_fs("0.0000000000000001s").is_err());
        assert!(parse_time_fs("-1ms").is_err());
    }
    #[test]
    fn ceil_never_precedes_stated_time() {
        assert_eq!(
            fs_to_tick_ceil(1_000_000_000_000, 125_000_000).unwrap(),
            125_000
        );
        assert_eq!(fs_to_tick_ceil(1, 125_000_000).unwrap(), 1);
    }
    #[test]
    fn fractional_femtoseconds_require_ratio() {
        assert!(tick_to_fs(1, 150_000_000).is_err());
        assert_eq!(
            tick_to_fs_ratio(1, 150_000_000).unwrap(),
            (1_000_000_000_000_000, 150_000_000)
        );
    }
    proptest! { #[test] fn tick_conversion_bounds(t in 0u64..1_000_000, hz in 1u64..1_000_000_000) {
        let (numerator, denominator) = tick_to_fs_ratio(t, hz).unwrap();
        let fs = numerator / u128::from(denominator);
        prop_assert!(fs_to_tick_ceil(fs, hz).unwrap() <= t);
    }}
    proptest! {
        #[test]
        fn exact_segments(steps in prop::collection::vec(
            (1u64..10000, prop::sample::select(vec![3, 7, 11, 24, 50, 125, 480])), 1..30
        )) {
            let mut timeline = Timeline::new(19, 1);
            let mut tick = 19;
            let mut elapsed = 0u128;
            let denominator = 3 * 7 * 11 * 24 * 50 * 125 * 480u128;
            let origin = 19 * ATTO;
            prop_assert_eq!(timeline.time_at(tick), origin);
            for (len, mhz) in steps {
                timeline.note(tick, mhz * 1_000_000);
                tick += len;
                elapsed += u128::from(len) * 1000 * (denominator / u128::from(mhz));
                let ns = (elapsed / denominator) as u64;
                prop_assert_eq!((timeline.time_at(tick) - origin) / 1_000_000_000, u128::from(ns));
                prop_assert_eq!(timeline.due_tick(origin + u128::from(ns) * 1_000_000_000), tick);
                prop_assert_eq!(timeline.due_tick(origin + (u128::from(ns) + 1) * 1_000_000_000), tick + 1);
            }
            prop_assert_eq!(timeline.due_tick(u128::MAX), u64::MAX);
        }
    }
}
