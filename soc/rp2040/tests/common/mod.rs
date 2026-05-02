//! Shared helpers for `isa_spec_*` integration tests.
//!
//! Re-exports the spec consts, runner types, and `init_rp2040_state()`
//! helper so each split test file can do `mod common; use common::*;`
//! without duplicating imports.

// Each split test file is its own integration-test binary and uses only
// a subset of these re-exports; suppress the noise rather than duplicate
// per-file selective `use` lists.
#![allow(unused_imports)]

pub use essiun_core::bus::{BusAccessor, MockBus};
pub use essiun_core::isa_spec::spec_validator;
pub use essiun_rp2040::cpu::execute::execute_one;
pub use essiun_rp2040::cpu::state::CpuState;
pub use essiun_rp2040::isa_spec::*;
pub use essiun_testkit::properties::{RUNNER_RAM_BASE, RunConfig, run_with, run_with_bus};

/// Fresh CPU state with PC pointing into the runner's RAM window and
/// SP set to the top of the same window. The runner has already
/// installed the instruction word at `pc` before `spec.setup` runs,
/// so fetch will hit the right bytes.
pub fn init_rp2040_state() -> CpuState {
    let mut s = CpuState::default();
    s.reg.pc = RUNNER_RAM_BASE;
    s.reg.sp_main = RUNNER_RAM_BASE + 0x4000;
    s
}
