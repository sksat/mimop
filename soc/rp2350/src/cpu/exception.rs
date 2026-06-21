//! ARMv8-M exception entry / return for the RP2350 Cortex-M33.
//!
//! MVP scope: external IRQ entry only — basic 8-word stack frame (no FPU
//! stacking), `EXC_RETURN` semantics for Thread+MSP and Handler+MSP returns,
//! IPSR.exception_number updated, mode switched to Handler. PSP returns are
//! decoded (so a firmware that legitimately came from Thread+PSP still
//! unwinds correctly), but the MVP does not exercise that path.
//!
//! Scope-out (see DESIGN.md §10.9 KNOWN LIMITATIONS):
//! - FPU stacking / FType=0 extended frames
//! - PSP-driven Thread mode swap on entry
//! - System exceptions (NMI / HardFault / PendSV / SysTick) entry path —
//!   PENDSV/PENDST set-bits live in [`crate::scs::Scs`] but their handlers
//!   are not invoked
//! - TrustZone secure / non-secure stacking and FNC_RETURN handling
//! - Tail-chaining and late arrival optimisations

use essiun_core::bus::BusAccessor;

use super::state::{CpuState, ExecMode};
use crate::nvic::Nvic;
use crate::scs::Scs;

/// EXC_RETURN magic values (ARMv8-M, no Security Extensions, FType=1).
pub const EXC_RETURN_HANDLER_MSP: u32 = 0xFFFF_FFF1;
pub const EXC_RETURN_THREAD_MSP: u32 = 0xFFFF_FFF9;
pub const EXC_RETURN_THREAD_PSP: u32 = 0xFFFF_FFFD;

/// True if `value` is in the EXC_RETURN range (`0xFFFF_FFF0` upwards).
///
/// Matches the broad 28-bit prefix check the RP2040 implementation uses —
/// firmware-emitted EXC_RETURN values typically have bit 0 set (Thumb),
/// but a POP `{..., PC}` will strip bit 0 in [`crate::cpu::execute`]; the
/// prefix check still classifies the stripped value correctly so the
/// system loop performs the unstacking.
pub fn is_exc_return(value: u32) -> bool {
    value & 0xFFFF_FFF0 == 0xFFFF_FFF0
}

/// External IRQ N → ARM exception number N + 16.
pub fn irq_to_exception_number(irq: u8) -> u16 {
    (irq as u16) + 16
}

/// Push the basic 8-word exception frame, switch to Handler mode, set
/// PC to the IRQ handler from the VTOR table, and update NVIC state.
///
/// MVP: only external IRQs (exception number = irq + 16). The Cortex-M33
/// extension over M0+ here is that we store the exception number into
/// `state.exception_number` so IPSR queries (MRS / xPSR fetch) reflect
/// the running exception, and we update `CONTROL.SPSEL` to 0 (Handler
/// mode always uses MSP — ARMv8-M ARM B3.3.4).
pub fn exception_entry<Ctx, B: BusAccessor<Ctx>>(
    state: &mut CpuState,
    bus: &mut B,
    ctx: &Ctx,
    nvic: &mut Nvic,
    scs: &Scs,
    irq: u8,
) -> Result<(), essiun_core::bus::BusError> {
    let exception_number = irq_to_exception_number(irq);

    let frame_sp = state.sp();
    let exc_return = if state.mode == ExecMode::Handler {
        EXC_RETURN_HANDLER_MSP
    } else if state.control & 0x02 != 0 {
        EXC_RETURN_THREAD_PSP
    } else {
        EXC_RETURN_THREAD_MSP
    };

    // 8-word basic frame (low-to-high address):
    //   SP+0:R0, +4:R1, +8:R2, +12:R3, +16:R12, +20:LR, +24:ReturnPC, +28:xPSR
    let new_sp = frame_sp.wrapping_sub(32);
    let return_pc = state.pc;

    bus.write32(ctx, new_sp, state.r[0])?;
    bus.write32(ctx, new_sp.wrapping_add(4), state.r[1])?;
    bus.write32(ctx, new_sp.wrapping_add(8), state.r[2])?;
    bus.write32(ctx, new_sp.wrapping_add(12), state.r[3])?;
    bus.write32(ctx, new_sp.wrapping_add(16), state.read_reg(12))?;
    bus.write32(ctx, new_sp.wrapping_add(20), state.lr)?;
    bus.write32(ctx, new_sp.wrapping_add(24), return_pc)?;
    bus.write32(ctx, new_sp.wrapping_add(28), state.xpsr())?;

    // Commit the new stack pointer to whichever bank we just stacked on.
    if state.mode == ExecMode::Handler || state.control & 0x02 == 0 {
        state.sp_main = new_sp;
    } else {
        state.sp_process = new_sp;
    }

    state.lr = exc_return;

    // Fetch the handler PC from VTOR + 4*exception_number.
    let vector_addr = scs.vtor().wrapping_add((exception_number as u32) * 4);
    let vector = bus.read32(ctx, vector_addr)?;
    state.pc = vector & !1; // drop Thumb bit

    // Handler mode: always uses MSP (SPSEL forced to 0 on entry — ARMv8-M B3.3.4).
    state.mode = ExecMode::Handler;
    state.control &= !0x02;
    state.exception_number = exception_number;

    nvic.clear_pending(irq);
    nvic.set_active(irq);

    Ok(())
}

/// Return-from-exception triggered when a BX / POP-PC writes an EXC_RETURN
/// value into PC. Returns `Ok(true)` if the unstacking actually happened
/// (i.e. `exc_return` matched a known pattern). On `Ok(false)` the caller
/// can treat `exc_return` as a normal branch target.
///
/// MVP supports Thread+MSP, Thread+PSP, and Handler+MSP returns. The
/// active-exception bookkeeping is performed by the system layer using
/// its per-core active-exception stack — see `Rp2350System::step_one`.
pub fn exception_return<Ctx, B: BusAccessor<Ctx>>(
    state: &mut CpuState,
    bus: &mut B,
    ctx: &Ctx,
    _nvic: &mut Nvic,
    exc_return: u32,
) -> Result<bool, essiun_core::bus::BusError> {
    if !is_exc_return(exc_return) {
        return Ok(false);
    }

    let use_psp = exc_return & 0x04 != 0; // bit 2: 0=MSP, 1=PSP
    let return_to_handler = exc_return & 0x08 == 0; // bit 3: 0=Handler, 1=Thread
    let frame_sp = if use_psp {
        state.sp_process
    } else {
        state.sp_main
    };

    let r0 = bus.read32(ctx, frame_sp)?;
    let r1 = bus.read32(ctx, frame_sp.wrapping_add(4))?;
    let r2 = bus.read32(ctx, frame_sp.wrapping_add(8))?;
    let r3 = bus.read32(ctx, frame_sp.wrapping_add(12))?;
    let r12 = bus.read32(ctx, frame_sp.wrapping_add(16))?;
    let lr = bus.read32(ctx, frame_sp.wrapping_add(20))?;
    let return_pc = bus.read32(ctx, frame_sp.wrapping_add(24))?;
    let xpsr = bus.read32(ctx, frame_sp.wrapping_add(28))?;

    state.r[0] = r0;
    state.r[1] = r1;
    state.r[2] = r2;
    state.r[3] = r3;
    state.write_reg(12, r12);
    state.lr = lr;
    state.pc = return_pc & !1;
    state.restore_xpsr(xpsr);

    let new_sp = frame_sp.wrapping_add(32);
    if use_psp {
        state.sp_process = new_sp;
    } else {
        state.sp_main = new_sp;
    }

    state.mode = if return_to_handler {
        ExecMode::Handler
    } else {
        ExecMode::Thread
    };
    // CONTROL.SPSEL follows the return target's stack selection.
    if return_to_handler {
        state.control &= !0x02;
    } else if use_psp {
        state.control |= 0x02;
    } else {
        state.control &= !0x02;
    }

    // IPSR cleared on Thread return; preserved (set by restore_xpsr if
    // implemented) on nested return. Since we model IPSR via
    // `exception_number`, mirror it here for the Thread case.
    if !return_to_handler {
        state.exception_number = 0;
    }

    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cpu::state::Registers;
    use essiun_core::bus::MockBus;

    fn setup_for_irq() -> (CpuState, MockBus, Nvic, Scs) {
        let mut bus = MockBus::new(0x2000_0000, 0x4_2000);
        let state = CpuState {
            reg: Registers {
                pc: 0x2000_1000,
                sp_main: 0x2004_0000,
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
            },
            ..Default::default()
        };

        let mut nvic = Nvic::new();
        let mut scs = Scs::new();
        // VTOR at 0x20000000. IRQ0 = exception 16 → offset 64 = 0x40.
        let handler_addr: u32 = 0x2000_2001; // Thumb bit set
        bus.load(0x2000_0040, &handler_addr.to_le_bytes());
        scs.write(0xD08, 0x2000_0000); // VTOR

        nvic.write_reg(0x100, 1); // enable IRQ0
        nvic.set_pending(0);

        (state, bus, nvic, scs)
    }

    #[test]
    fn entry_stacks_and_vectors() {
        let (mut state, mut bus, mut nvic, scs) = setup_for_irq();
        let old_pc = state.pc;
        let old_lr = state.lr;
        let old_sp = state.sp();

        exception_entry(&mut state, &mut bus, &(), &mut nvic, &scs, 0).unwrap();

        assert_eq!(state.pc, 0x2000_2000);
        assert_eq!(state.mode, ExecMode::Handler);
        assert_eq!(state.lr, EXC_RETURN_THREAD_MSP);
        assert_eq!(state.sp(), old_sp - 32);
        assert_eq!(state.exception_number, 16);

        let frame_sp = state.sp();
        assert_eq!(bus.read32(&(), frame_sp).unwrap(), 0x11);
        assert_eq!(bus.read32(&(), frame_sp + 4).unwrap(), 0x22);
        assert_eq!(bus.read32(&(), frame_sp + 8).unwrap(), 0x33);
        assert_eq!(bus.read32(&(), frame_sp + 12).unwrap(), 0x44);
        assert_eq!(bus.read32(&(), frame_sp + 20).unwrap(), old_lr);
        assert_eq!(bus.read32(&(), frame_sp + 24).unwrap(), old_pc);

        assert!(!nvic.is_pending(0));
        assert!(nvic.is_active(0));
    }

    #[test]
    fn return_unstacks_and_restores_mode() {
        let (mut state, mut bus, mut nvic, scs) = setup_for_irq();
        let saved_pc = state.pc;
        exception_entry(&mut state, &mut bus, &(), &mut nvic, &scs, 0).unwrap();

        // Pretend the handler scribbled over R0/R1.
        state.r[0] = 0xFF;
        state.r[1] = 0xEE;
        let exc_return = state.lr;

        let did = exception_return(&mut state, &mut bus, &(), &mut nvic, exc_return).unwrap();
        assert!(did);
        assert_eq!(state.r[0], 0x11);
        assert_eq!(state.r[1], 0x22);
        assert_eq!(state.r[2], 0x33);
        assert_eq!(state.r[3], 0x44);
        assert_eq!(state.pc, saved_pc);
        assert_eq!(state.mode, ExecMode::Thread);
        assert_eq!(state.sp(), 0x2004_0000);
        assert_eq!(state.exception_number, 0);
    }

    #[test]
    fn exc_return_pattern_detection() {
        assert!(is_exc_return(EXC_RETURN_HANDLER_MSP));
        assert!(is_exc_return(EXC_RETURN_THREAD_MSP));
        assert!(is_exc_return(EXC_RETURN_THREAD_PSP));
        // POP {PC} strips bit 0; the prefix check must still classify it.
        assert!(is_exc_return(EXC_RETURN_THREAD_MSP & !1));
        assert!(!is_exc_return(0x2000_0001));
        assert!(!is_exc_return(0));
    }

    #[test]
    fn nested_entry_marks_handler_msp_exc_return() {
        let mut bus = MockBus::new(0x2000_0000, 0x4_2000);
        let mut state = CpuState {
            reg: Registers {
                pc: 0x2000_1000,
                sp_main: 0x2004_0000,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut nvic = Nvic::new();
        let mut scs = Scs::new();
        scs.write(0xD08, 0x2000_0000);

        let handler0: u32 = 0x2000_2001;
        let handler1: u32 = 0x2000_3001;
        bus.load(0x2000_0040, &handler0.to_le_bytes());
        bus.load(0x2000_0044, &handler1.to_le_bytes());

        nvic.write_reg(0x100, 0b11);
        // IRQ0 prio 2 (0x20), IRQ1 prio 0 (0x00).
        nvic.write_reg(0x400, 0x20);

        nvic.set_pending(0);
        exception_entry(&mut state, &mut bus, &(), &mut nvic, &scs, 0).unwrap();
        assert_eq!(state.pc, 0x2000_2000);
        assert_eq!(state.mode, ExecMode::Handler);
        let sp_after_irq0 = state.sp();

        nvic.set_pending(1);
        // IRQ1 (prio 0) preempts IRQ0 (prio 2).
        assert_eq!(nvic.highest_pending_irq(false, 2), Some((1, 0)));

        exception_entry(&mut state, &mut bus, &(), &mut nvic, &scs, 1).unwrap();
        assert_eq!(state.pc, 0x2000_3000);
        assert_eq!(state.lr, EXC_RETURN_HANDLER_MSP);
        assert!(state.sp() < sp_after_irq0);
        assert_eq!(state.exception_number, 17);
    }
}
