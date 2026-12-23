const FS: u128 = 1_000_000_000_000_000;
const ATTO: u128 = FS * 1000;
struct Segment {
    tick: u64,
    hz: u64,
    start: u128,
}
impl Segment {
    fn elapsed(&self, tick: u64) -> u128 {
        u128::from(tick - self.tick) * ATTO
    }
}
/// Time starts at zero. Each completed clock segment rounds up by less
/// than one attosecond (under 1 ns even after a billion changes).
pub struct Timeline {
    segments: Vec<Segment>,
    last: u64,
}
impl Timeline {
    pub fn new(tick: u64, hz: u64) -> Self {
        assert_ne!(hz, 0);
        Self {
            segments: vec![Segment { tick, hz, start: 0 }],
            last: tick,
        }
    }
    pub fn note(&mut self, tick: u64, hz: u64) {
        assert!(tick >= self.last && hz != 0);
        self.last = tick;
        let current = self.segments.last_mut().unwrap();
        if current.hz == hz {
            return;
        }
        if current.tick == tick {
            current.hz = hz;
            return;
        }
        let start = current.start + current.elapsed(tick).div_ceil(u128::from(current.hz));
        self.segments.push(Segment { tick, hz, start });
    }
    /// Floors to nanoseconds for ticks at or after the origin, saturating on overflow.
    pub fn ns_at(&self, tick: u64) -> u64 {
        let i = self.segments.partition_point(|s| s.tick <= tick);
        let s = &self.segments[i - 1];
        let time = s.start + s.elapsed(tick) / u128::from(s.hz);
        u64::try_from(time / 1_000_000_000).unwrap_or(u64::MAX)
    }
    /// First tick in the current segment at or after fs, saturating at u64::MAX.
    pub fn due_tick(&self, fs: u128) -> u64 {
        let s = self.segments.last().unwrap();
        let delta = fs.saturating_mul(1000).saturating_sub(s.start);
        let hz = u128::from(s.hz);
        let ticks = (delta / ATTO)
            .saturating_mul(hz)
            .saturating_add(((delta % ATTO) * hz).div_ceil(ATTO));
        s.tick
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
            let mut history = vec![];
            for (len, mhz) in steps {
                timeline.note(tick, mhz * 1_000_000);
                tick += len;
                elapsed += u128::from(len) * 1000 * (denominator / u128::from(mhz));
                let ns = (elapsed / denominator) as u64;
                history.push((tick, ns));
                prop_assert_eq!(timeline.ns_at(tick), ns);
                prop_assert_eq!(timeline.due_tick(u128::from(ns) * 1_000_000), tick);
                prop_assert_eq!(timeline.due_tick((u128::from(ns) + 1) * 1_000_000), tick + 1);
            }
            for (tick, ns) in history {
                prop_assert_eq!(timeline.ns_at(tick), ns);
            }
            prop_assert_eq!(timeline.due_tick(u128::MAX), u64::MAX);
        }
    }
}
