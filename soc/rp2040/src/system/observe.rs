//! Architectural observation outside the RP2040 tick path.
use super::{MasterId, Rp2040System};
use essiun_core::{exec_observe::ExecObserver, time::Tick};
use essiun_cortex_m::observe_frame::locate;

#[derive(Clone, Copy)]
struct Before {
    pc: u32,
    msp: u32,
    ipsr: u8,
    depth: usize,
    eligible: bool,
    running: bool,
    wfe_sleeping: bool,
    runnable: bool,
}

impl Rp2040System {
    fn observe_before(&self, id: usize) -> Before {
        let core = if id == 0 { &self.core0 } else { &self.core1 };
        let runnable = (id == 0 || core.is_running())
            && !self.debug_halted[id]
            && !self.pending_exception_entry[id];
        Before {
            pc: core.cpu.pc,
            msp: core.cpu.sp_main,
            ipsr: core.cpu.ipsr,
            depth: core.active_exception_depth(),
            running: core.is_running(),
            wfe_sleeping: core.is_wfe_sleeping(),
            runnable,
            eligible: runnable && !core.is_sleeping(),
        }
    }
    fn observe_word(&self, address: u32) -> Option<u32> {
        self.bus.peek_read32(address)
    }
    /// Execute one tick and derive each core's committed architectural events.
    /// Watchdog domain resets and core 1 launches are visible. A reset that
    /// leaves identical PC, SP, and exception state is otherwise ambiguous.
    pub fn step_one_observed<O: ExecObserver + ?Sized>(&mut self, obs: &mut O) -> Option<Tick> {
        let before = [self.observe_before(0), self.observe_before(1)];
        let tick = self.current_tick.0;
        let reset_due = self.periph.watchdog.deadline() <= tick;
        let reset_domains = if reset_due {
            self.periph.psm.watchdog_reset_domains()
        } else {
            0
        };
        let contention_before = self.bus.contention_count();
        let result = self.step_one();
        let after = [self.observe_before(0), self.observe_before(1)];
        let mut entries = [None; 2];
        for id in 0..2 {
            let old = before[id];
            let new = after[id];
            let core = if id == 0 { &self.core0 } else { &self.core1 };
            if new.ipsr != 0 && new.ipsr != old.ipsr && new.depth >= old.depth {
                let (base, offset) = locate(old.msp, core.cpu.sp_process, core.cpu.lr, true);
                if let Some(return_pc) = self.observe_word(base + offset) {
                    let vtor = core.scs.nvic.vtor();
                    let handler = self
                        .observe_word(vtor + u32::from(new.ipsr) * 4)
                        .map(|pc| pc & !1)
                        .unwrap_or(core.cpu.pc);
                    entries[id] = Some((new.ipsr as u16, return_pc, handler));
                }
            }
            let fault =
                entries[id].is_some_and(|(n, ret, _)| (3..=7).contains(&n) && ret == old.pc);
            let stalled = id == 1
                && (self.bus.was_stalled(&MasterId::Cpu1)
                    || (self.bus.contention_count() > contention_before && new.pc == old.pc));
            let woke_and_ran = old.runnable
                && old.wfe_sleeping
                && !new.wfe_sleeping
                && new.pc != old.pc
                && entries[id].is_none();
            // A woken core executing `b .` leaves no observable PC change.
            if result.is_some()
                && (old.eligible || woke_and_ran)
                && !stalled
                && !fault
                && (!self.halted || new.pc != old.pc)
            {
                obs.retired(id as u8, old.pc, tick, 1);
            }
        }
        for id in 0..2 {
            if let Some((n, ret, handler)) = entries[id] {
                obs.exception_entry(id as u8, n, ret, handler, tick);
            }
            let reset_selected = reset_due && reset_domains & (1 << (15 + id)) != 0;
            let launched = !before[id].running && after[id].running;
            // A reset with identical vector state remains observationally ambiguous.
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bus::WriteKind;
    use essiun_core::exec_observe::{ExecEvent, RecordingObserver};
    #[test]
    fn watchdog_reset_reports_selected_cores() {
        let mut sys = Rp2040System::new();
        let pc = 0x2000_0000;
        sys.set_boot_params(pc, 0x2004_0000, pc);
        sys.core0.cpu.pc = pc;
        sys.bus.sram_mut().load(pc, &0xe7feu16.to_le_bytes());
        sys.periph
            .psm
            .write(8, (1 << 15) | (1 << 16), WriteKind::Normal);
        sys.periph.watchdog.write(0, 1 << 31, WriteKind::Set, 0);
        sys.refresh_system_deadline();
        let mut obs = RecordingObserver::default();
        assert!(sys.step_one_observed(&mut obs).is_some());
        assert_eq!(
            obs.events,
            [
                ExecEvent::Retired {
                    core: 0,
                    pc,
                    tick: 0,
                    ticks: 1
                },
                ExecEvent::CoreReset {
                    core: 0,
                    pc,
                    tick: 0
                },
                ExecEvent::CoreReset {
                    core: 1,
                    pc: 0,
                    tick: 0
                },
            ]
        );
    }
}
