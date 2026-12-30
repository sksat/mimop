use crate::system::Rp2040System;
use mimop_cortex_m::debug::{ArmV6M, CortexMDebug};
impl CortexMDebug for Rp2040System {
    type Profile = ArmV6M;
    fn core_active(&self, core: mimop_core::debug::CoreId) -> bool {
        core == 0 || (core == 1 && self.core1.is_running())
    }
}
