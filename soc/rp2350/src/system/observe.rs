//! Architectural observation outside the RP2350 tick path.
use super::{CpuCore, Rp2350System};
use essiun_core::exec_observe::ExecObserver;
use essiun_cortex_m::observe_frame::locate;

#[derive(Clone, Copy)]
struct Before {
    pc: u32,
    msp: u32,
    psp: u32,
    depth: usize,
    ipsr: u16,
    eligible: bool,
    running: bool,
    wfe_sleeping: bool,
}
impl Rp2350System {
    fn observe_before(&self, id: usize) -> Before {
        let core = if id == 0 { &self.core0 } else { &self.core1 };
        let running = id == 0 || self.core1_running;
        let depth = if id == 0 {
            self.scs0.active_stack().len()
        } else {
            self.scs1.active_stack().len()
        };
        if let CpuCore::Arm(cpu) = core {
            Before {
                pc: cpu.pc(),
                msp: cpu.sp_main(),
                psp: cpu.sp_process(),
                depth,
                ipsr: (cpu.xpsr() & 0x1ff) as u16,
                running,
                wfe_sleeping: self.wfe_sleeping[id],
                eligible: running && !self.wfe_sleeping[id] && !self.wfi_sleeping[id],
            }
        } else {
            Before {
                pc: 0,
                msp: 0,
                psp: 0,
                depth,
                ipsr: 0,
                running,
                wfe_sleeping: false,
                eligible: false,
            }
        }
    }
    fn observe_word(&self, addr: u32) -> Option<u32> {
        let bytes = [
            self.read_mem_u8(addr)?,
            self.read_mem_u8(addr + 1)?,
            self.read_mem_u8(addr + 2)?,
            self.read_mem_u8(addr + 3)?,
        ];
        Some(u32::from_le_bytes(bytes))
    }
    /// Execute one tick and derive per-core retirement and exception entries.
    /// Watchdog domain resets and core 1 launches are visible. Other resets
    /// with unchanged architectural state cannot be inferred.
    pub fn step_one_observed<O: ExecObserver + ?Sized>(&mut self, obs: &mut O) -> bool {
        let before = [self.observe_before(0), self.observe_before(1)];
        let tick = self.current_tick.0;
        let reset_due = self.periph.sysctrl.watchdog.watchdog_deadline() <= tick;
        let reset_domains = if reset_due {
            self.periph.sysctrl.psm.watchdog_reset_domains()
        } else {
            0
        };
        let result = self.step_one();
        let after = [self.observe_before(0), self.observe_before(1)];
        let mut entries = [None; 2];
        for id in 0..2 {
            let old = before[id];
            let new = after[id];
            if let CpuCore::Arm(cpu) = if id == 0 { &self.core0 } else { &self.core1 }
                && new.ipsr != 0
                && new.ipsr != old.ipsr
                && new.depth >= old.depth
                && (new.msp < old.msp
                    || cpu.sp_process() < old.psp
                    || new.pc
                        == self
                            .observe_word(
                                (if id == 0 { &self.scs0 } else { &self.scs1 }).vtor()
                                    + u32::from(new.ipsr) * 4,
                            )
                            .unwrap_or(0)
                            & !1)
            {
                let (base, offset) = locate(old.msp, cpu.sp_process(), cpu.lr(), true);
                if let Some(ret) = self.observe_word(base + offset) {
                    let scs = if id == 0 { &self.scs0 } else { &self.scs1 };
                    let handler = self
                        .observe_word(scs.vtor() + u32::from(new.ipsr) * 4)
                        .map(|v| v & !1)
                        .unwrap_or(new.pc);
                    entries[id] = Some((new.ipsr, ret, handler));
                }
            }
            let fault =
                entries[id].is_some_and(|(n, ret, _)| (3..=7).contains(&n) && ret == old.pc);
            let woke_and_ran = old.running
                && old.wfe_sleeping
                && !new.wfe_sleeping
                && new.pc != old.pc
                && entries[id].is_none();
            // A woken core executing `b .` leaves no observable PC change.
            if (old.eligible || woke_and_ran)
                && !fault
                && (!self.halted || reset_due || new.pc != old.pc)
            {
                obs.retired(id as u8, old.pc, tick, 1);
            }
        }
        for id in 0..2 {
            if let Some((n, ret, handler)) = entries[id] {
                obs.exception_entry(
                    id as u8,
                    n,
                    ret,
                    handler,
                    if n == 11 { tick } else { self.current_tick.0 },
                );
            }
            let reset_selected = reset_due
                && reset_domains
                    & (if id == 0 {
                        (1 << 0) | (1 << 23)
                    } else {
                        (1 << 0) | (1 << 24)
                    })
                    != 0;
            let launched = !before[id].running && after[id].running;
            let reset_vector = before[id].pc != after[id].pc
                && after[id].ipsr == 0
                && after[id].pc == 0
                && after[id].msp != before[id].msp;
            if reset_selected || launched || reset_vector {
                obs.core_reset(id as u8, after[id].pc, tick);
            }
        }
        result
    }
}
