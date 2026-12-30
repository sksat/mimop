use super::*;
mimop_stm32_mainline::impl_mainline_debug!([<C:F4Chip>] Stm32f4System<C>, mimop_core::debug::arm_reg::S31 + 1);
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
        self.sleep.wake_for_debug();
    }
}
impl<C: F4Chip> mimop_cortex_m::debug::CortexMDebug for Stm32f4System<C> {
    type Profile = mimop_cortex_m::debug::ArmV7EMFpu;
}
