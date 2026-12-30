//! Shared fused-loop entry for the Mainline core.
//!
//! The SoC crates inline `execute_one_cached_classified` into their fused
//! loops. Every `#[inline(never)]` function here becomes an upstream generic
//! instance exported from the SoC crate, so those slow paths must stay rare:
//! a hot instruction class belongs in the inlined arms, not behind them.
//! rustc places upstream instances in the SoC codegen unit by symbol name, so
//! the fused loop's code does not depend on the definition order in this
//! file. That rests on rustc's ordering, not on this crate: re-run the
//! reorder and rename probes when the toolchain changes (DESIGN.md §10.13).

use super::FpExtension;
use super::decode::{self, DecodeError, DecodedInsn};
use super::decode_cache::{DecodeCache, Decoder, Entry, InsnFlags, MASK};
use super::execute::{
    CpuError, FusedOutcome, FusedState, eval_condition, execute_fp_check, execute_hot_body,
    execute_insn, execute_resolved, execute_vfp_body, fetch, fpu_enabled, in_it_block, it_advance,
};
#[cfg(debug_assertions)]
use super::execute::{FPCCR_ADDR, IntRegisters, fp_context_mask};
use super::fetch_policy::FetchPolicy;
#[cfg(debug_assertions)]
use super::fp_regs::fpccr;
use super::profile::MainlineProfile;
use super::state::CpuState;
use mimop_core::bus::BusAccessor;
/// Execute one fetched instruction and return compact flags or a fault marker.
///
/// `INLINE_HOT` is true in the fused loops, which inline the hot body; cold
/// callers such as the polling-lap proof pass false to use the shared
/// out-of-line copy. It must not change behaviour.
#[inline(always)]
pub fn execute_one_cached_classified<
    const INLINE_HOT: bool,
    Ctx,
    B: BusAccessor<Ctx>,
    P: MainlineProfile,
>(
    state: &mut CpuState<P>,
    bus: &mut B,
    ctx: &Ctx,
    ports: &mut P::Ports<'_>,
    cache: &mut DecodeCache<P>,
    fast_fetch: &mut impl FetchPolicy<Ctx, B>,
    fused: &mut FusedState<P>,
) -> FusedOutcome {
    execute_one_fused::<INLINE_HOT, _, _, P>(state, bus, ctx, ports, cache, fast_fetch, fused)
}

/// A fetch outside side-effect-free memory may itself read a peripheral. Keep
/// this case out of the fused hot path, and include its effects at retirement.
#[inline(never)]
fn execute_checked_fetch<Ctx, B: BusAccessor<Ctx>, D: Decoder, P: MainlineProfile>(
    state: &mut CpuState<P>,
    bus: &mut B,
    ctx: &Ctx,
    ports: &mut P::Ports<'_>,
    decoder: &mut D,
    slot: D::Slot,
    first: Option<u16>,
    fused: &mut FusedState<P>,
) -> FusedOutcome {
    let hw1 = match first {
        Some(hw) => hw,
        None => match fetch(bus, ctx, state.pc()) {
            Ok(hw) => hw,
            Err(e) => return fused.fault(e),
        },
    };
    let wide = decode::is_32bit_prefix(hw1);
    let hw2 = if wide {
        let addr = state.pc().wrapping_add(2);
        // When only hw2 missed, its fast fetch has already been tried.
        let fast = if first.is_none() {
            bus.fetch16_fast(ctx, addr)
        } else {
            None
        };
        match fast {
            Some(hw) => hw,
            None => match fetch(bus, ctx, addr) {
                Ok(hw) => hw,
                Err(e) => return fused.fault(e),
            },
        }
    } else {
        0
    };
    let entry = match decoder.decode_fetched(slot, hw1, hw2, wide) {
        Ok(entry) => entry,
        Err(e) => return fused.fault(CpuError::DecodeError(e)),
    };
    let outcome = execute_resolved_slow(state, bus, ctx, ports, entry, fused);
    if outcome.is_fault() {
        outcome
    } else {
        FusedOutcome::success(outcome.flags().with_bus_access())
    }
}

/// Fused fetch/decode path. Errors stay in the caller-owned slot; only the
/// small outcome joins the hot and cold execution paths.
#[inline(always)]
fn execute_one_fused<const INLINE_HOT: bool, Ctx, B: BusAccessor<Ctx>, P: MainlineProfile>(
    state: &mut CpuState<P>,
    bus: &mut B,
    ctx: &Ctx,
    ports: &mut P::Ports<'_>,
    decoder: &mut DecodeCache<P>,
    fast_fetch: &mut impl FetchPolicy<Ctx, B>,
    fused: &mut FusedState<P>,
) -> FusedOutcome {
    debug_assert!(state.epsr_t);
    let decoded = if let Some(word) = fast_fetch.word(bus, ctx, state.pc()) {
        resolve_word(decoder, state.pc(), word)
    } else {
        let slot = decoder.peek(state.pc());
        let hw1 = match fast_fetch.halfword(bus, ctx, state.pc()) {
            Some(value) => value,
            None => {
                return execute_checked_fetch(state, bus, ctx, ports, decoder, slot, None, fused);
            }
        };
        let wide = decode::is_32bit_prefix(hw1);
        let hw2 = if wide {
            let addr = state.pc().wrapping_add(2);
            match fast_fetch.halfword(bus, ctx, addr) {
                Some(value) => value,
                None => {
                    return execute_checked_fetch(
                        state,
                        bus,
                        ctx,
                        ports,
                        decoder,
                        slot,
                        Some(hw1),
                        fused,
                    );
                }
            }
        } else {
            0
        };
        Decoder::decode_fetched(decoder, slot, hw1, hw2, wide)
    };
    let resolved = match decoded {
        Ok(resolved) => resolved,
        Err(error) => return fused.fault(CpuError::DecodeError(error)),
    };
    if resolved.flags.has(InsnFlags::FAST) && !in_it_block(state) {
        #[cfg(debug_assertions)]
        let saved = IntRegisters::save(&state.reg);
        #[cfg(debug_assertions)]
        let fp = (state.s, state.fpscr);
        #[cfg(debug_assertions)]
        let monitor = state.local_monitor;
        let result = if INLINE_HOT {
            execute_hot_body::<true, _, _, _>(state, bus, ctx, ports, &resolved.insn)
        } else {
            execute_insn(state, bus, ctx, ports, &resolved.insn)
        };
        #[cfg(debug_assertions)]
        {
            debug_assert_eq!((state.s, state.fpscr), fp);
            if result.is_err() {
                debug_assert!(IntRegisters::save(&state.reg) == saved);
                debug_assert_eq!(state.local_monitor, monitor);
            } else if !super::decode_cache::sp_checked_in_body(&resolved.insn) {
                debug_assert_eq!(state.sp_main(), saved.sp_main());
                debug_assert_eq!(state.sp_process(), saved.sp_process());
            }
        }
        let advanced = match result {
            Ok(advanced) => advanced,
            Err(error) => return fused.fault(error),
        };
        if advanced {
            let value = state.pc().wrapping_add(u32::from(resolved.width));
            state.set_pc(value);
        }
        return FusedOutcome::success(resolved.flags);
    }
    // The slow paths are exported instances in the SoC crate and must stay
    // rare; once the FP gate has passed in this window, FAST_VFP needs only
    // its out-of-line body (DESIGN.md §10.13).
    if resolved.flags.has(InsnFlags::FAST_VFP) && fused.fp_ready && !in_it_block(state) {
        let advanced = match execute_ready_vfp(state, bus, ctx, ports, &resolved.insn) {
            Ok(advanced) => advanced,
            Err(error) => return fused.fault(error),
        };
        if advanced {
            let value = state.pc().wrapping_add(u32::from(resolved.width));
            state.set_pc(value);
        }
        return FusedOutcome::success(resolved.flags);
    }
    execute_resolved_slow(state, bus, ctx, ports, resolved, fused)
}

#[inline(always)]
fn execute_ready_vfp<Ctx, B: BusAccessor<Ctx>, P: MainlineProfile>(
    state: &mut CpuState<P>,
    bus: &mut B,
    ctx: &Ctx,
    ports: &mut P::Ports<'_>,
    insn: &DecodedInsn,
) -> Result<bool, CpuError<P>> {
    #[cfg(debug_assertions)]
    {
        debug_assert!(fpu_enabled(state, bus, ctx));
        let fpccr = bus.read_sysreg32(ctx, FPCCR_ADDR).unwrap_or(fpccr::ASPEN);
        debug_assert_eq!(fpccr & fpccr::LSPACT, 0);
        debug_assert!(
            state.control() & fp_context_mask::<P>() == fp_context_mask::<P>()
                || fpccr & fpccr::ASPEN == 0
        );
    }
    execute_vfp_body(state, bus, ctx, ports, insn)
}

#[inline(always)]
fn execute_fast_vfp<Ctx, B: BusAccessor<Ctx>, P: MainlineProfile>(
    state: &mut CpuState<P>,
    bus: &mut B,
    ctx: &Ctx,
    ports: &mut P::Ports<'_>,
    insn: &DecodedInsn,
    fp_ready: bool,
) -> Result<bool, CpuError<P>> {
    if fp_ready {
        return execute_ready_vfp(state, bus, ctx, ports, insn);
    }
    if !fpu_enabled(state, bus, ctx) {
        return Err(CpuError::NoCoprocessor);
    }
    execute_fp_check(state, bus, ctx)?;
    execute_vfp_body(state, bus, ctx, ports, insn)
}

#[inline(never)]
fn execute_resolved_slow<Ctx, B: BusAccessor<Ctx>, P: MainlineProfile>(
    state: &mut CpuState<P>,
    bus: &mut B,
    ctx: &Ctx,
    ports: &mut P::Ports<'_>,
    resolved: &Entry,
    fused: &mut FusedState<P>,
) -> FusedOutcome {
    let was_in_it = in_it_block(state);
    let fast_vfp = resolved.flags.has(InsnFlags::FAST_VFP)
        && (fused.fp_ready || !resolved.flags.fp_ready_commit());
    if fast_vfp && !was_in_it {
        let advanced =
            match execute_fast_vfp(state, bus, ctx, ports, &resolved.insn, fused.fp_ready) {
                Ok(advanced) => advanced,
                Err(error) => return fused.fault(error),
            };
        if advanced {
            let value = state.pc().wrapping_add(u32::from(resolved.width));
            state.set_pc(value);
        }
        fused.fp_ready = P::FPU != FpExtension::None;
        return FusedOutcome::success(resolved.flags);
    }
    if was_in_it && (resolved.flags.has(InsnFlags::FAST) || fast_vfp) {
        return execute_fast_in_it(state, bus, ctx, ports, resolved, fused);
    }
    let executes = !was_in_it
        || resolved.flags.has(InsnFlags::IT)
        || eval_condition((state.it_state >> 4) & 0xf, &state.apsr);
    let result = execute_resolved(state, bus, ctx, ports, resolved);
    if executes && matches!(resolved.insn, DecodedInsn::Vlazy { .. }) {
        fused.fp_ready = false;
    } else if executes && result.as_ref().is_ok_and(|f| f.has(InsnFlags::VFP)) {
        fused.fp_ready = P::FPU != FpExtension::None;
    }
    fused.record_result(result)
}

#[inline(never)]
fn execute_fast_in_it<Ctx, B: BusAccessor<Ctx>, P: MainlineProfile>(
    state: &mut CpuState<P>,
    bus: &mut B,
    ctx: &Ctx,
    ports: &mut P::Ports<'_>,
    resolved: &Entry,
    fused: &mut FusedState<P>,
) -> FusedOutcome {
    let is_it = resolved.flags.has(InsnFlags::IT);
    if !is_it && !eval_condition((state.it_state >> 4) & 0xf, &state.apsr) {
        let value = state.pc().wrapping_add(u32::from(resolved.width));
        state.set_pc(value);
        it_advance(state);
        return FusedOutcome::success(resolved.flags);
    }
    #[cfg(debug_assertions)]
    let saved = IntRegisters::save(&state.reg);
    #[cfg(debug_assertions)]
    let saved_fp = (state.s, state.fpscr);
    #[cfg(debug_assertions)]
    let saved_monitor = state.local_monitor;
    let result = if resolved.flags.has(InsnFlags::FAST_VFP) {
        execute_fast_vfp(state, bus, ctx, ports, &resolved.insn, fused.fp_ready)
    } else {
        execute_insn(state, bus, ctx, ports, &resolved.insn)
    };
    #[cfg(debug_assertions)]
    {
        if result.is_err() {
            debug_assert!(IntRegisters::save(&state.reg) == saved);
            debug_assert_eq!((state.s, state.fpscr), saved_fp);
            debug_assert_eq!(state.local_monitor, saved_monitor);
        } else {
            if !super::decode_cache::sp_checked_in_body(&resolved.insn) {
                debug_assert_eq!(state.sp_main(), saved.sp_main());
                debug_assert_eq!(state.sp_process(), saved.sp_process());
            }
            debug_assert!(resolved.flags.has(InsnFlags::VFP) || (state.s, state.fpscr) == saved_fp);
        }
    }
    let advanced = match result {
        Ok(advanced) => advanced,
        Err(error) => return fused.fault(error),
    };
    if advanced {
        let value = state.pc().wrapping_add(u32::from(resolved.width));
        state.set_pc(value);
    }
    if !is_it {
        it_advance(state);
    }
    if resolved.flags.has(InsnFlags::VFP) {
        fused.fp_ready = P::FPU != FpExtension::None;
    }
    FusedOutcome::success(resolved.flags)
}

#[inline(always)]
fn resolve_word<P: MainlineProfile>(
    cache: &mut DecodeCache<P>,
    pc: u32,
    word: u32,
) -> Result<&Entry, DecodeError> {
    let entry = &mut cache.entries[((pc >> 1) as usize) & MASK];
    if word & entry.mask == entry.tag {
        return Ok(entry);
    }
    fill_word::<P>(entry, word)
}

#[cold]
#[inline(never)]
fn fill_word<P: MainlineProfile>(entry: &mut Entry, word: u32) -> Result<&Entry, DecodeError> {
    let hw1 = word as u16;
    let hw2 = decode::is_32bit_prefix(hw1).then_some((word >> 16) as u16);
    DecodeCache::<P>::fill(entry, hw1, hw2)
}

#[cfg(test)]
pub(crate) fn resolve_word_for_test<P: MainlineProfile>(
    cache: &mut DecodeCache<P>,
    pc: u32,
    word: u32,
) -> Result<&Entry, DecodeError> {
    resolve_word(cache, pc, word)
}
