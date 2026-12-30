use serde::{Deserialize, Serialize};

use crate::time::Tick;

/// A timestamped event shared across all test layers.
/// Events are ordered by `(tick, seq)` — `seq` disambiguates events within
/// the same tick to ensure deterministic ordering.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    pub tick: Tick,
    /// Sequence number within the same tick (assigned by TraceRecorder).
    pub seq: u32,
    pub kind: EventKind,
}

impl Event {
    /// Ordering key: (tick, seq).
    pub fn order_key(&self) -> (Tick, u32) {
        (self.tick, self.seq)
    }

    /// Returns `true` if this event represents an input (external → emulator).
    pub fn is_input(&self) -> bool {
        self.kind.is_input()
    }

    /// Returns `true` if this event represents an output (emulator → external).
    pub fn is_output(&self) -> bool {
        !self.is_input()
    }
}

impl PartialOrd for Event {
    fn partial_cmp(&self, other: &Self) -> Option<core::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Event {
    fn cmp(&self, other: &Self) -> core::cmp::Ordering {
        self.order_key().cmp(&other.order_key())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum EventKind {
    // Output events (emulator → external)
    UartTx { uart_id: u8, byte: u8 },
    GpioOutput { pin: u8, level: bool },
    IrqEntry { irq: u8 },
    IrqExit { irq: u8 },
    PcExecute { pc: u32 },

    // Input events (external → emulator)
    UartRx { uart_id: u8, byte: u8 },
    GpioInput { pin: u8, level: bool },
    ButtonPress { button: Button },
    ButtonRelease { button: Button },
}

impl EventKind {
    /// Returns `true` if this is an input event (external → emulator).
    pub fn is_input(&self) -> bool {
        matches!(
            self,
            EventKind::UartRx { .. }
                | EventKind::GpioInput { .. }
                | EventKind::ButtonPress { .. }
                | EventKind::ButtonRelease { .. }
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Button {
    Bootsel,
    Reset,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::time::Tick;

    #[test]
    fn event_ordering_by_tick_then_seq() {
        let e1 = Event {
            tick: Tick(10),
            seq: 0,
            kind: EventKind::UartTx {
                uart_id: 0,
                byte: b'A',
            },
        };
        let e2 = Event {
            tick: Tick(10),
            seq: 1,
            kind: EventKind::GpioOutput {
                pin: 25,
                level: true,
            },
        };
        let e3 = Event {
            tick: Tick(20),
            seq: 0,
            kind: EventKind::UartTx {
                uart_id: 0,
                byte: b'B',
            },
        };

        assert!(e1 < e2); // same tick, seq 0 < 1
        assert!(e2 < e3); // tick 10 < 20
        assert!(e1 < e3);
    }

    #[test]
    fn event_input_output_classification() {
        assert!(
            !EventKind::UartTx {
                uart_id: 0,
                byte: 0
            }
            .is_input()
        );
        assert!(
            EventKind::UartRx {
                uart_id: 0,
                byte: 0
            }
            .is_input()
        );
        assert!(
            !EventKind::GpioOutput {
                pin: 0,
                level: false
            }
            .is_input()
        );
        assert!(
            EventKind::GpioInput {
                pin: 0,
                level: false
            }
            .is_input()
        );
        assert!(
            EventKind::ButtonPress {
                button: Button::Bootsel
            }
            .is_input()
        );
        assert!(
            EventKind::ButtonRelease {
                button: Button::Reset
            }
            .is_input()
        );
        assert!(!EventKind::IrqEntry { irq: 0 }.is_input());
        assert!(!EventKind::IrqExit { irq: 0 }.is_input());
        assert!(!EventKind::PcExecute { pc: 0 }.is_input());
    }

    #[test]
    fn event_serde_roundtrip() {
        let event = Event {
            tick: Tick(42),
            seq: 3,
            kind: EventKind::UartTx {
                uart_id: 1,
                byte: b'X',
            },
        };
        let serialized = toml::to_string(&event).unwrap();
        let deserialized: Event = toml::from_str(&serialized).unwrap();
        assert_eq!(event, deserialized);
    }
}
