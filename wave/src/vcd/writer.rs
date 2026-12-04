use crate::signal::{SignalKind, Value};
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
    fn timestamp(self, tick: u64, hz: u64) -> io::Result<u64> {
        let denom = u128::from(hz) * self.fs;
        let n = u128::from(tick) * 1_000_000_000_000_000u128;
        u64::try_from(n / denom)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "VCD timestamp overflow"))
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
            "$version essiun {} $end\n$timescale {}{} $end\n$scope module {board} $end",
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
            scale,
            ids,
            last: Vec::new(),
            begun: false,
            last_tick: 0,
            last_stamp: None,
        })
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
        let stamp = self.scale.timestamp(tick, self.hz)?;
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
        let stamp = self.scale.timestamp(final_tick, self.hz)?;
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
    use crate::signal::{SignalKind, Value};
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
    use crate::vcd::reader::VcdCapture;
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
                let stamp = scale.timestamp(tick, hz).unwrap();
                assert_eq!(
                    crate::time::fs_to_tick_ceil(u128::from(stamp) * scale.fs, hz).unwrap(),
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
