use essiun_core::bus::BusAccessor;

use super::state::{CpuState, ExecMode};
use crate::nvic::Nvic;

/// EXC_RETURN magic values (Cortex-M0+).
/// Only Thread/Handler with MSP/PSP are relevant.
pub const EXC_RETURN_HANDLER_MSP: u32 = 0xFFFFFFF1;
pub const EXC_RETURN_THREAD_MSP: u32 = 0xFFFFFFF9;
pub const EXC_RETURN_THREAD_PSP: u32 = 0xFFFFFFFD;

/// Check if a value is an EXC_RETURN pattern.
pub fn is_exc_return(value: u32) -> bool {
    value & 0xFFFFFFF0 == 0xFFFFFFF0
}

/// Exception number for external IRQs: IRQ0 = exception 16, IRQ1 = 17, etc.
pub fn irq_to_exception_number(irq: u8) -> u8 {
    irq + 16
}

/// Perform exception entry: push stack frame, read vector, switch to Handler mode.
///
/// `exception_number` is the ARM exception number (16+ for IRQs).
/// Returns `Ok(())` on success.
pub fn exception_entry<Ctx, B: BusAccessor<Ctx>>(
    state: &mut CpuState,
    bus: &mut B,
    ctx: &Ctx,
    nvic: &mut Nvic,
    irq: u8,
) -> Result<(), essiun_core::bus::BusError> {
    let exception_number = irq_to_exception_number(irq);

    // Determine which SP to use for stacking
    let frame_sp = state.sp();

    // Compute EXC_RETURN value
    let exc_return = if state.mode == ExecMode::Handler {
        EXC_RETURN_HANDLER_MSP
    } else if state.control & 0x02 != 0 {
        EXC_RETURN_THREAD_PSP
    } else {
        EXC_RETURN_THREAD_MSP
    };

    // Push exception frame (8 words, descending)
    // Stack frame layout (low to high address):
    // SP+0: R0, SP+4: R1, SP+8: R2, SP+12: R3
    // SP+16: R12, SP+20: LR, SP+24: return PC, SP+28: xPSR
    let new_sp = frame_sp.wrapping_sub(32); // 8 * 4 bytes

    // Return address: current PC + width of current instruction
    // Since we call this before the instruction is "retired", the caller
    // should have set up the return PC already. We'll use state.pc as-is
    // (the instruction after the currently-executing one, or the interrupted one).
    let return_pc = state.pc;

    bus.write32(ctx, new_sp, state.r[0])?;
    bus.write32(ctx, new_sp.wrapping_add(4), state.r[1])?;
    bus.write32(ctx, new_sp.wrapping_add(8), state.r[2])?;
    bus.write32(ctx, new_sp.wrapping_add(12), state.r[3])?;
    bus.write32(ctx, new_sp.wrapping_add(16), state.read_reg(12))?;
    bus.write32(ctx, new_sp.wrapping_add(20), state.lr)?;
    bus.write32(ctx, new_sp.wrapping_add(24), return_pc)?;
    bus.write32(ctx, new_sp.wrapping_add(28), state.xpsr())?;

    // Update SP
    if state.mode == ExecMode::Handler || state.control & 0x02 == 0 {
        state.sp_main = new_sp;
    } else {
        state.sp_process = new_sp;
    }

    // Set LR to EXC_RETURN
    state.lr = exc_return;

    // Read vector from vector table
    let vector_addr = nvic.vtor().wrapping_add((exception_number as u32) * 4);
    let vector = bus.read32(ctx, vector_addr)?;

    // Set PC to handler (clear Thumb bit)
    state.pc = vector & !1;

    // Switch to Handler mode
    state.mode = ExecMode::Handler;

    // Update NVIC state
    nvic.clear_pending(irq);
    nvic.set_active(irq);

    Ok(())
}

/// Perform exception return: detect EXC_RETURN on BX, unstack, restore mode.
///
/// Returns `true` if the value was an EXC_RETURN and exception return was performed.
pub fn exception_return<Ctx, B: BusAccessor<Ctx>>(
    state: &mut CpuState,
    bus: &mut B,
    ctx: &Ctx,
    nvic: &mut Nvic,
    exc_return: u32,
) -> Result<bool, essiun_core::bus::BusError> {
    if !is_exc_return(exc_return) {
        return Ok(false);
    }

    // Determine which SP to unstack from based on EXC_RETURN value
    let use_psp = exc_return & 0x04 != 0; // bit 2: 0=MSP, 1=PSP
    let frame_sp = if use_psp {
        state.sp_process
    } else {
        state.sp_main
    };

    // Pop exception frame
    let r0 = bus.read32(ctx, frame_sp)?;
    let r1 = bus.read32(ctx, frame_sp.wrapping_add(4))?;
    let r2 = bus.read32(ctx, frame_sp.wrapping_add(8))?;
    let r3 = bus.read32(ctx, frame_sp.wrapping_add(12))?;
    let r12 = bus.read32(ctx, frame_sp.wrapping_add(16))?;
    let lr = bus.read32(ctx, frame_sp.wrapping_add(20))?;
    let return_pc = bus.read32(ctx, frame_sp.wrapping_add(24))?;
    let xpsr = bus.read32(ctx, frame_sp.wrapping_add(28))?;

    // Restore registers
    state.r[0] = r0;
    state.r[1] = r1;
    state.r[2] = r2;
    state.r[3] = r3;
    state.write_reg(12, r12);
    state.lr = lr;
    state.pc = return_pc;
    state.restore_xpsr(xpsr);

    // Update SP
    let new_sp = frame_sp.wrapping_add(32);
    if use_psp {
        state.sp_process = new_sp;
    } else {
        state.sp_main = new_sp;
    }

    // Determine return mode from EXC_RETURN
    let return_to_handler = exc_return & 0x08 == 0; // bit 3: 0=Handler, 1=Thread
    state.mode = if return_to_handler {
        ExecMode::Handler
    } else {
        ExecMode::Thread
    };

    // Find and clear the active IRQ
    // In a real implementation we'd track the active exception number,
    // but for simplicity we'll clear all active bits that aren't pending
    // TODO: Track active exception number properly in B14
    // For now, clear the lowest active IRQ (simple heuristic)
    for irq in 0..26u8 {
        // Clear active for any IRQ that we're returning from
        // This is a simplification — proper nested exception tracking
        // would need a stack of active exception numbers
        if !return_to_handler {
            // Returning to Thread mode means we're exiting the last handler
            nvic.clear_active(irq);
        }
    }

    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use essiun_core::bus::MockBus;

    fn setup_for_irq() -> (CpuState, MockBus, Nvic) {
        let mut bus = MockBus::new(0x20000000, 0x42000);
        let state = CpuState {
            pc: 0x20001000,
            sp_main: 0x20040000,
            r: {
                let mut r = [0u32; 13];
                r[0] = 0x11;
                r[1] = 0x22;
                r[2] = 0x33;
                r[3] = 0x44;
                r
            },
            lr: 0xAAAA,
            ..Default::default()
        };

        let mut nvic = Nvic::new();
        // Set up vector table at VTOR=0x20000000
        // IRQ0 = exception 16, vector at offset 16*4 = 64 = 0x40
        let handler_addr: u32 = 0x20002001; // Thumb bit set
        bus.load(0x20000040, &handler_addr.to_le_bytes());
        nvic.write_reg(0xE000ED08, 0x20000000); // VTOR

        nvic.write_reg(0xE000E100, 1); // enable IRQ0
        nvic.set_pending(0);

        (state, bus, nvic)
    }

    #[test]
    fn exception_entry_stacks_and_vectors() {
        let (mut state, mut bus, mut nvic) = setup_for_irq();
        let old_pc = state.pc;
        let old_lr = state.lr;
        let old_sp = state.sp();

        exception_entry(&mut state, &mut bus, &(), &mut nvic, 0).unwrap();

        // PC should be at handler
        assert_eq!(state.pc, 0x20002000);
        // Mode should be Handler
        assert_eq!(state.mode, ExecMode::Handler);
        // LR should be EXC_RETURN (Thread + MSP)
        assert_eq!(state.lr, EXC_RETURN_THREAD_MSP);
        // SP should be decremented by 32
        assert_eq!(state.sp(), old_sp - 32);

        // Verify stack frame
        let frame_sp = state.sp();
        assert_eq!(bus.read32(&(), frame_sp).unwrap(), 0x11); // R0
        assert_eq!(bus.read32(&(), frame_sp + 4).unwrap(), 0x22); // R1
        assert_eq!(bus.read32(&(), frame_sp + 8).unwrap(), 0x33); // R2
        assert_eq!(bus.read32(&(), frame_sp + 12).unwrap(), 0x44); // R3
        assert_eq!(bus.read32(&(), frame_sp + 20).unwrap(), old_lr); // LR
        assert_eq!(bus.read32(&(), frame_sp + 24).unwrap(), old_pc); // return PC

        // NVIC state
        assert!(!nvic.read_reg(0xE000E200).unwrap() & 1 != 0); // pending cleared
    }

    #[test]
    fn exception_return_unstacks() {
        let (mut state, mut bus, mut nvic) = setup_for_irq();

        // Enter exception
        exception_entry(&mut state, &mut bus, &(), &mut nvic, 0).unwrap();
        let saved_pc = 0x20001000; // original PC

        // Simulate handler modifying registers
        state.r[0] = 0xFF;
        state.r[1] = 0xEE;

        // Return from exception
        let exc_return = state.lr;
        let result = exception_return(&mut state, &mut bus, &(), &mut nvic, exc_return).unwrap();
        assert!(result);

        // Registers restored
        assert_eq!(state.r[0], 0x11);
        assert_eq!(state.r[1], 0x22);
        assert_eq!(state.r[2], 0x33);
        assert_eq!(state.r[3], 0x44);
        assert_eq!(state.pc, saved_pc);
        assert_eq!(state.mode, ExecMode::Thread);
        // SP restored
        assert_eq!(state.sp(), 0x20040000);
    }

    #[test]
    fn is_exc_return_detection() {
        assert!(is_exc_return(EXC_RETURN_HANDLER_MSP));
        assert!(is_exc_return(EXC_RETURN_THREAD_MSP));
        assert!(is_exc_return(EXC_RETURN_THREAD_PSP));
        assert!(!is_exc_return(0x20001000));
        assert!(!is_exc_return(0));
    }

    #[test]
    fn nested_irq_preemption() {
        let mut bus = MockBus::new(0x20000000, 0x42000);
        let mut state = CpuState {
            pc: 0x20001000,
            sp_main: 0x20040000,
            ..Default::default()
        };

        let mut nvic = Nvic::new();
        nvic.write_reg(0xE000ED08, 0x20000000);

        // IRQ0 handler at 0x20002000, IRQ1 handler at 0x20003000
        let handler0: u32 = 0x20002001;
        let handler1: u32 = 0x20003001;
        bus.load(0x20000040, &handler0.to_le_bytes()); // exception 16
        bus.load(0x20000044, &handler1.to_le_bytes()); // exception 17

        // Enable both, IRQ1 higher priority (lower value)
        nvic.write_reg(0xE000E100, 0x03);
        // IRQ0 priority=2 (0x80), IRQ1 priority=0 (0x00)
        nvic.write_reg(0xE000E400, 0x0080);

        // Enter IRQ0
        nvic.set_pending(0);
        exception_entry(&mut state, &mut bus, &(), &mut nvic, 0).unwrap();
        assert_eq!(state.pc, 0x20002000);
        assert_eq!(state.mode, ExecMode::Handler);
        let sp_after_irq0 = state.sp();

        // Now IRQ1 fires (higher priority, can preempt)
        nvic.set_pending(1);
        // Check that IRQ1 can preempt IRQ0 (IRQ0 priority=2, IRQ1 priority=0)
        let result = nvic.highest_pending_irq(false, 2);
        assert_eq!(result, Some((1, 0)));

        exception_entry(&mut state, &mut bus, &(), &mut nvic, 1).unwrap();
        assert_eq!(state.pc, 0x20003000);
        assert_eq!(state.lr, EXC_RETURN_HANDLER_MSP); // nested
        assert!(state.sp() < sp_after_irq0); // SP decremented further
    }
}
