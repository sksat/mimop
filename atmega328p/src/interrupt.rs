//! AVR interrupt controller for ATmega328P.
//!
//! Fixed vector table at flash address 0x0000. Each vector is 2 words (JMP).
//! SREG.I is the global interrupt enable. No nesting (SREG.I auto-cleared on entry).
//!
//! Interrupt entry: push PC (2 bytes), clear SREG.I, jump to vector address.
//! RETI: pop PC, set SREG.I (handled by executor).

use crate::cpu::state::{AvrCpuState, SREG_I};
use essiun_core::bus::{BusAccessor, BusError};

/// Minimum interrupt entry latency in cycles (4 for ATmega328P).
pub const IRQ_LATENCY_CYCLES: u8 = 4;

/// Execute interrupt entry: push PC, clear I flag, jump to vector.
///
/// `vector_num` is the 0-indexed vector number (0 = RESET, 14 = TIMER0_COMPA).
/// ATmega328P has 2-word (4-byte) vectors, so the flash word address of vector N
/// is N * 2. Example: TIMER0_COMPA (vector 14) → word addr 0x1C, byte addr 0x38.
///
/// Returns the number of cycles consumed (4).
pub fn enter_interrupt<Ctx>(
    cpu: &mut AvrCpuState,
    bus: &mut dyn BusAccessor<Ctx>,
    ctx: &Ctx,
    vector_num: u32,
) -> Result<u8, BusError> {
    // Push PC (return address) — 2 bytes, high byte first
    let ret_pc = cpu.pc as u16;
    bus.write8(ctx, cpu.sp as u32, (ret_pc >> 8) as u8)?;
    cpu.sp = cpu.sp.wrapping_sub(1);
    bus.write8(ctx, cpu.sp as u32, ret_pc as u8)?;
    cpu.sp = cpu.sp.wrapping_sub(1);

    // Clear global interrupt enable
    cpu.set_flag(SREG_I, false);

    // Jump to vector address (word address = vector_num * 2)
    cpu.pc = vector_num * 2;

    Ok(IRQ_LATENCY_CYCLES)
}

#[cfg(test)]
mod tests {
    use super::*;
    use essiun_core::bus::MockBus;

    #[test]
    fn interrupt_entry_pushes_pc_and_jumps() {
        let mut cpu = AvrCpuState::new();
        cpu.pc = 0x0042; // current PC (next instruction)
        cpu.sp = 0x08FF;
        cpu.set_flag(SREG_I, true); // interrupts enabled

        let mut bus = MockBus::new(0, 0x0900);

        let cycles = enter_interrupt(&mut cpu, &mut bus, &(), 14).unwrap(); // TIMER0_COMPA

        // PC should jump to vector 14 * 2 = 28 (word address)
        assert_eq!(cpu.pc, 28);
        // SP should have decremented by 2
        assert_eq!(cpu.sp, 0x08FD);
        // SREG.I should be cleared
        assert!(!cpu.flag(SREG_I));
        // Cycles = 4
        assert_eq!(cycles, 4);

        // Stack should contain return address (0x0042)
        // High byte at SP+2 (0x08FF), low byte at SP+1 (0x08FE)
        assert_eq!(bus.read8(&(), 0x08FF).unwrap(), 0x00); // high byte
        assert_eq!(bus.read8(&(), 0x08FE).unwrap(), 0x42); // low byte
    }

    #[test]
    fn interrupt_clears_i_flag() {
        let mut cpu = AvrCpuState::new();
        cpu.set_flag(SREG_I, true);
        let mut bus = MockBus::new(0, 0x0900);

        enter_interrupt(&mut cpu, &mut bus, &(), 0).unwrap();
        assert!(!cpu.flag(SREG_I));
    }
}
