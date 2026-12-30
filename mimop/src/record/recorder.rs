use crate::board_io::{GpioDrive, UartLineConfig};
use crate::record::signal::{SignalKind, Value};
use crate::record::uart_line::{UartLineSynth, frame_ticks};
use std::collections::BTreeMap;
#[derive(Debug, Clone, Copy)]
pub struct PinSample {
    pub out: u64,
    pub oe: u64,
    pub pad: u64,
    pub drive: GpioDrive,
}
pub trait ChangeSink {
    fn change(&mut self, tick: u64, index: usize, value: Value) -> Result<(), String>;
}
impl ChangeSink for Vec<(u64, usize, Value)> {
    fn change(&mut self, tick: u64, index: usize, value: Value) -> Result<(), String> {
        self.push((tick, index, value));
        Ok(())
    }
}
impl<W: std::io::Write> ChangeSink for crate::record::vcd::writer::VcdWriter<W> {
    fn change(&mut self, tick: u64, index: usize, value: Value) -> Result<(), String> {
        self.change(tick, index, value).map_err(|e| e.to_string())
    }
}
pub struct Recorder {
    selection: Vec<SignalKind>,
    last: Vec<Option<Value>>,
    pending: BTreeMap<(u64, u64), (usize, Value)>,
    seq: u64,
    tx: BTreeMap<u8, UartLineSynth>,
    rx: BTreeMap<u8, UartLineSynth>,
    pub warnings: Vec<String>,
    last_tick: u64,
}
impl Recorder {
    pub fn new(selection: Vec<SignalKind>) -> Self {
        let len = selection.len();
        Self {
            selection,
            last: vec![None; len],
            pending: BTreeMap::new(),
            seq: 0,
            tx: BTreeMap::new(),
            rx: BTreeMap::new(),
            warnings: Vec::new(),
            last_tick: 0,
        }
    }
    /// Values for the VCD `$dumpvars` block; they also become the baseline
    /// that later samples are compared against.
    pub fn initial_values(&mut self, s: &PinSample) -> Vec<Value> {
        let mut values = self
            .selection
            .iter()
            .map(|k| Self::pin_value(*k, s).unwrap_or(Value::V1))
            .collect::<Vec<_>>();
        for (_, &(index, value)) in self.pending.range(..=(0, u64::MAX)) {
            values[index] = value;
        }
        self.last = values.iter().copied().map(Some).collect();
        values
    }
    fn pin_value(kind: SignalKind, s: &PinSample) -> Option<Value> {
        let bit = |v: u64, p: u8| v & (1u64 << p) != 0;
        let val = |b| if b { Value::V1 } else { Value::V0 };
        match kind {
            SignalKind::Pad(p) => Some(val(bit(s.pad, p))),
            SignalKind::Out(p) => Some(val(bit(s.out, p))),
            SignalKind::Oe(p) => Some(val(bit(s.oe, p))),
            SignalKind::In(p) => Some(if !bit(s.drive.drive, p) {
                Value::Z
            } else {
                val(bit(s.drive.level, p))
            }),
            _ => None,
        }
    }
    pub fn sample(
        &mut self,
        tick: u64,
        s: &PinSample,
        sink: &mut impl ChangeSink,
    ) -> Result<(), String> {
        self.flush_until(tick, sink)?;
        for (i, k) in self.selection.iter().enumerate() {
            if let Some(v) = Self::pin_value(*k, s) {
                if self.last[i].is_some() && self.last[i] != Some(v) {
                    sink.change(tick, i, v)?
                }
                self.last[i] = Some(v)
            }
        }
        Ok(())
    }
    fn queue(&mut self, tick: u64, index: usize, value: Value) {
        self.pending.insert((tick, self.seq), (index, value));
        self.seq += 1
    }
    pub fn uart_tx(
        &mut self,
        tick: u64,
        port: u8,
        byte: u8,
        cfg: Option<UartLineConfig>,
    ) -> Result<(), String> {
        let Some(cfg) = cfg else {
            self.warnings
                .push(format!("UART {port} TX configuration unavailable"));
            return Ok(());
        };
        if frame_ticks(cfg).is_err() {
            let warning = format!("UART {port} TX framing unsupported; waveform skipped");
            if !self.warnings.contains(&warning) {
                self.warnings.push(warning);
            }
            return Ok(());
        }
        let edges = self.tx.entry(port).or_default().push(tick, byte, cfg)?;
        if let Some(i) = self
            .selection
            .iter()
            .position(|s| *s == SignalKind::UartTx(port))
        {
            for (t, level) in edges {
                self.queue(t, i, if level { Value::V1 } else { Value::V0 })
            }
        }
        Ok(())
    }
    pub fn uart_rx(
        &mut self,
        port: u8,
        byte: u8,
        at_tick: u64,
        due_tick: Option<u64>,
        cfg: UartLineConfig,
    ) -> Result<(), String> {
        if frame_ticks(cfg).is_err() {
            let warning = format!("UART {port} RX framing unsupported; waveform skipped");
            if !self.warnings.contains(&warning) {
                self.warnings.push(warning);
            }
            return Ok(());
        }
        let duration = frame_ticks(cfg)?;
        let start = due_tick
            .and_then(|due| due.checked_sub(duration))
            .unwrap_or(at_tick)
            .max(at_tick);
        let edges = self.rx.entry(port).or_default().push(start, byte, cfg)?;
        if let Some(i) = self
            .selection
            .iter()
            .position(|s| *s == SignalKind::UartRx(port))
        {
            for (t, level) in edges {
                self.queue(t, i, if level { Value::V1 } else { Value::V0 })
            }
        }
        Ok(())
    }
    pub fn flush_until(&mut self, tick: u64, sink: &mut impl ChangeSink) -> Result<(), String> {
        if tick < self.last_tick {
            return Err("recorder tick decreased".into());
        }
        let keys = self
            .pending
            .range(..=(tick, u64::MAX))
            .map(|(k, _)| *k)
            .collect::<Vec<_>>();
        for key in keys {
            let (i, v) = self.pending.remove(&key).unwrap();
            if self.last[i] != Some(v) {
                sink.change(key.0, i, v)?;
                self.last[i] = Some(v)
            }
        }
        self.last_tick = tick;
        Ok(())
    }
    pub fn finish(&mut self, tick: u64, sink: &mut impl ChangeSink) -> Result<u64, String> {
        let end = self
            .pending
            .keys()
            .next_back()
            .map(|k| k.0)
            .unwrap_or(tick)
            .max(tick)
            .max(self.tx.values().map(|s| s.line_free_at).max().unwrap_or(0))
            .max(self.rx.values().map(|s| s.line_free_at).max().unwrap_or(0));
        self.flush_until(end, sink)?;
        Ok(end)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::record::signal::*;
    #[test]
    fn samples_and_uart_are_ordered() {
        let mut r = Recorder::new(vec![
            SignalKind::Pad(0),
            SignalKind::In(0),
            SignalKind::UartTx(0),
        ]);
        let mut sink = Vec::new();
        r.sample(
            0,
            &PinSample {
                out: 0,
                oe: 0,
                pad: 0,
                drive: GpioDrive::default(),
            },
            &mut sink,
        )
        .unwrap();
        r.sample(
            2,
            &PinSample {
                out: 0,
                oe: 0,
                pad: 1,
                drive: GpioDrive { drive: 1, level: 1 },
            },
            &mut sink,
        )
        .unwrap();
        assert_eq!(sink, vec![(2, 0, Value::V1), (2, 1, Value::V1)]);
    }
}
#[cfg(test)]
mod unsupported_framing_tests {
    use super::*;
    use crate::board_io::UartParity;
    #[test]
    fn nine_bit_uart_does_not_abort_recording() {
        let cfg = UartLineConfig {
            bit_ticks_num: 10,
            bit_ticks_den: 1,
            data_bits: 9,
            parity: UartParity::None,
            stop_bits: 1,
        };
        let mut recorder = Recorder::new(vec![SignalKind::UartTx(0), SignalKind::UartRx(0)]);
        recorder.uart_tx(0, 0, 0x55, Some(cfg)).unwrap();
        recorder.uart_rx(0, 0x55, 0, None, cfg).unwrap();
        assert_eq!(recorder.warnings.len(), 2);
        let mut changes = Vec::new();
        recorder.finish(100, &mut changes).unwrap();
        assert!(changes.is_empty());
    }
}
#[cfg(test)]
mod future_edge_tests {
    use super::*;
    use crate::board_io::UartParity;
    #[test]
    fn finish_drains_uart_edges_beyond_last_sample() {
        let mut recorder = Recorder::new(vec![SignalKind::UartTx(0)]);
        let cfg = UartLineConfig {
            bit_ticks_num: 10,
            bit_ticks_den: 1,
            data_bits: 8,
            parity: UartParity::None,
            stop_bits: 1,
        };
        recorder.uart_tx(5, 0, 0, Some(cfg)).unwrap();
        let mut changes = Vec::new();
        let end = recorder.finish(5, &mut changes).unwrap();
        assert_eq!(end, 105);
        assert_eq!(changes.first(), Some(&(5, 0, Value::V0)));
        assert_eq!(changes.last(), Some(&(95, 0, Value::V1)));
        assert!(changes.windows(2).all(|w| w[0].0 <= w[1].0));
    }
}
#[cfg(test)]
mod rx_timing_tests {
    use super::*;
    use crate::board_io::UartParity;
    #[test]
    fn rx_uses_arrival_end_or_current_boundary() {
        let cfg = UartLineConfig {
            bit_ticks_num: 10,
            bit_ticks_den: 1,
            data_bits: 8,
            parity: UartParity::None,
            stop_bits: 1,
        };
        let mut recorder = Recorder::new(vec![SignalKind::UartRx(0)]);
        recorder.uart_rx(0, b'A', 5, Some(105), cfg).unwrap();
        let mut changes = Vec::new();
        recorder.finish(5, &mut changes).unwrap();
        assert_eq!(changes.first(), Some(&(5, 0, Value::V0)));
        let mut fallback = Recorder::new(vec![SignalKind::UartRx(0)]);
        fallback.uart_rx(0, b'A', 7, None, cfg).unwrap();
        let mut changes = Vec::new();
        fallback.finish(7, &mut changes).unwrap();
        assert_eq!(changes.first(), Some(&(7, 0, Value::V0)));
    }
    #[test]
    fn tick_zero_uart_start_is_an_initial_value() {
        let cfg = UartLineConfig {
            bit_ticks_num: 10,
            bit_ticks_den: 1,
            data_bits: 8,
            parity: UartParity::None,
            stop_bits: 1,
        };
        let mut recorder = Recorder::new(vec![SignalKind::UartRx(0)]);
        recorder.uart_rx(0, b'A', 0, None, cfg).unwrap();
        assert_eq!(
            recorder.initial_values(&PinSample {
                out: 0,
                oe: 0,
                pad: 0,
                drive: GpioDrive::default()
            }),
            vec![Value::V0]
        );
    }
}

#[cfg(test)]
mod initial_sample_tests {
    use super::*;

    // A pin that changes during the very first step after the VCD header
    // must still produce a change: the initial values are the baseline.
    #[test]
    fn first_sample_after_initial_values_emits_changes() {
        let sample = |pad| PinSample {
            out: 0,
            oe: 0,
            pad,
            drive: GpioDrive::default(),
        };
        let mut recorder = Recorder::new(vec![SignalKind::Pad(0)]);
        assert_eq!(recorder.initial_values(&sample(0)), vec![Value::V0]);
        let mut changes = Vec::new();
        recorder.sample(5, &sample(1), &mut changes).unwrap();
        assert_eq!(changes, vec![(5, 0, Value::V1)]);
    }
}
