use super::*;
essiun_stm32_mainline::impl_mainline_debug!([] Stm32f103System, essiun_core::debug::arm_reg::CONTROL + 1);
impl Stm32f103System {
    fn wake_for_debug(&mut self) {
        self.sleep.wake_for_debug();
    }
}
impl essiun_gdb::GdbDebuggee for Stm32f103System {
    type Profile = essiun_gdb::ArmV7M;
}
