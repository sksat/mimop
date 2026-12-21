use super::*;
essiun_stm32_mainline::impl_mainline_debug!([] Stm32h743System, essiun_core::debug::arm_reg::S31 + 1);
impl Stm32h743System {
    fn debug_boundary(&mut self) -> impl FnOnce(&mut Self) -> bool + use<> {
        if self.boundary_dirty || self.sleep.kind.is_some() {
            self.service_boundary();
        }
        // A second boundary service at the same tick is a no-op (the sleep
        // path already services each tick twice), and keeping step_one the
        // only caller of execute keeps it inlined there (+3 Ir/tick otherwise).
        move |s| s.step_one()
    }

    fn wake_for_debug(&mut self) {
        // Standby powers the core down; only a wakeup source or reset brings it back.
        if self.bus.power != PowerState::Standby && self.sleep.wake_for_debug() {
            self.finish_wake();
        }
    }
}
impl essiun_gdb::GdbDebuggee for Stm32h743System {
    type Profile = essiun_gdb::ArmV7EMFpu;
}
