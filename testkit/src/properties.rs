//! Property-based instruction spec test runner (Phase S, §13.7).
//!
//! Drives proptest against [`essiun_core::isa_spec::InstructionSpec<S>`].
//! ISA-neutral: SoC test crates import this and pass their own `S` type.
//!
//! # Runner flow (S-1 design)
//!
//! For each iteration the runner:
//! 1. Generates random operand values according to `spec.operands`
//!    (domain-constrained: register indices bounded, immediates bounded).
//! 2. Constructs a fresh `MockBus` and initializes CPU state by calling
//!    `spec.setup(state, operands)`.
//! 3. Clones pre-state.
//! 4. Calls `spec.execute(state, bus)` — which wraps the real SoC
//!    `execute_one` / `execute` and is the *only* place that touches
//!    the hot path.
//! 5. For each `Property` in `spec.properties`, calls
//!    `check(pre, post, operands)`.
//! 6. On failure, proptest shrinks operands and produces a minimal
//!    counter-example.
//!
//! # Phase S-0 status
//!
//! Skeleton only. [`run`] returns `unimplemented!()`. The real
//! implementation is the S-1 deliverable, and will be driven by
//! failing-test-first discipline (write a `#[test]` that calls
//! `run(&ADDS_REG3, 256)` and expects success before the runner body
//! is written).

use essiun_core::isa_spec::{InstructionSpec, PropFailure};

/// Run a spec for `iterations` random operand combinations.
///
/// Returns `Ok(())` if all properties hold for all iterations, or the
/// first (post-shrink) [`RunFailure`] otherwise.
///
/// Phase S-0: stub.
pub fn run<S>(_spec: &InstructionSpec<S>, _iterations: usize) -> Result<(), RunFailure<S>>
where
    S: Clone + std::fmt::Debug + 'static,
{
    unimplemented!("properties::run is a Phase S-1 deliverable")
}

/// Details of a failing property check, with the (post-shrink)
/// counter-example for reproducibility.
#[derive(Debug)]
pub struct RunFailure<S> {
    /// Instruction spec name (from `InstructionSpec::name`).
    pub spec_name: &'static str,
    /// Failing property name (from `Property::name`).
    pub property_name: &'static str,
    /// Static failure detail.
    pub detail: PropFailure,
    /// The minimal operand combination reproducing the failure.
    pub counter_example: Vec<u64>,
    /// Pre-state snapshot (immediately before `execute`).
    pub pre_state: S,
    /// Post-state snapshot (immediately after `execute`).
    pub post_state: S,
}
