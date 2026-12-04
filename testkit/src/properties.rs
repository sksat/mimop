//! Property-based instruction spec test runner (DESIGN.md §13.7).
//!
//! Drives proptest against [`essiun_core::isa_spec::InstructionSpec<S>`].
//! ISA-neutral: SoC test crates import this and pass their own `S` type.
//!
//! # Runner flow
//!
//! For each iteration the runner:
//! 1. Validates the spec (eagerly, at the top of [`run`]) via
//!    [`essiun_core::isa_spec::spec_validator::validate`] so malformed
//!    specs fail loudly instead of producing confusing property failures.
//! 2. Generates random operand values according to `spec.operands`
//!    (domain-constrained: register indices bounded by
//!    `OperandKind::Register { max }`, immediates bounded by
//!    `OperandKind::Immediate { min, max }`).
//! 3. Constructs a fresh [`MockBus`] window covering
//!    `0x2000_0000..0x2000_4000`.
//!    Assembles the instruction word from `spec.encoding` + the leading
//!    `operand_fields.len()` generated operands, and writes it to the
//!    bus at `RAM_BASE`.
//! 4. Initializes pre-state (`S::default()`), sets `pc = RAM_BASE`, and
//!    calls `spec.setup(&mut state, &mut bus, &operands)` for the
//!    SoC-specific environment-operand wiring.
//! 5. Clones `state` into `pre_state` (snapshot), then invokes
//!    `spec.execute(&mut state, &mut bus)`.
//! 6. Evaluates every property against `(pre_state, &state, &operands)`.
//!    Any failure aborts the iteration with a [`RunFailure`]; proptest
//!    then shrinks operands and retries until it finds a minimal
//!    counter-example.
//!
//! # Why `TestRunner` low-level API
//!
//! The built-in `proptest!` macro expects a fixed-at-compile-time
//! strategy, but each `InstructionSpec` has a different operand shape.
//! We therefore build a `Vec<BoxedStrategy<u64>>` at runtime and
//! drive it with `TestRunner::run()` directly — the same approach
//! `proptest::arbitrary` uses internally.
//!
//! Encoding fields may span multiple bit ranges; the first range holds
//! the most significant bits of the logical operand. `run_with` lets the
//! SoC initialize PC/SP in a fresh state before the spec's `setup` runs.

use essiun_core::bus::{BusAccessor, MockBus};
use essiun_core::isa_spec::{
    BusProperty, CpuSnapshot, InstructionSpec, OperandKind, spec_validator::validate,
};

use proptest::prelude::*;
use proptest::strategy::{BoxedStrategy, Strategy};
use proptest::test_runner::{Config, TestError, TestRunner};

/// Base address of the runner's MockBus RAM window, inside RP2040 SRAM.
pub const RUNNER_RAM_BASE: u32 = 0x2000_0000;

/// RAM window size (bytes). 16 KiB is enough for a single instruction
/// plus any load/store targets the SoC's `setup` might touch.
pub const RUNNER_RAM_SIZE: usize = 0x4000;

/// Result of a failed runner execution.
#[derive(Debug)]
pub struct RunFailure<S> {
    /// Instruction spec name.
    pub spec_name: &'static str,
    /// Failing property name (or a synthetic "`<spec validation>`" if the
    /// failure was pre-proptest). Stored as owned `String` to avoid
    /// leaking a `&'static str` on every test-time failure path.
    pub property_name: String,
    /// Human-readable failure detail.
    pub detail: String,
    /// The (post-shrink) operand combination that reproduces the failure.
    pub counter_example: Vec<u64>,
    /// Pre-state snapshot (immediately before `execute`).
    pub pre_state: Option<S>,
    /// Post-state snapshot (immediately after `execute`).
    pub post_state: Option<S>,
}

/// Runner configuration. Mirrors the subset of [`proptest::test_runner::Config`]
/// this runner uses, keeping the public API small.
#[derive(Debug, Clone)]
pub struct RunConfig {
    /// Number of proptest iterations. Higher values explore more
    /// operand combinations but take longer.
    pub cases: u32,
}

impl Default for RunConfig {
    fn default() -> Self {
        Self { cases: 256 }
    }
}

/// Run a spec for `config.cases` random operand combinations.
///
/// `init_state` is called once per iteration to produce a fresh pre-
/// state with PC/SP already pointing into the runner's RAM window. This
/// keeps the `InstructionSpec<S>::setup` signature untouched (it still
/// only wires environment operands) while letting the SoC control the
/// SoC-specific PC/SP initialization shape.
///
/// Returns `Ok(())` if all properties held for every iteration, or
/// `Err(RunFailure)` with the minimized counter-example on first
/// failure.
pub fn run_with<S, Init>(
    spec: &InstructionSpec<S>,
    config: RunConfig,
    init_state: Init,
) -> Result<(), RunFailure<S>>
where
    S: Clone + std::fmt::Debug + CpuSnapshot + 'static,
    Init: Fn() -> S,
{
    run_inner(spec, &[], config, init_state)
}

/// Run a spec with additional **bus-observing properties**. After every
/// state-property check passes, the runner also
/// evaluates each [`BusProperty`] against the post-execute
/// [`MockBus`]. This lets store instructions verify that the correct
/// value was written at the correct address.
///
/// State-only specs should use [`run_with`] (which passes `&[]` for
/// bus_properties).
pub fn run_with_bus<S, Init>(
    spec: &InstructionSpec<S>,
    bus_properties: &[BusProperty<S>],
    config: RunConfig,
    init_state: Init,
) -> Result<(), RunFailure<S>>
where
    S: Clone + std::fmt::Debug + CpuSnapshot + 'static,
    Init: Fn() -> S,
{
    run_inner(spec, bus_properties, config, init_state)
}

/// Convenience wrapper: run a spec with default config and
/// `S::default()` as the initial state. Equivalent to
/// `run_with(spec, RunConfig::default(), S::default)`.
pub fn run<S>(spec: &InstructionSpec<S>) -> Result<(), RunFailure<S>>
where
    S: Clone + std::fmt::Debug + Default + CpuSnapshot + 'static,
{
    run_with(spec, RunConfig::default(), S::default)
}

/// Shared implementation for [`run_with`] and [`run_with_bus`].
fn run_inner<S, Init>(
    spec: &InstructionSpec<S>,
    bus_properties: &[BusProperty<S>],
    config: RunConfig,
    init_state: Init,
) -> Result<(), RunFailure<S>>
where
    S: Clone + std::fmt::Debug + CpuSnapshot + 'static,
    Init: Fn() -> S,
{
    // 1. Validate eagerly — malformed specs deserve a clear error, not a
    //    mysterious runtime panic.
    let validation = validate(spec);
    if !validation.is_empty() {
        let detail = validation
            .iter()
            .map(|e| e.message.clone())
            .collect::<Vec<_>>()
            .join("; ");
        return Err(RunFailure {
            spec_name: spec.name,
            property_name: "<spec validation>".to_string(),
            detail,
            counter_example: Vec::new(),
            pre_state: None,
            post_state: None,
        });
    }

    let strategies: Vec<BoxedStrategy<u64>> = spec
        .operands
        .iter()
        .map(|def| operand_strategy(&def.kind))
        .collect();
    let joint: BoxedStrategy<Vec<u64>> = join_strategies(strategies);

    // 3. Drive it with a TestRunner. We snapshot pre/post state via
    //    an interior `RefCell` so the failure path can surface them on
    //    return. `CapturedFailure` is local to this function — it only
    //    exists to pass structured data from the proptest closure to
    //    the `match outcome` arm below.
    use std::cell::RefCell;
    struct CapturedFailure<S> {
        property_name: String,
        detail: String,
        pre_state: Option<S>,
        post_state: Option<S>,
    }
    let captured: RefCell<Option<CapturedFailure<S>>> = RefCell::new(None);

    let proptest_config = Config {
        cases: config.cases,
        failure_persistence: None,
        ..Config::default()
    };
    let mut runner = TestRunner::new(proptest_config);

    let outcome = runner.run(&joint, |operands| {
        let mut bus = MockBus::new(RUNNER_RAM_BASE, RUNNER_RAM_SIZE);
        let word = assemble_instruction_word(spec, &operands);
        write_instruction_word(&mut bus, RUNNER_RAM_BASE, word, spec.encoding.width);

        let mut state = init_state();
        (spec.setup)(&mut state, &mut bus, &operands);

        let pre_state = state.clone();
        (spec.execute)(&mut state, &mut bus);
        let post_state = state;

        for property in spec.properties {
            if let Err(failure) = property.check.eval(&pre_state, &post_state, &operands) {
                *captured.borrow_mut() = Some(CapturedFailure {
                    property_name: property.name.to_string(),
                    detail: failure.message.to_string(),
                    pre_state: Some(pre_state.clone()),
                    post_state: Some(post_state.clone()),
                });
                return Err(TestCaseError::fail(format!(
                    "{}: {} (operands={:?})",
                    property.name, failure.message, operands
                )));
            }
        }

        for bp in bus_properties {
            if let Err(failure) = (bp.check)(&pre_state, &post_state, &bus, &operands) {
                *captured.borrow_mut() = Some(CapturedFailure {
                    property_name: bp.name.to_string(),
                    detail: failure.message.to_string(),
                    pre_state: Some(pre_state.clone()),
                    post_state: Some(post_state.clone()),
                });
                return Err(TestCaseError::fail(format!(
                    "{}: {} (operands={:?})",
                    bp.name, failure.message, operands
                )));
            }
        }

        Ok(())
    });

    match outcome {
        Ok(()) => Ok(()),
        Err(TestError::Fail(_msg, shrunk_operands)) => {
            let cap = captured.into_inner().unwrap_or(CapturedFailure {
                property_name: "<unknown>".to_string(),
                detail: String::new(),
                pre_state: None,
                post_state: None,
            });
            Err(RunFailure {
                spec_name: spec.name,
                property_name: cap.property_name,
                detail: cap.detail,
                counter_example: shrunk_operands,
                pre_state: cap.pre_state,
                post_state: cap.post_state,
            })
        }
        Err(TestError::Abort(msg)) => Err(RunFailure {
            spec_name: spec.name,
            property_name: "<proptest abort>".to_string(),
            detail: msg.to_string(),
            counter_example: Vec::new(),
            pre_state: None,
            post_state: None,
        }),
    }
}

fn operand_strategy(kind: &OperandKind) -> BoxedStrategy<u64> {
    match *kind {
        OperandKind::Register { max } => (0u64..=(max as u64)).boxed(),
        OperandKind::RegisterExcluding { max, excluded_mask } => {
            // Enumerate the allowed registers so the generator never
            // produces an excluded one (e.g. SP in an ARM "{R0..R12, LR}"
            // domain). The spec_validator guarantees the set is non-empty
            // and max <= 31; the v >= 32 guard keeps the shift panic-free
            // for unvalidated specs.
            let allowed: Vec<u64> = (0u64..=(max as u64))
                .filter(|v| *v >= 32 || (excluded_mask >> *v) & 1 == 0)
                .collect();
            proptest::sample::select(allowed).boxed()
        }
        OperandKind::Immediate { min, max } => (min..=max).boxed(),
        OperandKind::Flag => (0u64..=1u64).boxed(),
    }
}

/// Box a heterogeneous vector of operand strategies. Each operand keeps
/// its own domain and shrinks independently toward its minimum.
fn join_strategies(strategies: Vec<BoxedStrategy<u64>>) -> BoxedStrategy<Vec<u64>> {
    strategies.boxed()
}

/// Assemble the encoded instruction word by OR-ing the base into the
/// leading `operand_fields.len()` operands, placed at their declared
/// bit positions. Returns the full `u32` word (ARM Thumb-16 / AVR use
/// only the low 16 bits; Thumb-2 uses all 32).
fn assemble_instruction_word<S>(spec: &InstructionSpec<S>, operands: &[u64]) -> u32 {
    let mut word = spec.encoding.base;
    for (i, field) in spec.encoding.operand_fields.iter().enumerate() {
        let value = operands[i];
        // Write field.bits MSB-first: the first range holds the most
        // significant bits of the logical operand.
        let total_width: u32 = field.bits.iter().map(|r| r.width as u32).sum();
        let mut remaining = total_width;
        for range in field.bits {
            remaining -= range.width as u32;
            let chunk_mask: u64 = if range.width == 64 {
                u64::MAX
            } else {
                (1u64 << range.width) - 1
            };
            let chunk = (value >> remaining) & chunk_mask;
            word |= (chunk as u32) << range.lsb;
        }
    }
    word
}

/// Write a 2- or 4-byte instruction word to `bus` at `pc` as little-endian;
/// unsupported widths panic.
fn write_instruction_word(bus: &mut MockBus, pc: u32, word: u32, width_bytes: u8) {
    match width_bytes {
        2 => {
            let _ = bus.write16(&(), pc, word as u16);
        }
        4 => {
            let _ = bus.write32(&(), pc, word);
        }
        other => panic!("unsupported instruction width: {} bytes", other),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use essiun_core::isa_spec::{
        BitRange, Encoding, InstructionSpec, OperandDef, OperandField, PropFailure, Property,
        PropertyCheck,
    };

    #[derive(Debug, Clone, Default)]
    struct DummyState {
        called: bool,
    }

    impl essiun_core::isa_spec::CpuSnapshot for DummyState {
        fn pc_byte_addr(&self) -> u64 {
            0
        }
        fn gpr(&self, _index: usize) -> Option<u64> {
            None
        }
        fn flag(&self, _id: u8) -> Option<bool> {
            None
        }
    }

    fn dummy_setup(s: &mut DummyState, _b: &mut MockBus, _o: &[u64]) {
        s.called = true;
    }
    fn dummy_exec(_s: &mut DummyState, _b: &mut MockBus) {}

    fn always_ok(_pre: &DummyState, post: &DummyState, _o: &[u64]) -> Result<(), PropFailure> {
        if post.called {
            Ok(())
        } else {
            Err(PropFailure::new("setup did not run"))
        }
    }

    fn always_fail(_pre: &DummyState, _post: &DummyState, _o: &[u64]) -> Result<(), PropFailure> {
        Err(PropFailure::new("intentional failure"))
    }

    const TRIVIAL_ENCODING: Encoding = Encoding {
        base: 0,
        width: 2,
        operand_fields: &[OperandField {
            name: "Rd",
            bits: &[BitRange { lsb: 0, width: 3 }],
        }],
    };
    const TRIVIAL_OPERANDS: &[OperandDef] = &[OperandDef {
        name: "Rd",
        kind: OperandKind::Register { max: 7 },
    }];

    fn ok_spec() -> InstructionSpec<DummyState> {
        InstructionSpec {
            name: "TRIVIAL_OK",
            encoding: TRIVIAL_ENCODING,
            operands: TRIVIAL_OPERANDS,
            setup: dummy_setup,
            execute: dummy_exec,
            properties: &[Property {
                name: "setup_ran",
                check: PropertyCheck::Custom(always_ok),
            }],
        }
    }

    fn failing_spec() -> InstructionSpec<DummyState> {
        InstructionSpec {
            name: "TRIVIAL_FAIL",
            encoding: TRIVIAL_ENCODING,
            operands: TRIVIAL_OPERANDS,
            setup: dummy_setup,
            execute: dummy_exec,
            properties: &[Property {
                name: "never",
                check: PropertyCheck::Custom(always_fail),
            }],
        }
    }

    #[test]
    fn runner_passes_trivial_spec() {
        run(&ok_spec()).unwrap();
    }

    #[test]
    fn runner_reports_property_failure_with_counter_example() {
        let err = run(&failing_spec()).unwrap_err();
        assert_eq!(err.spec_name, "TRIVIAL_FAIL");
        assert_eq!(err.property_name, "never");
        assert!(err.detail.contains("intentional failure"));
        assert_eq!(err.counter_example.len(), 1);
        // After shrink, the minimal Rd operand is 0.
        assert_eq!(err.counter_example[0], 0);
    }

    #[test]
    fn runner_rejects_malformed_spec() {
        // Register { max: 31 } doesn't fit into a 3-bit field.
        const BAD_OPERANDS: &[OperandDef] = &[OperandDef {
            name: "Rd",
            kind: OperandKind::Register { max: 31 },
        }];
        let spec = InstructionSpec::<DummyState> {
            name: "BAD_SPEC",
            encoding: TRIVIAL_ENCODING,
            operands: BAD_OPERANDS,
            setup: dummy_setup,
            execute: dummy_exec,
            properties: &[Property {
                name: "p",
                check: PropertyCheck::Custom(always_ok),
            }],
        };
        let err = run(&spec).unwrap_err();
        assert_eq!(err.property_name, "<spec validation>");
        assert!(err.detail.contains("exceeds"));
    }

    #[test]
    fn assemble_word_places_operand_bits() {
        // Single 3-bit field at lsb=0, operand value 5 → word = 5.
        let word = assemble_instruction_word(&ok_spec(), &[5]);
        assert_eq!(word, 5);
    }

    #[test]
    fn assemble_word_handles_split_field_msb_first() {
        // AVR ADD `r` operand: bit 9 (MSB, r[4]) + bits [3:0] (r[3:0]).
        // For r=0b10101 (21), we expect bit 9 set and bits [3:0] = 0101.
        const AVR_ENCODING: Encoding = Encoding {
            base: 0x0C00,
            width: 2,
            operand_fields: &[
                OperandField {
                    name: "d",
                    bits: &[BitRange { lsb: 4, width: 5 }],
                },
                OperandField {
                    name: "r",
                    bits: &[BitRange { lsb: 9, width: 1 }, BitRange { lsb: 0, width: 4 }],
                },
            ],
        };
        const AVR_OPERANDS: &[OperandDef] = &[
            OperandDef {
                name: "d",
                kind: OperandKind::Register { max: 31 },
            },
            OperandDef {
                name: "r",
                kind: OperandKind::Register { max: 31 },
            },
        ];
        let spec = InstructionSpec::<DummyState> {
            name: "AVR_ADD_TEST",
            encoding: AVR_ENCODING,
            operands: AVR_OPERANDS,
            setup: dummy_setup,
            execute: dummy_exec,
            properties: &[],
        };
        // d=0, r=21 (0b10101) → bit 9 = 1, bits [3:0] = 0b0101, bits [8:4] = 0
        let word = assemble_instruction_word(&spec, &[0, 21]);
        // Base 0x0C00 | (1 << 9) | 0b0101 = 0x0C00 | 0x0200 | 0x0005 = 0x0E05
        assert_eq!(word, 0x0E05);
    }
}
