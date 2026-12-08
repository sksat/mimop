//! Architectural observation outside the STM32 execution path.
use super::Stm32f411System;
use essiun_core::exec_observe::ExecObserver;
use essiun_cortex_m::observe_frame::locate;

impl Stm32f411System {
    /// Execute one step and derive boundary entry and instruction retirement.
    /// Explicit `reset()` calls occur outside this step and emit no event.
    pub fn step_one_observed<O: ExecObserver + ?Sized>(&mut self, obs: &mut O) -> bool {
        let pc = self.cpu.pc();
        let ipsr = (self.cpu.xpsr() & 0x1ff) as u16;
        let msp = self.cpu.sp_main();
        let active = self.scs.active_count();
        let stkalign = self.scs.ccr() & (1 << 9) != 0;
        let executed = self.executed;
        let tick = self.tick.0;
        let result = self.step_one();
        let new_ipsr = (self.cpu.xpsr() & 0x1ff) as u16;
        let mut entry = None;
        if new_ipsr != 0 && new_ipsr != ipsr && self.scs.active_count() >= active {
            let (base, offset) = locate(msp, self.cpu.sp_process(), self.cpu.lr(), stkalign);
            if let Some(return_pc) = self.bus.peek(base + offset, 4) {
                let handler = self
                    .bus
                    .peek(self.scs.vtor() + u32::from(new_ipsr) * 4, 4)
                    .map(|v| v & !1)
                    .unwrap_or(self.cpu.pc());
                entry = Some((new_ipsr, return_pc, handler));
            }
        }
        let did_execute = self.executed != executed;
        let boundary_entry = entry.is_some_and(|(n, ret, _)| ret == pc && !(3..=7).contains(&n));
        if boundary_entry {
            let (n, ret, handler) = entry.unwrap();
            obs.exception_entry(0, n, ret, handler, tick);
        }
        let fault = entry.is_some_and(|(n, ret, _)| (3..=7).contains(&n) && ret == pc);
        if did_execute && !fault && self.halt.is_none() {
            let insn_pc = if boundary_entry { entry.unwrap().2 } else { pc };
            obs.retired(0, insn_pc, tick, 1);
        }
        if !boundary_entry && let Some((n, ret, handler)) = entry {
            obs.exception_entry(0, n, ret, handler, self.tick.0);
        }
        result
    }
}
