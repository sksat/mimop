use super::*;
essiun_stm32_mainline::impl_mainline_debug!([<C:F4Chip>] Stm32f4System<C>, essiun_core::debug::arm_reg::S31 + 1);
impl<C: F4Chip> Stm32f4System<C> {
    fn wake_for_debug(&mut self) {
        self.sleep.wake_for_debug();
    }
}
impl<C: F4Chip> essiun_gdb::GdbDebuggee for Stm32f4System<C> {
    type Profile = essiun_gdb::ArmV7EMFpu;
}
