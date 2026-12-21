use super::*;
essiun_stm32_mainline::impl_mainline_debug!([] Stm32h743System, essiun_core::debug::arm_reg::S31 + 1);
impl Stm32h743System {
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
