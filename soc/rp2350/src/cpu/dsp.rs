//! Armv8-M DSP extension (Phase R-4): decode + execute of the Thumb-32
//! DSP instructions. The RP2350 Cortex-M33 implements the DSP extension
//! and `gcc -mcpu=cortex-m33` enables it by default (`+dsp`), so ACLE
//! intrinsics (`arm_acle.h`) and auto-vectorised / saturating C emit these.
//!
//! Covered (ARMv8-M ARM, DDI0553, C2.4):
//! * parallel add/subtract, prefixes S/Q/SH/U/UQ/UH x ADD16/ASX/SAX/SUB16/
//!   ADD8/SUB8;
//! * QADD/QSUB/QDADD/QDSUB, SSAT16/USAT16;
//! * SEL, USAD8/USADA8, PKHBT/PKHTB, SXTB16/SXTAB16/UXTB16/UXTAB16;
//! * SMUL<x><y>/SMLA<x><y>, SMULW<y>/SMLAW<y>, SMLAL<x><y>,
//!   SMUAD/SMUSD/SMLAD/SMLSD{X}, SMLALD/SMLSLD{X}, SMMUL/SMMLA/SMMLS{R}.
//!   (UMAAL, also DSP, lives with the long multiplies in `decode_int.rs`.)
//!
//! Decoder policy matches `decode_int.rs`: each `decode_*` function is
//! called by `decode.rs` for its encoding row and returns `None` for the
//! parts of the row that are not DSP (the caller then continues with the
//! base-ISA decode), `Some(Undefined)` for UNDEFINED rows, UNPREDICTABLE
//! register choices (SP/PC operands, Ra = SP, RdLo == RdHi, SMMLS with
//! Ra = PC) and should-be-zero violations, and `Some(Dsp(..))` otherwise.
//! Every word in these rows was `Undefined` before, so only canonical
//! encodings are accepted (THUMB32_COVERAGE.md permissiveness policy kind
//! 2) and an isa_spec per family can retire its whole sweep-gate slice.

use super::decode::DecodedInsn;
use super::profile::MainlineProfile;
use super::state::CpuState;

/// Prefix of a parallel add/subtract instruction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParallelPrefix {
    /// Signed modulo; sets GE.
    S,
    /// Signed saturating.
    Q,
    /// Signed halving.
    Sh,
    /// Unsigned modulo; sets GE.
    U,
    /// Unsigned saturating.
    Uq,
    /// Unsigned halving.
    Uh,
}

impl ParallelPrefix {
    fn signed(self) -> bool {
        matches!(self, Self::S | Self::Q | Self::Sh)
    }
}

/// Operation of a parallel add/subtract instruction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParallelOp {
    Add16,
    /// Add and subtract with exchange: lo = n.lo - m.hi, hi = n.hi + m.lo.
    Asx,
    /// Subtract and add with exchange: lo = n.lo + m.hi, hi = n.hi - m.lo.
    Sax,
    Sub16,
    Add8,
    Sub8,
}

/// QADD / QSUB / QDADD / QDSUB.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SatArithOp {
    Qadd,
    Qsub,
    Qdadd,
    Qdsub,
}

/// SMMUL (no accumulator) / SMMLA / SMMLS.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MostSigOp {
    Mul,
    Mla,
    Mls,
}

/// A decoded DSP instruction (payload of [`DecodedInsn::Dsp`]).
/// Register fields never hold SP or PC (the decoder refuses them).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DspInsn {
    /// `<prefix><op> Rd, Rn, Rm`.
    Parallel {
        prefix: ParallelPrefix,
        op: ParallelOp,
        rd: u8,
        rn: u8,
        rm: u8,
    },
    /// `QADD/QSUB/QDADD/QDSUB Rd, Rm, Rn` (note the operand order: the
    /// result is `Rm ± Rn` or `Rm ± sat(2 * Rn)`).
    SatArith {
        op: SatArithOp,
        rd: u8,
        rm: u8,
        rn: u8,
    },
    /// `SSAT16 Rd, #sat, Rn` (`sat` 1..=16) / `USAT16 Rd, #sat, Rn`
    /// (`sat` 0..=15).
    Sat16 {
        unsigned: bool,
        rd: u8,
        rn: u8,
        sat: u8,
    },
    /// `SEL Rd, Rn, Rm` — byte select by GE.
    Sel { rd: u8, rn: u8, rm: u8 },
    /// `USAD8 Rd, Rn, Rm` (`ra == None`) / `USADA8 Rd, Rn, Rm, Ra`.
    Usad8 {
        rd: u8,
        rn: u8,
        rm: u8,
        ra: Option<u8>,
    },
    /// `PKHBT Rd, Rn, Rm, LSL #shift` (`tb == false`, shift 0..=31) /
    /// `PKHTB Rd, Rn, Rm, ASR #shift` (`tb == true`, shift 1..=32).
    Pkh {
        tb: bool,
        rd: u8,
        rn: u8,
        rm: u8,
        shift: u8,
    },
    /// `SXTB16/UXTB16 Rd, Rm, ROR #rotation` (`rn == None`) and the
    /// accumulating `SXTAB16/UXTAB16 Rd, Rn, Rm, ROR #rotation`.
    /// `rotation` is in bits (0/8/16/24).
    Extend16 {
        unsigned: bool,
        rd: u8,
        rn: Option<u8>,
        rm: u8,
        rotation: u8,
    },
    /// `SMUL<x><y>` (`ra == None`) / `SMLA<x><y>`; `n_top`/`m_top`
    /// select the top halfword of Rn/Rm.
    MulHalf {
        rd: u8,
        rn: u8,
        rm: u8,
        ra: Option<u8>,
        n_top: bool,
        m_top: bool,
    },
    /// `SMULW<y>` (`ra == None`) / `SMLAW<y>`.
    MulWord {
        rd: u8,
        rn: u8,
        rm: u8,
        ra: Option<u8>,
        m_top: bool,
    },
    /// `SMLAL<x><y> RdLo, RdHi, Rn, Rm`.
    MulHalfLong {
        rdlo: u8,
        rdhi: u8,
        rn: u8,
        rm: u8,
        n_top: bool,
        m_top: bool,
    },
    /// `SMUAD{X}` / `SMUSD{X}` (`ra == None`) and `SMLAD{X}` / `SMLSD{X}`.
    DualMul {
        subtract: bool,
        exchange: bool,
        rd: u8,
        rn: u8,
        rm: u8,
        ra: Option<u8>,
    },
    /// `SMLALD{X}` / `SMLSLD{X} RdLo, RdHi, Rn, Rm`.
    DualMulLong {
        subtract: bool,
        exchange: bool,
        rdlo: u8,
        rdhi: u8,
        rn: u8,
        rm: u8,
    },
    /// `SMMUL{R}` / `SMMLA{R}` / `SMMLS{R}` (`ra` is 15 for SMMUL).
    MostSigMul {
        op: MostSigOp,
        round: bool,
        rd: u8,
        rn: u8,
        rm: u8,
        ra: u8,
    },
}

// --- Decode ----------------------------------------------------------------

fn undef(hw1: u16) -> Option<DecodedInsn> {
    Some(DecodedInsn::Undefined { halfword: hw1 })
}

/// SP or PC.
fn bad(r: u8) -> bool {
    r == 13 || r == 15
}

fn dsp(insn: DspInsn) -> Option<DecodedInsn> {
    Some(DecodedInsn::Dsp(insn))
}

/// Data-processing (register) with hw1 = 11111010 1xxx Rn and
/// hw2[15:12] = 1111: parallel add/subtract (hw2[7] = 0), QADD/QDADD/
/// QSUB/QDSUB (hw1[6:4] = 000, hw2[7:6] = 10) and SEL (hw1[6:4] = 010,
/// hw2[7:4] = 1000). `None` for the REV/RBIT/CLZ rows and the rest.
///
/// ```text
/// parallel: 11111010 1 op1(3) Rn | 1111 Rd 0 U op2(2) Rm
/// Q-arith:  11111010 1000 Rn     | 1111 Rd 10 op(2)   Rm
/// SEL:      11111010 1010 Rn     | 1111 Rd 1000       Rm
/// ```
pub(super) fn decode_reg_misc(hw1: u16, hw2: u16) -> Option<DecodedInsn> {
    let op1 = (hw1 >> 4) & 0x7;
    let rn = (hw1 & 0xF) as u8;
    let rd = ((hw2 >> 8) & 0xF) as u8;
    let rm = (hw2 & 0xF) as u8;
    let op2 = (hw2 >> 4) & 0x3;
    let regs_bad = bad(rd) || bad(rn) || bad(rm);

    if hw2 & 0x0080 == 0 {
        let op = match op1 {
            0b000 => ParallelOp::Add8,
            0b001 => ParallelOp::Add16,
            0b010 => ParallelOp::Asx,
            0b100 => ParallelOp::Sub8,
            0b101 => ParallelOp::Sub16,
            0b110 => ParallelOp::Sax,
            _ => return undef(hw1),
        };
        let unsigned = hw2 & 0x0040 != 0;
        let prefix = match (unsigned, op2) {
            (false, 0b00) => ParallelPrefix::S,
            (false, 0b01) => ParallelPrefix::Q,
            (false, 0b10) => ParallelPrefix::Sh,
            (true, 0b00) => ParallelPrefix::U,
            (true, 0b01) => ParallelPrefix::Uq,
            (true, 0b10) => ParallelPrefix::Uh,
            _ => return undef(hw1),
        };
        if regs_bad {
            return undef(hw1);
        }
        return dsp(DspInsn::Parallel {
            prefix,
            op,
            rd,
            rn,
            rm,
        });
    }

    match (op1, (hw2 >> 4) & 0xF) {
        (0b000, 0b1000..=0b1011) => {
            let op = match op2 {
                0b00 => SatArithOp::Qadd,
                0b01 => SatArithOp::Qdadd,
                0b10 => SatArithOp::Qsub,
                _ => SatArithOp::Qdsub,
            };
            if regs_bad {
                return undef(hw1);
            }
            dsp(DspInsn::SatArith { op, rd, rm, rn })
        }
        (0b010, 0b1000) => {
            if regs_bad {
                return undef(hw1);
            }
            dsp(DspInsn::Sel { rd, rn, rm })
        }
        _ => None,
    }
}

/// SXTAB16/SXTB16 (hw1[6:4] = 010) and UXTAB16/UXTB16 (011) from the
/// data-processing (register) row hw1 = 11111010 0xxx Rn, hw2 = 1111 Rd
/// 1 (0) rot Rm. `None` for the rest of the row (shifts, other extends).
pub(super) fn decode_extend16(hw1: u16, hw2: u16) -> Option<DecodedInsn> {
    let op1 = (hw1 >> 4) & 0x7;
    if hw2 & 0x0080 == 0 || !(op1 == 0b010 || op1 == 0b011) {
        return None;
    }
    let rn = (hw1 & 0xF) as u8;
    let rd = ((hw2 >> 8) & 0xF) as u8;
    let rm = (hw2 & 0xF) as u8;
    // hw2[6] is should-be-zero; Rn = SP is UNPREDICTABLE (Rn = PC is the
    // non-accumulating form).
    if hw2 & 0x0040 != 0 || bad(rd) || bad(rm) || rn == 13 {
        return undef(hw1);
    }
    dsp(DspInsn::Extend16 {
        unsigned: op1 == 0b011,
        rd,
        rn: if rn == 15 { None } else { Some(rn) },
        rm,
        rotation: (((hw2 >> 4) & 0x3) * 8) as u8,
    })
}

/// SSAT16 / USAT16 from the plain-binary-immediate group (caller checks
/// hw1[15:11] = 11110, hw1[9] = 1, hw2[15] = 0):
/// hw1 = 11110 (0) 11 U 01 0 Rn, hw2 = 0 000 Rd 00 (0)(0) sat_imm(4).
/// `None` unless op = 1U010 with imm3:imm2 = 0 (other shifts are SSAT/USAT).
pub(super) fn decode_sat16(hw1: u16, hw2: u16) -> Option<DecodedInsn> {
    let op5 = (hw1 >> 4) & 0x1F;
    if !(op5 == 0b10010 || op5 == 0b11010) || hw2 & 0x70C0 != 0 {
        return None;
    }
    let rn = (hw1 & 0xF) as u8;
    let rd = ((hw2 >> 8) & 0xF) as u8;
    // hw1[10] and hw2[5:4] are should-be-zero.
    if hw1 & 0x0400 != 0 || hw2 & 0x0030 != 0 || bad(rd) || bad(rn) {
        return undef(hw1);
    }
    let unsigned = op5 == 0b11010;
    let sat_imm = (hw2 & 0xF) as u8;
    dsp(DspInsn::Sat16 {
        unsigned,
        rd,
        rn,
        sat: if unsigned { sat_imm } else { sat_imm + 1 },
    })
}

/// PKHBT / PKHTB: data-processing (shifted register) op = 0110 (caller
/// checks hw1[15:9] = 1110101 and hw2[15] = 0):
/// hw1 = 1110101 0110 S Rn, hw2 = (0) imm3 Rd imm2 tb T Rm. S = 1 or
/// T = 1 is UNDEFINED. `None` for every other op.
pub(super) fn decode_pkh(hw1: u16, hw2: u16) -> Option<DecodedInsn> {
    if (hw1 >> 5) & 0xF != 0b0110 {
        return None;
    }
    let rn = (hw1 & 0xF) as u8;
    let rd = ((hw2 >> 8) & 0xF) as u8;
    let rm = (hw2 & 0xF) as u8;
    if hw1 & 0x0010 != 0 || hw2 & 0x0010 != 0 || bad(rd) || bad(rn) || bad(rm) {
        return undef(hw1);
    }
    let tb = hw2 & 0x0020 != 0;
    let imm5 = ((((hw2 >> 12) & 0x7) << 2) | ((hw2 >> 6) & 0x3)) as u8;
    // DecodeImmShift: LSL #imm5 for BT; ASR with imm5 = 0 meaning 32 for TB.
    let shift = if tb && imm5 == 0 { 32 } else { imm5 };
    dsp(DspInsn::Pkh {
        tb,
        rd,
        rn,
        rm,
        shift,
    })
}

/// Multiply row hw1 = 11111011 0 op1(3) Rn, hw2 = Ra Rd 00 op2(2) Rm with
/// op1 != 000 (op1 = 000 is MUL/MLA/MLS, `None`).
pub(super) fn decode_mul(hw1: u16, hw2: u16) -> Option<DecodedInsn> {
    let op1 = (hw1 >> 4) & 0x7;
    if op1 == 0 {
        return None;
    }
    let rn = (hw1 & 0xF) as u8;
    let ra = ((hw2 >> 12) & 0xF) as u8;
    let rd = ((hw2 >> 8) & 0xF) as u8;
    let rm = (hw2 & 0xF) as u8;
    let op2 = (hw2 >> 4) & 0xF; // hw2[7:6] must be 00
    let b1 = op2 & 0b10 != 0;
    let b0 = op2 & 0b01 != 0;
    let acc = if ra == 15 { None } else { Some(ra) };

    let insn = match (op1, op2) {
        (_, 0b0100..) => return undef(hw1),
        (0b001, _) => DspInsn::MulHalf {
            rd,
            rn,
            rm,
            ra: acc,
            n_top: b1,
            m_top: b0,
        },
        (0b010 | 0b100, 0b00 | 0b01) => DspInsn::DualMul {
            subtract: op1 == 0b100,
            exchange: b0,
            rd,
            rn,
            rm,
            ra: acc,
        },
        (0b011, 0b00 | 0b01) => DspInsn::MulWord {
            rd,
            rn,
            rm,
            ra: acc,
            m_top: b0,
        },
        (0b101 | 0b110, 0b00 | 0b01) => {
            let op = match (op1, acc) {
                (0b101, None) => MostSigOp::Mul,
                (0b101, Some(_)) => MostSigOp::Mla,
                // SMMLS with Ra = PC is UNPREDICTABLE (no SMMUL alias).
                (_, None) => return undef(hw1),
                (_, Some(_)) => MostSigOp::Mls,
            };
            DspInsn::MostSigMul {
                op,
                round: b0,
                rd,
                rn,
                rm,
                ra,
            }
        }
        (0b111, 0b00) => DspInsn::Usad8 {
            rd,
            rn,
            rm,
            ra: acc,
        },
        _ => return undef(hw1),
    };
    if bad(rd) || bad(rn) || bad(rm) || ra == 13 {
        return undef(hw1);
    }
    dsp(insn)
}

/// Long multiply row hw1 = 11111011 1 op1(3) Rn, hw2 = RdLo RdHi op2(4)
/// Rm: SMLAL<x><y> (op1 = 100, op2 = 10xy), SMLALD{X} (100, 110x) and
/// SMLSLD{X} (101, 110x). `None` for everything else (SMULL, UMAAL, ...).
pub(super) fn decode_long_mul(hw1: u16, hw2: u16) -> Option<DecodedInsn> {
    let op1 = (hw1 >> 4) & 0x7;
    let op2 = (hw2 >> 4) & 0xF;
    let rn = (hw1 & 0xF) as u8;
    let rdlo = ((hw2 >> 12) & 0xF) as u8;
    let rdhi = ((hw2 >> 8) & 0xF) as u8;
    let rm = (hw2 & 0xF) as u8;
    let insn = match (op1, op2) {
        (0b100, 0b1000..=0b1011) => DspInsn::MulHalfLong {
            rdlo,
            rdhi,
            rn,
            rm,
            n_top: op2 & 0b10 != 0,
            m_top: op2 & 0b01 != 0,
        },
        (0b100 | 0b101, 0b1100 | 0b1101) => DspInsn::DualMulLong {
            subtract: op1 == 0b101,
            exchange: op2 & 1 != 0,
            rdlo,
            rdhi,
            rn,
            rm,
        },
        _ => return None,
    };
    if bad(rdlo) || bad(rdhi) || bad(rn) || bad(rm) || rdlo == rdhi {
        return undef(hw1);
    }
    dsp(insn)
}

// --- Execute ---------------------------------------------------------------

/// `SignedSatQ(value, bits)`.
fn signed_sat(value: i64, bits: u32) -> (i64, bool) {
    let max = (1i64 << (bits - 1)) - 1;
    let min = -(1i64 << (bits - 1));
    if value > max {
        (max, true)
    } else if value < min {
        (min, true)
    } else {
        (value, false)
    }
}

/// `UnsignedSatQ(value, bits)`.
fn unsigned_sat(value: i64, bits: u32) -> (i64, bool) {
    let max = (1i64 << bits) - 1;
    if value > max {
        (max, true)
    } else if value < 0 {
        (0, true)
    } else {
        (value, false)
    }
}

/// Signed 16-bit halfword `idx` (0 = low) of `v`.
fn sh(v: u32, idx: u32) -> i64 {
    (v >> (16 * idx)) as u16 as i16 as i64
}

/// Signed 8-bit byte `idx` of `v`.
fn sb(v: u32, idx: u32) -> i64 {
    (v >> (8 * idx)) as u8 as i8 as i64
}

fn parallel(prefix: ParallelPrefix, op: ParallelOp, n: u32, m: u32, ge: &mut u8) -> u32 {
    let signed = prefix.signed();
    let half = |v: u32, i: u32| {
        if signed {
            sh(v, i)
        } else {
            ((v >> (16 * i)) & 0xFFFF) as i64
        }
    };
    let byte = |v: u32, i: u32| {
        if signed {
            sb(v, i)
        } else {
            ((v >> (8 * i)) & 0xFF) as i64
        }
    };
    // (full-precision lane results, lane width, per-lane "is an add").
    let (lanes, width, adds): ([i64; 4], u32, [bool; 4]) = match op {
        ParallelOp::Add16 => (
            [half(n, 0) + half(m, 0), half(n, 1) + half(m, 1), 0, 0],
            16,
            [true, true, false, false],
        ),
        ParallelOp::Sub16 => (
            [half(n, 0) - half(m, 0), half(n, 1) - half(m, 1), 0, 0],
            16,
            [false; 4],
        ),
        ParallelOp::Asx => (
            [half(n, 0) - half(m, 1), half(n, 1) + half(m, 0), 0, 0],
            16,
            [false, true, false, false],
        ),
        ParallelOp::Sax => (
            [half(n, 0) + half(m, 1), half(n, 1) - half(m, 0), 0, 0],
            16,
            [true, false, false, false],
        ),
        ParallelOp::Add8 => ([0, 1, 2, 3].map(|i| byte(n, i) + byte(m, i)), 8, [true; 4]),
        ParallelOp::Sub8 => ([0, 1, 2, 3].map(|i| byte(n, i) - byte(m, i)), 8, [false; 4]),
    };
    let count = 32 / width;
    let lane_mask = (1u32 << width) - 1;
    let ge_bits_per_lane = 4 / count; // 2 for halfwords, 1 for bytes
    let mut result = 0u32;
    let mut new_ge = 0u8;
    for i in 0..count as usize {
        let v = lanes[i];
        // The Q/UQ forms use SignedSat/UnsignedSat (not the ...SatQ
        // variants) in the ARM ARM pseudocode: they never touch APSR.Q.
        let lane = match prefix {
            ParallelPrefix::S | ParallelPrefix::U => v,
            ParallelPrefix::Q => signed_sat(v, width).0,
            ParallelPrefix::Uq => unsigned_sat(v, width).0,
            ParallelPrefix::Sh | ParallelPrefix::Uh => v >> 1,
        };
        result |= (lane as u32 & lane_mask) << (width * i as u32);
        let ge_set = match prefix {
            ParallelPrefix::S => v >= 0,
            ParallelPrefix::U if adds[i] => v >= 1 << width,
            ParallelPrefix::U => v >= 0,
            _ => false,
        };
        if ge_set {
            new_ge |= (((1u32 << ge_bits_per_lane) - 1) << (ge_bits_per_lane * i as u32)) as u8;
        }
    }
    if matches!(prefix, ParallelPrefix::S | ParallelPrefix::U) {
        *ge = new_ge;
    }
    result
}

/// Sign-extend a 32-bit register value.
fn s32(v: u32) -> i64 {
    v as i32 as i64
}

/// Low 32 bits of `v`, with `true` when `v` does not fit in a signed
/// 32-bit integer (the DSP multiplies' Q condition).
fn wrap_q(v: i64) -> (u32, bool) {
    (v as u32, v != v as i32 as i64)
}

/// Execute a DSP instruction. Always advances the PC (returns `true`,
/// same contract as `execute_insn`).
pub(super) fn execute<P: MainlineProfile>(state: &mut CpuState<P>, insn: &DspInsn) -> bool {
    let r = |state: &CpuState<P>, reg: u8| state.read_reg(reg);
    match *insn {
        DspInsn::Parallel {
            prefix,
            op,
            rd,
            rn,
            rm,
        } => {
            let (n, m) = (r(state, rn), r(state, rm));
            let mut ge = state.apsr.ge;
            let result = parallel(prefix, op, n, m, &mut ge);
            state.apsr.ge = ge;
            state.write_reg(rd, result);
        }

        DspInsn::SatArith { op, rd, rm, rn } => {
            let (m, n) = (s32(r(state, rm)), s32(r(state, rn)));
            let (result, sat) = match op {
                SatArithOp::Qadd => signed_sat(m + n, 32),
                SatArithOp::Qsub => signed_sat(m - n, 32),
                SatArithOp::Qdadd | SatArithOp::Qdsub => {
                    let (doubled, sat1) = signed_sat(2 * n, 32);
                    let sum = if op == SatArithOp::Qdadd {
                        m + doubled
                    } else {
                        m - doubled
                    };
                    let (result, sat2) = signed_sat(sum, 32);
                    (result, sat1 || sat2)
                }
            };
            state.apsr.q |= sat;
            state.write_reg(rd, result as u32);
        }

        DspInsn::Sat16 {
            unsigned,
            rd,
            rn,
            sat,
        } => {
            let n = r(state, rn);
            let mut result = 0u32;
            for i in 0..2 {
                let (v, s) = if unsigned {
                    unsigned_sat(sh(n, i), sat as u32)
                } else {
                    signed_sat(sh(n, i), sat as u32)
                };
                state.apsr.q |= s;
                result |= (v as u32 & 0xFFFF) << (16 * i);
            }
            state.write_reg(rd, result);
        }

        DspInsn::Sel { rd, rn, rm } => {
            let (n, m) = (r(state, rn), r(state, rm));
            let mut mask = 0u32;
            for i in 0..4 {
                if state.apsr.ge & (1 << i) != 0 {
                    mask |= 0xFF << (8 * i);
                }
            }
            state.write_reg(rd, (n & mask) | (m & !mask));
        }

        DspInsn::Usad8 { rd, rn, rm, ra } => {
            let (n, m) = (r(state, rn), r(state, rm));
            let sad: u32 = (0..4)
                .map(|i| ((n >> (8 * i)) as u8).abs_diff((m >> (8 * i)) as u8) as u32)
                .sum();
            let acc = ra.map_or(0, |ra| r(state, ra));
            state.write_reg(rd, acc.wrapping_add(sad));
        }

        DspInsn::Pkh {
            tb,
            rd,
            rn,
            rm,
            shift,
        } => {
            let (n, m) = (r(state, rn), r(state, rm));
            let result = if tb {
                // ASR #32 fills with the sign bit, as ASR #31 does.
                let shifted = (m as i32 >> shift.min(31)) as u32;
                (n & 0xFFFF_0000) | (shifted & 0xFFFF)
            } else {
                ((m << shift) & 0xFFFF_0000) | (n & 0xFFFF)
            };
            state.write_reg(rd, result);
        }

        DspInsn::Extend16 {
            unsigned,
            rd,
            rn,
            rm,
            rotation,
        } => {
            let rotated = r(state, rm).rotate_right(rotation as u32);
            let ext = |b: u32| {
                if unsigned {
                    b & 0xFF
                } else {
                    b as u8 as i8 as i16 as u16 as u32
                }
            };
            let acc = rn.map_or(0, |rn| r(state, rn));
            let lo = (acc as u16).wrapping_add(ext(rotated) as u16);
            let hi = ((acc >> 16) as u16).wrapping_add(ext(rotated >> 16) as u16);
            state.write_reg(rd, ((hi as u32) << 16) | lo as u32);
        }

        DspInsn::MulHalf {
            rd,
            rn,
            rm,
            ra,
            n_top,
            m_top,
        } => {
            let product = sh(r(state, rn), n_top as u32) * sh(r(state, rm), m_top as u32);
            let (result, overflow) = wrap_q(product + ra.map_or(0, |ra| s32(r(state, ra))));
            state.apsr.q |= overflow;
            state.write_reg(rd, result);
        }

        DspInsn::MulWord {
            rd,
            rn,
            rm,
            ra,
            m_top,
        } => {
            let product = s32(r(state, rn)) * sh(r(state, rm), m_top as u32);
            let sum = product + (ra.map_or(0, |ra| s32(r(state, ra))) << 16);
            let (result, overflow) = wrap_q(sum >> 16);
            state.apsr.q |= overflow;
            state.write_reg(rd, result);
        }

        DspInsn::MulHalfLong {
            rdlo,
            rdhi,
            rn,
            rm,
            n_top,
            m_top,
        } => {
            let product = sh(r(state, rn), n_top as u32) * sh(r(state, rm), m_top as u32);
            let acc = ((r(state, rdhi) as u64) << 32) | r(state, rdlo) as u64;
            let result = acc.wrapping_add(product as u64);
            state.write_reg(rdlo, result as u32);
            state.write_reg(rdhi, (result >> 32) as u32);
        }

        DspInsn::DualMul {
            subtract,
            exchange,
            rd,
            rn,
            rm,
            ra,
        } => {
            let (p1, p2) = dual_products(r(state, rn), r(state, rm), exchange);
            let sum = if subtract { p1 - p2 } else { p1 + p2 };
            let (result, overflow) = wrap_q(sum + ra.map_or(0, |ra| s32(r(state, ra))));
            state.apsr.q |= overflow;
            state.write_reg(rd, result);
        }

        DspInsn::DualMulLong {
            subtract,
            exchange,
            rdlo,
            rdhi,
            rn,
            rm,
        } => {
            let (p1, p2) = dual_products(r(state, rn), r(state, rm), exchange);
            let sum = if subtract { p1 - p2 } else { p1 + p2 };
            let acc = ((r(state, rdhi) as u64) << 32) | r(state, rdlo) as u64;
            let result = acc.wrapping_add(sum as u64);
            state.write_reg(rdlo, result as u32);
            state.write_reg(rdhi, (result >> 32) as u32);
        }

        DspInsn::MostSigMul {
            op,
            round,
            rd,
            rn,
            rm,
            ra,
        } => {
            let product = s32(r(state, rn)) * s32(r(state, rm));
            let acc = match op {
                MostSigOp::Mul => 0,
                _ => (r(state, ra) as u64) << 32,
            };
            // Only bits [63:32] are kept, so modulo-2^64 arithmetic is exact.
            let mut value = match op {
                MostSigOp::Mls => acc.wrapping_sub(product as u64),
                _ => acc.wrapping_add(product as u64),
            };
            if round {
                value = value.wrapping_add(0x8000_0000);
            }
            state.write_reg(rd, (value >> 32) as u32);
        }
    }
    true
}

/// The two signed halfword products of the dual multiplies; `exchange`
/// swaps Rm's halfwords first.
fn dual_products(n: u32, m: u32, exchange: bool) -> (i64, i64) {
    let m = if exchange { m.rotate_right(16) } else { m };
    (sh(n, 0) * sh(m, 0), sh(n, 1) * sh(m, 1))
}
