//! Architectural observation outside the RP2040 tick path.
use super::{MasterId, Rp2040System};
use mimop::{exec_observe::ExecObserver, time::Tick};
use mimop_cortex_m::observe_frame::{emit_transitions, retires_before_entry};

#[derive(Default)]
pub(super) struct Observation {
    pub cores: [mimop_cortex_m::observe_frame::ObserveState; 2],
    pub reset_commits: [u64; 2],
}

#[derive(Clone, Copy)]
struct Before {
    pc: u32,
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
            running: core.is_running(),
            wfe_sleeping: core.is_wfe_sleeping(),
            runnable,
            eligible: runnable && !core.is_sleeping(),
        }
    }
    /// Execute one tick and derive each core's committed architectural events.
    /// Watchdog domain resets and core 1 launches are visible. A reset that
    /// leaves identical PC, SP, and exception state is otherwise ambiguous.
    pub fn step_one_observed<O: ExecObserver + ?Sized>(&mut self, obs: &mut O) -> Option<Tick> {
        self.observe.get_or_insert_with(Default::default);
        let cursors = [
            self.observe.as_ref().unwrap().cores[0].cursor(),
            self.observe.as_ref().unwrap().cores[1].cursor(),
        ];
        let before = [self.observe_before(0), self.observe_before(1)];
        let tick = self.current_tick.0;
        let time = self.time().0;
        let reset_due = self.periph.watchdog.deadline() <= tick;
        let reset_domains = if reset_due {
            self.periph.psm.watchdog_reset_domains()
        } else {
            0
        };
        let contention_before = self.bus.contention_count();
        let reset_before = self.observe.as_ref().unwrap().reset_commits;
        let result = self.step_one();
        let end = self.time().0;
        let after = [self.observe_before(0), self.observe_before(1)];
        for id in 0..2 {
            let old = before[id];
            let new = after[id];
            let record = &self.observe.as_ref().unwrap().cores[id];
            let stalled = id == 1
                && (self.bus.was_stalled(&MasterId::Cpu1)
                    || (self.bus.contention_count() > contention_before && new.pc == old.pc));
            // SRAM bank contention rolls back core 1's instruction after execution.
            // RP2040 returns None when the scheduler made no tick of progress.
            if result.is_some()
                && retires_before_entry(
                    old.pc,
                    new.pc,
                    old.eligible,
                    old.runnable,
                    old.wfe_sleeping,
                    new.wfe_sleeping,
                    cursors[id],
                    record,
                )
                && !stalled
                && (!self.halted || new.pc != old.pc)
            {
                obs.retired(id as u8, old.pc, time, 1);
            }
            let reset_selected = reset_due && reset_domains & (1 << (15 + id)) != 0;
            let psm_reset = self.observe.as_ref().unwrap().reset_commits[id] != reset_before[id];
            // A reset discards the interrupted stack, so pre-reset transitions
            // cannot be replayed against the new CPU state.
            if !reset_selected && !psm_reset {
                emit_transitions(obs, id as u8, cursors[id], record, end);
            }
            let launched = !before[id].running && after[id].running;
            if reset_selected || launched || psm_reset {
                obs.core_reset(id as u8, after[id].pc, time);
            }
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bus::WriteKind;
    use mimop::exec_observe::{ExecEvent, RecordingObserver};
    #[test]
    fn plain_step_does_not_enable_recording() {
        let mut sys = Rp2040System::new();
        sys.step_one();
        assert!(sys.observe.is_none());
    }
    #[test]
    fn psm_proc0_reset_under_rom_flash_reports_rom_pc() {
        let mut sys = Rp2040System::new();
        let mut rom = vec![0; crate::bootrom::ROM_SIZE];
        rom[..4].copy_from_slice(&0x2004_2000u32.to_le_bytes());
        rom[4..8].copy_from_slice(&0x101u32.to_le_bytes());
        rom[16..20].copy_from_slice(b"Mu\x01\x03");
        sys.set_boot_mode(crate::bootrom::BootMode::RomFlash(
            crate::bootrom::BootRom::new(rom).unwrap(),
        ))
        .unwrap();
        let pc = 0x2000_0000;
        sys.bus.sram_mut().load(pc, &0x6008u16.to_le_bytes());
        sys.core0.cpu.pc = pc;
        sys.core0.cpu.r[0] = 1 << 14;
        sys.core0.cpu.r[1] = 0x4001_0004;
        let mut obs = RecordingObserver::default();
        sys.step_one_observed(&mut obs);
        assert!(obs.events.contains(&ExecEvent::CoreReset {
            core: 0,
            pc: 0x100,
            tick: 0
        }));
    }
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
