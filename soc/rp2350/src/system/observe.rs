//! Architectural observation outside the RP2350 tick path.
use super::{CpuCore, Rp2350System};
use essiun_core::exec_observe::ExecObserver;
use essiun_cortex_m::observe_frame::{emit_transitions, retires_before_entry};

#[derive(Clone, Copy)]
struct Before {
    pc: u32,
    observe: essiun_cortex_m::observe_frame::ObserveState,
    eligible: bool,
    running: bool,
    wfe_sleeping: bool,
}

impl Rp2350System {
    fn observe_before(&self, id: usize) -> Before {
        let core = if id == 0 { &self.core0 } else { &self.core1 };
        let running = id == 0 || self.core1_running;
        if let CpuCore::Arm(cpu) = core {
            Before {
                pc: cpu.pc(),
                observe: cpu.observe.as_deref().copied().unwrap_or_default(),
                running,
                wfe_sleeping: self.wfe_sleeping[id],
                eligible: running && !self.wfe_sleeping[id] && !self.wfi_sleeping[id],
            }
        } else {
            Before {
                pc: 0,
                observe: Default::default(),
                running,
                wfe_sleeping: false,
                eligible: false,
            }
        }
    }
    /// Execute one tick and derive per-core retirement and exception entries.
    /// Watchdog domain resets and core 1 launches are visible. Other resets
    /// with unchanged architectural state cannot be inferred.
    pub fn step_one_observed<O: ExecObserver + ?Sized>(&mut self, obs: &mut O) -> bool {
        if let CpuCore::Arm(cpu) = &mut self.core0 {
            cpu.observe.get_or_insert_with(Default::default);
        }
        if let CpuCore::Arm(cpu) = &mut self.core1 {
            cpu.observe.get_or_insert_with(Default::default);
        }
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
        for id in 0..2 {
            let old = before[id];
            let new = after[id];
            // A watchdog reset can halt the system after the core retired.
            if retires_before_entry(
                old.pc,
                new.pc,
                old.eligible,
                old.running,
                old.wfe_sleeping,
                new.wfe_sleeping,
                old.observe,
                new.observe,
            ) && (!self.halted || reset_due || new.pc != old.pc)
            {
                obs.retired(id as u8, old.pc, tick, 1);
            }
            let reset_selected = reset_due
                && reset_domains
                    & (if id == 0 {
                        (1 << 0) | (1 << 23)
                    } else {
                        (1 << 0) | (1 << 24)
                    })
                    != 0;
            // The reset event discards the old stack and its transitions.
            if !reset_selected {
                emit_transitions(obs, id as u8, old.observe, new.observe, tick + 1);
            }
            let launched = !before[id].running && after[id].running;
            if reset_selected || launched {
                obs.core_reset(id as u8, after[id].pc, tick);
            }
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_step_does_not_enable_recording() {
        let mut sys = Rp2350System::new();
        sys.step_one();
        for core in [&sys.core0, &sys.core1] {
            if let CpuCore::Arm(cpu) = core {
                assert!(cpu.observe.is_none());
            }
        }
    }
}
