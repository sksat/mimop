use essiun_core::event::{Event, EventKind};
use essiun_core::time::{Tick, TickDelta};
use essiun_core::trace::TraceRecorder;
use serde::{Deserialize, Serialize};

/// A single step in a peripheral contract test.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum TestStep {
    /// Write an 8-bit value to an address.
    Write8 { address: u32, value: u8 },
    /// Write a 16-bit value to an address.
    Write16 { address: u32, value: u16 },
    /// Write a 32-bit value to an address.
    Write32 { address: u32, value: u32 },
    /// Read an 8-bit value from an address and assert it equals `expected`.
    Read8 { address: u32, expected: u8 },
    /// Read a 16-bit value from an address and assert it equals `expected`.
    Read16 { address: u32, expected: u16 },
    /// Read a 32-bit value from an address and assert it equals `expected`.
    Read32 { address: u32, expected: u32 },
    /// Advance virtual time by `delta` ticks.
    Advance { delta: u64 },
    /// Assert that the next unverified trace event matches this kind.
    ExpectTrace { kind: EventKind },
    /// Assert that no more trace events have been recorded.
    ExpectNoTrace,
}

/// A serializable peripheral contract test case.
/// Designed for proptest shrinking → counterexample promotion to fixture.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PeripheralTestCase {
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub steps: Vec<TestStep>,
}

/// Builder for constructing `PeripheralTestCase` programmatically.
pub struct PeripheralTestCaseBuilder {
    name: String,
    description: String,
    steps: Vec<TestStep>,
}

impl PeripheralTestCaseBuilder {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            description: String::new(),
            steps: Vec::new(),
        }
    }

    pub fn description(mut self, desc: impl Into<String>) -> Self {
        self.description = desc.into();
        self
    }

    pub fn write8(mut self, address: u32, value: u8) -> Self {
        self.steps.push(TestStep::Write8 { address, value });
        self
    }

    pub fn write16(mut self, address: u32, value: u16) -> Self {
        self.steps.push(TestStep::Write16 { address, value });
        self
    }

    pub fn write32(mut self, address: u32, value: u32) -> Self {
        self.steps.push(TestStep::Write32 { address, value });
        self
    }

    pub fn read8(mut self, address: u32, expected: u8) -> Self {
        self.steps.push(TestStep::Read8 { address, expected });
        self
    }

    pub fn read16(mut self, address: u32, expected: u16) -> Self {
        self.steps.push(TestStep::Read16 { address, expected });
        self
    }

    pub fn read32(mut self, address: u32, expected: u32) -> Self {
        self.steps.push(TestStep::Read32 { address, expected });
        self
    }

    pub fn advance(mut self, delta: u64) -> Self {
        self.steps.push(TestStep::Advance { delta });
        self
    }

    pub fn expect_trace(mut self, kind: EventKind) -> Self {
        self.steps.push(TestStep::ExpectTrace { kind });
        self
    }

    pub fn expect_no_trace(mut self) -> Self {
        self.steps.push(TestStep::ExpectNoTrace);
        self
    }

    /// Push an arbitrary test step.
    pub fn step(mut self, s: TestStep) -> Self {
        self.steps.push(s);
        self
    }

    pub fn build(self) -> PeripheralTestCase {
        PeripheralTestCase {
            name: self.name,
            description: self.description,
            steps: self.steps,
        }
    }
}

/// Result of running a peripheral test step.
#[derive(Debug)]
pub enum StepError {
    ReadMismatch {
        step_index: usize,
        address: u32,
        expected: u32,
        actual: u32,
    },
    TraceMismatch {
        step_index: usize,
        expected: EventKind,
        actual: Option<Event>,
    },
    UnexpectedTrace {
        step_index: usize,
        event: Event,
    },
    ReadNotHandled {
        step_index: usize,
        address: u32,
    },
}

impl core::fmt::Display for StepError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            StepError::ReadMismatch {
                step_index,
                address,
                expected,
                actual,
            } => write!(
                f,
                "step {}: read at 0x{:08X}: expected 0x{:X}, got 0x{:X}",
                step_index, address, expected, actual
            ),
            StepError::TraceMismatch {
                step_index,
                expected,
                actual,
            } => write!(
                f,
                "step {}: expected trace {:?}, got {:?}",
                step_index, expected, actual
            ),
            StepError::UnexpectedTrace { step_index, event } => {
                write!(
                    f,
                    "step {}: expected no trace, but got {:?}",
                    step_index, event
                )
            }
            StepError::ReadNotHandled {
                step_index,
                address,
            } => write!(
                f,
                "step {}: read at 0x{:08X} not handled by bus_op (returned None)",
                step_index, address
            ),
        }
    }
}

/// Execute a peripheral test case using a bus accessor and trace recorder.
///
/// The `bus_op` callback handles bus read/write operations. The caller provides
/// a closure that dispatches to the actual peripheral under test.
///
/// Returns a list of errors (empty = pass).
pub fn run_peripheral_test<F>(
    test_case: &PeripheralTestCase,
    recorder: &mut TraceRecorder,
    bus_op: F,
) -> Vec<StepError>
where
    F: FnMut(&TestStep, Tick) -> Option<u32>,
{
    run_peripheral_test_with_tick(test_case, recorder, bus_op, |_| {})
}

/// Execute a peripheral test case with a DUT tick callback.
///
/// Like `run_peripheral_test`, but additionally calls `tick_callback` during
/// `Advance` steps so the device under test can process elapsed virtual time.
/// The callback receives the new tick value after advancement.
pub fn run_peripheral_test_with_tick<F, T>(
    test_case: &PeripheralTestCase,
    recorder: &mut TraceRecorder,
    mut bus_op: F,
    mut tick_callback: T,
) -> Vec<StepError>
where
    F: FnMut(&TestStep, Tick) -> Option<u32>,
    T: FnMut(Tick),
{
    let mut errors = Vec::new();
    let mut tick = Tick::ZERO;
    let mut trace_cursor = 0;

    for (i, step) in test_case.steps.iter().enumerate() {
        match step {
            TestStep::Advance { delta } => {
                tick += TickDelta(*delta);
                tick_callback(tick);
            }
            TestStep::Read8 { address, expected } => match bus_op(step, tick) {
                Some(actual) if actual != *expected as u32 => {
                    errors.push(StepError::ReadMismatch {
                        step_index: i,
                        address: *address,
                        expected: *expected as u32,
                        actual,
                    });
                }
                Some(_) => {}
                None => {
                    errors.push(StepError::ReadNotHandled {
                        step_index: i,
                        address: *address,
                    });
                }
            },
            TestStep::Read16 { address, expected } => match bus_op(step, tick) {
                Some(actual) if actual != *expected as u32 => {
                    errors.push(StepError::ReadMismatch {
                        step_index: i,
                        address: *address,
                        expected: *expected as u32,
                        actual,
                    });
                }
                Some(_) => {}
                None => {
                    errors.push(StepError::ReadNotHandled {
                        step_index: i,
                        address: *address,
                    });
                }
            },
            TestStep::Read32 { address, expected } => match bus_op(step, tick) {
                Some(actual) if actual != *expected as u32 => {
                    errors.push(StepError::ReadMismatch {
                        step_index: i,
                        address: *address,
                        expected: *expected as u32,
                        actual,
                    });
                }
                Some(_) => {}
                None => {
                    errors.push(StepError::ReadNotHandled {
                        step_index: i,
                        address: *address,
                    });
                }
            },
            TestStep::Write8 { .. } | TestStep::Write16 { .. } | TestStep::Write32 { .. } => {
                bus_op(step, tick);
            }
            TestStep::ExpectTrace { kind } => {
                let events = recorder.events();
                if trace_cursor < events.len() {
                    let event = &events[trace_cursor];
                    if event.kind != *kind {
                        errors.push(StepError::TraceMismatch {
                            step_index: i,
                            expected: kind.clone(),
                            actual: Some(event.clone()),
                        });
                    }
                    trace_cursor += 1;
                } else {
                    errors.push(StepError::TraceMismatch {
                        step_index: i,
                        expected: kind.clone(),
                        actual: None,
                    });
                }
            }
            TestStep::ExpectNoTrace => {
                let events = recorder.events();
                if trace_cursor < events.len() {
                    errors.push(StepError::UnexpectedTrace {
                        step_index: i,
                        event: events[trace_cursor].clone(),
                    });
                }
            }
        }
    }

    errors
}

/// Convenience macro for defining a peripheral contract test.
/// Thin sugar over `PeripheralTestCaseBuilder`.
#[macro_export]
macro_rules! peripheral_test {
    (
        name: $name:expr,
        steps: [ $( $step:expr ),* $(,)? ] $(,)?
    ) => {
        $crate::peripheral::PeripheralTestCaseBuilder::new($name)
            $( .step($step) )*
            .build()
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    use essiun_core::trace::TraceFilter;

    #[test]
    fn builder_creates_test_case() {
        let tc = PeripheralTestCaseBuilder::new("echo test")
            .description("Write then read back")
            .write32(0x40034000, 0x41)
            .advance(100)
            .read32(0x40034000, 0x41)
            .expect_no_trace()
            .build();

        assert_eq!(tc.name, "echo test");
        assert_eq!(tc.steps.len(), 4);
    }

    #[test]
    fn test_case_serde_roundtrip() {
        let tc = PeripheralTestCaseBuilder::new("serde test")
            .write32(0x40034000, 0x42)
            .advance(50)
            .expect_trace(EventKind::UartTx {
                uart_id: 0,
                byte: 0x42,
            })
            .build();

        let serialized = toml::to_string(&tc).unwrap();
        let deserialized: PeripheralTestCase = toml::from_str(&serialized).unwrap();
        assert_eq!(tc.name, deserialized.name);
        assert_eq!(tc.steps.len(), deserialized.steps.len());
    }

    #[test]
    fn run_test_with_mock_bus() {
        let tc = PeripheralTestCaseBuilder::new("mock echo")
            .write32(0x40034000, 0xAB)
            .read32(0x40034000, 0xAB)
            .expect_no_trace()
            .build();

        let mut recorder = TraceRecorder::new(TraceFilter::all());
        let mut stored_value: u32 = 0;

        let errors = run_peripheral_test(&tc, &mut recorder, |step, _tick| match step {
            TestStep::Write32 { value, .. } => {
                stored_value = *value;
                None
            }
            TestStep::Read32 { .. } => Some(stored_value),
            _ => None,
        });

        assert!(errors.is_empty(), "errors: {:?}", errors);
    }

    #[test]
    fn run_test_detects_read_mismatch() {
        let tc = PeripheralTestCaseBuilder::new("mismatch")
            .read32(0x40034000, 0x42)
            .build();

        let mut recorder = TraceRecorder::new(TraceFilter::all());

        let errors = run_peripheral_test(&tc, &mut recorder, |step, _tick| match step {
            TestStep::Read32 { .. } => Some(0x99), // wrong value
            _ => None,
        });

        assert_eq!(errors.len(), 1);
        assert!(matches!(errors[0], StepError::ReadMismatch { .. }));
    }

    #[test]
    fn run_test_detects_read_not_handled() {
        let tc = PeripheralTestCaseBuilder::new("not handled")
            .read32(0x40034000, 0x42)
            .build();

        let mut recorder = TraceRecorder::new(TraceFilter::all());

        let errors = run_peripheral_test(&tc, &mut recorder, |_step, _tick| None);

        assert_eq!(errors.len(), 1);
        assert!(matches!(errors[0], StepError::ReadNotHandled { .. }));
    }

    #[test]
    fn advance_invokes_tick_callback() {
        let tc = PeripheralTestCaseBuilder::new("advance callback")
            .advance(100)
            .advance(50)
            .build();

        let mut recorder = TraceRecorder::new(TraceFilter::all());
        let mut ticks_seen = Vec::new();

        let errors = run_peripheral_test_with_tick(
            &tc,
            &mut recorder,
            |_, _| None,
            |tick| ticks_seen.push(tick),
        );

        assert!(errors.is_empty());
        assert_eq!(ticks_seen, vec![Tick(100), Tick(150)]);
    }

    #[test]
    fn run_test_detects_trace_mismatch() {
        let tc = PeripheralTestCaseBuilder::new("trace mismatch")
            .expect_trace(EventKind::UartTx {
                uart_id: 0,
                byte: 0x41,
            })
            .build();

        let mut recorder = TraceRecorder::new(TraceFilter::all());
        // Record a different event
        recorder.record(
            Tick::ZERO,
            EventKind::UartTx {
                uart_id: 0,
                byte: 0x99,
            },
        );

        let errors = run_peripheral_test(&tc, &mut recorder, |_, _| None);

        assert_eq!(errors.len(), 1);
        assert!(matches!(errors[0], StepError::TraceMismatch { .. }));
    }
}
