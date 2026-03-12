use essiun_core::event::{Event, EventKind};
use essiun_core::time::{Tick, TickDelta};
use essiun_core::trace::TraceRecorder;
use serde::{Deserialize, Serialize};

/// External input that can be injected during a test at a specific point in time.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum TestInput {
    /// Inject a byte into UART RX FIFO.
    UartRx { uart_id: u8, byte: u8 },
    /// Set a single GPIO pin level (adapter tracks full mask internally).
    GpioLevel { pin: u8, level: bool },
}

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
    /// Inject an external input at the current virtual time.
    InjectInput { input: TestInput },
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
    pub fn inject(mut self, input: TestInput) -> Self {
        self.steps.push(TestStep::InjectInput { input });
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
    InjectNotHandled {
        step_index: usize,
        input: TestInput,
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
                "step {}: read at 0x{:08X} not handled by adapter (returned None)",
                step_index, address
            ),
            StepError::InjectNotHandled { step_index, input } => write!(
                f,
                "step {}: inject input not handled: {:?}",
                step_index, input
            ),
        }
    }
}

/// Adapter trait for peripheral contract tests.
///
/// Combines bus read/write, time advancement, and input injection into a single
/// `&mut self` interface, eliminating the need for `RefCell` workarounds.
pub trait PeripheralAdapter {
    /// Handle a bus read. Return `Some(value)` for handled addresses, `None` otherwise.
    fn bus_read(&mut self, tick: Tick, addr: u32, width: u8) -> Option<u32>;

    /// Handle a bus write.
    fn bus_write(&mut self, tick: Tick, addr: u32, width: u8, value: u32);

    /// Called when virtual time advances. Default: no-op.
    fn tick(&mut self, _tick: Tick) {}

    /// Handle an injected external input. Return `true` if handled.
    /// Default: returns `false` (reports error).
    fn inject(&mut self, _tick: Tick, _input: &TestInput) -> bool {
        false
    }
}

/// Execute a peripheral test case using a `PeripheralAdapter`.
///
/// This is the preferred entry point. The adapter handles bus operations,
/// time advancement, and input injection through a single `&mut self`.
pub fn run_peripheral_test_with_adapter<A: PeripheralAdapter>(
    test_case: &PeripheralTestCase,
    recorder: &mut TraceRecorder,
    adapter: &mut A,
) -> Vec<StepError> {
    let mut errors = Vec::new();
    let mut tick = Tick::ZERO;
    let mut trace_cursor = 0;

    for (i, step) in test_case.steps.iter().enumerate() {
        match step {
            TestStep::Advance { delta } => {
                tick += TickDelta(*delta);
                adapter.tick(tick);
            }
            TestStep::InjectInput { input } => {
                if !adapter.inject(tick, input) {
                    errors.push(StepError::InjectNotHandled {
                        step_index: i,
                        input: input.clone(),
                    });
                }
            }
            TestStep::Read8 { address, expected } => {
                match adapter.bus_read(tick, *address, 1) {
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
                }
            }
            TestStep::Read16 { address, expected } => {
                match adapter.bus_read(tick, *address, 2) {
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
                }
            }
            TestStep::Read32 { address, expected } => {
                match adapter.bus_read(tick, *address, 4) {
                    Some(actual) if actual != *expected => {
                        errors.push(StepError::ReadMismatch {
                            step_index: i,
                            address: *address,
                            expected: *expected,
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
                }
            }
            TestStep::Write8 { address, value } => {
                adapter.bus_write(tick, *address, 1, *value as u32);
            }
            TestStep::Write16 { address, value } => {
                adapter.bus_write(tick, *address, 2, *value as u32);
            }
            TestStep::Write32 { address, value } => {
                adapter.bus_write(tick, *address, 4, *value);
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

// ---------------------------------------------------------------------------
// Closure-based subset API (read/write/advance only)
// ---------------------------------------------------------------------------

/// Closure-based adapter that supports only read, write, and advance steps.
///
/// This is a subset of `PeripheralAdapter`:
/// - `InjectInput` steps are **not** supported (will produce `InjectNotHandled` errors).
/// - Read steps pass a synthetic `TestStep` with `expected: 0` to the closure.
///   The closure must not rely on the `expected` field — the runner handles comparison.
struct ClosureAdapter<F, T> {
    bus_op: F,
    tick_callback: T,
}

impl<F, T> PeripheralAdapter for ClosureAdapter<F, T>
where
    F: FnMut(&TestStep, Tick) -> Option<u32>,
    T: FnMut(Tick),
{
    fn bus_read(&mut self, tick: Tick, addr: u32, width: u8) -> Option<u32> {
        // Reconstruct a TestStep to pass to the legacy closure
        let step = match width {
            1 => TestStep::Read8 {
                address: addr,
                expected: 0,
            },
            2 => TestStep::Read16 {
                address: addr,
                expected: 0,
            },
            _ => TestStep::Read32 {
                address: addr,
                expected: 0,
            },
        };
        (self.bus_op)(&step, tick)
    }

    fn bus_write(&mut self, tick: Tick, addr: u32, width: u8, value: u32) {
        let step = match width {
            1 => TestStep::Write8 {
                address: addr,
                value: value as u8,
            },
            2 => TestStep::Write16 {
                address: addr,
                value: value as u16,
            },
            _ => TestStep::Write32 {
                address: addr,
                value,
            },
        };
        (self.bus_op)(&step, tick);
    }

    fn tick(&mut self, tick: Tick) {
        (self.tick_callback)(tick);
    }
}

/// Closure-based subset runner: supports read, write, advance, and trace steps only.
///
/// For `InjectInput` or other adapter features, use `run_peripheral_test_with_adapter`.
/// Read steps pass `expected: 0` to the closure — do not rely on the `expected` field.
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

/// Closure-based subset runner with tick callback: supports read, write, advance,
/// and trace steps only.
///
/// For `InjectInput` or other adapter features, use `run_peripheral_test_with_adapter`.
/// Read steps pass `expected: 0` to the closure — do not rely on the `expected` field.
pub fn run_peripheral_test_with_tick<F, T>(
    test_case: &PeripheralTestCase,
    recorder: &mut TraceRecorder,
    bus_op: F,
    tick_callback: T,
) -> Vec<StepError>
where
    F: FnMut(&TestStep, Tick) -> Option<u32>,
    T: FnMut(Tick),
{
    let mut adapter = ClosureAdapter {
        bus_op,
        tick_callback,
    };
    run_peripheral_test_with_adapter(test_case, recorder, &mut adapter)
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
    fn builder_inject_step() {
        let tc = PeripheralTestCaseBuilder::new("inject test")
            .inject(TestInput::UartRx {
                uart_id: 0,
                byte: 0x41,
            })
            .inject(TestInput::GpioLevel {
                pin: 5,
                level: true,
            })
            .build();

        assert_eq!(tc.steps.len(), 2);
        assert!(matches!(
            tc.steps[0],
            TestStep::InjectInput {
                input: TestInput::UartRx { .. }
            }
        ));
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
    fn inject_input_serde_roundtrip() {
        let tc = PeripheralTestCaseBuilder::new("inject serde")
            .inject(TestInput::UartRx {
                uart_id: 1,
                byte: 0xAB,
            })
            .inject(TestInput::GpioLevel {
                pin: 25,
                level: true,
            })
            .advance(100)
            .build();

        let serialized = toml::to_string(&tc).unwrap();
        let deserialized: PeripheralTestCase = toml::from_str(&serialized).unwrap();
        assert_eq!(tc.steps, deserialized.steps);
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

    // --- Adapter-based tests ---

    struct MockAdapter {
        stored: u32,
        ticks: Vec<Tick>,
        injected: Vec<TestInput>,
    }

    impl MockAdapter {
        fn new() -> Self {
            Self {
                stored: 0,
                ticks: Vec::new(),
                injected: Vec::new(),
            }
        }
    }

    impl PeripheralAdapter for MockAdapter {
        fn bus_read(&mut self, _tick: Tick, _addr: u32, _width: u8) -> Option<u32> {
            Some(self.stored)
        }

        fn bus_write(&mut self, _tick: Tick, _addr: u32, _width: u8, value: u32) {
            self.stored = value;
        }

        fn tick(&mut self, tick: Tick) {
            self.ticks.push(tick);
        }

        fn inject(&mut self, _tick: Tick, input: &TestInput) -> bool {
            self.injected.push(input.clone());
            true
        }
    }

    #[test]
    fn adapter_read_write_roundtrip() {
        let tc = PeripheralTestCaseBuilder::new("adapter echo")
            .write32(0x1000, 0xDEAD)
            .read32(0x1000, 0xDEAD)
            .build();

        let mut recorder = TraceRecorder::new(TraceFilter::all());
        let mut adapter = MockAdapter::new();
        let errors = run_peripheral_test_with_adapter(&tc, &mut recorder, &mut adapter);
        assert!(errors.is_empty(), "errors: {:?}", errors);
    }

    #[test]
    fn adapter_advance_calls_tick() {
        let tc = PeripheralTestCaseBuilder::new("adapter tick")
            .advance(100)
            .advance(50)
            .build();

        let mut recorder = TraceRecorder::new(TraceFilter::all());
        let mut adapter = MockAdapter::new();
        let errors = run_peripheral_test_with_adapter(&tc, &mut recorder, &mut adapter);
        assert!(errors.is_empty());
        assert_eq!(adapter.ticks, vec![Tick(100), Tick(150)]);
    }

    #[test]
    fn adapter_inject_dispatches() {
        let tc = PeripheralTestCaseBuilder::new("adapter inject")
            .inject(TestInput::UartRx {
                uart_id: 0,
                byte: 0x42,
            })
            .build();

        let mut recorder = TraceRecorder::new(TraceFilter::all());
        let mut adapter = MockAdapter::new();
        let errors = run_peripheral_test_with_adapter(&tc, &mut recorder, &mut adapter);
        assert!(errors.is_empty());
        assert_eq!(adapter.injected.len(), 1);
        assert_eq!(
            adapter.injected[0],
            TestInput::UartRx {
                uart_id: 0,
                byte: 0x42
            }
        );
    }

    #[test]
    fn adapter_inject_not_handled_reports_error() {
        let tc = PeripheralTestCaseBuilder::new("inject fail")
            .inject(TestInput::GpioLevel {
                pin: 5,
                level: true,
            })
            .build();

        let mut recorder = TraceRecorder::new(TraceFilter::all());

        // Adapter that does NOT handle inject (default impl returns false)
        struct NoInjectAdapter;
        impl PeripheralAdapter for NoInjectAdapter {
            fn bus_read(&mut self, _: Tick, _: u32, _: u8) -> Option<u32> {
                None
            }
            fn bus_write(&mut self, _: Tick, _: u32, _: u8, _: u32) {}
        }

        let mut adapter = NoInjectAdapter;
        let errors = run_peripheral_test_with_adapter(&tc, &mut recorder, &mut adapter);
        assert_eq!(errors.len(), 1);
        assert!(matches!(errors[0], StepError::InjectNotHandled { .. }));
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
