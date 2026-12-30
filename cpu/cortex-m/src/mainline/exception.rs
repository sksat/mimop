//! Profile-generic Mainline exception frame mechanics.
//!
//! Scope: the stack-frame mechanics shared by every exception — external
//! IRQs and the synchronous system exceptions, whose arbitration, priority
//! and escalation live in the SoC system layer (RP2350:
//! `mimop_rp2350::sysexc`) — the basic 8-word stack frame (plus the FP
//! extended frame, see below), `EXC_RETURN` semantics for Thread+MSP and
//! Handler+MSP returns, IPSR.exception_number updated, mode switched to
//! Handler. PSP returns are decoded (so a firmware that legitimately came
//! from Thread+PSP still unwinds correctly), but the MVP does not exercise
//! that path.
//!
//! CCR.STKALIGN is sampled separately on entry and return (DDI 0403E
//! B1.5.6, B1.5.8). It resets clear on Cortex-M3 r1p1 (PM0056), resets
//! set on Cortex-M4F and is RAO/WI on Armv8-M Mainline.
//!
//! FP context stacking: if CONTROL.FPCA is set at entry (a VFP instruction
//! was executed in the interrupted context with FPCCR.ASPEN = 1, or software
//! set FPCA with MSR CONTROL — see [`super::execute`]) the *extended*
//! FType=0 frame is allocated, which adds S0-S15 (SP+0x20..+0x5C), FPSCR
//! (SP+0x60) and a reserved word (SP+0x64) *above* the basic integer frame
//! for a 104-byte total (ARMv8-M ARM B3.19). Frame shape on return is
//! decided by EXC_RETURN.FType, never the live FPCA, so nested FP/non-FP
//! exceptions interleave correctly. S16-S31 are callee-saved and never
//! stacked.
//!
//! - Eager (FPCCR.LSPEN = 0): the FP area is written at entry and the
//!   matching return restores S0-S15 / FPSCR.
//! - Lazy (FPCCR.LSPEN = 1, the reset value): the FP area is only
//!   *reserved*; [`push_exception_frame`] returns its S0 slot and the SoC
//!   records it as an outstanding lazy save (FPCAR, FPCCR.LSPACT and the
//!   capture bits, ARMv8-M `UpdateFPCCR`) through [`LazyFpContext`]. The
//!   handler's first FP instruction stores the registers there
//!   (`PreserveFPState` in [`super::execute`]). A return with LSPACT still
//!   set means nothing was saved and the registers were never touched:
//!   LSPACT is cleared and S0-S15 / FPSCR are not reloaded (the FP area is
//!   not even read), as in ARMv8-M `PopStack`.
//!
//! Atomic stacking / unstacking: [`push_exception_frame`] first checks the
//! frame against the stack limit (MSPLIM / PSPLIM → STKOF) and preflights
//! every frame word with `BusAccessor::probe` (→ STKERR); only then does it
//! write the frame and commit the CPU state, so a failed push writes
//! nothing and changes nothing. The SoC then decides between the original
//! and the derived exception and enters it *without* stacking via
//! [`enter_after_failed_stacking`] (silicon also does not re-stack for a
//! derived exception; the frame content is UNKNOWN). [`exception_return`]
//! reads the whole frame before committing anything; on a bus error the
//! SoC delivers UNSTKERR by tail-chaining ([`enter_tail_chained`]).
//!
//! Scope-out (see DESIGN.md §10.9 KNOWN LIMITATIONS):
//! - The CPACR.CP10 check before FP unstacking (ARMv8-M `PopStack`
//!   raises NOCP when the returned-to context has no FP access) and
//!   before eager FP stacking (`PushStack`'s `CheckCPEnabled`).
//! - PSP-driven Thread mode swap on entry
//! - TrustZone secure / non-secure stacking and FNC_RETURN handling
//! - Tail-chaining and late arrival optimisations

use super::exc_return::EXC_RETURN_FTYPE_BIT;
pub use super::exc_return::{
    EXC_RETURN_HANDLER_MSP, EXC_RETURN_HANDLER_MSP_FP, EXC_RETURN_THREAD_MSP,
    EXC_RETURN_THREAD_MSP_FP, EXC_RETURN_THREAD_PSP, EXC_RETURN_THREAD_PSP_FP,
    exc_return_integrity, is_exc_return,
};
use super::execute::{load_words_slow, store_words, try_load_words};
use super::profile::MainlineProfile;
use super::state::{CpuState as GenericCpuState, ExecMode};
use super::{FpExtension, MainlineArch};
use mimop_core::bus::{BusAccessor, BusError};

/// CONTROL bit 2: FPCA (floating-point context active).
const CONTROL_FPCA_BIT: u8 = 0x04;

/// xPSR bit 9 — stack alignment flag inserted by exception entry when the
/// pre-entry SP was not 8-byte aligned. ARMv8-M ARM B3.3.1 / CCR.STKALIGN.
const XPSR_STKALIGN_BIT: u32 = 1 << 9;

/// FP lazy-save state needed by the CPU-only return path.
pub trait LazyFpContext {
    fn lspact(&self) -> bool;
    fn ts(&self) -> bool {
        false
    }
    fn set_lspact(&mut self, active: bool);
}

/// Why [`push_exception_frame`] could not stack. Nothing was written and
/// the CPU state is unchanged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StackingFault {
    /// The frame would go below MSPLIM / PSPLIM (UsageFault STKOF).
    Limit { limit: u32 },
    /// A frame word cannot be written (BusFault STKERR, no BFAR).
    Bus(BusError),
}

/// A failed exception-frame push, with what an entry that proceeds anyway
/// (derived exception, see the embedding SoC exception arbitration) must commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StackingFailure {
    pub fault: StackingFault,
    /// SP the failed push leaves behind: the frame address for a bus
    /// error (the frame is allocated, its content UNKNOWN), the stack limit
    /// for STKOF (ARMv8-M sets SP to the limit; no word is written).
    pub sp: u32,
    /// The frame belonged on the MSP (else the PSP).
    pub on_main: bool,
    /// EXC_RETURN describing the interrupted context.
    pub exc_return: u32,
    /// S0 slot of the FP area a lazy push reserved (as for a successful
    /// lazy push); `None` for a basic or eager frame. ARMv8-M `PushStack`
    /// records the lazy save even when the integer stacking faulted.
    pub lazy_fp: Option<u32>,
}

/// EXC_RETURN for an exception taken from the current context: Handler
/// or Thread (+ MSP / PSP), basic or extended (CONTROL.FPCA) frame.
pub fn exc_return_for<P: MainlineProfile>(state: &GenericCpuState<P>) -> u32 {
    let fp_active = P::FPU != FpExtension::None && state.control() & CONTROL_FPCA_BIT != 0;
    match (state.mode(), state.control() & 0x02 != 0, fp_active) {
        (ExecMode::Handler, _, false) => EXC_RETURN_HANDLER_MSP,
        (ExecMode::Handler, _, true) => EXC_RETURN_HANDLER_MSP_FP,
        (_, true, false) => EXC_RETURN_THREAD_PSP,
        (_, true, true) => EXC_RETURN_THREAD_PSP_FP,
        (_, false, false) => EXC_RETURN_THREAD_MSP,
        (_, false, true) => EXC_RETURN_THREAD_MSP_FP,
    }
}

/// Push the exception frame for `exception_number`, switch to Handler
/// mode and branch to `vector` (the already-fetched vector-table entry).
///
/// The Cortex-M33 extension over M0+ here is that we store the exception
/// number into `state.exception_number` so IPSR queries (MRS / xPSR
/// fetch) reflect the running exception, and we update `CONTROL.SPSEL` to
/// 0 (Handler mode always uses MSP — ARMv8-M ARM B3.3.4). EPSR.T is loaded
/// from `vector[0]`: an even handler address is *not* special-cased — the
/// handler's first instruction then faults with INVSTATE, exactly like
/// silicon.
///
/// Atomic (fault step F2): the frame is checked against the stack limit
/// (MSPLIM / PSPLIM of the stack it goes on) and every word is preflighted
/// with `BusAccessor::probe` before the first write. On failure nothing is
/// written and the CPU state is untouched; the returned
/// [`StackingFailure`] says what a derived entry must commit
/// ([`enter_after_failed_stacking`]).
///
/// `lazy_fp` is FPCCR.LSPEN. With CONTROL.FPCA = 1 and `lazy_fp` the
/// extended frame is reserved but only its integer part is written (and
/// preflighted); the S0 slot of the reserved FP area is returned
/// (`Ok(Some(fpcar))`, also in [`StackingFailure::lazy_fp`]) for the caller
/// to record as the outstanding lazy save. `Ok(None)`: basic or eager
/// frame, nothing to record.
pub fn push_exception_frame<Ctx, B: BusAccessor<Ctx>, P: MainlineProfile>(
    state: &mut GenericCpuState<P>,
    bus: &mut B,
    ctx: &Ctx,
    exception_number: u16,
    vector: u32,
    lazy_fp: bool,
    stkalign: bool,
) -> Result<Option<u32>, StackingFailure> {
    push_exception_frame_with_ts(
        state,
        bus,
        ctx,
        exception_number,
        vector,
        lazy_fp,
        stkalign,
        false,
    )
}

/// Secure FPCCR.TS extends the caller frame with S16-S31.
pub fn push_exception_frame_with_ts<Ctx, B: BusAccessor<Ctx>, P: MainlineProfile>(
    state: &mut GenericCpuState<P>,
    bus: &mut B,
    ctx: &Ctx,
    exception_number: u16,
    vector: u32,
    lazy_fp: bool,
    stkalign: bool,
    ts: bool,
) -> Result<Option<u32>, StackingFailure> {
    let frame_sp = state.sp();
    let on_main = state.sp_is_main();

    // FP context stacking: if the interrupted context had an active FP
    // context (CONTROL.FPCA == 1, set by [`super::execute`] when an FP
    // instruction opens a new context with FPCCR.ASPEN = 1, or by MSR CONTROL)
    // the *extended* frame (FType=0) is allocated, whose FP area holds
    // S0-S15 + FPSCR so the handler may freely clobber them: written now
    // (eager), or only reserved for a deferred save (lazy). Otherwise the
    // classic basic frame (FType=1) is pushed unchanged.
    let exc_return = exc_return_for(state);
    let fp_active = exc_return & EXC_RETURN_FTYPE_BIT == 0;
    let lazy = fp_active && lazy_fp;

    // Basic 8-word integer frame (low-to-high address):
    //   SP+0:R0, +4:R1, +8:R2, +12:R3, +16:R12, +20:LR, +24:ReturnPC, +28:xPSR
    // The extended frame (FType=0) appends, *above* the integer part
    // (ARMv8-M ARM B3.19 PushStack / FPCAR default = frameptr+0x20):
    //   SP+0x20..+0x5C: S0..S15, SP+0x60: FPSCR, SP+0x64: reserved word
    // for a total of 26 words = 104 bytes. R0 always sits at the lowest
    // (final-SP) address — the FP registers are stacked *higher*, never below
    // the integer frame.
    //
    // Both frame sizes preserve SP[2] before the PushStack alignment mask.
    // TS appends a 64-byte callee area above the reserved VPR slot.
    let callee = P::SECURE && fp_active && ts;
    let base_size: u32 = if callee {
        168
    } else if fp_active {
        104
    } else {
        32
    };
    let align_mask = if stkalign { 4 } else { 0 };
    let needs_padding = frame_sp & align_mask != 0;
    let new_sp = frame_sp.wrapping_sub(base_size) & !align_mask;
    // ARMv8-M PushStack: UpdateFPCCR(frameptr + 0x20) — FPCAR is the S0 slot.
    let lazy_area = lazy.then(|| new_sp.wrapping_add(0x20));
    // Words actually written now: the lazy frame only writes R0..xPSR.
    let written_words = if lazy { 8 } else { base_size / 4 };
    let return_pc = state.pc();
    let mut stacked_xpsr = state.xpsr() & !XPSR_STKALIGN_BIT;
    if P::SECURE && state.control() & super::execute::CONTROL_SFPA != 0 {
        stacked_xpsr |= 1 << 20;
    }
    if needs_padding {
        stacked_xpsr |= XPSR_STKALIGN_BIT;
    }

    // Stack limit (ARMv8-M PushStack): a frame below MSPLIM / PSPLIM is a
    // STKOF. SP is set to the limit and nothing is stacked (silicon may
    // write the words at or above the limit; the emulator writes none).
    let limit = state.sp_limit(on_main);
    if new_sp < limit {
        return Err(StackingFailure {
            fault: StackingFault::Limit { limit },
            sp: limit,
            on_main,
            exc_return,
            lazy_fp: lazy_area,
        });
    }
    let fail = |e| StackingFailure {
        fault: StackingFault::Bus(e),
        sp: new_sp,
        on_main,
        exc_return,
        lazy_fp: lazy_area,
    };
    let mut words = [0u32; 42];
    words[..8].copy_from_slice(&[
        state.r[0],
        state.r[1],
        state.r[2],
        state.r[3],
        state.read_reg(12),
        state.lr(),
        return_pc,
        stacked_xpsr,
    ]);
    if fp_active && !lazy {
        // Extended FP frame (ARMv8-M ARM B3.19 / Fig B1-3): the integer
        // frame (R0..xPSR) occupies the LOW addresses (SP+0x00..+0x1C) and
        // the FP registers sit ABOVE it:
        //   S0-S15  at SP+0x20..+0x5C
        //   FPSCR   at SP+0x60
        //   reserved at SP+0x64
        // Total 0x68 = 104 bytes (26 words). This layout is confirmed by
        // FPCAR defaulting to frameptr+0x20 (the base of the FP area) and
        // ensures fault/RTOS handlers can read stacked PC (SP+0x18) and
        // xPSR (SP+0x1C) at the same offsets as a basic frame.
        words[8..24].copy_from_slice(&state.s[..16]);
        words[24] = state.fpscr;
        words[25] = 0; // reserved
        if callee {
            words[26..].copy_from_slice(&state.s[16..]);
        }
    }
    store_words(bus, ctx, new_sp, &words[..written_words as usize]).map_err(fail)?;

    if callee && !lazy {
        state.s.fill(0);
        state.fpscr = 0;
    }
    // Commit the new stack pointer to whichever bank we just stacked on.
    if on_main {
        state.set_sp_main(new_sp);
    } else {
        state.set_sp_process(new_sp);
    }
    commit_handler_entry(state, exception_number, vector, exc_return, return_pc);
    Ok(lazy_area)
}

/// CPU-side half of exception entry (everything but the frame and SP):
/// LR = EXC_RETURN, Handler mode on MSP, IPSR, EPSR.T from the vector,
/// EPSR.IT = 0, CONTROL.FPCA = 0, local monitor cleared, PC = handler.
fn commit_handler_entry<P: MainlineProfile>(
    state: &mut GenericCpuState<P>,
    exception_number: u16,
    vector: u32,
    exc_return: u32,
    return_pc: u32,
) {
    // ARMv8-M ExceptionEntry: ClearExclusiveLocal() — an interrupted
    // LDREX/STREX sequence must fail its store-exclusive and retry.
    state.local_monitor = None;

    // ExceptionTaken: EPSR.IT = 0. The interrupted IT state lives only in
    // the stacked xPSR (restored on return); the handler's first
    // instructions must not be predicated by it.
    state.it_state = 0;

    state.set_lr(exc_return);

    // The handler runs with no active FP context until it itself touches a
    // VFP instruction; the interrupted context's FP-active state is now
    // recorded purely in EXC_RETURN.FType. ARMv8-M ARM B3.19.
    state.clear_control_bits(super::execute::fp_context_mask::<P>());

    // Branch to the handler; EPSR.T comes from the vector's bit 0.
    state.set_pc(vector & !1);
    state.epsr_t = vector & 1 != 0;

    // Handler mode: always uses MSP (SPSEL forced to 0 on entry — ARMv8-M B3.3.4).
    state.set_mode(ExecMode::Handler);
    state.clear_control_bits(0x02);
    state.exception_number = exception_number;
    if let Some(observe) = state.observe.as_deref_mut() {
        observe.entry(exception_number, return_pc, state.reg.pc());
    }
}

/// Enter `exception_number`'s handler after [`push_exception_frame`]
/// failed (a derived exception decided by the embedding SoC exception arbitration): commit the SP
/// the failed push leaves behind (frame address, or the limit for STKOF)
/// and the handler state, writing no memory. The interrupted context's
/// EXC_RETURN is kept, so the stacked frame is the (UNKNOWN) one that
/// failed — returning from such a handler is not expected to work.
pub fn enter_after_failed_stacking<P: MainlineProfile>(
    state: &mut GenericCpuState<P>,
    failure: &StackingFailure,
    exception_number: u16,
    vector: u32,
) {
    if failure.on_main {
        state.set_sp_main(failure.sp);
    } else {
        state.set_sp_process(failure.sp);
    }
    commit_handler_entry(
        state,
        exception_number,
        vector,
        failure.exc_return,
        state.pc(),
    );
}

/// Tail-chain into `exception_number` from a failed exception return
/// (UNSTKERR, fault step F2): no frame is pushed or popped — the frame the
/// return could not read stays where it is and the handler's LR is the
/// same `exc_return`, so a later return retries the same unstacking.
/// A normal priority tail chain sets `return_committed`; failed unstacking
/// leaves it false because no return was committed.
pub fn enter_tail_chained<P: MainlineProfile>(
    state: &mut GenericCpuState<P>,
    exception_number: u16,
    vector: u32,
    exc_return: u32,
    return_pc: u32,
    return_committed: bool,
) {
    if return_committed && let Some(observe) = state.observe.as_deref_mut() {
        observe.return_to(return_pc & !1);
    }
    commit_handler_entry(state, exception_number, vector, exc_return, return_pc);
}

/// Return-from-exception triggered when a BX / POP-PC writes an EXC_RETURN
/// value into PC. Returns `Ok(true)` if the unstacking actually happened
/// and `Ok(false)` for a non-return or a rejected no-FPU return. The SoC
/// must route integrity failures to INVPC before attempting to unstack.
///
/// An extended-frame return with FPCCR.LSPACT = 1 (`lazy_fp`) finds the lazy
/// save never happened: LSPACT is cleared and the live S0-S15 / FPSCR —
/// still the returned-to context's — are kept; the FP area is neither read
/// nor restored (ARMv8-M `PopStack`). The whole frame is still popped.
///
/// MVP supports Thread+MSP, Thread+PSP, and Handler+MSP returns. The
/// active-exception bookkeeping is performed by the system layer on the
/// per-core active-exception stack held in the SoC exception controller — see
/// the SoC step loop. For Armv7-M, the SoC must call
/// [`exc_return_integrity`] before this helper;
/// an invalid value must leave the frame and CPU untouched. Checks involving
/// CCR.NONBASETHRDENA, other active exceptions, and IPSR are SoC-level.
pub fn exception_return<Ctx, B: BusAccessor<Ctx>, P: MainlineProfile>(
    state: &mut GenericCpuState<P>,
    bus: &mut B,
    ctx: &Ctx,
    lazy_fp: &mut impl LazyFpContext,
    exc_return: u32,
    stkalign: bool,
) -> Result<bool, BusError> {
    if !is_exc_return(exc_return)
        || (P::FPU == FpExtension::None && exc_return_integrity::<P>(exc_return).is_err())
    {
        return Ok(false);
    }

    let use_psp = exc_return & 0x04 != 0; // bit 2: 0=MSP, 1=PSP
    let return_to_handler = exc_return & 0x08 == 0; // bit 3: 0=Handler, 1=Thread
    // FType (bit 4): 0 = extended (FP) frame, 1 = basic frame. The frame
    // shape MUST be derived from the EXC_RETURN value, NOT the current
    // CONTROL.FPCA — entry clears FPCA, and nested exceptions can interleave
    // FP and non-FP contexts, so only the LR carries the correct shape.
    let extended = exc_return & EXC_RETURN_FTYPE_BIT == 0;
    // Lazy save still outstanding: the FP registers were never stored nor
    // clobbered, so the FP area is skipped.
    let lazy_pending = extended && lazy_fp.lspact();
    let restore_fp = extended && !lazy_pending;
    let frame_sp = if use_psp {
        state.sp_process()
    } else {
        state.sp_main()
    };

    // Atomic unstacking (fault step F2): preflight and read the whole
    // frame before committing anything, so an UNSTKERR leaves every
    // register, SP and the local monitor as they were.
    let callee = P::SECURE && extended && lazy_fp.ts();
    let base_size: u32 = if callee {
        168
    } else if extended {
        104
    } else {
        32
    };
    let read_words = if restore_fp {
        base_size as usize / 4
    } else {
        8
    };
    let mut words = [0u32; 42];
    let frame = &mut words[..read_words];
    if !try_load_words(bus, ctx, frame_sp, frame) {
        load_words_slow(bus, ctx, frame_sp, frame)?;
    }
    let [r0, r1, r2, r3, r12, lr, return_pc, xpsr] = [
        words[0], words[1], words[2], words[3], words[4], words[5], words[6], words[7],
    ];

    // ARMv8-M ExceptionReturn: ClearExclusiveLocal().
    state.local_monitor = None;

    state.r[0] = r0;
    state.r[1] = r1;
    state.r[2] = r2;
    state.r[3] = r3;
    state.write_reg(12, r12);
    state.set_lr(lr);
    state.set_pc(return_pc & !1);
    state.restore_xpsr(xpsr);
    if P::SECURE {
        if xpsr & (1 << 20) != 0 {
            state.set_control_bits(super::execute::CONTROL_SFPA);
        } else {
            state.clear_control_bits(super::execute::CONTROL_SFPA);
        }
    }

    if lazy_pending {
        lazy_fp.set_lspact(false);
    }
    if restore_fp {
        if callee {
            state.s[16..].copy_from_slice(&words[26..]);
        }
        state.s[..16].copy_from_slice(&words[8..24]);
        // FPSCR reserved bits are RES0 (RAZ/WI), as for VMSR.
        state.fpscr = words[24] & super::softfp::FPSCR_MASK;
    }

    // DDI 0403E B1.5.8 PopStack sets SP[2] without a carry. Preserve
    // M4F/M33 addition for software-supplied frames with SP[2] already set.
    let pad = if stkalign && xpsr & XPSR_STKALIGN_BIT != 0 {
        4
    } else {
        0
    };
    let popped = frame_sp.wrapping_add(base_size);
    let new_sp = if P::ARCH == MainlineArch::V7M {
        popped | pad
    } else {
        popped.wrapping_add(pad)
    };
    if use_psp {
        state.set_sp_process(new_sp);
    } else {
        state.set_sp_main(new_sp);
    }

    // CONTROL.FPCA follows EXC_RETURN.FType on return: an extended-frame
    // return re-activates the FP context (so a further VFP use re-stacks),
    // a basic-frame return clears it. ARMv8-M ARM B3.19 (ExceptionReturn).
    if extended {
        state.set_control_bits(CONTROL_FPCA_BIT);
    } else {
        state.clear_control_bits(CONTROL_FPCA_BIT);
    }

    state.set_mode(if return_to_handler {
        ExecMode::Handler
    } else {
        ExecMode::Thread
    });
    // CONTROL.SPSEL follows the return target's stack selection.
    if return_to_handler {
        state.clear_control_bits(0x02);
    } else if use_psp {
        state.set_control_bits(0x02);
    } else {
        state.clear_control_bits(0x02);
    }

    // IPSR cleared on Thread return; preserved (set by restore_xpsr if
    // implemented) on nested return. Since we model IPSR via
    // `exception_number`, mirror it here for the Thread case.
    if !return_to_handler {
        state.exception_number = 0;
    }

    // FAULTMASK auto-clear on exception return: FAULTMASK is cleared on
    // return from every exception except NMI. This function does not know
    // which exception is returning (the active stack lives in the SoC
    // exception controller), so
    // it always clears; the SoC step loop restores FAULTMASK for
    // an NMI return (fault step F3).
    state.faultmask = false;

    if let Some(observe) = state.observe.as_deref_mut() {
        observe.return_to(state.reg.pc());
    }

    Ok(true)
}
#[cfg(test)]
mod tests {
    use super::super::CortexM33;
    use super::super::exc_return::EXC_RETURN_FTYPE_BIT;
    use super::super::state::Registers;
    use super::*;
    use mimop_core::bus::MockBus;

    #[derive(Default)]
    struct TestFpContext {
        active: bool,
        fpcar: u32,
    }

    impl LazyFpContext for TestFpContext {
        fn lspact(&self) -> bool {
            self.active
        }
        fn set_lspact(&mut self, active: bool) {
            self.active = active;
        }
    }

    impl TestFpContext {
        fn activate_lazy_fp(&mut self, fpcar: u32, _flags: u32) {
            self.fpcar = fpcar;
            self.active = true;
        }
        fn fpccr(&self) -> u32 {
            u32::from(self.active)
        }
    }

    mod test_fpccr {
        pub const LSPACT: u32 = 1;
        pub const THREAD: u32 = 2;
    }

    fn setup_for_irq() -> (GenericCpuState<CortexM33>, MockBus, (), TestFpContext) {
        let bus = MockBus::new(0x2000_0000, 0x4_2000);
        let state = GenericCpuState {
            reg: {
                let mut reg = Registers {
                    r: {
                        let mut r = [0u32; 16];
                        r[0] = 0x11;
                        r[1] = 0x22;
                        r[2] = 0x33;
                        r[3] = 0x44;
                        r
                    },
                    ..Default::default()
                };
                reg.set_sp_main(0x2004_0000);
                reg.set_lr(0xAAAA);
                reg.set_pc(0x2000_1000);
                reg
            },
            ..Default::default()
        };
        (state, bus, (), TestFpContext::default())
    }

    #[test]
    fn return_unstacks_and_restores_mode() {
        let (mut state, mut bus, _nvic, mut scs) = setup_for_irq();
        let saved_pc = state.pc();
        push_exception_frame(&mut state, &mut bus, &(), 16, 0x2000_2001, false, true).unwrap();

        // Pretend the handler scribbled over R0/R1.
        state.r[0] = 0xFF;
        state.r[1] = 0xEE;
        let exc_return = state.lr();

        let did = exception_return(&mut state, &mut bus, &(), &mut scs, exc_return, true).unwrap();
        assert!(did);
        assert_eq!(state.r[0], 0x11);
        assert_eq!(state.r[1], 0x22);
        assert_eq!(state.r[2], 0x33);
        assert_eq!(state.r[3], 0x44);
        assert_eq!(state.pc(), saved_pc);
        assert_eq!(state.mode(), ExecMode::Thread);
        assert_eq!(state.sp(), 0x2004_0000);
        assert_eq!(state.exception_number, 0);
    }

    #[test]
    fn thread_psp_entry_and_return_preserve_both_banks() {
        let (mut state, mut bus, _nvic, mut scs) = setup_for_irq();
        let msp = state.sp_main();
        let psp = msp - 0x100;
        state.set_sp_process(psp);
        state.set_control(0x02);
        let pc = state.pc();

        push_exception_frame(&mut state, &mut bus, &(), 16, 0x2000_2001, false, true).unwrap();
        assert_eq!(state.mode(), ExecMode::Handler);
        assert!(state.sp_is_main());
        assert_eq!(state.sp_main(), msp);
        assert_eq!(state.sp_process(), psp - 32);
        assert_eq!(state.lr(), EXC_RETURN_THREAD_PSP);

        let exc_return = state.lr();
        exception_return(&mut state, &mut bus, &(), &mut scs, exc_return, true).unwrap();
        assert_eq!(state.mode(), ExecMode::Thread);
        assert!(!state.sp_is_main());
        assert_eq!(state.sp_main(), msp);
        assert_eq!(state.sp_process(), psp);
        assert_eq!(state.pc(), pc);
    }

    /// ARMv8-M ARM B3.3.1: on exception entry the implementation forces the
    /// stack pointer to 8-byte alignment by inserting a padding word when
    /// the pre-entry SP[2] == 1, and records that fact in stacked xPSR[9].
    /// CCR.STKALIGN is RAO/WI on ARMv8-M Mainline, so the fixup is mandatory.
    #[test]
    fn entry_inserts_padding_when_sp_not_8byte_aligned() {
        let (mut state, mut bus, _nvic, _scs) = setup_for_irq();
        // Bias SP so it is 4-byte aligned but not 8-byte aligned.
        state.reg.set_sp_main(0x2004_0000 - 4); // bit 2 = 1
        let old_sp = state.sp();
        assert_eq!(old_sp & 0x4, 0x4, "test precondition: SP[2]==1");

        push_exception_frame(&mut state, &mut bus, &(), 16, 0x2000_2001, false, true).unwrap();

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
        let (mut state, mut bus, _nvic, _scs) = setup_for_irq();
        let old_sp = state.sp();
        assert_eq!(old_sp & 0x7, 0, "test precondition: SP is 8-byte aligned");

        push_exception_frame(&mut state, &mut bus, &(), 16, 0x2000_2001, false, true).unwrap();

        let new_sp = state.sp();
        assert_eq!(new_sp, old_sp.wrapping_sub(32));
        let stacked_xpsr = bus.read32(&(), new_sp + 28).unwrap();
        assert_eq!(stacked_xpsr & (1 << 9), 0, "stacked xPSR[9] must be 0");
    }

    #[test]
    fn return_consumes_alignment_padding() {
        let (mut state, mut bus, _nvic, mut scs) = setup_for_irq();
        // Force an unaligned entry SP so a pad word is inserted.
        state.reg.set_sp_main(0x2004_0000 - 4);
        let pre_entry_sp = state.sp();

        push_exception_frame(&mut state, &mut bus, &(), 16, 0x2000_2001, false, true).unwrap();
        let exc_return = state.lr();

        let did = exception_return(&mut state, &mut bus, &(), &mut scs, exc_return, true).unwrap();
        assert!(did);
        // SP must be fully restored, including the alignment padding word.
        assert_eq!(state.sp(), pre_entry_sp);
        // xPSR[9] is the stack-alignment bit and must NOT leak into APSR or IPSR.
        assert_eq!(state.exception_number, 0);
    }

    #[test]
    fn return_without_padding_leaves_sp_at_basic_frame_top() {
        let (mut state, mut bus, _nvic, mut scs) = setup_for_irq();
        let pre_entry_sp = state.sp();
        assert_eq!(pre_entry_sp & 0x7, 0);

        push_exception_frame(&mut state, &mut bus, &(), 16, 0x2000_2001, false, true).unwrap();
        let exc_return = state.lr();

        exception_return(&mut state, &mut bus, &(), &mut scs, exc_return, true).unwrap();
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
        let (mut state, mut bus, _nvic, mut scs) = setup_for_irq();
        push_exception_frame(&mut state, &mut bus, &(), 16, 0x2000_2001, false, true).unwrap();
        // Handler sets FAULTMASK (e.g. via CPSID f) while running.
        state.faultmask = true;
        let exc_return = state.lr();

        let did = exception_return(&mut state, &mut bus, &(), &mut scs, exc_return, true).unwrap();
        assert!(did);
        assert!(
            !state.faultmask,
            "exception return must auto-clear FAULTMASK (ARMv8-M B3.3.4)"
        );
        // Sanity: return restored Thread mode, so the auto-clear was the
        // real return path and not an early bail-out.
        assert_eq!(state.mode(), ExecMode::Thread);
    }

    /// Companion to `return_auto_clears_faultmask`: the unstack path itself
    /// must not depend on FAULTMASK to perform the clear — if FAULTMASK was
    /// already false on entry to the return, it stays false.
    #[test]
    fn return_leaves_faultmask_false_when_already_clear() {
        let (mut state, mut bus, _nvic, mut scs) = setup_for_irq();
        push_exception_frame(&mut state, &mut bus, &(), 16, 0x2000_2001, false, true).unwrap();
        assert!(!state.faultmask, "precondition");
        let exc_return = state.lr();

        exception_return(&mut state, &mut bus, &(), &mut scs, exc_return, true).unwrap();
        assert!(!state.faultmask);
    }

    /// ARMv8-M ExceptionEntry / ExceptionReturn both perform
    /// ClearExclusiveLocal(): an LDREX interrupted by an exception must see
    /// its STREX fail, and a handler's LDREX must not leak to the thread.
    #[test]
    fn entry_and_return_clear_the_local_exclusive_monitor() {
        use super::super::state::ExclusiveTag;
        let tag = ExclusiveTag {
            addr: 0x2000_1000,
            size: 4,
        };
        let (mut state, mut bus, _nvic, mut scs) = setup_for_irq();
        state.local_monitor = Some(tag);
        push_exception_frame(&mut state, &mut bus, &(), 16, 0x2000_2001, false, true).unwrap();
        assert_eq!(state.local_monitor, None, "entry clears");

        state.local_monitor = Some(tag); // handler LDREX
        let exc_return = state.lr();
        exception_return(&mut state, &mut bus, &(), &mut scs, exc_return, true).unwrap();
        assert_eq!(state.local_monitor, None, "return clears");
    }

    // ----- FPU eager FP context stacking (FType=0 extended frame) ----------

    /// FPCA == 0 → the basic integer frame is unchanged and the EXC_RETURN
    /// keeps FType (bit 4) set. Regression guard so the FP path never leaks
    /// into the non-FP case.
    #[test]
    fn entry_without_fpca_uses_basic_frame_ftype1() {
        let (mut state, mut bus, _nvic, _scs) = setup_for_irq();
        assert_eq!(state.control() & 0x04, 0, "precondition: FPCA clear");
        let old_sp = state.sp();

        push_exception_frame(&mut state, &mut bus, &(), 16, 0x2000_2001, false, true).unwrap();

        assert_eq!(state.lr(), EXC_RETURN_THREAD_MSP, "basic frame → FType=1");
        assert_ne!(state.lr() & EXC_RETURN_FTYPE_BIT, 0, "bit 4 set");
        assert_eq!(state.sp(), old_sp - 32, "basic frame is 32 bytes");
    }

    /// FPCA == 1 → extended FType=0 frame. Verify the exact ARM ARM (B3.19)
    /// layout: basic integer frame at SP+0..+0x1C, S0-S15 at SP+0x20..+0x5C,
    /// FPSCR at SP+0x60, reserved word at SP+0x64 (104 bytes total). The
    /// EXC_RETURN gains FType=0 and CONTROL.FPCA is cleared for the handler.
    #[test]
    fn entry_with_fpca_builds_extended_frame() {
        let (mut state, mut bus, _nvic, _scs) = setup_for_irq();
        state.set_control_bits(0x04); // FPCA
        // Distinct sentinel values in S0-S31 and FPSCR.
        for (i, s) in state.s.iter_mut().enumerate() {
            *s = 0x5000_0000 + i as u32;
        }
        state.fpscr = 0xABCD_0000;
        let old_sp = state.sp();
        let old_pc = state.pc();
        let old_lr = state.lr();

        push_exception_frame(&mut state, &mut bus, &(), 16, 0x2000_2001, false, true).unwrap();

        assert_eq!(state.lr(), EXC_RETURN_THREAD_MSP_FP, "extended → FType=0");
        assert_eq!(state.lr() & EXC_RETURN_FTYPE_BIT, 0, "bit 4 cleared");
        assert_eq!(state.sp(), old_sp - 104, "extended frame is 104 bytes");
        assert_eq!(state.control() & 0x04, 0, "FPCA cleared for the handler");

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
        let (mut state, mut bus, _nvic, mut scs) = setup_for_irq();
        state.set_control_bits(0x04); // FPCA
        for (i, s) in state.s.iter_mut().enumerate() {
            *s = 0x1000_0000 + i as u32;
        }
        state.fpscr = 0x0000_BEEF;
        let pre_entry_sp = state.sp();

        push_exception_frame(&mut state, &mut bus, &(), 16, 0x2000_2001, false, true).unwrap();
        let exc_return = state.lr();
        assert_eq!(state.control() & 0x04, 0, "FPCA cleared on entry");

        // Handler scribbles over the entire FP register file + FPSCR.
        for (i, s) in state.s.iter_mut().enumerate() {
            *s = 0xDEAD_0000 + i as u32;
        }
        state.fpscr = 0xFFFF_FFFF;

        let did = exception_return(&mut state, &mut bus, &(), &mut scs, exc_return, true).unwrap();
        assert!(did);
        // S0-S15 and FPSCR restored from the stacked frame.
        for (i, &s) in state.s[..16].iter().enumerate() {
            assert_eq!(s, 0x1000_0000 + i as u32, "S{i} restored");
        }
        // The stacked word's reserved bits are RAZ/WI on the restore (as for
        // VMSR): 0xBEEF keeps only IDC and IXC/UFC/OFC/DZC/IOC.
        assert_eq!(state.fpscr, 0x0000_008F, "FPSCR restored (masked)");
        // S16-S31 keep the handler's clobbered values.
        for (i, &s) in state.s.iter().enumerate().skip(16) {
            assert_eq!(s, 0xDEAD_0000 + i as u32, "S{i} NOT restored");
        }
        // FPCA re-activated, SP fully unwound.
        assert_ne!(
            state.control() & 0x04,
            0,
            "FPCA restored on extended return"
        );
        assert_eq!(state.sp(), pre_entry_sp, "SP fully restored");
    }

    /// Padding interacts with the extended frame: an unaligned entry SP makes
    /// the frame 104 + 4 bytes, and the return consumes the pad word too.
    #[test]
    fn extended_frame_consumes_alignment_padding() {
        let (mut state, mut bus, _nvic, mut scs) = setup_for_irq();
        state.set_control_bits(0x04);
        state.reg.set_sp_main(0x2004_0000 - 4); // SP[2] == 1
        let pre_entry_sp = state.sp();

        push_exception_frame(&mut state, &mut bus, &(), 16, 0x2000_2001, false, true).unwrap();
        assert_eq!(
            state.sp(),
            pre_entry_sp.wrapping_sub(108),
            "104 frame + 4 pad"
        );
        assert_eq!(state.sp() & 0x7, 0, "frame is 8-byte aligned");

        let exc_return = state.lr();
        exception_return(&mut state, &mut bus, &(), &mut scs, exc_return, true).unwrap();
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
        let mut state = GenericCpuState::<CortexM33> {
            reg: {
                let mut reg = Registers {
                    ..Default::default()
                };
                reg.set_sp_main(0x2004_0000);
                reg.set_pc(0x2000_1000);
                reg
            },
            ..Default::default()
        };
        let mut scs = TestFpContext::default();

        // Outer (Thread) context is FP-active with sentinel S registers.
        state.set_control_bits(0x04);
        for (i, s) in state.s[..16].iter_mut().enumerate() {
            *s = 0x7000_0000 + i as u32;
        }
        let thread_fpscr = 0x0140_0000; // FZ + RMode = RP
        state.fpscr = thread_fpscr;

        // Outer exception (IRQ0): extended frame, FType=0.
        push_exception_frame(&mut state, &mut bus, &(), 16, 0x2000_2001, false, true).unwrap();
        let outer_lr = state.lr();
        assert_eq!(
            outer_lr, EXC_RETURN_THREAD_MSP_FP,
            "outer from Thread+MSP+FP"
        );
        assert_eq!(outer_lr & EXC_RETURN_FTYPE_BIT, 0, "outer is extended");
        assert_eq!(state.control() & 0x04, 0, "FPCA cleared in handler0");

        // Inner exception (IRQ1) preempts WITHOUT any FP use → basic frame.
        push_exception_frame(&mut state, &mut bus, &(), 17, 0x2000_3001, false, true).unwrap();
        let inner_lr = state.lr();
        assert_eq!(inner_lr, EXC_RETURN_HANDLER_MSP, "inner is basic FType=1");
        assert_ne!(inner_lr & EXC_RETURN_FTYPE_BIT, 0);

        // Inner handler clobbers S registers (it is allowed to — they belong
        // to the outer FP context which was already stacked).
        for (i, s) in state.s.iter_mut().enumerate() {
            *s = 0xBAD0_0000 + i as u32;
        }

        // Return from inner: basic shape (LR.FType==1) even though the FP
        // context "morally" exists below it. FPCA must end up cleared.
        exception_return(&mut state, &mut bus, &(), &mut scs, inner_lr, true).unwrap();
        assert_eq!(state.lr(), outer_lr, "inner return restored outer LR");
        assert_eq!(state.control() & 0x04, 0, "basic return clears FPCA");

        // Return from outer: extended shape (LR.FType==0) restores S0-S15.
        exception_return(&mut state, &mut bus, &(), &mut scs, outer_lr, true).unwrap();
        assert_ne!(state.control() & 0x04, 0, "extended return restores FPCA");
        for (i, &s) in state.s[..16].iter().enumerate() {
            assert_eq!(s, 0x7000_0000 + i as u32, "outer S{i} restored");
        }
        assert_eq!(state.fpscr, thread_fpscr, "outer FPSCR restored");
        assert_eq!(state.mode(), ExecMode::Thread, "back to Thread");
    }

    const MOCK_END: u32 = 0x2004_2000;

    /// Push with an extended (FP) frame whose FP area alone crosses the end
    /// of memory: nothing is written (not even R0..xPSR) and the CPU state
    /// is untouched.
    #[test]
    fn extended_frame_push_is_atomic_when_only_the_fp_area_faults() {
        let (mut state, mut bus, _, _) = setup_for_irq();
        state.set_control_bits(0x04); // FPCA
        state.s[0] = 0x3F80_0000;
        // Frame = MOCK_END - 0x28 .. MOCK_END + 0x40: the integer part
        // (+0x00..+0x1C) is mapped, the FP words from +0x28 are not.
        state.set_sp_main(MOCK_END + 0x40);
        let before = state.reg.clone();
        bus.clear_log();
        let failure = push_exception_frame(&mut state, &mut bus, &(), 16, 0x2000_2001, false, true)
            .unwrap_err();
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
        state.set_control_bits(0x04);
        let sp = state.sp_main();
        state.msplim = sp - 64; // a basic frame would fit, an extended not
        bus.clear_log();
        let failure = push_exception_frame(&mut state, &mut bus, &(), 16, 0x2000_2001, false, true)
            .unwrap_err();
        assert_eq!(failure.fault, StackingFault::Limit { limit: sp - 64 });
        assert_eq!(failure.sp, sp - 64);
        assert!(bus.access_log().is_empty());
        // Without FPCA the same limit admits the basic frame.
        state.clear_control_bits(0x04);
        push_exception_frame(&mut state, &mut bus, &(), 16, 0x2000_2001, false, true).unwrap();
        assert_eq!(state.sp_main(), sp - 32);
    }

    /// Unstacking a frame whose tail is unmapped reads nothing (no read
    /// side effect) and commits nothing, for both frame shapes.
    #[test]
    fn unstacking_a_straddling_frame_reads_and_commits_nothing() {
        for (exc_return, size) in [(EXC_RETURN_THREAD_MSP, 32), (EXC_RETURN_THREAD_MSP_FP, 104)] {
            let (mut state, mut bus, _, mut scs) = setup_for_irq();
            state.set_mode(ExecMode::Handler);
            state.exception_number = 16;
            state.set_sp_main(MOCK_END - size + 4);
            let before = state.reg.clone();
            bus.clear_log();
            let err = exception_return(&mut state, &mut bus, &(), &mut scs, exc_return, true)
                .unwrap_err();
            assert_eq!(
                err,
                BusError::Unmapped { address: MOCK_END },
                "{exc_return:#x}"
            );
            assert!(bus.access_log().is_empty(), "{exc_return:#x}: frame read");
            assert_eq!(state.reg, before, "{exc_return:#x}: state committed");
            assert_eq!(state.mode(), ExecMode::Handler);
        }
    }

    // ----- Lazy FP context preservation (FPCCR.LSPEN = 1) ------------------

    const FP_SENTINEL: u32 = 0x5EED_5EED;

    /// A Thread+MSP context with an active FP context (FPCA = 1), distinct
    /// S0-S31 / FPSCR, and the would-be FP area of the extended frame
    /// pre-filled with a sentinel so "not written" is observable.
    fn setup_fp_context() -> (GenericCpuState<CortexM33>, MockBus, TestFpContext) {
        let (mut state, mut bus, _, scs) = setup_for_irq();
        state.set_control_bits(0x04);
        for (i, s) in state.s.iter_mut().enumerate() {
            *s = 0x4000_0000 + i as u32;
        }
        state.fpscr = 0x0040_0000;
        let frame = state.sp_main() - 104;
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
        let lazy =
            push_exception_frame(&mut state, &mut bus, &(), 16, 0x2000_2001, true, true).unwrap();
        let frame = old_sp - 104;
        assert_eq!(state.sp(), frame, "extended frame reserved");
        assert_eq!(lazy, Some(frame + 0x20), "FPCAR = S0 slot");
        assert_eq!(state.lr(), EXC_RETURN_THREAD_MSP_FP);
        assert_eq!(state.control() & 0x04, 0, "FPCA cleared for the handler");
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
        let value = state.sp_main() - 4;
        state.set_sp_main(value); // SP[2] == 1
        let old_sp = state.sp();
        let lazy =
            push_exception_frame(&mut state, &mut bus, &(), 16, 0x2000_2001, true, true).unwrap();
        assert_eq!(state.sp(), old_sp - 108);
        assert_eq!(lazy, Some(old_sp - 108 + 0x20));
    }

    /// Without an active FP context LSPEN changes nothing: basic frame, no
    /// lazy area.
    #[test]
    fn lazy_push_without_fpca_is_a_basic_frame() {
        let (mut state, mut bus, _, _) = setup_for_irq();
        let old_sp = state.sp();
        let lazy =
            push_exception_frame(&mut state, &mut bus, &(), 16, 0x2000_2001, true, true).unwrap();
        assert_eq!(lazy, None);
        assert_eq!(state.sp(), old_sp - 32);
        assert_eq!(state.lr(), EXC_RETURN_THREAD_MSP);
    }

    /// LSPEN = 0: eager stacking as before, nothing to record.
    #[test]
    fn eager_push_writes_the_fp_area_and_records_nothing() {
        let (mut state, mut bus, _) = setup_fp_context();
        let frame = state.sp() - 104;
        let lazy =
            push_exception_frame(&mut state, &mut bus, &(), 16, 0x2000_2001, false, true).unwrap();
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
        state.set_control_bits(0x04);
        // Frame = MOCK_END - 0x28 .. MOCK_END + 0x40: integer part mapped.
        state.set_sp_main(MOCK_END + 0x40);
        let lazy =
            push_exception_frame(&mut state, &mut bus, &(), 16, 0x2000_2001, true, true).unwrap();
        assert_eq!(lazy, Some(MOCK_END - 0x28 + 0x20));
        assert_eq!(state.sp_main(), MOCK_END - 0x28);
    }

    /// A failed lazy push still reports the reserved area (ARMv8-M
    /// PushStack calls UpdateFPCCR whatever the integer stacking did), so
    /// the derived entry can record it; STKOF reports the frame address,
    /// not the limit the SP is clamped to.
    #[test]
    fn failed_lazy_push_reports_the_reserved_fp_area() {
        let (mut state, mut bus, _) = setup_fp_context();
        let sp = state.sp_main();
        state.msplim = sp - 64;
        let failure = push_exception_frame(&mut state, &mut bus, &(), 16, 0x2000_2001, true, true)
            .unwrap_err();
        assert_eq!(failure.fault, StackingFault::Limit { limit: sp - 64 });
        assert_eq!(failure.sp, sp - 64);
        assert_eq!(failure.lazy_fp, Some(sp - 104 + 0x20));
        // Eager pushes never carry one.
        let failure = push_exception_frame(&mut state, &mut bus, &(), 16, 0x2000_2001, false, true)
            .unwrap_err();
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
        let lazy = push_exception_frame(&mut state, &mut bus, &(), 16, 0x2000_2001, true, true)
            .unwrap()
            .unwrap();
        scs.activate_lazy_fp(lazy, test_fpccr::THREAD);
        let exc_return = state.lr();
        bus.clear_log();
        assert!(exception_return(&mut state, &mut bus, &(), &mut scs, exc_return, true).unwrap());
        assert_eq!(scs.fpccr() & test_fpccr::LSPACT, 0, "LSPACT cleared");
        assert_eq!(state.s[0], 0x4000_0000, "S0 not reloaded from the sentinel");
        assert_eq!(state.s[15], 0x4000_000F);
        assert_eq!(state.fpscr, 0x0040_0000);
        assert_eq!(state.sp(), pre_sp, "whole extended frame popped");
        assert_ne!(state.control() & 0x04, 0, "FPCA = !FType");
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
        state.set_mode(ExecMode::Handler);
        state.exception_number = 16;
        state.set_sp_main(MOCK_END - 0x28); // FP words from +0x28 unmapped
        scs.activate_lazy_fp(MOCK_END - 0x08, 0);
        assert!(
            exception_return(
                &mut state,
                &mut bus,
                &(),
                &mut scs,
                EXC_RETURN_THREAD_MSP_FP,
                true,
            )
            .unwrap()
        );
        assert_eq!(state.sp_main(), MOCK_END + 0x40);
    }

    /// A failed return (UNSTKERR) commits nothing, LSPACT included.
    #[test]
    fn failed_return_keeps_lspact() {
        let (mut state, mut bus, _, mut scs) = setup_for_irq();
        state.set_mode(ExecMode::Handler);
        state.set_sp_main(MOCK_END - 4);
        scs.activate_lazy_fp(0x2000_0000, 0);
        exception_return(
            &mut state,
            &mut bus,
            &(),
            &mut scs,
            EXC_RETURN_THREAD_MSP_FP,
            true,
        )
        .unwrap_err();
        assert_ne!(scs.fpccr() & test_fpccr::LSPACT, 0);
    }

    /// A basic-frame return leaves an outstanding lazy save alone (it
    /// belongs to an outer extended frame).
    #[test]
    fn basic_return_leaves_lspact_alone() {
        let (mut state, mut bus, _nvic, mut scs) = setup_for_irq();
        push_exception_frame(&mut state, &mut bus, &(), 16, 0x2000_2001, false, true).unwrap();
        scs.activate_lazy_fp(0x2000_0000, 0);
        let exc_return = state.lr();
        exception_return(&mut state, &mut bus, &(), &mut scs, exc_return, true).unwrap();
        assert_ne!(scs.fpccr() & test_fpccr::LSPACT, 0);
    }
}
