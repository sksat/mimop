//! Executors for the Thumb-32 integer ISA completion (Phase R-4); see
//! `decode_int.rs` for the decode side. Semantics follow the ARMv8-M ARM
//! (DDI0553) pseudocode of each instruction.
//!
//! Exclusive monitor model: each core has a *local* monitor
//! ([`CpuState::local_monitor`]) holding the address + size of the last
//! load-exclusive. A store-exclusive succeeds only on an exact tag match
//! (the ARM ARM leaves a mismatching address IMPLEMENTATION DEFINED; the
//! exact match is the strict choice), and always leaves the monitor Open.
//! CLREX and exception entry/return clear it. The load-exclusive goes to the
//! bus as an exclusive read ([`BusAccessor::read_exclusive`]); a
//! store-exclusive whose local check passes goes out as an exclusive write
//! ([`BusAccessor::write_exclusive`]) and succeeds only if the bus fabric
//! reports success too. The SoC exclusive monitor snoops other
//! masters' writes; a local-check failure never reaches the bus.

use super::profile::MainlineProfile;
use essiun_core::bus::{AccessWidth, BusAccessKind, BusAccessor, BusError};

use super::decode::{AccessSize, DecodedInsn, ExtendOp, LongMulOp, MulOp, ReverseOp, ShiftType};
use super::execute::{
    CpuError, apply_shift_c, bx_write_pc, check_interworking_target, check_sp_limit, eval_hint,
    preflight_words, read16_any, ror_c,
};
use super::state::{CpuState, ExclusiveTag};

#[inline(always)]
pub(super) fn execute_hot<Ctx, B: BusAccessor<Ctx>, P: MainlineProfile>(
    state: &mut CpuState<P>,
    bus: &mut B,
    ctx: &Ctx,
    insn: &DecodedInsn,
) -> Result<bool, CpuError<P>> {
    match *insn {
        DecodedInsn::MulW { op, rd, rn, rm, ra } => {
            let product = state.read_reg(rn).wrapping_mul(state.read_reg(rm));
            let result = match op {
                MulOp::Mul => product,
                MulOp::Mla => state.read_reg(ra).wrapping_add(product),
                MulOp::Mls => state.read_reg(ra).wrapping_sub(product),
            };
            state.write_reg(rd, result);
            Ok(true)
        }

        DecodedInsn::LoadStoreDual {
            load,
            rt,
            rt2,
            rn,
            imm,
            index,
            wback,
        } => {
            let base = state.read_reg(rn);
            let offset_addr = base.wrapping_add(imm as u32);
            let addr = if index { offset_addr } else { base };
            // LDRD/STRD need word alignment even with CCR.UNALIGN_TRP = 0
            // (UNALIGNED otherwise); both words are preflighted so a fault
            // on the second leaves no partial store.
            if wback && rn == 13 {
                check_sp_limit(state, bus, ctx, state.sp_is_main(), offset_addr)?;
            }
            let kind = if load {
                BusAccessKind::Read
            } else {
                BusAccessKind::Write
            };
            preflight_words(bus, ctx, addr, 2, kind)?;
            if load {
                let v1 = bus.read32(ctx, addr)?;
                let v2 = bus.read32(ctx, addr.wrapping_add(4))?;
                state.write_reg(rt, v1);
                state.write_reg(rt2, v2);
            } else {
                bus.write32(ctx, addr, state.read_reg(rt))?;
                bus.write32(ctx, addr.wrapping_add(4), state.read_reg(rt2))?;
            }
            if wback {
                state.write_reg(rn, offset_addr);
            }
            Ok(true)
        }

        _ => unreachable!("expected MulW or LoadStoreDual"),
    }
}

/// Execute one of the R-4 integer instructions. Returns `true` when the PC
/// should advance by the instruction width (same contract as
/// `execute_insn`).
pub(super) fn execute<Ctx, B: BusAccessor<Ctx>, P: MainlineProfile>(
    state: &mut CpuState<P>,
    bus: &mut B,
    ctx: &Ctx,
    insn: &DecodedInsn,
) -> Result<bool, CpuError<P>> {
    match *insn {
        DecodedInsn::ShiftRegW {
            shift_type,
            rd,
            rn,
            rm,
            setflags,
        } => {
            let amount = state.read_reg(rm) & 0xFF;
            let (result, carry) =
                apply_shift_c(shift_type, state.read_reg(rn), amount, state.apsr.c);
            state.write_reg(rd, result);
            if setflags {
                state.apsr.update_nz(result);
                state.apsr.c = carry;
            }
            Ok(true)
        }

        DecodedInsn::ExtendW {
            op,
            rd,
            rn,
            rm,
            rotation,
        } => {
            let (rotated, _) = ror_c(state.read_reg(rm), rotation as u32, false);
            let ext = match op {
                ExtendOp::Sxtb => rotated as u8 as i8 as i32 as u32,
                ExtendOp::Sxth => rotated as u16 as i16 as i32 as u32,
                ExtendOp::Uxtb => rotated & 0xFF,
                ExtendOp::Uxth => rotated & 0xFFFF,
            };
            let result = match rn {
                Some(rn) => state.read_reg(rn).wrapping_add(ext),
                None => ext,
            };
            state.write_reg(rd, result);
            Ok(true)
        }

        DecodedInsn::ReverseW { op, rd, rm } => {
            let v = state.read_reg(rm);
            let result = match op {
                ReverseOp::Rev => v.swap_bytes(),
                ReverseOp::Rev16 => ((v & 0x00FF_00FF) << 8) | ((v >> 8) & 0x00FF_00FF),
                ReverseOp::Revsh => (v as u16).swap_bytes() as i16 as i32 as u32,
            };
            state.write_reg(rd, result);
            Ok(true)
        }

        DecodedInsn::MulW { .. } | DecodedInsn::LoadStoreDual { .. } => {
            execute_hot(state, bus, ctx, insn)
        }

        DecodedInsn::LongMul {
            op,
            rdlo,
            rdhi,
            rn,
            rm,
        } => {
            let n = state.read_reg(rn);
            let m = state.read_reg(rm);
            let lo = state.read_reg(rdlo) as u64;
            let hi = state.read_reg(rdhi) as u64;
            let acc = (hi << 32) | lo;
            let result: u64 = match op {
                LongMulOp::Umull => n as u64 * m as u64,
                LongMulOp::Smull => (n as i32 as i64 * m as i32 as i64) as u64,
                LongMulOp::Umlal => (n as u64 * m as u64).wrapping_add(acc),
                LongMulOp::Smlal => ((n as i32 as i64 * m as i32 as i64) as u64).wrapping_add(acc),
                // (2^32-1)^2 + 2*(2^32-1) = 2^64-1: never overflows.
                LongMulOp::Umaal => n as u64 * m as u64 + hi + lo,
            };
            state.write_reg(rdlo, result as u32);
            state.write_reg(rdhi, (result >> 32) as u32);
            Ok(true)
        }

        DecodedInsn::LdmW {
            rn,
            register_list,
            wback,
            decrement_before,
        } => {
            let base = state.read_reg(rn);
            let span = 4 * register_list.count_ones();
            let (mut addr, new_base) = if decrement_before {
                (base.wrapping_sub(span), base.wrapping_sub(span))
            } else {
                (base, base.wrapping_add(span))
            };
            // Preflight every word (alignment + bus), then load every word
            // and validate the PC target before committing anything: an
            // INVSTATE (PC bit 0 = 0), UNALIGNED or bus fault leaves the
            // registers and the base untouched and consumes no read side
            // effect (the LDM does not retire). An SP writeback below the
            // stack limit is a STKOF raised before any read.
            if wback && rn == 13 {
                check_sp_limit(state, bus, ctx, state.sp_is_main(), new_base)?;
            }
            preflight_words(
                bus,
                ctx,
                addr,
                register_list.count_ones(),
                BusAccessKind::Read,
            )?;
            let mut values = [0u32; 15];
            for (i, slot) in values.iter_mut().enumerate() {
                if register_list & (1 << i) != 0 {
                    *slot = bus.read32(ctx, addr)?;
                    addr = addr.wrapping_add(4);
                }
            }
            let new_pc = if register_list & 0x8000 != 0 {
                let value = bus.read32(ctx, addr)?;
                check_interworking_target(state, value)?;
                Some(value)
            } else {
                None
            };
            for (i, &value) in values.iter().enumerate() {
                if register_list & (1 << i) != 0 {
                    state.write_reg(i as u8, value);
                }
            }
            // The decoder refuses writeback with Rn in the list, so the
            // writeback never clobbers a loaded value.
            if wback {
                state.write_reg(rn, new_base);
            }
            match new_pc {
                Some(value) => {
                    bx_write_pc(state, value)?;
                    Ok(false)
                }
                None => Ok(true),
            }
        }

        DecodedInsn::StmW {
            rn,
            register_list,
            wback,
            decrement_before,
        } => {
            let base = state.read_reg(rn);
            let span = 4 * register_list.count_ones();
            let (mut addr, new_base) = if decrement_before {
                (base.wrapping_sub(span), base.wrapping_sub(span))
            } else {
                (base, base.wrapping_add(span))
            };
            // PUSH.W / STMDB SP!: a new SP below the stack limit stores
            // nothing (STKOF); then every word is preflighted so a later
            // bus fault leaves no partial store.
            if wback && rn == 13 {
                check_sp_limit(state, bus, ctx, state.sp_is_main(), new_base)?;
            }
            preflight_words(
                bus,
                ctx,
                addr,
                register_list.count_ones(),
                BusAccessKind::Write,
            )?;
            for i in 0..15u8 {
                if register_list & (1 << i) != 0 {
                    bus.write32(ctx, addr, state.read_reg(i))?;
                    addr = addr.wrapping_add(4);
                }
            }
            if wback {
                state.write_reg(rn, new_base);
            }
            Ok(true)
        }

        DecodedInsn::LdrdLiteral { rt, rt2, imm } => {
            let addr = state.literal_base_pc().wrapping_add(imm as u32);
            preflight_words(bus, ctx, addr, 2, BusAccessKind::Read)?;
            let v1 = bus.read32(ctx, addr)?;
            let v2 = bus.read32(ctx, addr.wrapping_add(4))?;
            state.write_reg(rt, v1);
            state.write_reg(rt2, v2);
            Ok(true)
        }

        DecodedInsn::LoadExclusive {
            size, rt, rn, imm, ..
        } => {
            let addr = state.read_reg(rn).wrapping_add(imm as u32);
            check_mema_alignment(size, addr)?;
            let value = bus.read_exclusive(ctx, addr, access_width(size))?;
            state.local_monitor = Some(ExclusiveTag {
                addr,
                size: size.bytes() as u8,
            });
            state.write_reg(rt, value);
            Ok(true)
        }

        DecodedInsn::StoreExclusive {
            size,
            rd,
            rt,
            rn,
            imm,
            ..
        } => {
            let addr = state.read_reg(rn).wrapping_add(imm as u32);
            let tag = ExclusiveTag {
                addr,
                size: size.bytes() as u8,
            };
            // Alignment is checked before the monitor (an unaligned
            // store-exclusive faults whatever the monitor state).
            check_mema_alignment(size, addr)?;
            let local_pass = state.local_monitor == Some(tag);
            state.local_monitor = None;
            // Only a locally-passing store-exclusive is issued on the bus;
            // the global monitor then decides (and may shoot it down).
            let pass = local_pass
                && bus.write_exclusive(ctx, addr, access_width(size), state.read_reg(rt))?;
            state.write_reg(rd, if pass { 0 } else { 1 });
            Ok(true)
        }

        DecodedInsn::LoadAcquire { size, rt, rn } => {
            let addr = state.read_reg(rn);
            let value = load_sized(bus, ctx, size, addr)?;
            state.write_reg(rt, value);
            Ok(true)
        }

        DecodedInsn::StoreRelease { size, rt, rn } => {
            let addr = state.read_reg(rn);
            store_sized(bus, ctx, size, addr, state.read_reg(rt))?;
            Ok(true)
        }

        DecodedInsn::Clrex => {
            state.local_monitor = None;
            Ok(true)
        }

        DecodedInsn::TableBranch { half, rn, rm } => {
            // Rn = PC reads the architectural PC (this instruction + 4).
            let base = if rn == 15 {
                state.architectural_pc()
            } else {
                state.read_reg(rn)
            };
            let index = state.read_reg(rm);
            // TBH reads with MemU (unaligned permitted, CCR.UNALIGN_TRP = 0).
            let entry = if half {
                read16_any(bus, ctx, base.wrapping_add(index << 1))? as u32
            } else {
                bus.read8(ctx, base.wrapping_add(index))? as u32
            };
            let value = state.architectural_pc().wrapping_add(entry * 2);
            state.set_pc(value);
            Ok(false)
        }

        DecodedInsn::Tt {
            rd,
            rn,
            alt,
            unpriv,
        } => {
            let address = state.read_reg(rn);
            let resp = bus
                .tt_attribution(
                    ctx,
                    address,
                    alt,
                    unpriv,
                    super::coproc_access::is_privileged(state),
                )
                .unwrap_or_else(|| tt_response(state, address, alt, unpriv));
            state.write_reg(rd, resp);
            Ok(true)
        }

        DecodedInsn::HintW { op } => {
            eval_hint(state, op);
            Ok(true)
        }

        DecodedInsn::Ssat {
            rd,
            rn,
            sat,
            shift_type,
            shift_amount,
        } => {
            let operand = shifted(state, rn, shift_type, shift_amount) as i32 as i64;
            let max = (1i64 << (sat - 1)) - 1;
            let min = -(1i64 << (sat - 1));
            let result = operand.clamp(min, max);
            if result != operand {
                state.apsr.q = true;
            }
            state.write_reg(rd, result as i32 as u32);
            Ok(true)
        }

        DecodedInsn::Usat {
            rd,
            rn,
            sat,
            shift_type,
            shift_amount,
        } => {
            let operand = shifted(state, rn, shift_type, shift_amount) as i32 as i64;
            let max = (1i64 << sat) - 1;
            let result = operand.clamp(0, max);
            if result != operand {
                state.apsr.q = true;
            }
            state.write_reg(rd, result as u32);
            Ok(true)
        }

        _ => unreachable!("execute_int::execute called with {insn:?}"),
    }
}

/// `Shift(R[n], type, amount, APSR.C)` (carry discarded).
fn shifted<P: MainlineProfile>(
    state: &CpuState<P>,
    rn: u8,
    shift_type: ShiftType,
    amount: u8,
) -> u32 {
    apply_shift_c(shift_type, state.read_reg(rn), amount as u32, state.apsr.c).0
}

/// TT_RESP for an emulator without an MPU (MPU_TYPE.DREGION = 0) or a
/// modelled Security Extension (SAU/IDAU):
///
/// * MREGION = 0, MRVALID = 0 (no MPU region can match);
/// * R (bit 18) / RW (bit 19): the ARM ARM `TTResp()` computes access
///   permissions only when the PE is privileged or A = 1, otherwise they
///   read 0. With no MPU the default memory map decides: every address is
///   readable and writable, except the PPB (0xE000_0000..0xE010_0000),
///   which is privileged-only. The query is unprivileged for TTT/TTAT
///   (forced) or when the PE itself is unprivileged (TTA), so the PPB then
///   reports R = RW = 0. Execute-never is not a TT permission;
/// * S, SREGION, SRVALID, IREGION, IRVALID, NSR, NSRW = 0.
///
/// TTA/TTAT are architecturally UNDEFINED without the Security Extension
/// (and Secure-only with it). This emulator models neither SAU nor
/// security states, so A is accepted and
/// only affects the privilege gate above (never halts).
fn tt_response<P: MainlineProfile>(
    state: &CpuState<P>,
    address: u32,
    alt: bool,
    unpriv: bool,
) -> u32 {
    const R: u32 = 1 << 18;
    const RW: u32 = 1 << 19;
    let privileged = super::coproc_access::is_privileged(state);
    if !alt && !privileged {
        return 0;
    }
    let query_privileged = privileged && !unpriv;
    let ppb = (0xE000_0000..0xE010_0000).contains(&address);
    if ppb && !query_privileged { 0 } else { R | RW }
}

/// MemA alignment for the exclusive / acquire-release families: an
/// unaligned address is UsageFault UNALIGNED whatever CCR.UNALIGN_TRP says.
/// Checked by the executor rather than left to the bus, because
/// `SystemBus` routes an unaligned access to an MMIO window without an
/// alignment error.
fn check_mema_alignment<P: MainlineProfile>(
    size: AccessSize,
    addr: u32,
) -> Result<(), CpuError<P>> {
    if addr.is_multiple_of(size.bytes()) {
        return Ok(());
    }
    Err(CpuError::BusError(BusError::Alignment {
        address: addr,
        width: access_width(size),
    }))
}

fn access_width(size: AccessSize) -> AccessWidth {
    match size {
        AccessSize::Byte => AccessWidth::Byte,
        AccessSize::Half => AccessWidth::HalfWord,
        AccessSize::Word => AccessWidth::Word,
    }
}

/// MemA load (LDREX* / LDA*): alignment-checked before any bus access.
fn load_sized<Ctx, B: BusAccessor<Ctx>, P: MainlineProfile>(
    bus: &mut B,
    ctx: &Ctx,
    size: AccessSize,
    addr: u32,
) -> Result<u32, CpuError<P>> {
    check_mema_alignment(size, addr)?;
    Ok(match size {
        AccessSize::Byte => bus.read8(ctx, addr)? as u32,
        AccessSize::Half => bus.read16(ctx, addr)? as u32,
        AccessSize::Word => bus.read32(ctx, addr)?,
    })
}

/// MemA store (STREX* / STL*): alignment-checked before any bus access.
fn store_sized<Ctx, B: BusAccessor<Ctx>, P: MainlineProfile>(
    bus: &mut B,
    ctx: &Ctx,
    size: AccessSize,
    addr: u32,
    value: u32,
) -> Result<(), CpuError<P>> {
    check_mema_alignment(size, addr)?;
    match size {
        AccessSize::Byte => bus.write8(ctx, addr, value as u8)?,
        AccessSize::Half => bus.write16(ctx, addr, value as u16)?,
        AccessSize::Word => bus.write32(ctx, addr, value)?,
    }
    Ok(())
}
