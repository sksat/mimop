use mimop::record::time::{Timeline, parse_time_fs};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Limit {
    Tick(u64),
    /// Attoseconds relative to the invocation boundary.
    Duration(u128),
}

impl std::str::FromStr for Limit {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, String> {
        let hint = "use 200ms for virtual time or 100tick for clock cycles";
        if let Some(n) = s.strip_suffix("tick").or_else(|| s.strip_suffix("ticks")) {
            if n.bytes().all(|b| b.is_ascii_digit())
                && let Ok(tick) = n.parse()
            {
                return Ok(Self::Tick(tick));
            }
            return Err(format!("expected integer ticks; {hint}"));
        }
        parse_time_fs(s)
            .and_then(|fs| fs.checked_mul(1000).ok_or("time overflow".into()))
            .map(Self::Duration)
            .map_err(|e| format!("{e}; {hint}"))
    }
}

impl std::fmt::Display for Limit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Tick(n) => write!(f, "{n}tick"),
            Self::Duration(t) => write!(f, "{}", duration(*t)),
        }
    }
}

fn duration(t: u128) -> String {
    for (scale, unit) in [
        (1_000_000_000_000_000_000, "s"),
        (1_000_000_000_000_000, "ms"),
        (1_000_000_000_000, "us"),
        (1_000_000_000, "ns"),
        (1000, "fs"),
    ] {
        if t >= scale {
            return format!("{} {unit}", t as f64 / scale as f64);
        }
    }
    "0 s".into()
}

pub fn position(elapsed: u128, tick: u64) -> String {
    let digits = tick.to_string();
    let mut grouped = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(c);
    }
    format!("{} ({grouped} tick)", duration(elapsed))
}

impl Limit {
    pub const TEN_SECONDS: Self = Self::Duration(10_000_000_000_000_000_000);
    pub fn due(self, clock: &Timeline) -> u64 {
        match self {
            Self::Tick(t) => t,
            Self::Duration(t) => clock.due_tick(t),
        }
    }
}
