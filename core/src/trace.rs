use crate::event::{Event, EventKind};
use crate::time::Tick;

/// Controls which event kinds are recorded.
#[derive(Debug, Clone)]
pub struct TraceFilter {
    pub uart_tx: bool,
    pub uart_rx: bool,
    pub gpio_output: bool,
    pub gpio_input: bool,
    pub irq: bool,
    pub pc: bool,
    pub button: bool,
}

impl TraceFilter {
    /// All event kinds enabled.
    pub fn all() -> Self {
        Self {
            uart_tx: true,
            uart_rx: true,
            gpio_output: true,
            gpio_input: true,
            irq: true,
            pc: true,
            button: true,
        }
    }

    /// No event kinds enabled.
    pub fn none() -> Self {
        Self {
            uart_tx: false,
            uart_rx: false,
            gpio_output: false,
            gpio_input: false,
            irq: false,
            pc: false,
            button: false,
        }
    }

    fn accepts(&self, kind: &EventKind) -> bool {
        match kind {
            EventKind::UartTx { .. } => self.uart_tx,
            EventKind::UartRx { .. } => self.uart_rx,
            EventKind::GpioOutput { .. } => self.gpio_output,
            EventKind::GpioInput { .. } => self.gpio_input,
            EventKind::IrqEntry { .. } | EventKind::IrqExit { .. } => self.irq,
            EventKind::PcExecute { .. } => self.pc,
            EventKind::ButtonPress { .. } | EventKind::ButtonRelease { .. } => self.button,
        }
    }
}

impl Default for TraceFilter {
    fn default() -> Self {
        Self::all()
    }
}

/// Records events during emulation, auto-assigning sequence numbers.
pub struct TraceRecorder {
    events: Vec<Event>,
    filter: TraceFilter,
    /// Tracks seq per tick for auto-assignment.
    current_tick: Tick,
    next_seq: u32,
}

impl TraceRecorder {
    pub fn new(filter: TraceFilter) -> Self {
        Self {
            events: Vec::new(),
            filter,
            current_tick: Tick::ZERO,
            next_seq: 0,
        }
    }

    /// Record an event at the given tick. Sequence number is auto-assigned.
    /// Returns `false` if filtered out.
    pub fn record(&mut self, tick: Tick, kind: EventKind) -> bool {
        if !self.filter.accepts(&kind) {
            return false;
        }

        if tick != self.current_tick {
            self.current_tick = tick;
            self.next_seq = 0;
        }

        let seq = self.next_seq;
        self.next_seq += 1;

        self.events.push(Event { tick, seq, kind });
        true
    }

    pub fn events(&self) -> &[Event] {
        &self.events
    }

    pub fn drain(&mut self) -> Vec<Event> {
        self.current_tick = Tick::ZERO;
        self.next_seq = 0;
        core::mem::take(&mut self.events)
    }

    pub fn clear(&mut self) {
        self.events.clear();
        self.current_tick = Tick::ZERO;
        self.next_seq = 0;
    }
}

/// Replays input events at their recorded virtual timestamps.
pub struct TraceReplayer {
    inputs: Vec<Event>,
    cursor: usize,
}

impl TraceReplayer {
    /// Create a replayer from a list of input events.
    /// Only input events (is_input() == true) are kept; they are sorted by order_key.
    pub fn new(mut inputs: Vec<Event>) -> Self {
        inputs.retain(|e| e.is_input());
        inputs.sort();
        Self { inputs, cursor: 0 }
    }

    /// Returns all input events due at or before `tick`.
    pub fn events_due(&mut self, tick: Tick) -> &[Event] {
        let start = self.cursor;
        while self.cursor < self.inputs.len() && self.inputs[self.cursor].tick <= tick {
            self.cursor += 1;
        }
        &self.inputs[start..self.cursor]
    }

    /// Whether all inputs have been consumed.
    pub fn is_exhausted(&self) -> bool {
        self.cursor >= self.inputs.len()
    }
}

/// A difference found between two event traces.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TraceDiffEntry {
    /// Event present only in the left trace.
    OnlyLeft(Event),
    /// Event present only in the right trace.
    OnlyRight(Event),
    /// Events at the same position differ.
    Mismatch { left: Event, right: Event },
}

/// Compares two event traces and reports differences.
pub struct TraceDiff;

impl TraceDiff {
    /// Compare two event sequences strictly (exact match, same order).
    /// Only output events are compared by default.
    pub fn compare_outputs(left: &[Event], right: &[Event]) -> Vec<TraceDiffEntry> {
        let left_outputs: Vec<_> = left.iter().filter(|e| e.is_output()).collect();
        let right_outputs: Vec<_> = right.iter().filter(|e| e.is_output()).collect();
        Self::compare_slices(&left_outputs, &right_outputs)
    }

    /// Compare two event sequences strictly (all events, exact match).
    pub fn compare_all(left: &[Event], right: &[Event]) -> Vec<TraceDiffEntry> {
        let left_refs: Vec<_> = left.iter().collect();
        let right_refs: Vec<_> = right.iter().collect();
        Self::compare_slices(&left_refs, &right_refs)
    }

    fn compare_slices(left: &[&Event], right: &[&Event]) -> Vec<TraceDiffEntry> {
        let mut diffs = Vec::new();
        let max_len = left.len().max(right.len());

        for i in 0..max_len {
            match (left.get(i), right.get(i)) {
                (Some(l), Some(r)) => {
                    if l != r {
                        diffs.push(TraceDiffEntry::Mismatch {
                            left: (*l).clone(),
                            right: (*r).clone(),
                        });
                    }
                }
                (Some(l), None) => {
                    diffs.push(TraceDiffEntry::OnlyLeft((*l).clone()));
                }
                (None, Some(r)) => {
                    diffs.push(TraceDiffEntry::OnlyRight((*r).clone()));
                }
                (None, None) => unreachable!(),
            }
        }

        diffs
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn uart_tx(tick: u64, byte: u8) -> (Tick, EventKind) {
        (
            Tick(tick),
            EventKind::UartTx {
                uart_id: 0,
                byte,
            },
        )
    }

    fn gpio_out(tick: u64, pin: u8, level: bool) -> (Tick, EventKind) {
        (Tick(tick), EventKind::GpioOutput { pin, level })
    }

    // --- TraceRecorder tests ---

    #[test]
    fn recorder_records_events_with_auto_seq() {
        let mut rec = TraceRecorder::new(TraceFilter::all());
        let (t, k) = uart_tx(10, b'A');
        rec.record(t, k);
        let (t, k) = uart_tx(10, b'B');
        rec.record(t, k);
        let (t, k) = uart_tx(20, b'C');
        rec.record(t, k);

        let events = rec.events();
        assert_eq!(events.len(), 3);
        assert_eq!(events[0].seq, 0);
        assert_eq!(events[1].seq, 1); // same tick, incremented
        assert_eq!(events[2].seq, 0); // new tick, reset
    }

    #[test]
    fn recorder_filter_suppresses_events() {
        let mut filter = TraceFilter::all();
        filter.uart_tx = false;
        let mut rec = TraceRecorder::new(filter);

        let (t, k) = uart_tx(10, b'A');
        assert!(!rec.record(t, k));

        let (t, k) = gpio_out(10, 25, true);
        assert!(rec.record(t, k));

        assert_eq!(rec.events().len(), 1);
    }

    #[test]
    fn recorder_drain_resets_state() {
        let mut rec = TraceRecorder::new(TraceFilter::all());
        let (t, k) = uart_tx(10, b'A');
        rec.record(t, k);

        let drained = rec.drain();
        assert_eq!(drained.len(), 1);
        assert!(rec.events().is_empty());

        // After drain, seq resets
        let (t, k) = uart_tx(10, b'B');
        rec.record(t, k);
        assert_eq!(rec.events()[0].seq, 0);
    }

    #[test]
    fn recorder_clear() {
        let mut rec = TraceRecorder::new(TraceFilter::all());
        let (t, k) = uart_tx(10, b'A');
        rec.record(t, k);
        rec.clear();
        assert!(rec.events().is_empty());
    }

    // --- TraceReplayer tests ---

    #[test]
    fn replayer_delivers_inputs_at_correct_ticks() {
        let events = vec![
            Event {
                tick: Tick(10),
                seq: 0,
                kind: EventKind::UartRx {
                    uart_id: 0,
                    byte: b'A',
                },
            },
            Event {
                tick: Tick(20),
                seq: 0,
                kind: EventKind::UartRx {
                    uart_id: 0,
                    byte: b'B',
                },
            },
            Event {
                tick: Tick(30),
                seq: 0,
                kind: EventKind::UartRx {
                    uart_id: 0,
                    byte: b'C',
                },
            },
        ];
        let mut replayer = TraceReplayer::new(events);

        assert!(!replayer.is_exhausted());

        let due = replayer.events_due(Tick(5));
        assert!(due.is_empty());

        let due = replayer.events_due(Tick(10));
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].tick, Tick(10));

        let due = replayer.events_due(Tick(25));
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].tick, Tick(20));

        let due = replayer.events_due(Tick(100));
        assert_eq!(due.len(), 1);

        assert!(replayer.is_exhausted());
    }

    #[test]
    fn replayer_filters_out_output_events() {
        let events = vec![
            Event {
                tick: Tick(10),
                seq: 0,
                kind: EventKind::UartTx {
                    uart_id: 0,
                    byte: b'A',
                },
            }, // output, filtered
            Event {
                tick: Tick(10),
                seq: 1,
                kind: EventKind::UartRx {
                    uart_id: 0,
                    byte: b'B',
                },
            }, // input, kept
        ];
        let mut replayer = TraceReplayer::new(events);
        let due = replayer.events_due(Tick(100));
        assert_eq!(due.len(), 1);
        assert!(due[0].is_input());
    }

    // --- TraceDiff tests ---

    #[test]
    fn diff_identical_traces() {
        let events = vec![
            Event {
                tick: Tick(10),
                seq: 0,
                kind: EventKind::UartTx {
                    uart_id: 0,
                    byte: b'A',
                },
            },
            Event {
                tick: Tick(20),
                seq: 0,
                kind: EventKind::GpioOutput {
                    pin: 25,
                    level: true,
                },
            },
        ];
        let diffs = TraceDiff::compare_all(&events, &events);
        assert!(diffs.is_empty());
    }

    #[test]
    fn diff_detects_mismatch() {
        let left = vec![Event {
            tick: Tick(10),
            seq: 0,
            kind: EventKind::UartTx {
                uart_id: 0,
                byte: b'A',
            },
        }];
        let right = vec![Event {
            tick: Tick(10),
            seq: 0,
            kind: EventKind::UartTx {
                uart_id: 0,
                byte: b'B',
            },
        }];
        let diffs = TraceDiff::compare_all(&left, &right);
        assert_eq!(diffs.len(), 1);
        assert!(matches!(diffs[0], TraceDiffEntry::Mismatch { .. }));
    }

    #[test]
    fn diff_detects_extra_events() {
        let left = vec![
            Event {
                tick: Tick(10),
                seq: 0,
                kind: EventKind::UartTx {
                    uart_id: 0,
                    byte: b'A',
                },
            },
            Event {
                tick: Tick(20),
                seq: 0,
                kind: EventKind::UartTx {
                    uart_id: 0,
                    byte: b'B',
                },
            },
        ];
        let right = vec![Event {
            tick: Tick(10),
            seq: 0,
            kind: EventKind::UartTx {
                uart_id: 0,
                byte: b'A',
            },
        }];
        let diffs = TraceDiff::compare_all(&left, &right);
        assert_eq!(diffs.len(), 1);
        assert!(matches!(diffs[0], TraceDiffEntry::OnlyLeft(_)));
    }

    #[test]
    fn diff_compare_outputs_ignores_inputs() {
        let left = vec![
            Event {
                tick: Tick(10),
                seq: 0,
                kind: EventKind::UartRx {
                    uart_id: 0,
                    byte: b'X',
                },
            }, // input
            Event {
                tick: Tick(20),
                seq: 0,
                kind: EventKind::UartTx {
                    uart_id: 0,
                    byte: b'A',
                },
            }, // output
        ];
        let right = vec![
            // different input, same output
            Event {
                tick: Tick(10),
                seq: 0,
                kind: EventKind::UartRx {
                    uart_id: 0,
                    byte: b'Y',
                },
            },
            Event {
                tick: Tick(20),
                seq: 0,
                kind: EventKind::UartTx {
                    uart_id: 0,
                    byte: b'A',
                },
            },
        ];
        let diffs = TraceDiff::compare_outputs(&left, &right);
        assert!(diffs.is_empty()); // outputs match
    }

    #[test]
    fn deterministic_replay_verification() {
        // Simulate: same inputs → same outputs = deterministic
        let mut rec1 = TraceRecorder::new(TraceFilter::all());
        let mut rec2 = TraceRecorder::new(TraceFilter::all());

        // Simulate identical execution twice
        for rec in [&mut rec1, &mut rec2] {
            rec.record(
                Tick(10),
                EventKind::UartTx {
                    uart_id: 0,
                    byte: b'H',
                },
            );
            rec.record(
                Tick(10),
                EventKind::GpioOutput {
                    pin: 25,
                    level: true,
                },
            );
            rec.record(
                Tick(20),
                EventKind::UartTx {
                    uart_id: 0,
                    byte: b'i',
                },
            );
        }

        let diffs = TraceDiff::compare_all(rec1.events(), rec2.events());
        assert!(diffs.is_empty(), "Deterministic replay should produce identical traces");
    }
}
