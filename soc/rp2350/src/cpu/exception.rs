//! RP2350 exception entry, including vector lookup and the `Scs`
//! implementation of [`LazyFpContext`]. Exception arbitration and escalation
//! belong to the RP2350 system layer.
//!
//! Profile-generic frame stacking, FP lazy-save handling, and atomic
//! unstacking live in [`essiun_cortex_m::mainline::exception`]; this module
//! re-exports those helpers for the RP2350 facade.

use essiun_core::bus::{BusAccessor, BusError};

#[cfg(test)]
use super::mainline::exc_return::EXC_RETURN_FTYPE_BIT;
use super::state::CpuState;
#[cfg(test)]
use super::state::ExecMode;
use crate::nvic::Nvic;
use crate::scs::{Scs, fpccr};

pub use super::mainline::exception::{
    EXC_RETURN_HANDLER_MSP, EXC_RETURN_HANDLER_MSP_FP, EXC_RETURN_THREAD_MSP,
    EXC_RETURN_THREAD_MSP_FP, EXC_RETURN_THREAD_PSP, EXC_RETURN_THREAD_PSP_FP, LazyFpContext,
    StackingFailure, StackingFault, enter_after_failed_stacking, enter_tail_chained,
    exc_return_for, exc_return_integrity, exception_return, is_exc_return, push_exception_frame,
};

impl LazyFpContext for Scs {
    fn lspact(&self) -> bool {
        self.fpccr() & fpccr::LSPACT != 0
    }

    fn set_lspact(&mut self, active: bool) {
        Scs::set_lspact(self, active);
    }
}

/// External IRQ N → ARM exception number N + 16.
pub fn irq_to_exception_number(irq: u8) -> u16 {
    (irq as u16) + 16
}

/// Vector-table slot address of `exception_number` (VTOR + 4n).
pub fn vector_address(scs: &Scs, exception_number: u16) -> u32 {
    scs.vtor().wrapping_add((exception_number as u32) * 4)
}

/// Why [`exception_entry`] failed. Nothing was committed in either case.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EntryError {
    /// The vector-table read failed (architecturally HFSR.VECTTBL, not a
    /// stacking fault; the system path latches it in
    /// `sysexc::fetch_vector`).
    VectorFetch(BusError),
    /// The frame push failed (STKERR / STKOF).
    Stacking(StackingFailure),
}

/// External-IRQ entry: fetch the vector, push the frame
/// ([`push_exception_frame`]) and move the IRQ from pending to active in
/// the NVIC. The caller (system layer) records the active exception on the
/// per-core stack. The vector is read *before* anything is stacked, so a
/// failed vector fetch leaves the CPU untouched.
///
/// A bare frame-mechanics helper: it always stacks FP context *eagerly*
/// (it cannot record a lazy save, which needs the priority state of
/// [`crate::sysexc`]). The system entry path is
/// [`crate::sysexc::take_exception`], which honours FPCCR.LSPEN.
pub fn exception_entry<Ctx, B: BusAccessor<Ctx>>(
    state: &mut CpuState,
    bus: &mut B,
    ctx: &Ctx,
    nvic: &mut Nvic,
    scs: &Scs,
    irq: u8,
) -> Result<(), EntryError> {
    let exception_number = irq_to_exception_number(irq);
    let vector = bus
        .read32(ctx, vector_address(scs, exception_number))
        .map_err(EntryError::VectorFetch)?;
    push_exception_frame(state, bus, ctx, exception_number, vector, false)
        .map_err(EntryError::Stacking)?;
    nvic.clear_pending(irq);
    nvic.set_active(irq);
    Ok(())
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
        let (mut state, mut bus, mut nvic, mut scs) = setup_for_irq();
        let saved_pc = state.pc;
        exception_entry(&mut state, &mut bus, &(), &mut nvic, &scs, 0).unwrap();

        // Pretend the handler scribbled over R0/R1.
        state.r[0] = 0xFF;
        state.r[1] = 0xEE;
        let exc_return = state.lr;

        let did = exception_return(&mut state, &mut bus, &(), &mut scs, exc_return).unwrap();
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

    /// ARMv8-M ARM B3.3.1: on exception entry the implementation forces the
    /// stack pointer to 8-byte alignment by inserting a padding word when
    /// the pre-entry SP[2] == 1, and records that fact in stacked xPSR[9].
    /// CCR.STKALIGN is RAO/WI on ARMv8-M Mainline, so the fixup is mandatory.
    #[test]
    fn entry_inserts_padding_when_sp_not_8byte_aligned() {
        let (mut state, mut bus, mut nvic, scs) = setup_for_irq();
        // Bias SP so it is 4-byte aligned but not 8-byte aligned.
        state.reg.sp_main = 0x2004_0000 - 4; // bit 2 = 1
        let old_sp = state.sp();
        assert_eq!(old_sp & 0x4, 0x4, "test precondition: SP[2]==1");

        exception_entry(&mut state, &mut bus, &(), &mut nvic, &scs, 0).unwrap();

        // 32 bytes for the basic frame + 4 bytes of padding to realign.
        let new_sp = state.sp();
        assert_eq!(new_sp, old_sp.wrapping_sub(36));
        assert_eq!(new_sp & 0x7, 0, "SP must be 8-byte aligned after entry");

        // Stacked xPSR (at SP + 28) carries the alignment bit (xPSR[9]).
        let stacked_xpsr = bus.read32(&(), new_sp + 28).unwrap();
        assert_ne!(stacked_xpsr & (1 << 9), 0, "stacked xPSR[9] must be 1");
    }

    #[test]
    fn entry_does_not_pad_when_sp_already_8byte_aligned() {
        let (mut state, mut bus, mut nvic, scs) = setup_for_irq();
        let old_sp = state.sp();
        assert_eq!(old_sp & 0x7, 0, "test precondition: SP is 8-byte aligned");

        exception_entry(&mut state, &mut bus, &(), &mut nvic, &scs, 0).unwrap();

        let new_sp = state.sp();
        assert_eq!(new_sp, old_sp.wrapping_sub(32));
        let stacked_xpsr = bus.read32(&(), new_sp + 28).unwrap();
        assert_eq!(stacked_xpsr & (1 << 9), 0, "stacked xPSR[9] must be 0");
    }

    #[test]
    fn return_consumes_alignment_padding() {
        let (mut state, mut bus, mut nvic, mut scs) = setup_for_irq();
        // Force an unaligned entry SP so a pad word is inserted.
        state.reg.sp_main = 0x2004_0000 - 4;
        let pre_entry_sp = state.sp();

        exception_entry(&mut state, &mut bus, &(), &mut nvic, &scs, 0).unwrap();
        let exc_return = state.lr;

        let did = exception_return(&mut state, &mut bus, &(), &mut scs, exc_return).unwrap();
        assert!(did);
        // SP must be fully restored, including the alignment padding word.
        assert_eq!(state.sp(), pre_entry_sp);
        // xPSR[9] is the stack-alignment bit and must NOT leak into APSR or IPSR.
        assert_eq!(state.exception_number, 0);
    }

    #[test]
    fn return_without_padding_leaves_sp_at_basic_frame_top() {
        let (mut state, mut bus, mut nvic, mut scs) = setup_for_irq();
        let pre_entry_sp = state.sp();
        assert_eq!(pre_entry_sp & 0x7, 0);

        exception_entry(&mut state, &mut bus, &(), &mut nvic, &scs, 0).unwrap();
        let exc_return = state.lr;

        exception_return(&mut state, &mut bus, &(), &mut scs, exc_return).unwrap();
        assert_eq!(state.sp(), pre_entry_sp);
    }

    #[test]
    fn exc_return_pattern_detection() {
        assert!(is_exc_return(EXC_RETURN_HANDLER_MSP));
        assert!(is_exc_return(EXC_RETURN_THREAD_MSP));
        assert!(is_exc_return(EXC_RETURN_THREAD_PSP));
        // FType=0 extended-frame EXC_RETURN values must also be recognised.
        assert!(is_exc_return(EXC_RETURN_HANDLER_MSP_FP));
        assert!(is_exc_return(EXC_RETURN_THREAD_MSP_FP));
        assert!(is_exc_return(EXC_RETURN_THREAD_PSP_FP));
        // POP {PC} strips bit 0; the prefix check must still classify it.
        assert!(is_exc_return(EXC_RETURN_THREAD_MSP & !1));
        assert!(is_exc_return(EXC_RETURN_THREAD_MSP_FP & !1));
        assert!(!is_exc_return(0x2000_0001));
        assert!(!is_exc_return(0));
    }

    /// FAULTMASK is auto-cleared on return from every exception except
    /// NMI; `exception_return` always clears it (the system layer restores
    /// it for an NMI return). This unit test exercises the clear
    /// directly by setting FAULTMASK=true after entry and confirming the
    /// matching `exception_return` clears it — independent of the system
    /// dispatch loop, where mask state interacts with IRQ pending logic.
    #[test]
    fn return_auto_clears_faultmask() {
        let (mut state, mut bus, mut nvic, mut scs) = setup_for_irq();
        exception_entry(&mut state, &mut bus, &(), &mut nvic, &scs, 0).unwrap();
        // Handler sets FAULTMASK (e.g. via CPSID f) while running.
        state.faultmask = true;
        let exc_return = state.lr;

        let did = exception_return(&mut state, &mut bus, &(), &mut scs, exc_return).unwrap();
        assert!(did);
        assert!(
            !state.faultmask,
            "exception return must auto-clear FAULTMASK (ARMv8-M B3.3.4)"
        );
        // Sanity: return restored Thread mode, so the auto-clear was the
        // real return path and not an early bail-out.
        assert_eq!(state.mode, ExecMode::Thread);
    }

    /// Companion to `return_auto_clears_faultmask`: the unstack path itself
    /// must not depend on FAULTMASK to perform the clear — if FAULTMASK was
    /// already false on entry to the return, it stays false.
    #[test]
    fn return_leaves_faultmask_false_when_already_clear() {
        let (mut state, mut bus, mut nvic, mut scs) = setup_for_irq();
        exception_entry(&mut state, &mut bus, &(), &mut nvic, &scs, 0).unwrap();
        assert!(!state.faultmask, "precondition");
        let exc_return = state.lr;

        exception_return(&mut state, &mut bus, &(), &mut scs, exc_return).unwrap();
        assert!(!state.faultmask);
    }

    /// ARMv8-M ExceptionEntry / ExceptionReturn both perform
    /// ClearExclusiveLocal(): an LDREX interrupted by an exception must see
    /// its STREX fail, and a handler's LDREX must not leak to the thread.
    #[test]
    fn entry_and_return_clear_the_local_exclusive_monitor() {
        use crate::cpu::state::ExclusiveTag;
        let tag = ExclusiveTag {
            addr: 0x2000_1000,
            size: 4,
        };
        let (mut state, mut bus, mut nvic, mut scs) = setup_for_irq();
        state.local_monitor = Some(tag);
        exception_entry(&mut state, &mut bus, &(), &mut nvic, &scs, 0).unwrap();
        assert_eq!(state.local_monitor, None, "entry clears");

        state.local_monitor = Some(tag); // handler LDREX
        let exc_return = state.lr;
        exception_return(&mut state, &mut bus, &(), &mut scs, exc_return).unwrap();
        assert_eq!(state.local_monitor, None, "return clears");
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
        assert_eq!(
            nvic.highest_pending_irq(crate::nvic::IrqMask::default(), 2),
            Some((1, 0))
        );

        exception_entry(&mut state, &mut bus, &(), &mut nvic, &scs, 1).unwrap();
        assert_eq!(state.pc, 0x2000_3000);
        assert_eq!(state.lr, EXC_RETURN_HANDLER_MSP);
        assert!(state.sp() < sp_after_irq0);
        assert_eq!(state.exception_number, 17);
    }

    // ----- FPU eager FP context stacking (FType=0 extended frame) ----------

    /// FPCA == 0 → the basic integer frame is unchanged and the EXC_RETURN
    /// keeps FType (bit 4) set. Regression guard so the FP path never leaks
    /// into the non-FP case.
    #[test]
    fn entry_without_fpca_uses_basic_frame_ftype1() {
        let (mut state, mut bus, mut nvic, scs) = setup_for_irq();
        assert_eq!(state.control & 0x04, 0, "precondition: FPCA clear");
        let old_sp = state.sp();

        exception_entry(&mut state, &mut bus, &(), &mut nvic, &scs, 0).unwrap();

        assert_eq!(state.lr, EXC_RETURN_THREAD_MSP, "basic frame → FType=1");
        assert_ne!(state.lr & EXC_RETURN_FTYPE_BIT, 0, "bit 4 set");
        assert_eq!(state.sp(), old_sp - 32, "basic frame is 32 bytes");
    }

    /// FPCA == 1 → extended FType=0 frame. Verify the exact ARM ARM (B3.19)
    /// layout: basic integer frame at SP+0..+0x1C, S0-S15 at SP+0x20..+0x5C,
    /// FPSCR at SP+0x60, reserved word at SP+0x64 (104 bytes total). The
    /// EXC_RETURN gains FType=0 and CONTROL.FPCA is cleared for the handler.
    #[test]
    fn entry_with_fpca_builds_extended_frame() {
        let (mut state, mut bus, mut nvic, scs) = setup_for_irq();
        state.control |= 0x04; // FPCA
        // Distinct sentinel values in S0-S31 and FPSCR.
        for i in 0..32 {
            state.s[i] = 0x5000_0000 + i as u32;
        }
        state.fpscr = 0xABCD_0000;
        let old_sp = state.sp();
        let old_pc = state.pc;
        let old_lr = state.lr;

        exception_entry(&mut state, &mut bus, &(), &mut nvic, &scs, 0).unwrap();

        assert_eq!(state.lr, EXC_RETURN_THREAD_MSP_FP, "extended → FType=0");
        assert_eq!(state.lr & EXC_RETURN_FTYPE_BIT, 0, "bit 4 cleared");
        assert_eq!(state.sp(), old_sp - 104, "extended frame is 104 bytes");
        assert_eq!(state.control & 0x04, 0, "FPCA cleared for the handler");

        let fp = state.sp();
        // Basic integer frame at the low addresses (R0 at the final SP).
        assert_eq!(bus.read32(&(), fp).unwrap(), 0x11, "R0 at SP+0");
        assert_eq!(bus.read32(&(), fp + 4).unwrap(), 0x22);
        assert_eq!(bus.read32(&(), fp + 8).unwrap(), 0x33);
        assert_eq!(bus.read32(&(), fp + 12).unwrap(), 0x44);
        assert_eq!(bus.read32(&(), fp + 20).unwrap(), old_lr, "LR at SP+0x14");
        assert_eq!(bus.read32(&(), fp + 24).unwrap(), old_pc, "PC at SP+0x18");
        // S0-S15 at SP+0x20..+0x5C.
        for i in 0..16u32 {
            assert_eq!(
                bus.read32(&(), fp + 0x20 + i * 4).unwrap(),
                0x5000_0000 + i,
                "S{i} at SP+{:#x}",
                0x20 + i * 4
            );
        }
        // FPSCR at SP+0x60, reserved at SP+0x64.
        assert_eq!(bus.read32(&(), fp + 0x60).unwrap(), 0xABCD_0000, "FPSCR");
        assert_eq!(bus.read32(&(), fp + 0x64).unwrap(), 0, "reserved word");
    }

    /// Round-trip: a handler that clobbers S0-S15/FPSCR and S16-S31 must, on
    /// return, see S0-S15/FPSCR restored from the extended frame while
    /// S16-S31 keep the clobbered values (callee-saved, never stacked).
    #[test]
    fn return_restores_s0_s15_and_fpscr_but_not_s16_s31() {
        let (mut state, mut bus, mut nvic, mut scs) = setup_for_irq();
        state.control |= 0x04; // FPCA
        for i in 0..32 {
            state.s[i] = 0x1000_0000 + i as u32;
        }
        state.fpscr = 0x0000_BEEF;
        let pre_entry_sp = state.sp();

        exception_entry(&mut state, &mut bus, &(), &mut nvic, &scs, 0).unwrap();
        let exc_return = state.lr;
        assert_eq!(state.control & 0x04, 0, "FPCA cleared on entry");

        // Handler scribbles over the entire FP register file + FPSCR.
        for i in 0..32 {
            state.s[i] = 0xDEAD_0000 + i as u32;
        }
        state.fpscr = 0xFFFF_FFFF;

        let did = exception_return(&mut state, &mut bus, &(), &mut scs, exc_return).unwrap();
        assert!(did);
        // S0-S15 and FPSCR restored from the stacked frame.
        for i in 0..16 {
            assert_eq!(state.s[i], 0x1000_0000 + i as u32, "S{i} restored");
        }
        // The stacked word's reserved bits are RAZ/WI on the restore (as for
        // VMSR): 0xBEEF keeps only IDC and IXC/UFC/OFC/DZC/IOC.
        assert_eq!(state.fpscr, 0x0000_008F, "FPSCR restored (masked)");
        // S16-S31 keep the handler's clobbered values.
        for i in 16..32 {
            assert_eq!(state.s[i], 0xDEAD_0000 + i as u32, "S{i} NOT restored");
        }
        // FPCA re-activated, SP fully unwound.
        assert_ne!(state.control & 0x04, 0, "FPCA restored on extended return");
        assert_eq!(state.sp(), pre_entry_sp, "SP fully restored");
    }

    /// Padding interacts with the extended frame: an unaligned entry SP makes
    /// the frame 104 + 4 bytes, and the return consumes the pad word too.
    #[test]
    fn extended_frame_consumes_alignment_padding() {
        let (mut state, mut bus, mut nvic, mut scs) = setup_for_irq();
        state.control |= 0x04;
        state.reg.sp_main = 0x2004_0000 - 4; // SP[2] == 1
        let pre_entry_sp = state.sp();

        exception_entry(&mut state, &mut bus, &(), &mut nvic, &scs, 0).unwrap();
        assert_eq!(
            state.sp(),
            pre_entry_sp.wrapping_sub(108),
            "104 frame + 4 pad"
        );
        assert_eq!(state.sp() & 0x7, 0, "frame is 8-byte aligned");

        let exc_return = state.lr;
        exception_return(&mut state, &mut bus, &(), &mut scs, exc_return).unwrap();
        assert_eq!(state.sp(), pre_entry_sp, "SP restored incl. pad word");
    }

    /// Nested FP/non-FP exceptions: the OUTER context is FP (extended frame),
    /// an INNER non-FP exception preempts it (basic frame, FPCA was cleared by
    /// the outer entry). Returning from the inner exception must use the basic
    /// shape (its LR.FType==1) and returning from the outer must use the
    /// extended shape (its LR.FType==0) — driven by the LR value, not the live
    /// FPCA. Verifies S registers survive the whole nest.
    #[test]
    fn nested_return_shape_follows_lr_ftype_not_live_fpca() {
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

        // Outer (Thread) context is FP-active with sentinel S registers.
        state.control |= 0x04;
        for i in 0..16 {
            state.s[i] = 0x7000_0000 + i as u32;
        }
        let thread_fpscr = 0x0140_0000; // FZ + RMode = RP
        state.fpscr = thread_fpscr;

        // Outer exception (IRQ0): extended frame, FType=0.
        nvic.set_pending(0);
        exception_entry(&mut state, &mut bus, &(), &mut nvic, &scs, 0).unwrap();
        let outer_lr = state.lr;
        assert_eq!(
            outer_lr, EXC_RETURN_THREAD_MSP_FP,
            "outer from Thread+MSP+FP"
        );
        assert_eq!(outer_lr & EXC_RETURN_FTYPE_BIT, 0, "outer is extended");
        assert_eq!(state.control & 0x04, 0, "FPCA cleared in handler0");

        // Inner exception (IRQ1) preempts WITHOUT any FP use → basic frame.
        nvic.set_pending(1);
        exception_entry(&mut state, &mut bus, &(), &mut nvic, &scs, 1).unwrap();
        let inner_lr = state.lr;
        assert_eq!(inner_lr, EXC_RETURN_HANDLER_MSP, "inner is basic FType=1");
        assert_ne!(inner_lr & EXC_RETURN_FTYPE_BIT, 0);

        // Inner handler clobbers S registers (it is allowed to — they belong
        // to the outer FP context which was already stacked).
        for i in 0..32 {
            state.s[i] = 0xBAD0_0000 + i as u32;
        }

        // Return from inner: basic shape (LR.FType==1) even though the FP
        // context "morally" exists below it. FPCA must end up cleared.
        exception_return(&mut state, &mut bus, &(), &mut scs, inner_lr).unwrap();
        assert_eq!(state.lr, outer_lr, "inner return restored outer LR");
        assert_eq!(state.control & 0x04, 0, "basic return clears FPCA");

        // Return from outer: extended shape (LR.FType==0) restores S0-S15.
        exception_return(&mut state, &mut bus, &(), &mut scs, outer_lr).unwrap();
        assert_ne!(state.control & 0x04, 0, "extended return restores FPCA");
        for i in 0..16 {
            assert_eq!(state.s[i], 0x7000_0000 + i as u32, "outer S{i} restored");
        }
        assert_eq!(state.fpscr, thread_fpscr, "outer FPSCR restored");
        assert_eq!(state.mode, ExecMode::Thread, "back to Thread");
    }

    const MOCK_END: u32 = 0x2004_2000;

    /// Push with an extended (FP) frame whose FP area alone crosses the end
    /// of memory: nothing is written (not even R0..xPSR) and the CPU state
    /// is untouched.
    #[test]
    fn extended_frame_push_is_atomic_when_only_the_fp_area_faults() {
        let (mut state, mut bus, _, _) = setup_for_irq();
        state.control |= 0x04; // FPCA
        state.s[0] = 0x3F80_0000;
        // Frame = MOCK_END - 0x28 .. MOCK_END + 0x40: the integer part
        // (+0x00..+0x1C) is mapped, the FP words from +0x28 are not.
        state.sp_main = MOCK_END + 0x40;
        let before = state.reg.clone();
        bus.clear_log();
        let failure =
            push_exception_frame(&mut state, &mut bus, &(), 16, 0x2000_2001, false).unwrap_err();
        assert_eq!(
            failure.fault,
            StackingFault::Bus(BusError::Unmapped { address: MOCK_END })
        );
        assert_eq!(failure.sp, MOCK_END - 0x28, "extended frame address");
        assert_eq!(failure.exc_return, EXC_RETURN_THREAD_MSP_FP);
        assert!(bus.access_log().is_empty(), "no frame word written");
        assert_eq!(state.reg, before, "CPU state untouched");
    }

    /// The stack limit is checked against the full 104-byte extended frame.
    #[test]
    fn extended_frame_push_is_limit_checked_against_104_bytes() {
        let (mut state, mut bus, _, _) = setup_for_irq();
        state.control |= 0x04;
        let sp = state.sp_main;
        state.msplim = sp - 64; // a basic frame would fit, an extended not
        bus.clear_log();
        let failure =
            push_exception_frame(&mut state, &mut bus, &(), 16, 0x2000_2001, false).unwrap_err();
        assert_eq!(failure.fault, StackingFault::Limit { limit: sp - 64 });
        assert_eq!(failure.sp, sp - 64);
        assert!(bus.access_log().is_empty());
        // Without FPCA the same limit admits the basic frame.
        state.control &= !0x04;
        push_exception_frame(&mut state, &mut bus, &(), 16, 0x2000_2001, false).unwrap();
        assert_eq!(state.sp_main, sp - 32);
    }

    /// Unstacking a frame whose tail is unmapped reads nothing (no read
    /// side effect) and commits nothing, for both frame shapes.
    #[test]
    fn unstacking_a_straddling_frame_reads_and_commits_nothing() {
        for (exc_return, size) in [(EXC_RETURN_THREAD_MSP, 32), (EXC_RETURN_THREAD_MSP_FP, 104)] {
            let (mut state, mut bus, _, mut scs) = setup_for_irq();
            state.mode = ExecMode::Handler;
            state.exception_number = 16;
            state.sp_main = MOCK_END - size + 4;
            let before = state.reg.clone();
            bus.clear_log();
            let err =
                exception_return(&mut state, &mut bus, &(), &mut scs, exc_return).unwrap_err();
            assert_eq!(
                err,
                BusError::Unmapped { address: MOCK_END },
                "{exc_return:#x}"
            );
            assert!(bus.access_log().is_empty(), "{exc_return:#x}: frame read");
            assert_eq!(state.reg, before, "{exc_return:#x}: state committed");
            assert_eq!(state.mode, ExecMode::Handler);
        }
    }

    /// A failed vector fetch is not a stacking fault (HFSR.VECTTBL, not
    /// STKERR).
    #[test]
    fn exception_entry_reports_a_vector_fetch_failure_as_such() {
        let (mut state, mut bus, mut nvic, mut scs) = setup_for_irq();
        scs.write(0xD08, 0x3000_0000); // VTOR over nothing
        let err = exception_entry(&mut state, &mut bus, &(), &mut nvic, &scs, 0).unwrap_err();
        assert_eq!(
            err,
            EntryError::VectorFetch(BusError::Unmapped {
                address: 0x3000_0040
            })
        );
        assert!(nvic.is_pending(0));
    }

    // ----- Lazy FP context preservation (FPCCR.LSPEN = 1) ------------------

    const FP_SENTINEL: u32 = 0x5EED_5EED;

    /// A Thread+MSP context with an active FP context (FPCA = 1), distinct
    /// S0-S31 / FPSCR, and the would-be FP area of the extended frame
    /// pre-filled with a sentinel so "not written" is observable.
    fn setup_fp_context() -> (CpuState, MockBus, Scs) {
        let (mut state, mut bus, _, scs) = setup_for_irq();
        state.control |= 0x04;
        for i in 0..32 {
            state.s[i] = 0x4000_0000 + i as u32;
        }
        state.fpscr = 0x0040_0000;
        let frame = state.sp_main - 104;
        for i in 8..26u32 {
            bus.write32(&(), frame + 4 * i, FP_SENTINEL).unwrap();
        }
        (state, bus, scs)
    }

    /// LSPEN = 1: the extended frame is *reserved* (SP moves by 104 and
    /// EXC_RETURN.FType = 0) but only the integer part is written; the FP
    /// area keeps whatever was there and its S0 slot is returned as the
    /// FPCAR to record (ARMv8-M PushStack -> UpdateFPCCR(frameptr + 0x20)).
    #[test]
    fn lazy_push_reserves_the_fp_area_without_writing_it() {
        let (mut state, mut bus, _) = setup_fp_context();
        let old_sp = state.sp();
        let lazy = push_exception_frame(&mut state, &mut bus, &(), 16, 0x2000_2001, true).unwrap();
        let frame = old_sp - 104;
        assert_eq!(state.sp(), frame, "extended frame reserved");
        assert_eq!(lazy, Some(frame + 0x20), "FPCAR = S0 slot");
        assert_eq!(state.lr, EXC_RETURN_THREAD_MSP_FP);
        assert_eq!(state.control & 0x04, 0, "FPCA cleared for the handler");
        assert_eq!(bus.read32(&(), frame).unwrap(), 0x11, "R0 stacked");
        for i in 8..26u32 {
            assert_eq!(
                bus.read32(&(), frame + 4 * i).unwrap(),
                FP_SENTINEL,
                "FP word {i} not written at entry"
            );
        }
        // The live FP registers are untouched (they still hold the
        // interrupted context's values the deferred save will store).
        assert_eq!(state.s[0], 0x4000_0000);
        assert_eq!(state.fpscr, 0x0040_0000);
    }

    /// Lazy stacking honours the pad word like the eager frame.
    #[test]
    fn lazy_push_with_alignment_padding_reports_the_padded_frame() {
        let (mut state, mut bus, _) = setup_fp_context();
        state.sp_main -= 4; // SP[2] == 1
        let old_sp = state.sp();
        let lazy = push_exception_frame(&mut state, &mut bus, &(), 16, 0x2000_2001, true).unwrap();
        assert_eq!(state.sp(), old_sp - 108);
        assert_eq!(lazy, Some(old_sp - 108 + 0x20));
    }

    /// Without an active FP context LSPEN changes nothing: basic frame, no
    /// lazy area.
    #[test]
    fn lazy_push_without_fpca_is_a_basic_frame() {
        let (mut state, mut bus, _, _) = setup_for_irq();
        let old_sp = state.sp();
        let lazy = push_exception_frame(&mut state, &mut bus, &(), 16, 0x2000_2001, true).unwrap();
        assert_eq!(lazy, None);
        assert_eq!(state.sp(), old_sp - 32);
        assert_eq!(state.lr, EXC_RETURN_THREAD_MSP);
    }

    /// LSPEN = 0: eager stacking as before, nothing to record.
    #[test]
    fn eager_push_writes_the_fp_area_and_records_nothing() {
        let (mut state, mut bus, _) = setup_fp_context();
        let frame = state.sp() - 104;
        let lazy = push_exception_frame(&mut state, &mut bus, &(), 16, 0x2000_2001, false).unwrap();
        assert_eq!(lazy, None);
        assert_eq!(bus.read32(&(), frame + 0x20).unwrap(), 0x4000_0000, "S0");
        assert_eq!(bus.read32(&(), frame + 0x60).unwrap(), 0x0040_0000, "FPSCR");
    }

    /// The lazy push only writes (and so only preflights) the integer
    /// part: an FP area over unmapped memory does not fault at entry; the
    /// deferred save will (LSPERR).
    #[test]
    fn lazy_push_does_not_touch_an_unmapped_fp_area() {
        let (mut state, mut bus, _, _) = setup_for_irq();
        state.control |= 0x04;
        // Frame = MOCK_END - 0x28 .. MOCK_END + 0x40: integer part mapped.
        state.sp_main = MOCK_END + 0x40;
        let lazy = push_exception_frame(&mut state, &mut bus, &(), 16, 0x2000_2001, true).unwrap();
        assert_eq!(lazy, Some(MOCK_END - 0x28 + 0x20));
        assert_eq!(state.sp_main, MOCK_END - 0x28);
    }

    /// A failed lazy push still reports the reserved area (ARMv8-M
    /// PushStack calls UpdateFPCCR whatever the integer stacking did), so
    /// the derived entry can record it; STKOF reports the frame address,
    /// not the limit the SP is clamped to.
    #[test]
    fn failed_lazy_push_reports_the_reserved_fp_area() {
        let (mut state, mut bus, _) = setup_fp_context();
        let sp = state.sp_main;
        state.msplim = sp - 64;
        let failure =
            push_exception_frame(&mut state, &mut bus, &(), 16, 0x2000_2001, true).unwrap_err();
        assert_eq!(failure.fault, StackingFault::Limit { limit: sp - 64 });
        assert_eq!(failure.sp, sp - 64);
        assert_eq!(failure.lazy_fp, Some(sp - 104 + 0x20));
        // Eager pushes never carry one.
        let failure =
            push_exception_frame(&mut state, &mut bus, &(), 16, 0x2000_2001, false).unwrap_err();
        assert_eq!(failure.lazy_fp, None);
    }

    /// ARMv8-M PopStack: with FPCCR.LSPACT = 1 the deferred save never
    /// happened, so the FP registers still hold the interrupted context:
    /// the return clears LSPACT and leaves S0-S15 / FPSCR alone (the FP
    /// area is not even read), while still popping the whole 104 bytes.
    #[test]
    fn return_with_lspact_keeps_the_live_fp_registers_and_clears_lspact() {
        let (mut state, mut bus, mut scs) = setup_fp_context();
        let pre_sp = state.sp();
        let lazy = push_exception_frame(&mut state, &mut bus, &(), 16, 0x2000_2001, true)
            .unwrap()
            .unwrap();
        scs.activate_lazy_fp(lazy, crate::scs::fpccr::THREAD);
        let exc_return = state.lr;
        bus.clear_log();
        assert!(exception_return(&mut state, &mut bus, &(), &mut scs, exc_return).unwrap());
        assert_eq!(scs.fpccr() & crate::scs::fpccr::LSPACT, 0, "LSPACT cleared");
        assert_eq!(state.s[0], 0x4000_0000, "S0 not reloaded from the sentinel");
        assert_eq!(state.s[15], 0x4000_000F);
        assert_eq!(state.fpscr, 0x0040_0000);
        assert_eq!(state.sp(), pre_sp, "whole extended frame popped");
        assert_ne!(state.control & 0x04, 0, "FPCA = !FType");
        assert_eq!(
            bus.access_log().len(),
            8,
            "only the integer frame is read: {:?}",
            bus.access_log()
        );
    }

    /// With LSPACT = 1 an FP area over unmapped memory does not fault the
    /// return (it is never read).
    #[test]
    fn return_with_lspact_does_not_read_an_unmapped_fp_area() {
        let (mut state, mut bus, _, mut scs) = setup_for_irq();
        state.mode = ExecMode::Handler;
        state.exception_number = 16;
        state.sp_main = MOCK_END - 0x28; // FP words from +0x28 unmapped
        scs.activate_lazy_fp(MOCK_END - 0x08, 0);
        assert!(
            exception_return(
                &mut state,
                &mut bus,
                &(),
                &mut scs,
                EXC_RETURN_THREAD_MSP_FP
            )
            .unwrap()
        );
        assert_eq!(state.sp_main, MOCK_END + 0x40);
    }

    /// A failed return (UNSTKERR) commits nothing, LSPACT included.
    #[test]
    fn failed_return_keeps_lspact() {
        let (mut state, mut bus, _, mut scs) = setup_for_irq();
        state.mode = ExecMode::Handler;
        state.sp_main = MOCK_END - 4;
        scs.activate_lazy_fp(0x2000_0000, 0);
        exception_return(
            &mut state,
            &mut bus,
            &(),
            &mut scs,
            EXC_RETURN_THREAD_MSP_FP,
        )
        .unwrap_err();
        assert_ne!(scs.fpccr() & crate::scs::fpccr::LSPACT, 0);
    }

    /// A basic-frame return leaves an outstanding lazy save alone (it
    /// belongs to an outer extended frame).
    #[test]
    fn basic_return_leaves_lspact_alone() {
        let (mut state, mut bus, mut nvic, mut scs) = setup_for_irq();
        exception_entry(&mut state, &mut bus, &(), &mut nvic, &scs, 0).unwrap();
        scs.activate_lazy_fp(0x2000_0000, 0);
        let exc_return = state.lr;
        exception_return(&mut state, &mut bus, &(), &mut scs, exc_return).unwrap();
        assert_ne!(scs.fpccr() & crate::scs::fpccr::LSPACT, 0);
    }
}
