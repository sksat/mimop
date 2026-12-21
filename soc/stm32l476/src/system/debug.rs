use super::*;
essiun_stm32_mainline::impl_mainline_debug!([] Stm32l476System, essiun_core::debug::arm_reg::S31 + 1);
impl Stm32l476System {
    fn wake_for_debug(&mut self) {
        if self.sleep.wake_for_debug() {
            if self.bus.power.stopped() {
                self.scs.resume_systick(self.tick.0);
            }
            self.bus.wake();
            // Resample IRQs on resume: Stop exit changes clocks, but halt must not take exceptions.
            self.boundary_dirty = true;
        }
    }
}
impl essiun_gdb::GdbDebuggee for Stm32l476System {
    type Profile = essiun_gdb::ArmV7EMFpu;
}
