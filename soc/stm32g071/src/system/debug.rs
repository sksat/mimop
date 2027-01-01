use super::*;
mimop_cortex_m::impl_cortex_m_debug!([] Stm32g071System, v6m, mimop::debug::arm_reg::CONTROL + 1, debug_visible; debug_memory);
impl Stm32g071System {
    fn debug_boundary(&mut self) -> impl FnOnce(&mut Self) -> bool + use<> {
        let reset = self.service_boundary();
        move |s| reset || s.after_boundary::<true>()
    }
    fn debug_read_word(&mut self, a: u32) -> Option<u32> {
        self.peek(a, 4).or_else(|| self.cpu_read32(a).ok())
    }
    fn wake_for_debug(&mut self) {
        if !self.bus.debug_visible() || self.bus.resets() {
            return;
        }
        if self.bus.stopped {
            self.bus.resume_stop();
            self.scs.systick.resume(self.tick.0);
            self.boundary_dirty = true;
        }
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
impl mimop_cortex_m::debug::CortexMDebug for Stm32g071System {
    type Profile = mimop_cortex_m::debug::ArmV6M;
}

#[test]
fn bkpt_precedes_exception_arriving_during_instruction() {
    use mimop::debug::DebugTarget;
    let mut s = Stm32g071System::new(None);
    let pc = 0x0800_0100;
    s.cpu.pc = pc;
    assert!(s.write_register(0, 13, 0x2000_1000));
    assert_eq!(s.write_memory(pc, &0xbe00u16.to_le_bytes()), 2);
    assert_eq!(
        s.write_memory(0x0800_0038, &0x0800_0201u32.to_le_bytes()),
        4
    );
    s.debug.begin_execution();
    let advance = s.debug_boundary();
    s.cpu_write32(0xe000_ed04, 1 << 28).unwrap();
    advance(&mut s);
    assert!(s.debug.trapped());
    assert_eq!((s.cpu.pc, s.cpu.ipsr), (pc, 0));
    assert_ne!(s.cpu_read32(0xe000_ed04).unwrap() & (1 << 28), 0);
}
