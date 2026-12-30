pub use crate::CpuState;
pub use crate::isa_spec::*;
pub use mimop::bus::{BusAccessor, MockBus};
pub use mimop_cortex_m::v6m::execute::execute_one;
pub use mimop_testkit::isa_spec::spec_validator;
pub use mimop_testkit::properties::{RUNNER_RAM_BASE, RunConfig, run_with, run_with_bus};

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
