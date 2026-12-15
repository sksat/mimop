//! FPv5-SP-D16 execution and the CP10/CP11 decoders that extend `decode.rs`.
//!
//! Covered here (ARMv8-M ARM, "Floating-point instructions"):
//!
//! * Extension register load/store (T = 0, `hw1 = 1110 110P UDWL Rn`):
//!   VLDR/VSTR (.32 and .64), VLDM/VSTM (IA, IA!, DB!) for S and D register
//!   lists — VPUSH/VPOP are the SP forms — and the deprecated FLDMX/FSTMX
//!   (odd `imm8` D-register lists, which transfer `imm8 DIV 2` D registers
//!   but move the base by `imm8` words; the extra "format" word is neither
//!   read nor written). VLSTM/VLLDM (Secure lazy FP state save/restore)
//!   decode as `Undefined`: ARMv8-M decodes them `if !IsSecure() then
//!   UNDEFINED`, and without a Security Extension model the core is never
//!   Secure. A SoC running Secure executes them, so the executor
//!   stops the emulator on them as an unmodelled instruction
//!   (`mainline::unmodelled`) rather than delivering UNDEFINSTR. Every other row
//!   is UNDEFINED.
//! * 64-bit transfers `VMOV Rt, Rt2, Dm` / `VMOV Rt, Rt2, Sm, Sm1` and the
//!   reverse ([`DecodedInsn::Vmov2`]).
//! * `VMOV.32 Dd[x], Rt` / `VMOV.32 Rt, Dd[x]`, which on a D16 bank is
//!   exactly `VMOV S(2d+x) <-> Rt` and so decodes as
//!   [`DecodedInsn::VmovSingleReg`]. 8/16-bit scalar forms need Advanced
//!   SIMD / MVE and are UNDEFINED. VMRS/VMSR of anything but FPSCR are
//!   UNDEFINED on ARMv8-M (the MVFRx live in the SCS).
//! * T = 0 two-register group members: fixed-point VCVT, VCVTR, VCVTB/
//!   VCVTT (half precision), VRINTR/VRINTZ/VRINTX.
//! * T = 1 (FPv5 / ARMv8) data processing: VSEL, VMAXNM/VMINNM,
//!   VRINT{A,N,P,M}, VCVT{A,N,P,M}.
//!
//! IT blocks: the T = 1 ARMv8 FP instructions (VSEL, VMAXNM/VMINNM,
//! VRINT{A,N,P,M}, VCVT{A,N,P,M}) are UNPREDICTABLE inside an IT block
//! (ARMv8-M ARM: `if InITBlock() then UNPREDICTABLE`). The emulator does not
//! trap them: like every other instruction they are skipped when the
//! current IT condition fails and executed normally (VSEL still evaluating
//! its own `cond`) when it passes, and ITSTATE advances as usual. Real
//! silicon may behave differently; compilers never emit these words inside
//! an IT block. The T = 0 FP instructions are ordinary conditional
//! instructions in an IT block.
//!
//! Double-precision (CP11 `sz = 1`) data processing is UNDEFINED on
//! FPv5-SP. D registers only exist as S-register pairs (`D<n> = S<2n+1>:
//! S<2n>`), so 64-bit loads, stores and moves are plain two-word copies.
//!
//! Numeric model: every conversion / rounding goes through
//! [`super::softfp`] (Armv8-M pseudocode, bit-exact): FPSCR.RMode for the
//! FPSCR-rounded forms (VCVTR, VRINTR, VRINTX, VCVTB/VCVTT to half), FZ on
//! single-precision inputs, DN, AHP for the half-precision conversions and
//! the cumulative exception flags. Instructions with an explicit rounding
//! use it regardless of FPSCR: VRINT{A,N,P,M,Z}, VCVT{A,N,P,M}, the RZ
//! float→fixed VCVT and the round-to-nearest fixed→float VCVT (ARM ARM
//! "VCVT (between floating-point and fixed-point)").
//!
//! Memory accesses are MemA like VLDR.32: word alignment is required
//! (UsageFault UNALIGNED otherwise) and every word is preflighted before
//! the first transfer (fault step F2).

use super::profile::MainlineProfile;
use essiun_core::bus::{BusAccessKind, BusAccessor};

use super::decode::DecodedInsn;
use super::execute::{
    CpuError, check_sp_limit, eval_condition, load_words_slow, preflight_words, store_words,
    try_load_words,
};
use super::softfp::{self, Rounding};
use super::state::CpuState;

/// Rounding selection for the round-to-integral / to-integer / to-half
/// conversions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FpRounding {
    /// Round to nearest, ties to even (RN).
    TiesEven,
    /// Round to nearest, ties away from zero (VRINTA / VCVTA).
    TiesAway,
    /// Round towards +infinity (RP).
    PlusInf,
    /// Round towards -infinity (RM).
    MinusInf,
    /// Round towards zero (RZ).
    Zero,
    /// Use FPSCR.RMode at execution time.
    Fpscr,
}

/// The concrete rounding for `rmode`, reading FPSCR.RMode for `Fpscr`.
pub(super) fn resolve<P: MainlineProfile>(rmode: FpRounding, state: &CpuState<P>) -> Rounding {
    match rmode {
        FpRounding::TiesEven => Rounding::TiesEven,
        FpRounding::TiesAway => Rounding::TiesAway,
        FpRounding::PlusInf => Rounding::PlusInf,
        FpRounding::MinusInf => Rounding::MinusInf,
        FpRounding::Zero => Rounding::Zero,
        FpRounding::Fpscr => Rounding::from_fpscr(state.fpscr),
    }
}

// ---------------------------------------------------------------------------
// Decode
// ---------------------------------------------------------------------------

fn undef(hw1: u16) -> DecodedInsn {
    DecodedInsn::Undefined { halfword: hw1 }
}

/// Single-precision register number from a 4-bit field and its split bit
/// (`Sx = V:x`).
fn sreg(v: u16, bit: u16) -> u8 {
    ((v << 1) | bit) as u8
}

/// Extension register load/store space, T = 0: `hw1 = 1110 110P UDWL Rn`,
/// `hw2 = Vd 101x imm8` (CP10 = single, CP11 = double).
pub(super) fn decode_ldst(hw1: u16, hw2: u16) -> DecodedInsn {
    debug_assert!(hw1 & 0xFE00 == 0xEC00);
    let double = hw2 & 0x0100 != 0;
    let p = hw1 & 0x0100 != 0;
    let u = hw1 & 0x0080 != 0;
    let dbit = (hw1 >> 6) & 1;
    let w = hw1 & 0x0020 != 0;
    let load = hw1 & 0x0010 != 0;
    let rn = (hw1 & 0xF) as u8;
    let vd = (hw2 >> 12) & 0xF;
    let imm8 = hw2 & 0xFF;

    if !p && !u && !w {
        // 0010x: 64-bit transfers; D = 0 is the reserved op1 = 00000x row.
        return if dbit == 1 {
            decode_vmov2(hw1, hw2, double)
        } else {
            undef(hw1)
        };
    }
    if !p && !u && w {
        // VLSTM (L = 0) / VLLDM (L = 1): `1110 1100 001L Rn | 0000 1010
        // 0000 0000`. Secure-only (`if !IsSecure() then UNDEFINED`), and
        // IsSecure() is FALSE without the Security Extension (the executor
        // then halts on them as unmodelled, see `mainline::unmodelled`); the
        // rest of the row is unallocated.
        return undef(hw1);
    }
    if p && !w {
        // VLDR / VSTR (offset form; Rn = PC is the literal form).
        let imm = (imm8 as i32) * 4;
        let imm = if u { imm } else { -imm };
        if double {
            if dbit == 1 {
                return undef(hw1); // D16-D31 do not exist
            }
            let dd = vd as u8;
            return if load {
                DecodedInsn::Vldr64 { dd, rn, imm }
            } else {
                DecodedInsn::Vstr64 { dd, rn, imm }
            };
        }
        let sd = sreg(vd, dbit);
        return if load {
            DecodedInsn::Vldr { sd, rn, imm }
        } else {
            DecodedInsn::Vstr { sd, rn, imm }
        };
    }
    if p == u {
        // P = U = W = 1 (P = U = 0 with W = 1 was VLSTM/VLLDM above).
        return undef(hw1);
    }
    // VLDM / VSTM: P = 0, U = 1 (IA, W optional) or P = 1, U = 0, W = 1 (DB!).
    // Rn = PC and empty / out-of-bank register lists are UNPREDICTABLE;
    // decode them as UNDEFINED so they trap instead of guessing.
    if rn == 15 {
        return undef(hw1);
    }
    let (sd, count, fx) = if double {
        let regs = imm8 / 2;
        if dbit == 1 || regs == 0 || vd + regs > 16 {
            return undef(hw1);
        }
        ((vd * 2) as u8, (regs * 2) as u8, imm8 & 1 == 1)
    } else {
        let sd = sreg(vd, dbit);
        if imm8 == 0 || sd as u16 + imm8 > 32 {
            return undef(hw1);
        }
        (sd, imm8 as u8, false)
    };
    let add = u;
    let wback = w;
    if load {
        DecodedInsn::Vldm {
            rn,
            sd,
            count,
            add,
            wback,
            fx,
        }
    } else {
        DecodedInsn::Vstm {
            rn,
            sd,
            count,
            add,
            wback,
            fx,
        }
    }
}

/// `VMOV` between two core registers and a D register (CP11) or two
/// consecutive S registers (CP10): `hw1 = 1110 1100 010 op Rt2`,
/// `hw2 = Rt 101 sz 00 M 1 Vm`.
fn decode_vmov2(hw1: u16, hw2: u16, double: bool) -> DecodedInsn {
    if hw2 & 0x00D0 != 0x0010 {
        return undef(hw1); // hw2[7:6] = 00, hw2[4] = 1
    }
    let to_arm = hw1 & 0x0010 != 0;
    let rt = ((hw2 >> 12) & 0xF) as u8;
    let rt2 = (hw1 & 0xF) as u8;
    let mbit = (hw2 >> 5) & 1;
    let vm = hw2 & 0xF;
    let sm = if double {
        if mbit == 1 {
            return undef(hw1);
        }
        (vm * 2) as u8
    } else {
        let sm = sreg(vm, mbit);
        if sm == 31 {
            return undef(hw1);
        }
        sm
    };
    // Rt/Rt2 = SP or PC (T32 `t IN {13,15} || t2 IN {13,15}`), or
    // Rt == Rt2 on a read, are UNPREDICTABLE: decode them as UNDEFINED so
    // they trap instead of guessing.
    if matches!(rt, 13 | 15) || matches!(rt2, 13 | 15) || (to_arm && rt == rt2) {
        return undef(hw1);
    }
    DecodedInsn::Vmov2 {
        to_arm,
        rt,
        rt2,
        sm,
    }
}

/// CP11 single-register transfers (`hw1 = 1110 1110 xxxL Vd`, `hw2[4] = 1`):
/// only `VMOV.32 Dd[x], Rt` / `VMOV.32 Rt, Dd[x]` exist on FPv5-SP-D16.
/// `hw1 = 1110 1110 0 0 x L Vd`, `hw2 = Rt 1011 D 00 1 0000`.
pub(super) fn decode_scalar_transfer(hw1: u16, hw2: u16) -> DecodedInsn {
    // hw1[7:6] = 00 (U = 0 / opc1<1> = 0) and hw2[6:5] = opc2 = 00 select
    // the 32-bit scalar; hw2[7] = D must be 0 (D16+ do not exist).
    // hw2[3:0] is the `(0)(0)(0)(0)` SBZ field: a nonzero value is
    // CONSTRAINED UNPREDICTABLE (UNDEFINED is a permitted outcome); follow
    // the VFP decoder's fixed-field convention (VCMP #0.0 M:Vm) and reject.
    if hw1 & 0x00C0 != 0 || hw2 & 0x00EF != 0 {
        return undef(hw1);
    }
    let x = (hw1 >> 5) & 1;
    let vd = hw1 & 0xF;
    DecodedInsn::VmovSingleReg {
        to_arm: hw1 & 0x0010 != 0,
        sn: ((vd << 1) | x) as u8,
        rt: ((hw2 >> 12) & 0xF) as u8,
    }
}

/// T = 0 two-register "other" group members not handled by `decode_vfp`
/// (opc2 = `hw1[3:0]` ∈ {0010, 0011, 0110, 0111, 1001, 1010, 1011, 1110,
/// 1111}, plus the VCVTR half of 1100/1101). `hw2[6] = 1`, `hw2[4] = 0`.
pub(super) fn decode_other_2reg(hw1: u16, hw2: u16) -> DecodedInsn {
    let double = hw2 & 0x0100 != 0;
    if double {
        // Every member with sz = 1 reads or writes a double → UNDEFINED.
        return undef(hw1);
    }
    let opc2 = hw1 & 0xF;
    let op = (hw2 >> 7) & 1;
    let sd = sreg((hw2 >> 12) & 0xF, (hw1 >> 6) & 1);
    let sm = sreg(hw2 & 0xF, (hw2 >> 5) & 1);
    match opc2 {
        // VCVTB/VCVTT: opc2[0] = 0 → F16→F32, 1 → F32→F16; hw2[7] = T.
        0b0010 | 0b0011 => DecodedInsn::VcvtHalf {
            sd,
            sm,
            to_half: opc2 == 0b0011,
            top: op == 1,
        },
        // VRINTR (op = 0) / VRINTZ (op = 1).
        0b0110 => DecodedInsn::VrintF32 {
            sd,
            sm,
            rmode: if op == 1 {
                FpRounding::Zero
            } else {
                FpRounding::Fpscr
            },
            exact: false,
        },
        // VRINTX (op = 0); op = 1 is VCVT between F32 and F64 → UNDEFINED.
        0b0111 if op == 0 => DecodedInsn::VrintF32 {
            sd,
            sm,
            rmode: FpRounding::Fpscr,
            exact: true,
        },
        // VCVTR (op = 0; op = 1 is the RTZ VCVT handled by decode_vfp).
        0b1100 | 0b1101 if op == 0 => DecodedInsn::VcvtF32ToIntRm {
            sd,
            sm,
            signed: opc2 == 0b1101,
            rmode: FpRounding::Fpscr,
        },
        // Fixed-point VCVT: opc2 = 1 op 1 U, hw2 = Vd 101 sf sx 1 i 0 imm4.
        // Vd is both source and destination; frac_bits = size - imm4:i.
        0b1010 | 0b1011 | 0b1110 | 0b1111 => {
            let size: u8 = if op == 1 { 32 } else { 16 };
            let imm5 = (((hw2 & 0xF) << 1) | ((hw2 >> 5) & 1)) as u8;
            if imm5 > size {
                return undef(hw1); // frac_bits < 0: UNPREDICTABLE
            }
            DecodedInsn::VcvtFixed {
                sd,
                to_fixed: opc2 & 0b0100 != 0,
                unsigned: opc2 & 1 == 1,
                size,
                fbits: size - imm5,
            }
        }
        // 1001 (VJCVT, ARMv8.3-A only) and the remaining shapes.
        _ => undef(hw1),
    }
}

/// CP10/CP11 encodings with `hw1[12]` (T) = 1 (0xFx prefix): the ARMv8 FP
/// data-processing extension (VSEL, VMAXNM/VMINNM, VRINT{A,N,P,M},
/// VCVT{A,N,P,M}) in the data-processing shape (`hw1[11:8]` = 1110,
/// `hw2[4]` = 0), single precision only. Every other T = 1 CP10/CP11 shape
/// (the MCR2/MRC2/MCRR2/MRRC2/LDC2/STC2 rows), every double-precision
/// (`sz = 1`) twin and every reserved field combination is UNDEFINED.
///
/// These instructions are UNPREDICTABLE inside an IT block. The decoder has
/// no ITSTATE, so it cannot reject them there; the executor treats them as
/// ordinary IT-conditional instructions (see the module docs).
pub(super) fn decode_t1(hw1: u16, hw2: u16) -> DecodedInsn {
    debug_assert!(hw1 & 0x1000 != 0);
    if hw1 & 0x0F00 != 0x0E00 || hw2 & 0x0010 != 0 || hw2 & 0x0100 != 0 {
        return undef(hw1);
    }
    let dbit = (hw1 >> 6) & 1;
    let sd = sreg((hw2 >> 12) & 0xF, dbit);
    let sn = sreg(hw1 & 0xF, (hw2 >> 7) & 1);
    let sm = sreg(hw2 & 0xF, (hw2 >> 5) & 1);
    let op6 = (hw2 >> 6) & 1;
    if hw1 & 0x0080 == 0 {
        // VSEL: 1111 1110 0 D cc Vn | Vd 101 0 N 0 M 0 Vm.
        if op6 != 0 {
            return undef(hw1);
        }
        let cc = ((hw1 >> 4) & 3) as u8;
        // cond = cc : (cc<1> XOR cc<0>) : 0 → EQ, VS, GE, GT.
        let cond = (cc << 2) | ((((cc >> 1) ^ cc) & 1) << 1);
        return DecodedInsn::VselF32 { sd, sn, sm, cond };
    }
    match (hw1 >> 4) & 3 {
        // VMAXNM (op = 0) / VMINNM (op = 1): 1111 1110 1 D 00 Vn | ...
        0b00 => {
            if op6 == 0 {
                DecodedInsn::VmaxnmF32 { sd, sn, sm }
            } else {
                DecodedInsn::VminnmF32 { sd, sn, sm }
            }
        }
        // VRINT{A,N,P,M} (opc2 = 10 RM) / VCVT{A,N,P,M} (opc2 = 11 RM):
        // 1111 1110 1 D 11 opc2 | Vd 101 0 op 1 M 0 Vm.
        0b11 => {
            if op6 != 1 {
                return undef(hw1);
            }
            let rmode = match hw1 & 3 {
                0b00 => FpRounding::TiesAway,
                0b01 => FpRounding::TiesEven,
                0b10 => FpRounding::PlusInf,
                _ => FpRounding::MinusInf,
            };
            let op = (hw2 >> 7) & 1;
            match (hw1 >> 2) & 3 {
                0b10 if op == 0 => DecodedInsn::VrintF32 {
                    sd,
                    sm,
                    rmode,
                    exact: false,
                },
                0b11 => DecodedInsn::VcvtF32ToIntRm {
                    sd,
                    sm,
                    signed: op == 1,
                    rmode,
                },
                _ => undef(hw1),
            }
        }
        _ => undef(hw1),
    }
}

// ---------------------------------------------------------------------------
// Execute
// ---------------------------------------------------------------------------

/// VLDR / VSTR / VLDM / VSTM after the CPACR.CP10 gate and the
/// new-FP-context step of `ExecuteFPCheck`. They are MemA (word alignment
/// required whatever CCR.UNALIGN_TRP says) and every word is preflighted
/// before the first transfer (fault step F2).
#[inline(never)]
pub(super) fn execute_memory<Ctx, B: BusAccessor<Ctx>, P: MainlineProfile>(
    state: &mut CpuState<P>,
    bus: &mut B,
    ctx: &Ctx,
    insn: &DecodedInsn,
) -> Result<bool, CpuError<P>> {
    match *insn {
        DecodedInsn::Vldr { sd, rn, imm } => transfer(
            state,
            bus,
            ctx,
            Transfer::Vldr,
            sd,
            base(state, rn).wrapping_add(imm as u32),
        )?,
        DecodedInsn::Vstr { sd, rn, imm } => transfer(
            state,
            bus,
            ctx,
            Transfer::Vstr,
            sd,
            base(state, rn).wrapping_add(imm as u32),
        )?,
        DecodedInsn::Vldm {
            rn,
            sd,
            count,
            add,
            wback,
            fx,
        }
        | DecodedInsn::Vstm {
            rn,
            sd,
            count,
            add,
            wback,
            fx,
        } => {
            let load = matches!(insn, DecodedInsn::Vldm { .. });
            transfer_multiple(
                state,
                bus,
                ctx,
                Multiple {
                    load,
                    rn,
                    sd,
                    count,
                    add,
                    wback,
                    fx,
                },
            )?;
        }
        _ => unreachable!("expected a common VFP memory instruction"),
    }
    Ok(true)
}

/// The remaining instructions this module decodes. The caller has already
/// applied the CPACR.CP10 gate and the new-FP-context step of
/// `ExecuteFPCheck` (CONTROL.FPCA / FPDSCR when FPCCR.ASPEN = 1).
pub(super) fn execute<Ctx, B: BusAccessor<Ctx>, P: MainlineProfile>(
    state: &mut CpuState<P>,
    bus: &mut B,
    ctx: &Ctx,
    insn: &DecodedInsn,
) -> Result<bool, CpuError<P>> {
    match *insn {
        DecodedInsn::Vldr64 { dd, rn, imm } => transfer(
            state,
            bus,
            ctx,
            Transfer::Vldr64,
            2 * dd,
            base(state, rn).wrapping_add(imm as u32),
        )?,
        DecodedInsn::Vstr64 { dd, rn, imm } => transfer(
            state,
            bus,
            ctx,
            Transfer::Vstr64,
            2 * dd,
            base(state, rn).wrapping_add(imm as u32),
        )?,
        _ => return execute_register(state, insn),
    }
    Ok(true)
}

#[derive(Clone, Copy)]
pub(super) enum Transfer {
    Vldr,
    Vstr,
    Vldr64,
    Vstr64,
}

#[inline(always)]
pub(super) fn transfer<Ctx, B: BusAccessor<Ctx>, P: MainlineProfile>(
    state: &mut CpuState<P>,
    bus: &mut B,
    ctx: &Ctx,
    op: Transfer,
    sd: u8,
    addr: u32,
) -> Result<(), CpuError<P>> {
    match op {
        // Checked here, not left to the bus: `SystemBus` routes an unaligned
        // word to an MMIO window without an alignment error.
        Transfer::Vldr => {
            preflight_words(bus, ctx, addr, 1, BusAccessKind::Read)?;
            state.s[sd as usize] = bus.read32(ctx, addr)?;
        }
        Transfer::Vstr => {
            let v = state.s[sd as usize];
            preflight_words(bus, ctx, addr, 1, BusAccessKind::Write)?;
            bus.write32(ctx, addr, v)?;
        }
        Transfer::Vldr64 => {
            preflight_words(bus, ctx, addr, 2, BusAccessKind::Read)?;
            let lo = bus.read32(ctx, addr)?;
            let hi = bus.read32(ctx, addr.wrapping_add(4))?;
            state.s[sd as usize] = lo;
            state.s[sd as usize + 1] = hi;
        }
        Transfer::Vstr64 => {
            preflight_words(bus, ctx, addr, 2, BusAccessKind::Write)?;
            bus.write32(ctx, addr, state.s[sd as usize])?;
            bus.write32(ctx, addr.wrapping_add(4), state.s[sd as usize + 1])?;
        }
    }
    Ok(())
}

#[derive(Clone, Copy)]
pub(super) struct Multiple {
    pub load: bool,
    pub rn: u8,
    pub sd: u8,
    pub count: u8,
    pub add: bool,
    pub wback: bool,
    pub fx: bool,
}

#[inline(always)]
pub(super) fn transfer_multiple<Ctx, B: BusAccessor<Ctx>, P: MainlineProfile>(
    state: &mut CpuState<P>,
    bus: &mut B,
    ctx: &Ctx,
    op: Multiple,
) -> Result<(), CpuError<P>> {
    let Multiple {
        load,
        rn,
        sd,
        count,
        add,
        wback,
        fx,
    } = op;
    let span = 4 * (count as u32 + fx as u32);
    let rn_val = state.read_reg(rn);
    let start = if add {
        rn_val
    } else {
        rn_val.wrapping_sub(span)
    };
    let new_base = if add {
        rn_val.wrapping_add(span)
    } else {
        start
    };
    // VPUSH / VPOP / VLDM / VSTM with SP writeback: a new SP below
    // the stack limit is a STKOF raised before any access (no store,
    // no read side effect), whichever direction SP moves.
    if wback && rn == 13 {
        check_sp_limit(state, bus, ctx, state.sp_is_main(), new_base)?;
    }
    if load && count == 1 {
        // The only fallible read precedes the register write.
        let reg = &mut state.s[sd as usize];
        if !try_load_words(bus, ctx, start, std::slice::from_mut(reg)) {
            preflight_words(bus, ctx, start, 1, BusAccessKind::Read)?;
            *reg = bus.read32(ctx, start)?;
        }
    } else {
        let regs = &mut state.s[sd as usize..sd as usize + count as usize];
        if load {
            if !try_load_words(bus, ctx, start, regs) {
                load_fp_words_slow(bus, ctx, start, regs)?;
            }
        } else {
            store_words(bus, ctx, start, regs)?;
        }
    }
    if wback {
        state.write_reg(rn, new_base);
    }

    Ok(())
}

fn base<P: MainlineProfile>(state: &CpuState<P>, rn: u8) -> u32 {
    if rn == 15 {
        state.literal_base_pc()
    } else {
        state.read_reg(rn)
    }
}

#[cold]
#[inline(never)]
fn load_fp_words_slow<Ctx, B: BusAccessor<Ctx>>(
    bus: &mut B,
    ctx: &Ctx,
    addr: u32,
    regs: &mut [u32],
) -> Result<(), essiun_core::bus::BusError> {
    // Even after a successful probe a later real read may fail.
    let mut words = [0; 32];
    load_words_slow(bus, ctx, addr, &mut words[..regs.len()])?;
    regs.copy_from_slice(&words[..regs.len()]);
    Ok(())
}

// Keep register operands byte-sized so the block can store them inline.
// Full-width constants have their own uops.
macro_rules! fp_register_ops {
    ($($op:ident { $($field:ident: $ty:ty),+ } => $helper:ident),+ $(,)?) => {
        #[derive(Clone, Copy)]
        pub(super) enum FpReg {
            $($op { $($field: $ty),+ }),+
        }

        impl FpReg {
            pub(super) fn lower(insn: &DecodedInsn) -> Option<Self> {
                match *insn {
                    $(DecodedInsn::$op { $($field),+ } => Some(Self::$op { $($field),+ }),)+
                    _ => None,
                }
            }

            pub(super) fn execute<P: MainlineProfile>(self, state: &mut CpuState<P>) {
                match self {
                    $(Self::$op { $($field),+ } => $helper(state, $($field),+),)+
                }
            }
        }

        // Keep bus helpers out of the arithmetic frame.
        #[inline(never)]
        pub(super) fn execute_register<P: MainlineProfile>(
            state: &mut CpuState<P>, insn: &DecodedInsn,
        ) -> Result<bool, CpuError<P>> {
            match *insn {
                DecodedInsn::VmovSingleReg { rt: 15, .. } => return Err(CpuError::Unimplemented(*insn)),
                DecodedInsn::VmovImmF32 { sd, imm32 } => state.s[sd as usize] = imm32,
                $(DecodedInsn::$op { $($field),+ } => $helper(state, $($field),+),)+
                _ => unreachable!("expected a VFP register instruction"),
            }
            Ok(true)
        }
    };
}

fp_register_ops! {
    VmovSingleReg { to_arm: bool, sn: u8, rt: u8 } => vmov_single_reg,
    VaddF32 { sd: u8, sn: u8, sm: u8 } => vadd,
    VsubF32 { sd: u8, sn: u8, sm: u8 } => vsub,
    VmulF32 { sd: u8, sn: u8, sm: u8 } => vmul,
    VdivF32 { sd: u8, sn: u8, sm: u8 } => vdiv,
    Vmrs { rt: u8 } => vmrs,
    Vmsr { rt: u8 } => vmsr,
    VcmpF32 { sd: u8, sm: u8, with_zero: bool, signaling: bool } => vcmp,
    VcvtF32ToInt { sd: u8, sm: u8, signed: bool } => vcvt_f32_to_int,
    VcvtIntToF32 { sd: u8, sm: u8, signed: bool } => vcvt_int_to_f32,
    VmovRegF32 { sd: u8, sm: u8 } => vmov_reg,
    VabsF32 { sd: u8, sm: u8 } => vabs,
    VnegF32 { sd: u8, sm: u8 } => vneg,
    VsqrtF32 { sd: u8, sm: u8 } => vsqrt,
    VmlaF32 { sd: u8, sn: u8, sm: u8 } => vmla,
    VmlsF32 { sd: u8, sn: u8, sm: u8 } => vmls,
    VnmulF32 { sd: u8, sn: u8, sm: u8 } => vnmul,
    VnmlaF32 { sd: u8, sn: u8, sm: u8 } => vnmla,
    VnmlsF32 { sd: u8, sn: u8, sm: u8 } => vnmls,
    VfmaF32 { sd: u8, sn: u8, sm: u8 } => vfma,
    VfmsF32 { sd: u8, sn: u8, sm: u8 } => vfms,
    VfnmaF32 { sd: u8, sn: u8, sm: u8 } => vfnma,
    VfnmsF32 { sd: u8, sn: u8, sm: u8 } => vfnms,
    Vmov2 { to_arm: bool, rt: u8, rt2: u8, sm: u8 } => vmov2,
    VcvtFixed { sd: u8, to_fixed: bool, unsigned: bool, size: u8, fbits: u8 } => vcvt_fixed,
    VcvtF32ToIntRm { sd: u8, sm: u8, signed: bool, rmode: FpRounding } => vcvt_f32_to_int_rm,
    VrintF32 { sd: u8, sm: u8, rmode: FpRounding, exact: bool } => vrint,
    VcvtHalf { sd: u8, sm: u8, to_half: bool, top: bool } => vcvt_half,
    VselF32 { sd: u8, sn: u8, sm: u8, cond: u8 } => vsel,
    VmaxnmF32 { sd: u8, sn: u8, sm: u8 } => vmaxnm,
    VminnmF32 { sd: u8, sn: u8, sm: u8 } => vminnm,
}

#[inline(always)]
fn vmov_single_reg<P: MainlineProfile>(state: &mut CpuState<P>, to_arm: bool, sn: u8, rt: u8) {
    if to_arm {
        let v = state.s[sn as usize];
        state.write_reg(rt, v);
    } else {
        let v = state.read_reg(rt);
        state.s[sn as usize] = v;
    }
}

#[inline(always)]
fn vadd<P: MainlineProfile>(state: &mut CpuState<P>, sd: u8, sn: u8, sm: u8) {
    let (a, b) = (state.s[sn as usize], state.s[sm as usize]);
    state.s[sd as usize] = softfp::add(&mut state.fpscr, a, b);
}

#[inline(always)]
fn vsub<P: MainlineProfile>(state: &mut CpuState<P>, sd: u8, sn: u8, sm: u8) {
    let (a, b) = (state.s[sn as usize], state.s[sm as usize]);
    state.s[sd as usize] = softfp::sub(&mut state.fpscr, a, b);
}

#[inline(always)]
fn vmul<P: MainlineProfile>(state: &mut CpuState<P>, sd: u8, sn: u8, sm: u8) {
    let (a, b) = (state.s[sn as usize], state.s[sm as usize]);
    state.s[sd as usize] = softfp::mul(&mut state.fpscr, a, b);
}

#[inline(always)]
fn vdiv<P: MainlineProfile>(state: &mut CpuState<P>, sd: u8, sn: u8, sm: u8) {
    let (a, b) = (state.s[sn as usize], state.s[sm as usize]);
    state.s[sd as usize] = softfp::div(&mut state.fpscr, a, b);
}

#[inline(always)]
fn vmrs<P: MainlineProfile>(state: &mut CpuState<P>, rt: u8) {
    if rt == 15 {
        // VMRS APSR_nzcv, FPSCR: transfer FPSCR[31:28] (N/Z/C/V) into
        // the APSR condition flags so a following Bcc can branch on a
        // float comparison. Other APSR bits (Q, GE) are untouched.
        let f = state.fpscr;
        state.apsr.n = f & (1 << 31) != 0;
        state.apsr.z = f & (1 << 30) != 0;
        state.apsr.c = f & (1 << 29) != 0;
        state.apsr.v = f & (1 << 28) != 0;
        return;
    }
    let fpscr = state.fpscr;
    state.write_reg(rt, fpscr);
}

#[inline(always)]
fn vmsr<P: MainlineProfile>(state: &mut CpuState<P>, rt: u8) {
    // Reserved FPSCR bits are RES0 on the M33 (RAZ/WI).
    state.fpscr = state.read_reg(rt) & softfp::FPSCR_MASK;
}

#[inline(always)]
fn vcmp<P: MainlineProfile>(
    state: &mut CpuState<P>,
    sd: u8,
    sm: u8,
    with_zero: bool,
    signaling: bool,
) {
    // FPCompare → FPSCR.NZCV (LT 1000, EQ 0110, GT 0010, unordered
    // 0011). IOC on a signalling NaN, and on any NaN for VCMPE.
    let a = state.s[sd as usize];
    let b = if with_zero { 0 } else { state.s[sm as usize] };
    let nzcv = softfp::compare(&mut state.fpscr, a, b, signaling);
    state.fpscr = (state.fpscr & 0x0FFF_FFFF) | (nzcv << 28);
}

#[inline(always)]
fn vcvt_f32_to_int<P: MainlineProfile>(state: &mut CpuState<P>, sd: u8, sm: u8, signed: bool) {
    // float → integer, round towards zero regardless of FPSCR.RMode
    // (VCVTR is the FPSCR-rounded form): saturating, NaN → 0 (IOC).
    let a = state.s[sm as usize];
    state.s[sd as usize] =
        softfp::to_fixed(&mut state.fpscr, a, 0, 32, !signed, softfp::Rounding::Zero);
}

#[inline(always)]
fn vcvt_int_to_f32<P: MainlineProfile>(state: &mut CpuState<P>, sd: u8, sm: u8, signed: bool) {
    // integer → float, rounded per FPSCR.RMode (IXC when > 24
    // significant bits are lost).
    let a = state.s[sm as usize];
    let rnd = softfp::Rounding::from_fpscr(state.fpscr);
    state.s[sd as usize] = softfp::fixed_to_fp(&mut state.fpscr, a, 0, 32, !signed, rnd);
}

#[inline(always)]
fn vmov_reg<P: MainlineProfile>(state: &mut CpuState<P>, sd: u8, sm: u8) {
    // Register copy: bit-exact (raw u32 move, never an f32 round-trip),
    // so NaN payloads and -0.0 are preserved like VMOV Sn<->Rt.
    state.s[sd as usize] = state.s[sm as usize];
}

#[inline(always)]
fn vabs<P: MainlineProfile>(state: &mut CpuState<P>, sd: u8, sm: u8) {
    // FPAbs = clear the sign bit: a pure bit operation (no FZ, no
    // NaN processing, no flags), so NaN payloads survive exactly.
    state.s[sd as usize] = state.s[sm as usize] & 0x7FFF_FFFF;
}

#[inline(always)]
fn vneg<P: MainlineProfile>(state: &mut CpuState<P>, sd: u8, sm: u8) {
    // FPNeg = flip the sign bit (pure bit operation, like VABS).
    state.s[sd as usize] = state.s[sm as usize] ^ 0x8000_0000;
}

#[inline(always)]
fn vsqrt<P: MainlineProfile>(state: &mut CpuState<P>, sd: u8, sm: u8) {
    let a = state.s[sm as usize];
    state.s[sd as usize] = softfp::sqrt(&mut state.fpscr, a);
}

// Transcribed from the Armv8-M pseudocode. Non-fused forms round the
// product first (`FPMul`), then `FPAdd` with FPNeg applied to the
// *operands* (never to the sum):
//   VMLA  = FPAdd(D, P)          VMLS  = FPAdd(D, FPNeg(P))
//   VNMLA = FPAdd(FPNeg(D), FPNeg(P))
//   VNMLS = FPAdd(FPNeg(D), P)   VNMUL = FPNeg(P)
// so an exactly cancelling VNMLA/VNMLS gives the rounding-mode zero
// (+0.0 in RN), and FPNeg flips the sign of a NaN product.
// Fused forms are one FPMulAdd(addend, op1, op2) (single rounding):
//   VFMA  = FPMulAdd(D, N, M)          VFMS  = FPMulAdd(D, FPNeg(N), M)
//   VFNMA = FPMulAdd(FPNeg(D), FPNeg(N), M)
//   VFNMS = FPMulAdd(FPNeg(D), N, M)
#[inline(always)]
fn vmla<P: MainlineProfile>(state: &mut CpuState<P>, sd: u8, sn: u8, sm: u8) {
    let (n, m) = (state.s[sn as usize], state.s[sm as usize]);
    let p = softfp::mul(&mut state.fpscr, n, m);
    let d = state.s[sd as usize];
    state.s[sd as usize] = softfp::add(&mut state.fpscr, d, p);
}

#[inline(always)]
fn vmls<P: MainlineProfile>(state: &mut CpuState<P>, sd: u8, sn: u8, sm: u8) {
    let (n, m) = (state.s[sn as usize], state.s[sm as usize]);
    let p = softfp::mul(&mut state.fpscr, n, m);
    let d = state.s[sd as usize];
    state.s[sd as usize] = softfp::add(&mut state.fpscr, d, p ^ 0x8000_0000);
}

#[inline(always)]
fn vnmul<P: MainlineProfile>(state: &mut CpuState<P>, sd: u8, sn: u8, sm: u8) {
    let (n, m) = (state.s[sn as usize], state.s[sm as usize]);
    let p = softfp::mul(&mut state.fpscr, n, m);
    state.s[sd as usize] = p ^ 0x8000_0000;
}

#[inline(always)]
fn vnmla<P: MainlineProfile>(state: &mut CpuState<P>, sd: u8, sn: u8, sm: u8) {
    let (n, m) = (state.s[sn as usize], state.s[sm as usize]);
    let p = softfp::mul(&mut state.fpscr, n, m);
    let d = state.s[sd as usize];
    state.s[sd as usize] = softfp::add(&mut state.fpscr, d ^ 0x8000_0000, p ^ 0x8000_0000);
}

#[inline(always)]
fn vnmls<P: MainlineProfile>(state: &mut CpuState<P>, sd: u8, sn: u8, sm: u8) {
    let (n, m) = (state.s[sn as usize], state.s[sm as usize]);
    let p = softfp::mul(&mut state.fpscr, n, m);
    let d = state.s[sd as usize];
    state.s[sd as usize] = softfp::add(&mut state.fpscr, d ^ 0x8000_0000, p);
}

#[inline(always)]
fn vfma<P: MainlineProfile>(state: &mut CpuState<P>, sd: u8, sn: u8, sm: u8) {
    let (d, n, m) = (
        state.s[sd as usize],
        state.s[sn as usize],
        state.s[sm as usize],
    );
    state.s[sd as usize] = softfp::mul_add(&mut state.fpscr, d, n, m);
}

#[inline(always)]
fn vfms<P: MainlineProfile>(state: &mut CpuState<P>, sd: u8, sn: u8, sm: u8) {
    let (d, n, m) = (
        state.s[sd as usize],
        state.s[sn as usize],
        state.s[sm as usize],
    );
    state.s[sd as usize] = softfp::mul_add(&mut state.fpscr, d, n ^ 0x8000_0000, m);
}

#[inline(always)]
fn vfnma<P: MainlineProfile>(state: &mut CpuState<P>, sd: u8, sn: u8, sm: u8) {
    let (d, n, m) = (
        state.s[sd as usize],
        state.s[sn as usize],
        state.s[sm as usize],
    );
    state.s[sd as usize] = softfp::mul_add(&mut state.fpscr, d ^ 0x8000_0000, n ^ 0x8000_0000, m);
}

#[inline(always)]
fn vfnms<P: MainlineProfile>(state: &mut CpuState<P>, sd: u8, sn: u8, sm: u8) {
    let (d, n, m) = (
        state.s[sd as usize],
        state.s[sn as usize],
        state.s[sm as usize],
    );
    state.s[sd as usize] = softfp::mul_add(&mut state.fpscr, d ^ 0x8000_0000, n, m);
}

#[inline(always)]
fn vmov2<P: MainlineProfile>(state: &mut CpuState<P>, to_arm: bool, rt: u8, rt2: u8, sm: u8) {
    let sm = sm as usize;
    if to_arm {
        let (lo, hi) = (state.s[sm], state.s[sm + 1]);
        state.write_reg(rt, lo);
        state.write_reg(rt2, hi);
    } else {
        state.s[sm] = state.read_reg(rt);
        state.s[sm + 1] = state.read_reg(rt2);
    }
}

#[inline(always)]
fn vcvt_fixed<P: MainlineProfile>(
    state: &mut CpuState<P>,
    sd: u8,
    to_fixed: bool,
    unsigned: bool,
    size: u8,
    fbits: u8,
) {
    // float → fixed rounds towards zero, fixed → float to nearest,
    // whatever FPSCR.RMode says.
    let v = state.s[sd as usize];
    let fpscr = &mut state.fpscr;
    state.s[sd as usize] = if to_fixed {
        softfp::to_fixed(fpscr, v, fbits, size, unsigned, Rounding::Zero)
    } else {
        softfp::fixed_to_fp(fpscr, v, fbits, size, unsigned, Rounding::TiesEven)
    };
}

#[inline(always)]
fn vcvt_f32_to_int_rm<P: MainlineProfile>(
    state: &mut CpuState<P>,
    sd: u8,
    sm: u8,
    signed: bool,
    rmode: FpRounding,
) {
    let rnd = resolve(rmode, state);
    let v = state.s[sm as usize];
    state.s[sd as usize] = softfp::to_fixed(&mut state.fpscr, v, 0, 32, !signed, rnd);
}

#[inline(always)]
fn vrint<P: MainlineProfile>(
    state: &mut CpuState<P>,
    sd: u8,
    sm: u8,
    rmode: FpRounding,
    exact: bool,
) {
    // VRINTX (`exact`) is the only form that signals Inexact.
    let rnd = resolve(rmode, state);
    let v = state.s[sm as usize];
    state.s[sd as usize] = softfp::round_int(&mut state.fpscr, v, rnd, exact);
}

#[inline(always)]
fn vcvt_half<P: MainlineProfile>(
    state: &mut CpuState<P>,
    sd: u8,
    sm: u8,
    to_half: bool,
    top: bool,
) {
    let shift = if top { 16 } else { 0 };
    if to_half {
        let v = state.s[sm as usize];
        let h = softfp::f32_to_f16(&mut state.fpscr, v) as u32;
        let keep = state.s[sd as usize] & !(0xFFFF << shift);
        state.s[sd as usize] = keep | (h << shift);
    } else {
        let h = (state.s[sm as usize] >> shift) as u16;
        state.s[sd as usize] = softfp::f16_to_f32(&mut state.fpscr, h);
    }
}

#[inline(always)]
fn vsel<P: MainlineProfile>(state: &mut CpuState<P>, sd: u8, sn: u8, sm: u8, cond: u8) {
    let src = if eval_condition(cond, &state.apsr) {
        sn
    } else {
        sm
    };
    state.s[sd as usize] = state.s[src as usize];
}

#[inline(always)]
fn vmaxnm<P: MainlineProfile>(state: &mut CpuState<P>, sd: u8, sn: u8, sm: u8) {
    let (a, b) = (state.s[sn as usize], state.s[sm as usize]);
    state.s[sd as usize] = softfp::max_min_num(&mut state.fpscr, a, b, false);
}

#[inline(always)]
fn vminnm<P: MainlineProfile>(state: &mut CpuState<P>, sd: u8, sn: u8, sm: u8) {
    let (a, b) = (state.s[sn as usize], state.s[sm as usize]);
    state.s[sd as usize] = softfp::max_min_num(&mut state.fpscr, a, b, true);
}
