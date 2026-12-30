use super::*;
mimop_stm32_mainline::impl_mainline_debug!([] Stm32f103System, mimop_core::debug::arm_reg::CONTROL + 1);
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
        self.sleep.wake_for_debug();
    }
}
impl mimop_cortex_m::debug::CortexMDebug for Stm32f103System {
    type Profile = mimop_cortex_m::debug::ArmV7M;
}
