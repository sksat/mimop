//! RP2040 GDB RSP integration (DESIGN.md §9.2).
use crate::system::Rp2040System;
pub use essiun_gdb::{
    ArmCortexM0Plus, CortexMBreakpointKind, RunEvent, core_to_tid, gdb_reg_to_debug_reg, signals,
    stop_reason_to_signal,
};
use essiun_gdb::{ArmV6M, GdbDebuggee};
pub type GdbTarget = essiun_gdb::GdbTarget<Rp2040System>;
pub type CortexMRegs = essiun_gdb::CortexMRegs<ArmV6M>;
pub type CortexMRegId = essiun_gdb::CortexMRegId<ArmV6M>;
impl GdbDebuggee for Rp2040System {
    type Profile = ArmV6M;
    fn core_active(&self, core: essiun_core::debug::CoreId) -> bool {
        core == 0 || (core == 1 && self.core1.is_running())
    }
}
