use super::*;
essiun_cortex_m::impl_cortex_m_debug!([] Stm32g071System, v6m, essiun_core::debug::arm_reg::CONTROL + 1);
impl Stm32g071System {
    fn debug_boundary(&mut self) -> impl FnOnce(&mut Self) -> bool + use<> {
        let reset = self.service_boundary();
        move |s| reset || s.after_boundary()
    }
    fn debug_read_word(&mut self, a: u32) -> Option<u32> {
        self.peek(a, 4).or_else(|| self.cpu_read32(a).ok())
    }
    fn wake_for_debug(&mut self) {
        self.sleeping = None;
    }
    pub fn is_sleeping(&self) -> bool {
        self.sleeping.is_some()
    }
    fn debug_pc(&self) -> u32 {
        self.cpu.pc
    }
    fn debug_patch(&mut self, a: u32, byte: u8) -> bool {
        self.bus.debug_patch(a, byte)
    }
    fn invalidate_debug_code(&mut self) {
        self.cache.invalidate_all();
        self.cache_epoch = self.bus.code_epoch();
    }
}
impl essiun_gdb::GdbDebuggee for Stm32g071System {
    type Profile = essiun_gdb::ArmV6M;
}
