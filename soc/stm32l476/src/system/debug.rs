use super::*;
mimop_cortex_m::impl_v7m_debug!([] Stm32l476System, mimop::debug::arm_reg::S31 + 1, debug_visible; debug_memory);
impl Stm32l476System {
    fn debug_boundary(&mut self) -> impl FnOnce(&mut Self) -> bool + use<> {
        let check = self.scs.mpu_enabled();
        if self.boundary_dirty || self.sleep.kind.is_some() {
            self.service_boundary();
        }
        move |s| {
            if check {
                s.after_boundary::<true, true>()
            } else {
                s.after_boundary::<false, true>()
            }
        }
    }
    fn debug_read_word(&mut self, a: u32) -> Option<u32> {
        self.debug_read_mapped_word(a)
    }
    fn wake_for_debug(&mut self) {
        if !self.bus.debug_visible() || self.bus.power.resets() {
            return;
        }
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
impl mimop_cortex_m::debug::CortexMDebug for Stm32l476System {
    type Profile = mimop_cortex_m::debug::ArmV7EMFpu;
}
