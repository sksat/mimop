//! Architectural observation outside the AVR execution path.
use super::Atmega328pSystem;
use crate::{cpu::state::SREG_I, interrupt};
use mimop::{exec_observe::ExecObserver, time::Tick};

impl Atmega328pSystem {
    /// Execute one step and derive retirement, interrupt, and reset events.
    /// A watchdog reset is visible when MCUSR.WDRF rises; repeated resets while
    /// that sticky bit remains set cannot be distinguished from ordinary steps.
    pub fn step_one_observed<O: ExecObserver + ?Sized>(&mut self, obs: &mut O) -> Option<Tick> {
        let sleeping = self.sleep_mode().is_some() || self.reset_remaining() != 0;
        let pc = self.cpu.pc;
        let sp = self.cpu.sp;
        let i_enabled = self.cpu.flag(SREG_I);
        let tick = self.current_tick.0;
        let wdrf = self.wdt.mcusr() & (1 << crate::watchdog::MCUSR_WDRF) != 0;
        let reti = self.flash.get(pc as usize * 2..pc as usize * 2 + 2) == Some(&[0x18, 0x95][..]);
        let result = self.step_one();
        let delta = self.current_tick.0.saturating_sub(tick);
        // The entry's return-address push is the last stack write of the
        // step, so the instruction's own pushes only lower SP further.
        // ATmega328P has 26 two-word vector slots (datasheet 12.1).
        let entry = result.is_some()
            && i_enabled
            && !self.cpu.flag(SREG_I)
            && self.cpu.sp < sp
            && self.cpu.pc != 0
            && self.cpu.pc < 26 * 2
            && self.cpu.pc.is_multiple_of(2);
        let cycles = delta.saturating_sub(if entry {
            interrupt::IRQ_LATENCY_CYCLES as u64
        } else {
            0
        });
        if result.is_some() && !self.halted && !sleeping {
            obs.retired(0, pc * 2, tick, cycles as u32);
            if reti {
                obs.exception_return(0, self.cpu.pc * 2, tick + cycles);
            }
        }
        if entry {
            let lo = self.bus.peek_u8(self.cpu.sp.wrapping_add(1) as u32);
            let hi = self.bus.peek_u8(self.cpu.sp.wrapping_add(2) as u32);
            if let (Some(lo), Some(hi)) = (lo, hi) {
                let return_pc = u16::from_le_bytes([lo, hi]) as u32 * 2;
                obs.exception_entry(
                    0,
                    (self.cpu.pc / 2) as u16,
                    return_pc,
                    self.cpu.pc * 2,
                    tick + cycles,
                );
            }
        }
        // WDRF is sticky; a new edge plus reset architectural state is reliable.
        if !wdrf && self.wdt.mcusr() & (1 << crate::watchdog::MCUSR_WDRF) != 0 && self.cpu.pc == 0 {
            obs.core_reset(0, 0, self.current_tick.0);
        }
        result
    }
}
