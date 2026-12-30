use crate::record::signal::{SignalKind, Value};
use std::io::{self, Write};
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timescale {
    pub fs: u128,
    pub number: u32,
    pub unit: &'static str,
    pub exact: bool,
}
impl Timescale {
    pub fn for_clock(hz: u64) -> Result<Self, String> {
        if hz == 0 {
            return Err("zero clock".into());
        }
        for (unit, base) in [
            ("s", 1_000_000_000_000_000u128),
            ("ms", 1_000_000_000_000),
            ("us", 1_000_000_000),
            ("ns", 1_000_000),
            ("ps", 1_000),
            ("fs", 1),
        ] {
            for number in [100u32, 10, 1] {
                let fs = base * u128::from(number);
                if 1_000_000_000_000_000u128.is_multiple_of(u128::from(hz) * fs) {
                    return Ok(Self {
                        fs,
                        number,
                        unit,
                        exact: true,
                    });
                }
            }
        }
        Ok(Self {
            fs: 1_000,
            number: 1,
            unit: "ps",
            exact: false,
        })
    }
    fn units_per_second(self) -> u128 {
        1_000_000_000_000_000 / self.fs
    }
}

fn gcd(mut a: u128, mut b: u128) -> u128 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

// Both operands are below d, but their sum may exceed u128.
fn add_mod(a: u128, b: u128, d: u128) -> (u128, u128) {
    if a >= d - b {
        (1, a - (d - b))
    } else {
        (0, a + b)
    }
}

// Long multiplication keeps the quotient below hz and the residue below d.
fn rescale(r: u128, d: u128, hz: u128) -> u128 {
    if let Some(product) = r.checked_mul(hz) {
        return product / d;
    }
    let (mut q, mut residue) = (0, 0);
    for bit in (0..u64::BITS).rev() {
        let (carry, double) = add_mod(residue, residue, d);
        let (extra, next) = add_mod(double, if hz & (1 << bit) != 0 { r } else { 0 }, d);
        q = 2 * q + carry + extra;
        residue = next;
    }
    q
}

#[derive(Clone, Copy)]
struct Elapsed {
    whole: u64,
    remainder: u128,
    denominator: u128,
}

impl Elapsed {
    const ZERO: Self = Self {
        whole: 0,
        remainder: 0,
        denominator: 1,
    };

    fn advance(self, ticks: u64, hz: u64, scale: Timescale) -> io::Result<Self> {
        let overflow = || io::Error::new(io::ErrorKind::InvalidInput, "VCD timestamp overflow");
        let units = u128::from(ticks) * scale.units_per_second();
        let hz = u128::from(hz);
        let mut whole = u128::from(self.whole) + units / hz;
        let mut remainder = self.remainder;
        let mut denominator = self.denominator;
        if !units.is_multiple_of(hz) {
            let factor = hz / gcd(denominator, hz);
            if let Some(common) = denominator.checked_mul(factor) {
                remainder *= factor;
                denominator = common;
            } else {
                // Flooring loses less than 1/hz of a VCD unit per fallback
                // and cannot move the whole timestamp backwards.
                remainder = rescale(remainder, denominator, hz);
                denominator = hz;
            }
            let added = (units % hz) * (denominator / hz);
            let (carry, sum) = add_mod(remainder, added, denominator);
            whole += carry;
            let divisor = gcd(sum, denominator);
            remainder = sum / divisor;
            denominator /= divisor;
        }
        Ok(Self {
            whole: whole.try_into().map_err(|_| overflow())?,
            remainder,
            denominator,
        })
    }
}
fn code(mut n: usize) -> String {
    let mut s = String::new();
    loop {
        s.push(char::from(b'!' + (n % 94) as u8));
        n /= 94;
        if n == 0 {
            break;
        }
    }
    s
}
fn value_char(v: Value) -> char {
    match v {
        Value::V0 => '0',
        Value::V1 => '1',
        Value::X => 'x',
        Value::Z => 'z',
    }
}
pub struct VcdWriter<W: Write> {
    out: W,
    hz: u64,
    segment_tick: u64,
    elapsed: Elapsed,
    quantised: bool,
    scale: Timescale,
    ids: Vec<String>,
    last: Vec<Value>,
    begun: bool,
    last_tick: u64,
    last_stamp: Option<u64>,
}
impl<W: Write> VcdWriter<W> {
    pub fn new(
        mut out: W,
        board: &str,
        hz: u64,
        signals: &[SignalKind],
        aliases: &[(u8, String)],
    ) -> io::Result<Self> {
        let scale =
            Timescale::for_clock(hz).map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
        if !board
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_')
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid VCD board name",
            ));
        }
        writeln!(
            out,
            "$version mimop {} $end\n$timescale {}{} $end\n$scope module {board} $end",
            env!("CARGO_PKG_VERSION"),
            scale.number,
            scale.unit
        )?;
        let mut ids = Vec::new();
        for (i, signal) in signals.iter().enumerate() {
            let id = code(i);
            // Flat one-bit wire names remain visible in PulseView; the suffix encodes the canonical dotted id.
            let name = signal.canonical().replace('.', "_");
            writeln!(out, "$var wire 1 {id} {name} $end")?;
            if let SignalKind::Pad(pin) = signal {
                for (_, alias) in aliases.iter().filter(|(p, _)| p == pin) {
                    if alias.is_empty()
                        || !alias
                            .bytes()
                            .all(|c| c.is_ascii_alphanumeric() || c == b'_')
                    {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidInput,
                            "invalid VCD alias",
                        ));
                    }
                    writeln!(out, "$var wire 1 {id} {alias} $end")?;
                }
            }
            ids.push(id)
        }
        writeln!(out, "$upscope $end\n$enddefinitions $end")?;
        Ok(Self {
            out,
            hz,
            segment_tick: 0,
            elapsed: Elapsed::ZERO,
            quantised: !scale.exact,
            scale,
            ids,
            last: Vec::new(),
            begun: false,
            last_tick: 0,
            last_stamp: None,
        })
    }
    pub(crate) fn clock_hz(&self) -> u64 {
        self.hz
    }

    fn elapsed_at(&self, tick: u64) -> io::Result<Elapsed> {
        let delta = tick.checked_sub(self.segment_tick).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "tick precedes VCD clock segment",
            )
        })?;
        self.elapsed.advance(delta, self.hz, self.scale)
    }

    /// Returns true on the first switch requiring quantisation at the fixed timescale.
    pub fn set_clock(&mut self, tick: u64, hz: u64) -> io::Result<bool> {
        if hz == 0 || tick < self.last_tick {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid VCD clock change",
            ));
        }
        if hz == self.hz {
            return Ok(false);
        }
        self.elapsed = self.elapsed_at(tick)?;
        self.segment_tick = tick;
        self.hz = hz;
        let warn = !self.quantised && !self.scale.units_per_second().is_multiple_of(u128::from(hz));
        self.quantised |= warn;
        Ok(warn)
    }

    pub fn begin(&mut self, initial: &[Value]) -> io::Result<()> {
        if self.begun || initial.len() != self.ids.len() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid initial values",
            ));
        }
        self.begun = true;
        self.last = initial.to_vec();
        writeln!(self.out, "#0\n$dumpvars")?;
        for (id, v) in self.ids.iter().zip(initial) {
            writeln!(self.out, "{}{id}", value_char(*v))?
        }
        writeln!(self.out, "$end")?;
        self.last_stamp = Some(0);
        Ok(())
    }
    pub fn change(&mut self, tick: u64, index: usize, value: Value) -> io::Result<()> {
        if !self.begun || tick < self.last_tick || index >= self.ids.len() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid VCD change",
            ));
        }
        self.last_tick = tick;
        if self.last[index] == value {
            return Ok(());
        }
        let stamp = self.elapsed_at(tick)?.whole;
        if self.last_stamp != Some(stamp) {
            writeln!(self.out, "#{stamp}")?;
            self.last_stamp = Some(stamp)
        }
        writeln!(self.out, "{}{}", value_char(value), self.ids[index])?;
        self.last[index] = value;
        Ok(())
    }
    pub fn finish(&mut self, final_tick: u64) -> io::Result<()> {
        if !self.begun || final_tick < self.last_tick {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid final tick",
            ));
        }
        let stamp = self.elapsed_at(final_tick)?.whole;
        if self.last_stamp != Some(stamp) {
            writeln!(self.out, "#{stamp}")?;
            self.last_stamp = Some(stamp)
        }
        self.out.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::record::signal::{SignalKind, Value};
    fn recording(hz: u64) -> VcdWriter<Vec<u8>> {
        let mut w = VcdWriter::new(Vec::new(), "board", hz, &[SignalKind::In(0)], &[]).unwrap();
        w.begin(&[Value::V0]).unwrap();
        w
    }

    #[test]
    fn coprime_clock_changes_preserve_stamps() {
        let rates = [
            100000007, 100000037, 100000039, 100000049, 100000073, 100000081,
        ];
        let mut w = recording(rates[0]);
        let mut lower = 0u128;
        const PRECISION: u128 = 1_000_000_000_000;
        for (i, hz) in rates.into_iter().enumerate() {
            let tick = i as u64 + 1;
            w.set_clock(tick - 1, hz).unwrap();
            w.change(tick, 0, if i % 2 == 0 { Value::V1 } else { Value::V0 })
                .unwrap();
            // Both rational bounds must prove the same exact integer stamp.
            lower += PRECISION * 1_000_000_000_000 / u128::from(hz);
            assert_eq!(lower / PRECISION, (lower + u128::from(tick)) / PRECISION);
            assert_eq!(w.last_stamp, Some((lower / PRECISION) as u64));
        }
        w.finish(6).unwrap();
    }

    #[test]
    fn pll_switch_preserves_elapsed_time() {
        let mut w = recording(64_000_000);
        w.set_clock(64, 400_000_000).unwrap();
        w.change(464, 0, Value::V1).unwrap();
        assert_eq!(w.last_stamp, Some(2_000_000));
        w.finish(864).unwrap();
        assert_eq!(w.last_stamp, Some(3_000_000));
    }

    #[test]
    fn alternating_clocks_preserve_fractional_ticks() {
        let mut w = recording(1_000_000);
        for i in 0..1000 {
            w.set_clock(2 * i, 3_000_000).unwrap();
            w.set_clock(2 * i + 1, 6_000_000).unwrap();
        }
        w.finish(2000).unwrap();
        assert_eq!(w.last_stamp, Some(500));
    }

    #[test]
    fn inexact_clock_keeps_timestamps_monotonic() {
        let mut w = recording(1_000_000);
        w.change(10, 0, Value::V1).unwrap();
        w.set_clock(10, 3_000_000).unwrap();
        for tick in 11..=20 {
            w.change(tick, 0, if tick % 2 == 0 { Value::V1 } else { Value::V0 })
                .unwrap();
            assert_eq!(w.last_stamp, Some(10 + (tick - 10) / 3));
        }
    }

    #[test]
    fn writes_initial_values_and_single_timestamp() {
        let mut out = Vec::new();
        {
            let mut w = VcdWriter::new(
                &mut out,
                "board",
                125_000_000,
                &[SignalKind::Pad(0), SignalKind::In(0)],
                &[],
            )
            .unwrap();
            w.begin(&[Value::V0, Value::Z]).unwrap();
            w.change(2, 0, Value::V1).unwrap();
            w.change(2, 1, Value::V1).unwrap();
            w.finish(4).unwrap();
        }
        let s = String::from_utf8(out).unwrap();
        assert!(s.contains("$timescale 1ns $end"));
        assert_eq!(s.matches("#16\n").count(), 1);
        assert!(s.ends_with("#32\n"));
    }
}
#[cfg(test)]
mod more_tests {
    use super::*;
    use crate::record::vcd::reader::VcdCapture;
    #[test]
    fn timestamps_round_trip_through_stimulus_ticks() {
        for hz in [
            150_000_000,
            16_000_000,
            125_000_000,
            123_456_789,
            48_000_001,
        ] {
            let scale = Timescale::for_clock(hz).unwrap();
            for tick in 0..10_000 {
                let stamp = Elapsed::ZERO.advance(tick, hz, scale).unwrap().whole;
                assert_eq!(
                    crate::record::time::fs_to_tick_ceil(u128::from(stamp) * scale.fs, hz).unwrap(),
                    tick,
                    "hz={hz} tick={tick}"
                );
            }
        }
    }
    #[test]
    fn exact_and_fallback_timescales() {
        assert_eq!(Timescale::for_clock(16_000_000).unwrap().fs, 100_000);
        let fallback = Timescale::for_clock(150_000_000).unwrap();
        assert_eq!(fallback.fs, 1_000);
        assert!(!fallback.exact);
    }
    #[test]
    fn alias_keeps_canonical_signal() {
        let mut out = Vec::new();
        let mut w = VcdWriter::new(
            &mut out,
            "board",
            125_000_000,
            &[SignalKind::Pad(3)],
            &[(3, "D3".into())],
        )
        .unwrap();
        w.begin(&[Value::V0]).unwrap();
        w.finish(1).unwrap();
        let cap = VcdCapture::parse(std::str::from_utf8(&out).unwrap()).unwrap();
        assert_eq!(cap.vars.len(), 2);
        assert_eq!(cap.vars[0].canonical_signal(), Some(SignalKind::Pad(3)));
        assert_eq!(cap.vars[1].name, "D3");
    }
}
