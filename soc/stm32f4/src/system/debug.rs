use super::*;
mimop_cortex_m::impl_v7m_debug!([<C:F4Chip>] Stm32f4System<C>, mimop::debug::arm_reg::S31 + 1, debug_visible; debug_memory);
impl<C: F4Chip> Stm32f4System<C> {
    fn debug_boundary(&mut self) -> impl FnOnce(&mut Self) -> bool + use<C> {
        let check = self.scs.mpu_enabled();
        let deadline = self.service_boundary();
        move |s| {
            if check {
                s.after_boundary::<true, true>(deadline)
            } else {
                s.after_boundary::<false, true>(deadline)
            }
        }
    }
    fn debug_read_word(&mut self, a: u32) -> Option<u32> {
        self.debug_read_mapped_word(a)
    }
    fn wake_for_debug(&mut self) {
        if !self.bus.debug_visible() || self.bus.standby() {
            return;
        }
        if self.sleep.wake_for_debug() && self.bus.stopped {
            self.bus.resume_stop();
            self.scs.resume_systick(self.tick.0);
            self.boundary_dirty = true;
        }
    }
}
impl<C: F4Chip> mimop_cortex_m::debug::CortexMDebug for Stm32f4System<C> {
    type Profile = mimop_cortex_m::debug::ArmV7EMFpu;
}
