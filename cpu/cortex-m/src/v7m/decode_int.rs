//! Thumb-32 integer ISA completion (Phase R-4): decoders for the
//! ARMv8-M Mainline integer encoding groups that `decode_32bit` did not
//! cover before — register-controlled shifts and extends, the multiply
//! groups, load/store multiple, the "load/store dual or exclusive, table
//! branch" group, 32-bit hints and SSAT/USAT.
//!
//! Kept in its own file so the (large) main decoder only gains dispatch
//! lines. The DSP-extension rows sharing these encoding groups (SXTB16
//! family, `SMLA<x><y>`/SMLAD/SMMUL/USAD8, `SMLAL<x><y>`/SMLALD/SMLSLD,
//! SSAT16/USAT16) are decoded by `mainline::dsp`, which `decode.rs` consults
//! first. Every function here returns `Undefined` for encodings that are
//! UNDEFINED or UNPREDICTABLE (by register choice or register-list size; ARMv8-M ARM,
//! DDI0553): the decoder's policy is to refuse UNPREDICTABLE forms rather
//! than pick a behaviour. Should-be-one / should-be-zero bits are
//! enforced too: every word these decoders accept was `Undefined` before
//! R-4, and a word violating an SBO/SBZ bit is CONSTRAINED UNPREDICTABLE,
//! so THUMB32_COVERAGE.md's permissiveness policy (kind 2: keep the
//! previous behaviour absent hardware evidence) keeps it `Undefined`. The
//! decoder therefore accepts only canonical encodings of these families,
//! and an isa_spec for each family can retire its whole allowlist slice.

use super::decode::{
    AccessSize, DecodedInsn, ExtendOp, HintOp, LongMulOp, MulOp, ReverseOp, ShiftType,
    decode_imm_shift,
};

fn undef(hw1: u16) -> DecodedInsn {
    DecodedInsn::Undefined { halfword: hw1 }
}

/// SP or PC — the registers most integer encodings reject.
fn bad(r: u8) -> bool {
    r == 13 || r == 15
}

/// Data-processing (register), hw1 = 1111 1010 0xxx xxxx, `hw2[15:12]` = 1111:
/// LSL/LSR/ASR/ROR (register) and the (accumulating) extends.
///
/// ```text
/// shift:  hw1 = 11111010 0 type S Rn   hw2 = 1111 Rd 0000 Rm
/// extend: hw1 = 11111010 0 op(3)  Rn   hw2 = 1111 Rd 1 (0) rot Rm
/// ```
pub(super) fn decode_shift_extend_reg(hw1: u16, hw2: u16) -> DecodedInsn {
    let rn = (hw1 & 0xF) as u8;
    let rd = ((hw2 >> 8) & 0xF) as u8;
    let rm = (hw2 & 0xF) as u8;

    if hw2 & 0x0080 == 0 {
        // Register-controlled shift; hw2[6:4] must be 000 (others are
        // unallocated in this row).
        if hw2 & 0x0070 != 0 {
            return undef(hw1);
        }
        if bad(rd) || bad(rn) || bad(rm) {
            return undef(hw1);
        }
        let shift_type = match (hw1 >> 5) & 0x3 {
            0b00 => ShiftType::Lsl,
            0b01 => ShiftType::Lsr,
            0b10 => ShiftType::Asr,
            _ => ShiftType::Ror,
        };
        return DecodedInsn::ShiftRegW {
            shift_type,
            rd,
            rn,
            rm,
            setflags: hw1 & 0x10 != 0,
        };
    }

    // hw2 = 1111 Rd 1 (0) rot Rm: bit 6 is should-be-zero.
    if hw2 & 0x0040 != 0 {
        return undef(hw1);
    }
    let op = match (hw1 >> 4) & 0x7 {
        0b000 => ExtendOp::Sxth,
        0b001 => ExtendOp::Uxth,
        // 0b010 SXTB16/SXTAB16, 0b011 UXTB16/UXTAB16: decoded by
        // `dsp::decode_extend16` before this function is reached.
        0b100 => ExtendOp::Sxtb,
        0b101 => ExtendOp::Uxtb,
        _ => return undef(hw1),
    };
    if bad(rd) || bad(rm) || rn == 13 {
        return undef(hw1);
    }
    let rotation = (((hw2 >> 4) & 0x3) * 8) as u8;
    DecodedInsn::ExtendW {
        op,
        rd,
        rn: if rn == 15 { None } else { Some(rn) },
        rm,
        rotation,
    }
}

/// REV/REV16/REVSH.W from the "miscellaneous operations" row
/// (hw1 = 1111 1010 1001 Rm, hw2 = 1111 Rd 10 op2 Rm). Returns `None` for
/// anything else so the caller keeps its CLZ/RBIT handling. Rm is encoded
/// twice (`hw1[3:0]` and `hw2[3:0]`); unlike the pre-R-4 CLZ/RBIT decode
/// (HIL-gated slice), a mismatching copy is refused (`!Consistent(Rm)` is
/// UNPREDICTABLE and these words were `Undefined` before R-4).
pub(super) fn decode_reverse(hw1: u16, hw2: u16) -> Option<DecodedInsn> {
    if (hw1 >> 4) & 0xF != 0b1001 {
        return None;
    }
    let op = match (hw2 >> 4) & 0xF {
        0b1000 => ReverseOp::Rev,
        0b1001 => ReverseOp::Rev16,
        0b1011 => ReverseOp::Revsh,
        _ => return None,
    };
    let rm = (hw1 & 0xF) as u8;
    let rd = ((hw2 >> 8) & 0xF) as u8;
    if bad(rd) || bad(rm) || (hw2 & 0xF) as u8 != rm {
        return Some(undef(hw1));
    }
    Some(DecodedInsn::ReverseW { op, rd, rm })
}

/// Multiply / multiply-accumulate, hw1 = 1111 1011 0 op1(3) Rn,
/// hw2 = Ra Rd op2(4) Rm. Only op1 = 000 (MUL/MLA/MLS) is base Mainline;
/// the rest of the row (`SMLA<x><y>`, SMLAD, SMMUL, USAD8, ...) is DSP and
/// is decoded by `dsp::decode_mul` first.
pub(super) fn decode_mul_acc(hw1: u16, hw2: u16) -> DecodedInsn {
    let op1 = (hw1 >> 4) & 0x7;
    let op2 = (hw2 >> 4) & 0xF;
    let rn = (hw1 & 0xF) as u8;
    let ra = ((hw2 >> 12) & 0xF) as u8;
    let rd = ((hw2 >> 8) & 0xF) as u8;
    let rm = (hw2 & 0xF) as u8;
    if op1 != 0 {
        return undef(hw1);
    }
    let op = match op2 {
        0b0000 if ra == 15 => MulOp::Mul,
        0b0000 => MulOp::Mla,
        0b0001 if ra != 15 => MulOp::Mls,
        _ => return undef(hw1),
    };
    if bad(rd) || bad(rn) || bad(rm) || ra == 13 {
        return undef(hw1);
    }
    DecodedInsn::MulW { op, rd, rn, rm, ra }
}

/// Long multiply (SDIV/UDIV are matched earlier), hw1 = 1111 1011 1 op1(3)
/// Rn, hw2 = RdLo RdHi op2(4) Rm.
pub(super) fn decode_long_mul(hw1: u16, hw2: u16) -> DecodedInsn {
    let op1 = (hw1 >> 4) & 0x7;
    let op2 = (hw2 >> 4) & 0xF;
    let op = match (op1, op2) {
        (0b000, 0b0000) => LongMulOp::Smull,
        (0b010, 0b0000) => LongMulOp::Umull,
        (0b100, 0b0000) => LongMulOp::Smlal,
        (0b110, 0b0000) => LongMulOp::Umlal,
        // UMAAL is architecturally part of the DSP extension, which the
        // RP2350 Cortex-M33 implements; it is cheap and compilers emit it.
        (0b110, 0b0110) => LongMulOp::Umaal,
        // SMLAL<x><y>, SMLALD, SMLSLD: `dsp::decode_long_mul` (dispatched
        // first).
        _ => return undef(hw1),
    };
    let rn = (hw1 & 0xF) as u8;
    let rdlo = ((hw2 >> 12) & 0xF) as u8;
    let rdhi = ((hw2 >> 8) & 0xF) as u8;
    let rm = (hw2 & 0xF) as u8;
    if bad(rdlo) || bad(rdhi) || bad(rn) || bad(rm) || rdlo == rdhi {
        return undef(hw1);
    }
    DecodedInsn::LongMul {
        op,
        rdlo,
        rdhi,
        rn,
        rm,
    }
}

/// `hw1[15:9]` = 1110100: load/store multiple (`hw1[6]` = 0) or load/store
/// dual / exclusive / table branch (`hw1[6]` = 1).
pub(super) fn decode_ldm_stm_dual_excl(hw1: u16, hw2: u16) -> DecodedInsn {
    if hw1 & 0x0040 == 0 {
        decode_ldm_stm(hw1, hw2)
    } else {
        decode_dual_excl(hw1, hw2)
    }
}

/// LDM/STM (T2): hw1 = 1110100 op(2) 0 W L Rn, op = 01 IA / 10 DB
/// (00/11 are SRS/RFE, not in M-profile). hw2 = P M (0) list(13) for LDM,
/// (0) M (0) list for STM.
///
/// Refused (ARMv8-M UNPREDICTABLE): Rn = PC, fewer than two registers
/// (`BitCount(registers) < 2`; assemblers emit LDR/STR for one register),
/// SP in the list, PC in an STM list, both PC and LR in an LDM list, and
/// writeback with Rn in the list.
fn decode_ldm_stm(hw1: u16, hw2: u16) -> DecodedInsn {
    let op = (hw1 >> 7) & 0x3;
    let decrement_before = match op {
        0b01 => false,
        0b10 => true,
        _ => return undef(hw1),
    };
    let wback = hw1 & 0x0020 != 0;
    let load = hw1 & 0x0010 != 0;
    let rn = (hw1 & 0xF) as u8;
    let register_list = hw2;

    if rn == 15 || register_list.count_ones() < 2 || register_list & (1 << 13) != 0 {
        return undef(hw1);
    }
    if wback && register_list & (1 << rn) != 0 {
        return undef(hw1);
    }
    if load {
        if register_list & 0xC000 == 0xC000 {
            return undef(hw1);
        }
        DecodedInsn::LdmW {
            rn,
            register_list,
            wback,
            decrement_before,
        }
    } else {
        if register_list & 0x8000 != 0 {
            return undef(hw1);
        }
        DecodedInsn::StmW {
            rn,
            register_list,
            wback,
            decrement_before,
        }
    }
}

/// Load/store dual or exclusive, table branch:
/// hw1 = 1110100 P U 1 W L Rn.
fn decode_dual_excl(hw1: u16, hw2: u16) -> DecodedInsn {
    let p = hw1 & 0x0100 != 0;
    let u = hw1 & 0x0080 != 0;
    let w = hw1 & 0x0020 != 0;
    let load = hw1 & 0x0010 != 0;
    let rn = (hw1 & 0xF) as u8;
    let rt = ((hw2 >> 12) & 0xF) as u8;
    let rt2 = ((hw2 >> 8) & 0xF) as u8;

    // SG (Secure Gateway) reuses the LDRD-literal-with-writeback space.
    // The emulator runs everything in one (Secure) state with no SAU, and
    // SG executed in Secure state has no architectural effect, so it
    // executes as NOP.W (the ARM ARM also defines SG as a NOP on a PE
    // without the Security Extension).
    if hw1 == 0xE97F && hw2 == 0xE97F {
        return DecodedInsn::HintW { op: HintOp::Nop };
    }

    if p || w {
        // LDRD/STRD (immediate / literal). imm32 = imm8 << 2.
        let imm8 = (hw2 & 0xFF) as i32 * 4;
        let imm = if u { imm8 } else { -imm8 };
        if load {
            if bad(rt) || bad(rt2) || rt == rt2 {
                return undef(hw1);
            }
            if rn == 15 {
                // Literal form: no writeback (W = 1 is UNPREDICTABLE).
                if w {
                    return undef(hw1);
                }
                return DecodedInsn::LdrdLiteral { rt, rt2, imm };
            }
            if w && (rn == rt || rn == rt2) {
                return undef(hw1);
            }
        } else if rn == 15 || bad(rt) || bad(rt2) || (w && (rn == rt || rn == rt2)) {
            return undef(hw1);
        }
        return DecodedInsn::LoadStoreDual {
            load,
            rt,
            rt2,
            rn,
            imm,
            index: p,
            wback: w,
        };
    }

    // P = 0, W = 0: exclusives, acquire/release, table branch, TT.
    match (u, load) {
        // STREX / TT (U = 0, L = 0).
        (false, false) => {
            if rt == 15 {
                // TT{A}{T}: hw2 = 1111 Rd A T (0)(0)(0)(0)(0)(0).
                let rd = rt2;
                if bad(rd) || rn == 15 || hw2 & 0x003F != 0 {
                    return undef(hw1);
                }
                return DecodedInsn::Tt {
                    rd,
                    rn,
                    unpriv: hw2 & 0x0040 != 0,
                    alt: hw2 & 0x0080 != 0,
                };
            }
            let rd = rt2;
            if bad(rd) || bad(rt) || rn == 15 || rd == rn || rd == rt {
                return undef(hw1);
            }
            DecodedInsn::StoreExclusive {
                size: AccessSize::Word,
                rd,
                rt,
                rn,
                imm: (hw2 & 0xFF) * 4,
                release: false,
            }
        }
        // LDREX (U = 0, L = 1): hw2 = Rt (1111) imm8.
        (false, true) => {
            if bad(rt) || rn == 15 || rt2 != 0xF {
                return undef(hw1);
            }
            DecodedInsn::LoadExclusive {
                size: AccessSize::Word,
                rt,
                rn,
                imm: (hw2 & 0xFF) * 4,
                acquire: false,
            }
        }
        // U = 1: op3 = hw2[7:4] selects the instruction.
        (true, _) => decode_excl_op3(hw1, hw2, load),
    }
}

/// hw1 = 1110 1000 110L Rn (0xE8Cx / 0xE8Dx), op3 = `hw2[7:4]`.
fn decode_excl_op3(hw1: u16, hw2: u16, load: bool) -> DecodedInsn {
    let rn = (hw1 & 0xF) as u8;
    let rt = ((hw2 >> 12) & 0xF) as u8;
    let rd = (hw2 & 0xF) as u8;
    let op3 = (hw2 >> 4) & 0xF;
    // hw2[11:8] is (1)(1)(1)(1) for every exclusive / acquire / release
    // form, and hw2[3:0] (Rd slot) is (1)(1)(1)(1) for the non-exclusive
    // loads, LDA/STL and the load-exclusives.
    let sbo_11_8 = (hw2 >> 8) & 0xF == 0xF;
    let sbo_3_0 = hw2 & 0xF == 0xF;

    if load {
        match op3 {
            0b0000 | 0b0001 => {
                // TBB/TBH: hw2 = (1)(1)(1)(1) (0)(0)(0)(0) 000H Rm.
                let rm = (hw2 & 0xF) as u8;
                if hw2 & 0xFF00 != 0xF000 || rn == 13 || bad(rm) {
                    return undef(hw1);
                }
                return DecodedInsn::TableBranch {
                    half: op3 == 0b0001,
                    rn,
                    rm,
                };
            }
            _ => {}
        }
        let (size, kind) = match op3 {
            0b0100 => (AccessSize::Byte, 0), // LDREXB
            0b0101 => (AccessSize::Half, 0), // LDREXH
            0b1000 => (AccessSize::Byte, 1), // LDAB
            0b1001 => (AccessSize::Half, 1), // LDAH
            0b1010 => (AccessSize::Word, 1), // LDA
            0b1100 => (AccessSize::Byte, 2), // LDAEXB
            0b1101 => (AccessSize::Half, 2), // LDAEXH
            0b1110 => (AccessSize::Word, 2), // LDAEX
            _ => return undef(hw1),
        };
        if bad(rt) || rn == 15 || !sbo_11_8 || !sbo_3_0 {
            return undef(hw1);
        }
        match kind {
            1 => DecodedInsn::LoadAcquire { size, rt, rn },
            _ => DecodedInsn::LoadExclusive {
                size,
                rt,
                rn,
                imm: 0,
                acquire: kind == 2,
            },
        }
    } else {
        let (size, kind) = match op3 {
            0b0100 => (AccessSize::Byte, 0), // STREXB
            0b0101 => (AccessSize::Half, 0), // STREXH
            0b1000 => (AccessSize::Byte, 1), // STLB
            0b1001 => (AccessSize::Half, 1), // STLH
            0b1010 => (AccessSize::Word, 1), // STL
            0b1100 => (AccessSize::Byte, 2), // STLEXB
            0b1101 => (AccessSize::Half, 2), // STLEXH
            0b1110 => (AccessSize::Word, 2), // STLEX
            _ => return undef(hw1),
        };
        if bad(rt) || rn == 15 || !sbo_11_8 {
            return undef(hw1);
        }
        if kind == 1 {
            if !sbo_3_0 {
                return undef(hw1);
            }
            return DecodedInsn::StoreRelease { size, rt, rn };
        }
        if bad(rd) || rd == rn || rd == rt {
            return undef(hw1);
        }
        DecodedInsn::StoreExclusive {
            size,
            rd,
            rt,
            rn,
            imm: 0,
            release: kind == 2,
        }
    }
}

/// 32-bit hints: hw1 = 0xF3AF, hw2 = 10(0)0 (0)000 hint(8). Callers check
/// the fixed and should-be-zero bits (`hw2[15:8]` == 0x80). Unallocated hint numbers (DBG, CSDB, ESB, ...) execute
/// as NOP per the ARM ARM.
pub(super) fn decode_hint(hw2: u16) -> DecodedInsn {
    let op = match hw2 & 0xFF {
        0x01 => HintOp::Yield,
        0x02 => HintOp::Wfe,
        0x03 => HintOp::Wfi,
        0x04 => HintOp::Sev,
        _ => HintOp::Nop,
    };
    DecodedInsn::HintW { op }
}

/// SSAT / USAT from the plain-binary-immediate group: hw1 = 11110 (0) 11
/// U 0 sh 0 Rn, hw2 = 0 imm3 Rd imm2 (0) sat_imm(5). `sh = 1` with
/// imm3:imm2 = 0 is SSAT16/USAT16, decoded by `dsp::decode_sat16` before
/// this function is reached (refused here defensively). Words with the
/// should-be-zero `hw1[10]` / `hw2[5]` set are refused.
pub(super) fn decode_sat(hw1: u16, hw2: u16) -> DecodedInsn {
    if hw1 & 0x0400 != 0 || hw2 & 0x0020 != 0 {
        return undef(hw1);
    }
    let unsigned = hw1 & 0x0080 != 0;
    let sh = ((hw1 >> 5) & 1) as u8;
    let rn = (hw1 & 0xF) as u8;
    let rd = ((hw2 >> 8) & 0xF) as u8;
    let imm5 = ((((hw2 >> 12) & 0x7) << 2) | ((hw2 >> 6) & 0x3)) as u8;
    let sat_imm = (hw2 & 0x1F) as u8;
    if sh == 1 && imm5 == 0 {
        return undef(hw1); // SSAT16 / USAT16: handled by cpu::dsp
    }
    if bad(rd) || bad(rn) {
        return undef(hw1);
    }
    let (shift_type, shift_amount) = decode_imm_shift(sh << 1, imm5);
    if unsigned {
        DecodedInsn::Usat {
            rd,
            rn,
            sat: sat_imm,
            shift_type,
            shift_amount,
        }
    } else {
        DecodedInsn::Ssat {
            rd,
            rn,
            sat: sat_imm + 1,
            shift_type,
            shift_amount,
        }
    }
}
