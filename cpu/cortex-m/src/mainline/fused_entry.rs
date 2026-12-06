/// Expand the fused entry once in the SoC crate: rustc exports upstream generic
/// `#[inline(never)]` instances from an rlib. Keep the entry at most `pub(crate)`
/// and its slow paths private so their instances retain internal linkage.
#[macro_export]
#[doc(hidden)]
macro_rules! mainline_fused_entry {
    ($vis:vis) => {
        use $crate::__core::bus::BusAccessor;
        use $crate::mainline::decode::{self, DecodeError, DecodedInsn};
        use $crate::mainline::decode_cache::{DecodeCache, Decoder, Entry, InsnFlags, MASK};
        use $crate::mainline::execute::{
            CpuError as CoreCpuError,
            FusedOutcome as CoreFusedOutcome,
            FusedState as CoreFusedState,
            eval_condition as core_eval_condition,
            execute_cold_body as core_execute_cold_body,
            execute_fp_check as core_execute_fp_check,
            execute_hot_body as core_execute_hot_body,
            execute_insn as core_execute_insn,
            execute_resolved as core_execute_resolved,
            fetch as core_fetch,
            fpu_enabled as core_fpu_enabled,
            in_it_block as core_in_it_block,
            it_advance as core_it_advance,
        };
        use $crate::mainline::fetch_policy::FetchPolicy;
        #[cfg(debug_assertions)]
        use $crate::mainline::execute::{
            IntRegisters as CoreIntRegisters, CONTROL_FPCA as CoreCONTROL_FPCA,
            FPCCR_ADDR as CoreFPCCR_ADDR,
        };
        #[cfg(debug_assertions)]
        use $crate::mainline::fp_regs::fpccr;
        use $crate::mainline::profile::MainlineProfile;
        use $crate::mainline::state::CpuState;
        /// Execute one fetched instruction and return compact flags or a fault marker.
        ///
        /// `INLINE_HOT` is true in the fused loops, which inline the hot body; cold
        /// callers such as the polling-lap proof pass false to use the shared
        /// out-of-line copy. It must not change behaviour.
        #[inline(always)]
        $vis fn execute_one_cached_classified<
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
            fused: &mut CoreFusedState<P>,
        ) -> CoreFusedOutcome {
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
            fused: &mut CoreFusedState<P>,
        ) -> CoreFusedOutcome {
            let hw1 = match first {
                Some(hw) => hw,
                None => match core_fetch(bus, ctx, state.pc()) {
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
                    None => match core_fetch(bus, ctx, addr) {
                        Ok(hw) => hw,
                        Err(e) => return fused.fault(e),
                    },
                }
            } else {
                0
            };
            let entry = match decoder.decode_fetched(slot, hw1, hw2, wide) {
                Ok(entry) => entry,
                Err(e) => return fused.fault(CoreCpuError::DecodeError(e)),
            };
            let outcome = execute_resolved_slow(state, bus, ctx, ports, entry, fused);
            if outcome.is_fault() {
                outcome
            } else {
                CoreFusedOutcome::success(outcome.flags().with_bus_access())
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
            fused: &mut CoreFusedState<P>,
        ) -> CoreFusedOutcome {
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
                Err(error) => return fused.fault(CoreCpuError::DecodeError(error)),
            };
            if resolved.flags.has(InsnFlags::FAST) && !core_in_it_block(state) {
                #[cfg(debug_assertions)]
                let saved = CoreIntRegisters::save(&state.reg);
                #[cfg(debug_assertions)]
                let fp = (state.s, state.fpscr);
                #[cfg(debug_assertions)]
                let monitor = state.local_monitor;
                let result = if INLINE_HOT {
                    core_execute_hot_body(state, bus, ctx, ports, &resolved.insn)
                } else {
                    core_execute_insn(state, bus, ctx, ports, &resolved.insn)
                };
                #[cfg(debug_assertions)]
                {
                    debug_assert_eq!((state.s, state.fpscr), fp);
                    if result.is_err() {
                        debug_assert!(CoreIntRegisters::save(&state.reg) == saved);
                        debug_assert_eq!(state.local_monitor, monitor);
                    } else if !$crate::mainline::decode_cache::sp_checked_in_body(&resolved.insn) {
                        debug_assert_eq!(state.sp_main(), saved.sp_main());
                        debug_assert_eq!(state.sp_process(), saved.sp_process());
                    }
                }
                let advanced = match result {
                    Ok(advanced) => advanced,
                    Err(error) => return fused.fault(error),
                };
                if advanced {
                    let value = state.pc().wrapping_add(u32::from(resolved.width)); state.set_pc(value);
                }
                return CoreFusedOutcome::success(resolved.flags);
            }
            execute_resolved_slow(state, bus, ctx, ports, resolved, fused)
        }

        #[inline(always)]
        fn execute_fast_vfp<Ctx, B: BusAccessor<Ctx>, P: MainlineProfile>(
            state: &mut CpuState<P>,
            bus: &mut B,
            ctx: &Ctx,
            ports: &mut P::Ports<'_>,
            insn: &DecodedInsn,
            fp_ready: bool,
        ) -> Result<bool, CoreCpuError<P>> {
            if fp_ready {
                #[cfg(debug_assertions)]
                {
                    debug_assert!(core_fpu_enabled(state, bus, ctx));
                    let fpccr = bus.read_sysreg32(ctx, CoreFPCCR_ADDR).unwrap_or(fpccr::ASPEN);
                    debug_assert_eq!(fpccr & fpccr::LSPACT, 0);
                    debug_assert!(state.control() & CoreCONTROL_FPCA != 0 || fpccr & fpccr::ASPEN == 0);
                }
            } else {
                if !core_fpu_enabled(state, bus, ctx) {
                    return Err(CoreCpuError::NoCoprocessor);
                }
                core_execute_fp_check(state, bus, ctx)?;
            }
            core_execute_cold_body(state, bus, ctx, ports, insn)
        }

        #[inline(never)]
        fn execute_resolved_slow<Ctx, B: BusAccessor<Ctx>, P: MainlineProfile>(
            state: &mut CpuState<P>,
            bus: &mut B,
            ctx: &Ctx,
            ports: &mut P::Ports<'_>,
            resolved: &Entry,
            fused: &mut CoreFusedState<P>,
        ) -> CoreFusedOutcome {
            let was_in_it = core_in_it_block(state);
            let fast_vfp = resolved.flags.has(InsnFlags::FAST_VFP)
                && (fused.fp_ready || !resolved.flags.fp_ready_commit());
            if fast_vfp && !was_in_it {
                let advanced =
                    match execute_fast_vfp(state, bus, ctx, ports, &resolved.insn, fused.fp_ready) {
                        Ok(advanced) => advanced,
                        Err(error) => return fused.fault(error),
                    };
                if advanced {
                    let value = state.pc().wrapping_add(u32::from(resolved.width)); state.set_pc(value);
                }
                fused.fp_ready = true;
                return CoreFusedOutcome::success(resolved.flags);
            }
            if was_in_it && (resolved.flags.has(InsnFlags::FAST) || fast_vfp) {
                return execute_fast_in_it(state, bus, ctx, ports, resolved, fused);
            }
            let executes = !was_in_it
                || resolved.flags.has(InsnFlags::IT)
                || core_eval_condition((state.it_state >> 4) & 0xf, &state.apsr);
            let result = core_execute_resolved(state, bus, ctx, ports, resolved);
            if executes && result.as_ref().is_ok_and(|f| f.has(InsnFlags::VFP)) {
                fused.fp_ready = true;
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
            fused: &mut CoreFusedState<P>,
        ) -> CoreFusedOutcome {
            let is_it = resolved.flags.has(InsnFlags::IT);
            if !is_it && !core_eval_condition((state.it_state >> 4) & 0xf, &state.apsr) {
                let value = state.pc().wrapping_add(u32::from(resolved.width)); state.set_pc(value);
                core_it_advance(state);
                return CoreFusedOutcome::success(resolved.flags);
            }
            #[cfg(debug_assertions)]
            let saved = CoreIntRegisters::save(&state.reg);
            #[cfg(debug_assertions)]
            let saved_fp = (state.s, state.fpscr);
            #[cfg(debug_assertions)]
            let saved_monitor = state.local_monitor;
            let result = if resolved.flags.has(InsnFlags::FAST_VFP) {
                execute_fast_vfp(state, bus, ctx, ports, &resolved.insn, fused.fp_ready)
            } else {
                core_execute_insn(state, bus, ctx, ports, &resolved.insn)
            };
            #[cfg(debug_assertions)]
            {
                if result.is_err() {
                    debug_assert!(CoreIntRegisters::save(&state.reg) == saved);
                    debug_assert_eq!((state.s, state.fpscr), saved_fp);
                    debug_assert_eq!(state.local_monitor, saved_monitor);
                } else {
                    if !$crate::mainline::decode_cache::sp_checked_in_body(&resolved.insn) {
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
                let value = state.pc().wrapping_add(u32::from(resolved.width)); state.set_pc(value);
            }
            if !is_it {
                core_it_advance(state);
            }
            if resolved.flags.has(InsnFlags::VFP) {
                fused.fp_ready = true;
            }
            CoreFusedOutcome::success(resolved.flags)
        }

            #[inline(always)]
            fn resolve_word<P: MainlineProfile>(cache: &mut DecodeCache<P>, pc: u32, word: u32) -> Result<&Entry, DecodeError> {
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

    };
}
