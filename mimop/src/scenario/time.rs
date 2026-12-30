//! Deterministic virtual-time conversion and rendering.
pub use crate::record::time::{fs_to_tick_ceil, parse_time_fs};
/// Scenario durations accept what `parse_time_fs` accepts plus the exponent
/// form JS prints for very small or large numbers (`1e-7ms`), so the
/// `s.ms(n)` helpers round-trip; the exponent is folded into a plain decimal
/// and the record parser stays the single source of unit and rounding rules.
pub fn duration_ticks(text: &str, hz: u64) -> Result<u64, String> {
    let invalid = || format!("invalid duration: {text}");
    if text.trim() != text {
        return Err(invalid());
    }
    let (number, unit) = ["ms", "us", "µs", "ns", "ps", "fs", "s"]
        .into_iter()
        .find_map(|unit| text.strip_suffix(unit).map(|number| (number, unit)))
        .ok_or_else(|| "invalid time unit".to_string())?;
    let plain = match number.split_once(['e', 'E']) {
        Some((mantissa, exponent)) => {
            let exponent = exponent.parse::<i32>().map_err(|_| invalid())?;
            shift_decimal(mantissa, exponent).ok_or_else(invalid)?
        }
        None => number.to_string(),
    };
    let fs = parse_time_fs(&format!("{plain}{unit}")).map_err(|e| format!("{}: {e}", invalid()))?;
    fs_to_tick_ceil(fs, hz)
}
/// Moves the decimal point of an unsigned decimal; `None` for a malformed
/// mantissa or a shift too large to represent any finite time.
fn shift_decimal(mantissa: &str, exponent: i32) -> Option<String> {
    let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    if whole.is_empty()
        || !whole.bytes().all(|b| b.is_ascii_digit())
        || !fraction.bytes().all(|b| b.is_ascii_digit())
        || exponent.unsigned_abs() > 64
    {
        return None;
    }
    let digits = format!("{whole}{fraction}");
    let point = i64::try_from(whole.len()).ok()? + i64::from(exponent);
    Some(if point <= 0 {
        format!("0.{}{digits}", "0".repeat(point.unsigned_abs() as usize))
    } else if point as usize >= digits.len() {
        format!("{digits}{}", "0".repeat(point as usize - digits.len()))
    } else {
        let (int, frac) = digits.split_at(point as usize);
        format!("{int}.{frac}")
    })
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
        const SCALE: u128 = 1_000_000_000;
        let rounded = (num * SCALE + den / 2) / den;
        format!("~{}.{:09}{unit}", rounded / SCALE, rounded % SCALE)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn approximate_ticks_round_with_carry() {
        assert_eq!(format_tick(167_127_911, 150_000_000), "~1114.186073333ms");
        assert_eq!(format_tick(3, 3_000_000_001), "~1.000000000ns");
    }
    #[test]
    fn exact_sub_nanosecond_and_fractional_nanoseconds() {
        assert_eq!(format_tick(1, 16_000_000), "62.5ns");
        assert_eq!(format_tick(125_000, 125_000_000), "1ms");
        assert_eq!(duration_ticks("1.5us", 125_000_000).unwrap(), 188);
    }
    #[test]
    fn exponent_durations_and_malformed_numbers() {
        assert_eq!(duration_ticks("1e-7ms", 125_000_000).unwrap(), 1);
        assert_eq!(duration_ticks("1.5e3us", 125_000_000).unwrap(), 187_500);
        for text in [
            " 1ms",
            "1ms ",
            "0x10ms",
            "-1ms",
            "1e-ms",
            ".5ms",
            "1.2e-2147483648ms",
        ] {
            let err = duration_ticks(text, 125_000_000).unwrap_err();
            assert!(
                err.starts_with(&format!("invalid duration: {text}")),
                "{err}"
            );
        }
        assert_eq!(
            duration_ticks("1fortnight", 125_000_000).unwrap_err(),
            "invalid time unit"
        );
        assert_eq!(duration_ticks("1e3ps", 1_000_000_000).unwrap(), 1);
        assert_eq!(duration_ticks("2.5E1ns", 1_000_000_000).unwrap(), 25);
        assert_eq!(duration_ticks("1e+2us", 1_000_000).unwrap(), 100);
    }
}
