use super::*;
mimop_cortex_m::impl_v7m_debug!([] Stm32f103System, mimop::debug::arm_reg::CONTROL + 1, debug_visible; debug_memory);
impl Stm32f103System {
    fn debug_boundary(&mut self) -> impl FnOnce(&mut Self) -> bool + use<> {
        if self.boundary_dirty || self.sleep.kind.is_some() {
            self.service_boundary();
        }
        move |s| s.after_boundary::<false, true>()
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
impl mimop_cortex_m::debug::CortexMDebug for Stm32f103System {
    type Profile = mimop_cortex_m::debug::ArmV7M;
}
