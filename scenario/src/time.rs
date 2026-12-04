//! Deterministic virtual-time conversion and rendering.
pub use essiun_wave::time::{fs_to_tick_ceil, parse_time_fs};
pub fn duration_ticks(text: &str, hz: u64) -> Result<u64, String> {
    fs_to_tick_ceil(parse_time_fs(text)?, hz)
}
fn gcd(mut a: u128, mut b: u128) -> u128 {
    while b != 0 {
        let r = a % b;
        a = b;
        b = r;
    }
    a
}
pub fn format_tick(tick: u64, hz: u64) -> String {
    if hz == 0 {
        return format!("{tick} ticks");
    }
    let ns_num = u128::from(tick) * 1_000_000_000;
    let hz = u128::from(hz);
    let (num, den, unit) = if ns_num >= hz * 1_000_000 {
        (ns_num, hz * 1_000_000, "ms")
    } else if ns_num >= hz * 1_000 {
        (ns_num, hz * 1_000, "us")
    } else {
        (ns_num, hz, "ns")
    };
    let whole = num / den;
    let mut rem = num % den;
    if rem == 0 {
        return format!("{whole}{unit}");
    }
    let mut frac = String::new();
    for _ in 0..18 {
        rem *= 10;
        frac.push(char::from(b'0' + (rem / den) as u8));
        rem %= den;
        if rem == 0 {
            break;
        }
    }
    if rem == 0 {
        format!("{whole}.{frac}{unit}")
    } else {
        let divisor = gcd(num, den);
        format!("{}/{}{unit}", num / divisor, den / divisor)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_sub_nanosecond_and_fractional_nanoseconds() {
        assert_eq!(format_tick(1, 16_000_000), "62.5ns");
        assert_eq!(format_tick(125_000, 125_000_000), "1ms");
        assert_eq!(duration_ticks("1.5us", 125_000_000).unwrap(), 188);
    }
}
