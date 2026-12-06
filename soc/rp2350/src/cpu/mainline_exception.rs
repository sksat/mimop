//! Profile-generic Mainline exception frame mechanics (Cortex-M33 and
//! Cortex-M4F).
//!
//! Scope: the stack-frame mechanics shared by every exception — external
//! IRQs and the synchronous system exceptions, whose arbitration, priority
//! and escalation live in the SoC system layer (RP2350:
//! `essiun_rp2350::sysexc`) — the basic 8-word stack frame (plus the FP
//! extended frame, see below), `EXC_RETURN` semantics for Thread+MSP and
//! Handler+MSP returns, IPSR.exception_number updated, mode switched to
//! Handler. PSP returns are decoded (so a firmware that legitimately came
//! from Thread+PSP still unwinds correctly), but the MVP does not exercise
//! that path.
//!
//! CCR.STKALIGN (RAO/WI on ARMv8-M Mainline) is honoured: if the pre-entry
//! SP is not 8-byte aligned an extra padding word is pushed and the stacked
//! xPSR bit 9 is set so the matching return pops it back (ARMv8-M ARM
//! B3.3.1). Cortex-M4F reset STKALIGN is 1 (r0p1); an SoC that permits
//! STKALIGN=0 must pass that setting into these helpers in a later
//! extension.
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
use super::execute::preflight_words;
use super::profile::MainlineProfile;
use super::state::{CpuState as GenericCpuState, ExecMode};
use essiun_core::bus::{BusAccessKind, BusAccessor, BusError};

/// CONTROL bit 2: FPCA (floating-point context active).
const CONTROL_FPCA_BIT: u8 = 0x04;

/// xPSR bit 9 — stack alignment flag inserted by exception entry when the
/// pre-entry SP was not 8-byte aligned. ARMv8-M ARM B3.3.1 / CCR.STKALIGN.
const XPSR_STKALIGN_BIT: u32 = 1 << 9;

/// FP lazy-save state needed by the CPU-only return path.
pub trait LazyFpContext {
    fn lspact(&self) -> bool;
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
    let fp_active = state.control & CONTROL_FPCA_BIT != 0;
    match (state.mode, state.control & 0x02 != 0, fp_active) {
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
    let fp_active = state.control & CONTROL_FPCA_BIT != 0;
    let lazy = fp_active && lazy_fp;
    let exc_return = exc_return_for(state);

    // Basic 8-word integer frame (low-to-high address):
    //   SP+0:R0, +4:R1, +8:R2, +12:R3, +16:R12, +20:LR, +24:ReturnPC, +28:xPSR
    // The extended frame (FType=0) appends, *above* the integer part
    // (ARMv8-M ARM B3.19 PushStack / FPCAR default = frameptr+0x20):
    //   SP+0x20..+0x5C: S0..S15, SP+0x60: FPSCR, SP+0x64: reserved word
    // for a total of 26 words = 104 bytes. R0 always sits at the lowest
    // (final-SP) address — the FP registers are stacked *higher*, never below
    // the integer frame.
    //
    // ARMv8-M Mainline mandates 8-byte SP alignment at exception entry
    // (CCR.STKALIGN is RAO/WI — ARMv8-M ARM B3.3.1 / B3.5.7). If SP[2] is
    // set we insert a single padding word so the frame is placed at an
    // 8-byte aligned address, and we record this in stacked xPSR[9] so the
    // matching exception_return pops the pad word back. Both 32 and 104 are
    // multiples of 8, so the alignment decision is independent of frame size.
    let base_size: u32 = if fp_active { 104 } else { 32 };
    let needs_padding = (frame_sp & 0x4) != 0;
    let adjustment = if needs_padding {
        base_size + 4
    } else {
        base_size
    };
    let new_sp = frame_sp.wrapping_sub(adjustment);
    // ARMv8-M PushStack: UpdateFPCCR(frameptr + 0x20) — FPCAR is the S0 slot.
    let lazy_area = lazy.then(|| new_sp.wrapping_add(0x20));
    // Words actually written now: the lazy frame only writes R0..xPSR.
    let written_words = if lazy { 8 } else { base_size / 4 };
    let return_pc = state.pc;
    let mut stacked_xpsr = state.xpsr() & !XPSR_STKALIGN_BIT;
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
    // Preflight every frame word so a bus error part-way through the frame
    // writes nothing (STKERR).
    preflight_words(bus, ctx, new_sp, written_words, BusAccessKind::Write).map_err(fail)?;

    let mut words = [0u32; 26];
    words[..8].copy_from_slice(&[
        state.r[0],
        state.r[1],
        state.r[2],
        state.r[3],
        state.read_reg(12),
        state.lr,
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
    }
    for (i, &w) in words[..written_words as usize].iter().enumerate() {
        bus.write32(ctx, new_sp.wrapping_add(4 * i as u32), w)
            .map_err(fail)?;
    }

    // Commit the new stack pointer to whichever bank we just stacked on.
    if on_main {
        state.sp_main = new_sp;
    } else {
        state.sp_process = new_sp;
    }
    commit_handler_entry(state, exception_number, vector, exc_return);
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
) {
    // ARMv8-M ExceptionEntry: ClearExclusiveLocal() — an interrupted
    // LDREX/STREX sequence must fail its store-exclusive and retry.
    state.local_monitor = None;

    // ExceptionTaken: EPSR.IT = 0. The interrupted IT state lives only in
    // the stacked xPSR (restored on return); the handler's first
    // instructions must not be predicated by it.
    state.it_state = 0;

    state.lr = exc_return;

    // The handler runs with no active FP context until it itself touches a
    // VFP instruction; the interrupted context's FP-active state is now
    // recorded purely in EXC_RETURN.FType. ARMv8-M ARM B3.19.
    state.control &= !CONTROL_FPCA_BIT;

    // Branch to the handler; EPSR.T comes from the vector's bit 0.
    state.pc = vector & !1;
    state.epsr_t = vector & 1 != 0;

    // Handler mode: always uses MSP (SPSEL forced to 0 on entry — ARMv8-M B3.3.4).
    state.mode = ExecMode::Handler;
    state.control &= !0x02;
    state.exception_number = exception_number;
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
        state.sp_main = failure.sp;
    } else {
        state.sp_process = failure.sp;
    }
    commit_handler_entry(state, exception_number, vector, failure.exc_return);
}

/// Tail-chain into `exception_number` from a failed exception return
/// (UNSTKERR, fault step F2): no frame is pushed or popped — the frame the
/// return could not read stays where it is and the handler's LR is the
/// same `exc_return`, so a later return retries the same unstacking.
pub fn enter_tail_chained<P: MainlineProfile>(
    state: &mut GenericCpuState<P>,
    exception_number: u16,
    vector: u32,
    exc_return: u32,
) {
    commit_handler_entry(state, exception_number, vector, exc_return);
}

/// Return-from-exception triggered when a BX / POP-PC writes an EXC_RETURN
/// value into PC. Returns `Ok(true)` if the unstacking actually happened
/// (i.e. `exc_return` matched a known pattern). On `Ok(false)` the caller
/// can treat `exc_return` as a normal branch target.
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
) -> Result<bool, BusError> {
    if !is_exc_return(exc_return) {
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
        state.sp_process
    } else {
        state.sp_main
    };

    // Atomic unstacking (fault step F2): preflight and read the whole
    // frame before committing anything, so an UNSTKERR leaves every
    // register, SP and the local monitor as they were.
    let base_size: u32 = if extended { 104 } else { 32 };
    let read_words = if restore_fp { 26 } else { 8 };
    preflight_words(bus, ctx, frame_sp, read_words, BusAccessKind::Read)?;
    let mut words = [0u32; 26];
    for (i, w) in words[..read_words as usize].iter_mut().enumerate() {
        *w = bus.read32(ctx, frame_sp.wrapping_add(4 * i as u32))?;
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
    state.lr = lr;
    state.pc = return_pc & !1;
    state.restore_xpsr(xpsr);

    if lazy_pending {
        lazy_fp.set_lspact(false);
    }
    if restore_fp {
        // Restore S0-S15 from SP+0x20..+0x5C and FPSCR from SP+0x60. S16-S31
        // are callee-saved and were never stacked, so they are intentionally
        // left untouched (the handler "owns" them across the return).
        state.s[..16].copy_from_slice(&words[8..24]);
        // FPSCR reserved bits are RES0 (RAZ/WI), as for VMSR.
        state.fpscr = words[24] & super::softfp::FPSCR_MASK;
    }

    // Reverse the CCR.STKALIGN fixup: if the entry inserted a pad word the
    // stacked xPSR[9] is 1, so add an extra word back on top of the frame to
    // restore the pre-entry SP. ARMv8-M ARM B3.3.4. The base frame size is
    // 104 for the extended frame, 32 for the basic frame.
    let stkalign_pad = if xpsr & XPSR_STKALIGN_BIT != 0 { 4 } else { 0 };
    let new_sp = frame_sp.wrapping_add(base_size).wrapping_add(stkalign_pad);
    if use_psp {
        state.sp_process = new_sp;
    } else {
        state.sp_main = new_sp;
    }

    // CONTROL.FPCA follows EXC_RETURN.FType on return: an extended-frame
    // return re-activates the FP context (so a further VFP use re-stacks),
    // a basic-frame return clears it. ARMv8-M ARM B3.19 (ExceptionReturn).
    if extended {
        state.control |= CONTROL_FPCA_BIT;
    } else {
        state.control &= !CONTROL_FPCA_BIT;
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

    // FAULTMASK auto-clear on exception return: FAULTMASK is cleared on
    // return from every exception except NMI. This function does not know
    // which exception is returning (the active stack lives in the SoC
    // exception controller), so
    // it always clears; the SoC step loop restores FAULTMASK for
    // an NMI return (fault step F3).
    state.faultmask = false;

    Ok(true)
}
