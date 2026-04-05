//! Phase S-2 PoC: drive the RP2350 Thumb-16 `UXTB Rd, Rm`
//! [`InstructionSpec`] through the proptest runner.
//!
//! Pair with [`soc/rp2040/tests/isa_spec_runner.rs`]: same runner, same
//! `InstructionSpec<S>` shape, different ISA (Cortex-M33 vs M0+). The
//! purpose is to prove that the Layer 1 runner built in S-1 transfers
//! cleanly to a second ARM variant without any runner-side changes.
//!
//! UXTB is deliberately simple (no flag updates, no bus access) so the
//! test isolates the IR + runner plumbing from instruction-specific
//! edge cases.
//!
//! # Why there is no drift guard here (unlike AVR ADD)
//!
//! The AVR sibling test (`soc/atmega328p/tests/isa_spec_runner.rs`) has
//! a 1024-combination drift guard because `setup_avr_add` hand-assembles
//! the instruction word into `state.flash[0..2]` in parallel with the
//! runner's MockBus-side assembly, creating two independent sources of
//! truth that must stay aligned. UXTB's setup does no such hand-encoding:
//! `execute_one` fetches the instruction bytes directly from MockBus,
//! where the runner's `write_instruction_word` already put them. Single
//! source of truth, no drift possible.

use essiun_core::isa_spec::spec_validator;
use essiun_rp2350::cpu::state::CpuState;
use essiun_rp2350::isa_spec::UXTB;
use essiun_testkit::properties::{RUNNER_RAM_BASE, RunConfig, run_with};

/// Fresh CPU state with PC pointing into the runner's RAM window, SP at
/// the top of the window, and `it_state = 0` (Cortex-M33 IT block
/// inactive — see DESIGN.md §13.7 Exclusion K).
fn init_rp2350_state() -> CpuState {
    let mut s = CpuState::default();
    s.reg.pc = RUNNER_RAM_BASE;
    s.reg.sp_main = RUNNER_RAM_BASE + 0x4000;
    // `it_state` defaults to 0 via `CpuState::default()`, but set it
    // explicitly to make the "Layer 1 runs outside any IT block"
    // contract from DESIGN.md §13.7 visible at the call site.
    s.reg.it_state = 0;
    s
}

#[test]
fn uxtb_spec_validates() {
    let errors = spec_validator::validate(&UXTB);
    assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
}

#[test]
fn uxtb_runner_256_cases() {
    run_with(&UXTB, RunConfig { cases: 256 }, init_rp2350_state)
        .expect("UXTB should pass 256 random iterations");
}
