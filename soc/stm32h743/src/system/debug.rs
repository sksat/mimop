use super::*;
mimop_cortex_m::impl_v7m_debug!([] Stm32h743System, mimop::debug::arm_reg::S31 + 1,debug_visible; debug_memory);
impl Stm32h743System {
    fn debug_boundary(&mut self) -> impl FnOnce(&mut Self) -> bool + use<> {
        if self.boundary_dirty || self.sleep.kind.is_some() {
            self.service_boundary();
        }
        move |s| s.step_one_impl::<true>()
    }

    fn wake_for_debug(&mut self) {
        // Standby powers the core down; only a wakeup source or reset brings it back.
        if self.bus.power != PowerState::Standby && self.sleep.wake_for_debug() {
            self.finish_wake();
        }
    }
}
impl mimop_cortex_m::debug::CortexMDebug for Stm32h743System {
    type Profile = mimop_cortex_m::debug::ArmV7EMFpu;
}
