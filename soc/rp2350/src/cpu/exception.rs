//! RP2350 exception entry, including vector lookup and the `Scs`
//! implementation of [`LazyFpContext`]. Exception arbitration and escalation
//! belong to the RP2350 system layer.
//!
//! Profile-generic frame stacking, FP lazy-save handling, and atomic
//! unstacking live in [`mimop_cortex_m::mainline::exception`]; this module
//! re-exports those helpers for the RP2350 facade.

use mimop_core::bus::{BusAccessor, BusError};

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
    push_exception_frame_with_ts,
};

impl LazyFpContext for Scs {
    fn ts(&self) -> bool {
        self.fpccr() & fpccr::TS != 0
    }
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
    push_exception_frame_with_ts(
        state,
        bus,
        ctx,
        exception_number,
        vector,
        false,
        true,
        scs.ts(),
    )
    .map_err(EntryError::Stacking)?;
    nvic.clear_pending(irq);
    nvic.set_active(irq);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cpu::state::Registers;
    use mimop_core::bus::MockBus;

    fn setup_for_irq() -> (CpuState, MockBus, Nvic, Scs) {
        let mut bus = MockBus::new(0x2000_0000, 0x4_2000);
        let state = CpuState {
            reg: {
                let mut reg = {
                    let mut reg = Registers::default();
                    reg.r = {
                        let mut r = [0u32; 16];
                        r[0] = 0x11;
                        r[1] = 0x22;
                        r[2] = 0x33;
                        r[3] = 0x44;
                        r
                    };
                    reg
                };
                reg.set_sp_main(0x2004_0000);
                reg.set_lr(0xAAAA);
                reg.set_pc(0x2000_1000);
                reg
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
        let old_pc = state.pc();
        let old_lr = state.lr();
        let old_sp = state.sp();

        exception_entry(&mut state, &mut bus, &(), &mut nvic, &scs, 0).unwrap();

        assert_eq!(state.pc(), 0x2000_2000);
        assert_eq!(state.mode(), ExecMode::Handler);
        assert_eq!(state.lr(), EXC_RETURN_THREAD_MSP);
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

    /// ARMv8-M ExceptionEntry / ExceptionReturn both perform
    /// ClearExclusiveLocal(): an LDREX interrupted by an exception must see
    /// its STREX fail, and a handler's LDREX must not leak to the thread.

    #[test]
    fn nested_entry_marks_handler_msp_exc_return() {
        let mut bus = MockBus::new(0x2000_0000, 0x4_2000);
        let mut state = CpuState {
            reg: {
                let mut reg = Registers::default();
                reg.set_sp_main(0x2004_0000);
                reg.set_pc(0x2000_1000);
                reg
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
        assert_eq!(state.pc(), 0x2000_2000);
        assert_eq!(state.mode(), ExecMode::Handler);
        let sp_after_irq0 = state.sp();

        nvic.set_pending(1);
        // IRQ1 (prio 0) preempts IRQ0 (prio 2).
        assert_eq!(
            nvic.highest_pending_irq(crate::nvic::IrqMask::default(), 2),
            Some((1, 0))
        );

        exception_entry(&mut state, &mut bus, &(), &mut nvic, &scs, 1).unwrap();
        assert_eq!(state.pc(), 0x2000_3000);
        assert_eq!(state.lr(), EXC_RETURN_HANDLER_MSP);
        assert!(state.sp() < sp_after_irq0);
        assert_eq!(state.exception_number, 17);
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
}
