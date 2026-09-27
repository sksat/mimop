//! FPv5-SP-D16 completeness layer (Phase R-4 FPU): decode + execute for
//! the CP10/CP11 instructions beyond the F1-F5 single-precision core that
//! lives in `decode.rs` / `execute.rs`.
//!
//! Covered here (ARMv8-M ARM, "Floating-point instructions"):
//!
//! * Extension register load/store (T = 0, `hw1 = 1110 110P UDWL Rn`):
//!   VLDR/VSTR (.32 and .64), VLDM/VSTM (IA, IA!, DB!) for S and D register
//!   lists — VPUSH/VPOP are the SP forms — and the deprecated FLDMX/FSTMX
//!   (odd `imm8` D-register lists, which transfer `imm8 DIV 2` D registers
//!   but move the base by `imm8` words; the extra "format" word is neither
//!   read nor written). VLSTM/VLLDM (Secure lazy FP state save/restore)
//!   stay on the residual [`DecodedInsn::CoprocStub`] — the emulator has no
//!   Security Extension model. Every other row is UNDEFINED.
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
//! Numeric model: FPSCR.RMode is not modelled (FPSCR-controlled rounding is
//! always round-to-nearest-even, like the arithmetic ops), FPSCR.DN / FZ /
//! AHP and the cumulative exception flags are ignored. Instructions with an
//! explicit rounding mode (VRINT{A,N,P,M,Z}, VCVT{A,N,P,M}, the RTZ
//! float→fixed VCVT) use it regardless of FPSCR. NaN operands are
//! propagated with the quiet bit set (FPProcessNaN without DN).
//!
//! Memory accesses are MemA like VLDR.32: word alignment is required
//! (UsageFault UNALIGNED otherwise) and every word is preflighted before
//! the first transfer (fault step F2).

use essiun_core::bus::{BusAccessKind, BusAccessor};

use super::decode::DecodedInsn;
use super::execute::{CpuError, check_sp_limit, eval_condition, preflight_words};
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
    /// Use FPSCR.RMode. The emulator fixes FPSCR rounding at round to
    /// nearest (see [`fpscr_rounding`]).
    Fpscr,
}

/// FPSCR-controlled rounding mode. FPSCR.RMode is stored (VMSR writes it
/// verbatim) but not honoured anywhere in the FPU model: every
/// FPSCR-rounded operation, including VADD & co., rounds to nearest even.
fn fpscr_rounding(_state: &CpuState) -> FpRounding {
    FpRounding::TiesEven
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
        // 0000 0000`. Secure lazy FP state handling is not modelled; keep
        // the exact CP10 shape on the residual stub (SBZ bits ignored) and
        // reject everything else in this row.
        return if dbit == 0 && !double {
            DecodedInsn::CoprocStub {
                rt: None,
                rt2: None,
            }
        } else {
            undef(hw1)
        };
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
/// (opc2 = hw1[3:0] ∈ {0010, 0011, 0110, 0111, 1001, 1010, 1011, 1110,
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

/// CP10/CP11 encodings with hw1[12] (T) = 1 (0xFx prefix): the ARMv8 FP
/// data-processing extension (VSEL, VMAXNM/VMINNM, VRINT{A,N,P,M},
/// VCVT{A,N,P,M}) in the data-processing shape (hw1[11:8] = 1110,
/// hw2[4] = 0), single precision only. Every other T = 1 CP10/CP11 shape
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
// Numeric helpers (pure, bit-exact)
// ---------------------------------------------------------------------------

const QUIET_BIT: u32 = 0x0040_0000;

fn is_nan(bits: u32) -> bool {
    bits & 0x7FFF_FFFF > 0x7F80_0000
}

fn is_snan(bits: u32) -> bool {
    is_nan(bits) && bits & QUIET_BIT == 0
}

fn is_qnan(bits: u32) -> bool {
    is_nan(bits) && bits & QUIET_BIT != 0
}

/// FPProcessNaN (FPSCR.DN = 0): return the NaN with its quiet bit set.
fn quiet(bits: u32) -> u32 {
    bits | QUIET_BIT
}

fn resolve(rmode: FpRounding, state: &CpuState) -> FpRounding {
    match rmode {
        FpRounding::Fpscr => fpscr_rounding(state),
        other => other,
    }
}

/// Round an exactly-represented f64 to an integral f64 in `rmode`
/// (`Fpscr` must already be resolved).
fn round_f64(x: f64, rmode: FpRounding) -> f64 {
    match rmode {
        FpRounding::TiesEven | FpRounding::Fpscr => x.round_ties_even(),
        FpRounding::TiesAway => x.round(),
        FpRounding::PlusInf => x.ceil(),
        FpRounding::MinusInf => x.floor(),
        FpRounding::Zero => x.trunc(),
    }
}

/// FPToFixed for single precision: `op · 2^fbits` rounded in `rmode`,
/// saturated to a `size`-bit signed/unsigned integer and extended to 32
/// bits (sign-extended when signed). NaN → 0.
pub fn fp_to_fixed(bits: u32, fbits: u8, size: u8, unsigned: bool, rmode: FpRounding) -> u32 {
    if is_nan(bits) {
        return 0;
    }
    // f32 → f64 and the power-of-two scaling are exact (|x| < 2^160).
    let x = f32::from_bits(bits) as f64 * 2f64.powi(fbits as i32);
    let r = round_f64(x, rmode);
    let (lo, hi) = if unsigned {
        (0.0, ((1u64 << size) - 1) as f64)
    } else {
        (
            -((1u64 << (size - 1)) as f64),
            ((1u64 << (size - 1)) - 1) as f64,
        )
    };
    let v = r.clamp(lo, hi) as i64;
    v as i32 as u32
}

/// FixedToFP for single precision, round to nearest even: interpret the low
/// `size` bits of `bits` as a signed/unsigned fixed-point number with
/// `fbits` fraction bits.
pub fn fixed_to_fp(bits: u32, fbits: u8, size: u8, unsigned: bool) -> u32 {
    let v: i64 = match (size, unsigned) {
        (16, true) => bits as u16 as i64,
        (16, false) => bits as u16 as i16 as i64,
        (_, true) => bits as i64,
        (_, false) => bits as i32 as i64,
    };
    // v and v · 2^-fbits are exact in f64; the single f64 → f32 rounding
    // is IEEE round-to-nearest-even.
    ((v as f64 * 2f64.powi(-(fbits as i32))) as f32).to_bits()
}

/// FPRoundInt for single precision. Zero, infinity and integral inputs
/// are returned unchanged; a zero result keeps the operand's sign.
pub fn round_to_integral(bits: u32, rmode: FpRounding) -> u32 {
    if is_nan(bits) {
        return quiet(bits);
    }
    let x = f32::from_bits(bits);
    let r = round_f64(x as f64, rmode) as f32;
    if r == 0.0 {
        // f64 rounding already preserves the sign of zero for every mode
        // (e.g. ceil(-0.5) = -0.0); pin it explicitly to the operand sign.
        return bits & 0x8000_0000;
    }
    r.to_bits()
}

/// FPMaxNum / FPMinNum (IEEE 754-2008 maxNum / minNum): a single quiet NaN
/// operand is ignored, a signalling NaN is quieted and returned, two quiet
/// NaNs return the first; max(+0, -0) = +0 and min(+0, -0) = -0.
pub fn max_min_num(a: u32, b: u32, min: bool) -> u32 {
    // Replace a lone quiet NaN by the infinity that loses the comparison.
    let loser = if min { 0x7F80_0000 } else { 0xFF80_0000 };
    let (a, b) = match (is_qnan(a), is_qnan(b)) {
        (true, false) => (loser, b),
        (false, true) => (a, loser),
        _ => (a, b),
    };
    // FPMax / FPMin: FPProcessNaNs priority is sNaN(op1), sNaN(op2),
    // qNaN(op1), qNaN(op2).
    if is_snan(a) {
        return quiet(a);
    }
    if is_snan(b) {
        return quiet(b);
    }
    if is_nan(a) {
        return a;
    }
    if is_nan(b) {
        return b;
    }
    let (fa, fb) = (f32::from_bits(a), f32::from_bits(b));
    if fa == 0.0 && fb == 0.0 {
        // Signed zeros: max → sign1 AND sign2, min → sign1 OR sign2.
        return if min {
            (a | b) & 0x8000_0000
        } else {
            a & b & 0x8000_0000
        };
    }
    let pick_a = if min { fa < fb } else { fa > fb };
    if pick_a { a } else { b }
}

/// IEEE half → single (exact). NaNs are quieted with their payload kept.
pub fn f16_to_f32(h: u16) -> u32 {
    let sign = ((h as u32) & 0x8000) << 16;
    let exp = ((h >> 10) & 0x1F) as u32;
    let man = (h & 0x3FF) as u32;
    match exp {
        0x1F if man == 0 => sign | 0x7F80_0000,
        0x1F => sign | 0x7F80_0000 | QUIET_BIT | (man << 13),
        0 if man == 0 => sign,
        // Subnormal: man · 2^-24, exact in f32.
        0 => sign | (man as f32 * 2f32.powi(-24)).to_bits(),
        _ => sign | ((exp + 127 - 15) << 23) | (man << 13),
    }
}

/// IEEE single → half, round to nearest even. NaNs are quieted and keep
/// the top payload bits; overflow rounds to infinity.
pub fn f32_to_f16(bits: u32) -> u16 {
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exp = ((bits >> 23) & 0xFF) as i32;
    let man = bits & 0x007F_FFFF;
    if exp == 0xFF {
        return if man == 0 {
            sign | 0x7C00
        } else {
            sign | 0x7E00 | ((man >> 13) & 0x1FF) as u16
        };
    }
    if exp == 0 {
        // f32 zero / subnormal (< 2^-126): far below half's 2^-25 tie.
        return sign;
    }
    let e = exp - 127 + 15; // biased half exponent
    let m = man | 0x0080_0000; // 24-bit significand
    // Number of significand bits to drop: 13 for a normal half, more for a
    // half subnormal (e <= 0).
    let shift = if e >= 1 { 13 } else { 14 - e };
    if shift > 25 {
        return sign; // below half of the smallest subnormal
    }
    let mut q = m >> shift;
    let rem = m & ((1u32 << shift) - 1);
    let half = 1u32 << (shift - 1);
    if rem > half || (rem == half && q & 1 == 1) {
        q += 1;
    }
    // For a normal half, q still carries the implicit bit (bit 10); adding
    // the biased exponent above it lets a mantissa carry ripple into the
    // exponent (and up to infinity) naturally.
    let h = if e >= 1 {
        let v = (((e - 1) as u32) << 10) + q;
        if v >= 0x7C00 { 0x7C00 } else { v }
    } else {
        q
    };
    sign | h as u16
}

// ---------------------------------------------------------------------------
// Execute
// ---------------------------------------------------------------------------

/// Execute one of the instructions this module decodes. The caller has
/// already applied the CPACR.CP10 gate and set CONTROL.FPCA.
pub(super) fn execute<Ctx, B: BusAccessor<Ctx>>(
    state: &mut CpuState,
    bus: &mut B,
    ctx: &Ctx,
    insn: &DecodedInsn,
) -> Result<bool, CpuError> {
    match *insn {
        // VLDR / VSTR / VLDM / VSTM are MemA (word alignment required,
        // UNALIGNED otherwise, whatever CCR.UNALIGN_TRP says) and every
        // word is preflighted before the first transfer (fault step F2).
        DecodedInsn::Vldr64 { dd, rn, imm } => {
            let addr = base(state, rn).wrapping_add(imm as u32);
            preflight_words(bus, ctx, addr, 2, BusAccessKind::Read)?;
            let lo = bus.read32(ctx, addr)?;
            let hi = bus.read32(ctx, addr.wrapping_add(4))?;
            state.s[2 * dd as usize] = lo;
            state.s[2 * dd as usize + 1] = hi;
        }
        DecodedInsn::Vstr64 { dd, rn, imm } => {
            let addr = base(state, rn).wrapping_add(imm as u32);
            preflight_words(bus, ctx, addr, 2, BusAccessKind::Write)?;
            bus.write32(ctx, addr, state.s[2 * dd as usize])?;
            bus.write32(ctx, addr.wrapping_add(4), state.s[2 * dd as usize + 1])?;
        }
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
            let kind = if load {
                BusAccessKind::Read
            } else {
                BusAccessKind::Write
            };
            preflight_words(bus, ctx, start, count as u32, kind)?;
            for i in 0..count as usize {
                let addr = start.wrapping_add(4 * i as u32);
                let reg = sd as usize + i;
                if load {
                    state.s[reg] = bus.read32(ctx, addr)?;
                } else {
                    bus.write32(ctx, addr, state.s[reg])?;
                }
            }
            if wback {
                state.write_reg(rn, new_base);
            }
        }
        DecodedInsn::Vmov2 {
            to_arm,
            rt,
            rt2,
            sm,
        } => {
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
        DecodedInsn::VcvtFixed {
            sd,
            to_fixed,
            unsigned,
            size,
            fbits,
        } => {
            let v = state.s[sd as usize];
            state.s[sd as usize] = if to_fixed {
                fp_to_fixed(v, fbits, size, unsigned, FpRounding::Zero)
            } else {
                fixed_to_fp(v, fbits, size, unsigned)
            };
        }
        DecodedInsn::VcvtF32ToIntRm {
            sd,
            sm,
            signed,
            rmode,
        } => {
            let rmode = resolve(rmode, state);
            state.s[sd as usize] = fp_to_fixed(state.s[sm as usize], 0, 32, !signed, rmode);
        }
        DecodedInsn::VrintF32 {
            sd,
            sm,
            rmode,
            // VRINTX only differs by signalling Inexact (flags unmodelled).
            exact: _,
        } => {
            let rmode = resolve(rmode, state);
            state.s[sd as usize] = round_to_integral(state.s[sm as usize], rmode);
        }
        DecodedInsn::VcvtHalf {
            sd,
            sm,
            to_half,
            top,
        } => {
            let shift = if top { 16 } else { 0 };
            if to_half {
                let h = f32_to_f16(state.s[sm as usize]) as u32;
                let keep = state.s[sd as usize] & !(0xFFFF << shift);
                state.s[sd as usize] = keep | (h << shift);
            } else {
                let h = (state.s[sm as usize] >> shift) as u16;
                state.s[sd as usize] = f16_to_f32(h);
            }
        }
        DecodedInsn::VselF32 { sd, sn, sm, cond } => {
            let src = if eval_condition(cond, &state.apsr) {
                sn
            } else {
                sm
            };
            state.s[sd as usize] = state.s[src as usize];
        }
        DecodedInsn::VmaxnmF32 { sd, sn, sm } => {
            state.s[sd as usize] = max_min_num(state.s[sn as usize], state.s[sm as usize], false);
        }
        DecodedInsn::VminnmF32 { sd, sn, sm } => {
            state.s[sd as usize] = max_min_num(state.s[sn as usize], state.s[sm as usize], true);
        }
        _ => unreachable!("fp::execute called with {insn:?}"),
    }
    Ok(true)
}

fn base(state: &CpuState, rn: u8) -> u32 {
    if rn == 15 {
        state.literal_base_pc()
    } else {
        state.read_reg(rn)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(v: f32) -> u32 {
        v.to_bits()
    }

    #[test]
    fn f16_roundtrip_is_exact_for_every_non_nan_half() {
        for h in 0u16..=0xFFFF {
            let w = f16_to_f32(h);
            if is_nan(w) {
                // NaNs come back quiet with the payload top bits kept.
                assert_eq!(f32_to_f16(w), h | 0x0200, "{h:#06X}");
            } else {
                assert_eq!(f32_to_f16(w), h, "{h:#06X}");
            }
        }
    }

    #[test]
    fn f32_to_f16_matches_exhaustive_reference_on_ties() {
        // Every f32 that is exactly halfway between two adjacent halves
        // rounds to the even one.
        for h in 0u16..0x7BFF {
            let lo = f32::from_bits(f16_to_f32(h));
            let hi = f32::from_bits(f16_to_f32(h + 1));
            let mid = (lo as f64 + hi as f64) / 2.0;
            let mid32 = mid as f32;
            assert_eq!(mid32 as f64, mid, "midpoint must be exact in f32");
            let want = if h & 1 == 0 { h } else { h + 1 };
            assert_eq!(f32_to_f16(mid32.to_bits()), want, "tie above {h:#06X}");
        }
    }

    proptest::proptest! {
        /// Independent reference: round |x| to the half grid in f64
        /// (unit 2^-24 below 2^-14, else 2^(e-10)), ties to even, overflow
        /// at the 65520 midpoint → infinity.
        #[test]
        fn f32_to_f16_is_correctly_rounded(bits in proptest::prelude::any::<u32>()) {
            let x = f32::from_bits(bits);
            proptest::prop_assume!(x.is_finite());
            let h = f32_to_f16(bits);
            proptest::prop_assert_eq!(h & 0x8000, ((bits >> 16) & 0x8000) as u16);
            let ax = (x as f64).abs();
            let want = if ax >= 65520.0 {
                f64::INFINITY
            } else {
                let unit = if ax < 2f64.powi(-14) {
                    2f64.powi(-24)
                } else {
                    let e = ((ax.to_bits() >> 52) as i32) - 1023;
                    2f64.powi(e - 10)
                };
                (ax / unit).round_ties_even() * unit
            };
            let got = f32::from_bits(f16_to_f32(h & 0x7FFF)) as f64;
            proptest::prop_assert_eq!(got, want, "x = {:e} → {:#06X}", x, h);
        }
    }

    #[test]
    fn fp_to_fixed_bounds() {
        use FpRounding::*;
        assert_eq!(fp_to_fixed(f(2147483520.0), 0, 32, false, Zero), 2147483520);
        assert_eq!(
            fp_to_fixed(f(2147483648.0), 0, 32, false, Zero),
            0x7FFF_FFFF
        );
        assert_eq!(
            fp_to_fixed(f(-2147483648.0), 0, 32, false, Zero),
            0x8000_0000
        );
        assert_eq!(fp_to_fixed(f(4294967296.0), 0, 32, true, Zero), 0xFFFF_FFFF);
        assert_eq!(fp_to_fixed(f(-0.9), 0, 32, true, Zero), 0);
        assert_eq!(fp_to_fixed(f(-32768.5), 0, 16, false, Zero), 0xFFFF_8000);
        assert_eq!(
            fp_to_fixed(f(-32768.5), 0, 16, false, MinusInf),
            0xFFFF_8000
        );
        assert_eq!(fp_to_fixed(f(65535.5), 0, 16, true, TiesEven), 0xFFFF);
    }
}
