use super::*;

// ---------------------------------------------------------------------------
// Properties
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// The spec
// ---------------------------------------------------------------------------

// ADD-specific encoding/operand layouts now share AVR_RD_RR_FIELDS /
// AVR_RD_RR_OPERANDS (defined alongside the carry-aware variants). Only
// the per-spec property list remains spec-specific.

const AVR_ADD_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "result == Rd + Rr (mod 256)",
        check: PropertyCheck::RegEq {
            reg_op: 0,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                let r = ops[1] as usize;
                pre.cpu.r[d].wrapping_add(pre.cpu.r[r]) as u64
            },
        },
    },
    Property {
        name: "Z flag",
        check: PropertyCheck::FlagEq {
            flag: SREG_Z,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                let r = ops[1] as usize;
                let (result, _, _) = add_with_carry_u8(pre.cpu.r[d], pre.cpu.r[r], false);
                let (_, z) = nz_u8(result);
                z
            },
        },
    },
    Property {
        name: "N flag",
        check: PropertyCheck::FlagEq {
            flag: SREG_N,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                let r = ops[1] as usize;
                let (result, _, _) = add_with_carry_u8(pre.cpu.r[d], pre.cpu.r[r], false);
                let (n, _) = nz_u8(result);
                n
            },
        },
    },
    Property {
        name: "C flag",
        check: PropertyCheck::FlagEq {
            flag: SREG_C,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                let r = ops[1] as usize;
                let (_, carry, _) = add_with_carry_u8(pre.cpu.r[d], pre.cpu.r[r], false);
                carry
            },
        },
    },
    Property {
        name: "V flag",
        check: PropertyCheck::FlagEq {
            flag: SREG_V,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                let r = ops[1] as usize;
                let (_, _, overflow) = add_with_carry_u8(pre.cpu.r[d], pre.cpu.r[r], false);
                overflow
            },
        },
    },
    Property {
        name: "H flag (half carry)",
        check: PropertyCheck::FlagEq {
            flag: SREG_H,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                let r = ops[1] as usize;
                let rd = pre.cpu.r[d];
                let rr = pre.cpu.r[r];
                let (result, _, _) = add_with_carry_u8(rd, rr, false);
                half_carry_add_u8(rd, rr, result)
            },
        },
    },
    Property {
        name: "S flag (S == N XOR V)",
        check: PropertyCheck::Custom(prop_avr_carry_s),
    },
    Property {
        name: "PC advances by 1 word",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

// ATmega328P `ADD Rd, Rr` specification.
avr_rd_rr_spec!(AVR_ADD, "AVR ADD (Rd, Rr)", 0x0C00, AVR_ADD_PROPERTIES);

// ---------------------------------------------------------------------------
// AVR `SUB Rd, Rr` — Phase S-2 Step 3 arithmetic sibling of ADD
// ---------------------------------------------------------------------------
//
// Encoding: `0001 10rd dddd rrrr` → 0x1800 base. Same split-field for `r`
// as ADD (`r[4]` at bit 9, `r[3:0]` at bits [3:0]).
//
// Per ATmega328P datasheet §6.4.101:
//   Rd ← Rd - Rr
//   H = !Rd3·Rr3 + Rr3·R3 + R3·!Rd3                (half-borrow)
//   S = N XOR V                                    (sign flag)
//   V = Rd7·!Rr7·!R7 + !Rd7·Rr7·R7                 (signed overflow)
//   N = R7                                         (result MSB)
//   Z = (R == 0)
//   C = !Rd7·Rr7 + Rr7·R7 + R7·!Rd7                (unsigned borrow)
//
// Critical contrast with RP2040 SUBS: AVR `C = 1` on subtract means
// *borrow happened*, opposite of ARM's "no borrow" convention. See
// `core/src/isa_spec/bv.rs::sub_with_borrow_u8` for the helper the
// properties call.

const AVR_SUB_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "result == Rd - Rr (mod 256)",
        check: PropertyCheck::RegEq {
            reg_op: 0,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                let r = ops[1] as usize;
                pre.cpu.r[d].wrapping_sub(pre.cpu.r[r]) as u64
            },
        },
    },
    Property {
        name: "Z flag",
        check: PropertyCheck::FlagEq {
            flag: SREG_Z,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                let r = ops[1] as usize;
                let (result, _, _) = sub_with_borrow_u8(pre.cpu.r[d], pre.cpu.r[r], false);
                let (_, z) = nz_u8(result);
                z
            },
        },
    },
    Property {
        name: "N flag",
        check: PropertyCheck::FlagEq {
            flag: SREG_N,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                let r = ops[1] as usize;
                let (result, _, _) = sub_with_borrow_u8(pre.cpu.r[d], pre.cpu.r[r], false);
                let (n, _) = nz_u8(result);
                n
            },
        },
    },
    Property {
        name: "C flag (AVR convention: 1 = borrow)",
        check: PropertyCheck::FlagEq {
            flag: SREG_C,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                let r = ops[1] as usize;
                let (_, borrow, _) = sub_with_borrow_u8(pre.cpu.r[d], pre.cpu.r[r], false);
                borrow
            },
        },
    },
    Property {
        name: "V flag",
        check: PropertyCheck::FlagEq {
            flag: SREG_V,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                let r = ops[1] as usize;
                let (_, _, overflow) = sub_with_borrow_u8(pre.cpu.r[d], pre.cpu.r[r], false);
                overflow
            },
        },
    },
    Property {
        name: "H flag (half-borrow)",
        check: PropertyCheck::FlagEq {
            flag: SREG_H,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                let r = ops[1] as usize;
                let rd = pre.cpu.r[d];
                let rr = pre.cpu.r[r];
                let (result, _, _) = sub_with_borrow_u8(rd, rr, false);
                half_borrow_sub_u8(rd, rr, result)
            },
        },
    },
    Property {
        name: "S flag (S == N XOR V)",
        check: PropertyCheck::Custom(prop_avr_carry_s),
    },
    Property {
        name: "PC advances by 1 word",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

// ATmega328P `SUB Rd, Rr` specification.
avr_rd_rr_spec!(AVR_SUB, "AVR SUB (Rd, Rr)", 0x1800, AVR_SUB_PROPERTIES);

// ===== ADC =====

/// ADC `r[d] = pre.r[d] + pre.r[r] + pre.C` (mod 256). Custom because
/// the carry-in is read from `pre.cpu.flag(SREG_C)`, not an encoded
/// operand position the typed `RegEq.expected` closure could see
/// without state access.
fn prop_avr_adc_result(
    pre: &AvrTestState,
    post: &AvrTestState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let d = ops[0] as usize;
    let r = ops[1] as usize;
    let c_in = pre.cpu.flag(SREG_C);
    let (expected, _, _) = add_with_carry_u8(pre.cpu.r[d], pre.cpu.r[r], c_in);
    if post.cpu.r[d] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("AVR ADC result mismatch"))
    }
}

fn prop_avr_adc_n(pre: &AvrTestState, post: &AvrTestState, ops: &[u64]) -> Result<(), PropFailure> {
    let d = ops[0] as usize;
    let r = ops[1] as usize;
    let (result, _, _) = add_with_carry_u8(pre.cpu.r[d], pre.cpu.r[r], pre.cpu.flag(SREG_C));
    let (n, _) = nz_u8(result);
    if post.cpu.flag(SREG_N) == n {
        Ok(())
    } else {
        Err(PropFailure::new("AVR ADC N flag mismatch"))
    }
}

fn prop_avr_adc_z_preserve(
    pre: &AvrTestState,
    post: &AvrTestState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let d = ops[0] as usize;
    let r = ops[1] as usize;
    let (result, _, _) = add_with_carry_u8(pre.cpu.r[d], pre.cpu.r[r], pre.cpu.flag(SREG_C));
    let expected = if result == 0 {
        pre.cpu.flag(SREG_Z)
    } else {
        false
    };
    if post.cpu.flag(SREG_Z) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "AVR ADC Z mismatch (Z_post must be Z_pre when result==0, else false)",
        ))
    }
}

fn prop_avr_adc_c(pre: &AvrTestState, post: &AvrTestState, ops: &[u64]) -> Result<(), PropFailure> {
    let d = ops[0] as usize;
    let r = ops[1] as usize;
    let (_, carry, _) = add_with_carry_u8(pre.cpu.r[d], pre.cpu.r[r], pre.cpu.flag(SREG_C));
    if post.cpu.flag(SREG_C) == carry {
        Ok(())
    } else {
        Err(PropFailure::new("AVR ADC C flag mismatch"))
    }
}

fn prop_avr_adc_v(pre: &AvrTestState, post: &AvrTestState, ops: &[u64]) -> Result<(), PropFailure> {
    let d = ops[0] as usize;
    let r = ops[1] as usize;
    let (_, _, overflow) = add_with_carry_u8(pre.cpu.r[d], pre.cpu.r[r], pre.cpu.flag(SREG_C));
    if post.cpu.flag(SREG_V) == overflow {
        Ok(())
    } else {
        Err(PropFailure::new("AVR ADC V flag mismatch"))
    }
}

fn prop_avr_adc_h(pre: &AvrTestState, post: &AvrTestState, ops: &[u64]) -> Result<(), PropFailure> {
    let d = ops[0] as usize;
    let r = ops[1] as usize;
    let rd = pre.cpu.r[d];
    let rr = pre.cpu.r[r];
    let (result, _, _) = add_with_carry_u8(rd, rr, pre.cpu.flag(SREG_C));
    let expected = half_carry_add_u8(rd, rr, result);
    if post.cpu.flag(SREG_H) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("AVR ADC H flag mismatch"))
    }
}

const AVR_ADC_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "result == Rd + Rr + C (mod 256)",
        check: PropertyCheck::Custom(prop_avr_adc_result),
    },
    Property {
        name: "Z preserved when result == 0 (multi-byte chain)",
        check: PropertyCheck::Custom(prop_avr_adc_z_preserve),
    },
    Property {
        name: "N flag",
        check: PropertyCheck::Custom(prop_avr_adc_n),
    },
    Property {
        name: "C flag",
        check: PropertyCheck::Custom(prop_avr_adc_c),
    },
    Property {
        name: "V flag",
        check: PropertyCheck::Custom(prop_avr_adc_v),
    },
    Property {
        name: "H flag (half carry)",
        check: PropertyCheck::Custom(prop_avr_adc_h),
    },
    Property {
        name: "S flag (S == N XOR V)",
        check: PropertyCheck::Custom(prop_avr_carry_s),
    },
    Property {
        name: "T unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_T),
    },
    Property {
        name: "I unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_I),
    },
    Property {
        name: "PC advances by 1 word",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

avr_carry_rd_rr_spec!(AVR_ADC, "AVR ADC (Rd, Rr)", 0x1C00, AVR_ADC_PROPERTIES);

// ===== SBC =====

pub(super) fn prop_avr_sbc_result(
    pre: &AvrTestState,
    post: &AvrTestState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let d = ops[0] as usize;
    let r = ops[1] as usize;
    let c_in = pre.cpu.flag(SREG_C);
    let (expected, _, _) = sub_with_borrow_u8(pre.cpu.r[d], pre.cpu.r[r], c_in);
    if post.cpu.r[d] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("AVR SBC result mismatch"))
    }
}

pub(super) fn prop_avr_sbc_n(
    pre: &AvrTestState,
    post: &AvrTestState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let d = ops[0] as usize;
    let r = ops[1] as usize;
    let (result, _, _) = sub_with_borrow_u8(pre.cpu.r[d], pre.cpu.r[r], pre.cpu.flag(SREG_C));
    let (n, _) = nz_u8(result);
    if post.cpu.flag(SREG_N) == n {
        Ok(())
    } else {
        Err(PropFailure::new("AVR SBC N flag mismatch"))
    }
}

pub(super) fn prop_avr_sbc_z_preserve(
    pre: &AvrTestState,
    post: &AvrTestState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let d = ops[0] as usize;
    let r = ops[1] as usize;
    let (result, _, _) = sub_with_borrow_u8(pre.cpu.r[d], pre.cpu.r[r], pre.cpu.flag(SREG_C));
    let expected = if result == 0 {
        pre.cpu.flag(SREG_Z)
    } else {
        false
    };
    if post.cpu.flag(SREG_Z) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "AVR SBC Z mismatch (Z_post must be Z_pre when result==0, else false)",
        ))
    }
}

pub(super) fn prop_avr_sbc_c(
    pre: &AvrTestState,
    post: &AvrTestState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let d = ops[0] as usize;
    let r = ops[1] as usize;
    let (_, borrow, _) = sub_with_borrow_u8(pre.cpu.r[d], pre.cpu.r[r], pre.cpu.flag(SREG_C));
    if post.cpu.flag(SREG_C) == borrow {
        Ok(())
    } else {
        Err(PropFailure::new("AVR SBC C flag mismatch"))
    }
}

pub(super) fn prop_avr_sbc_v(
    pre: &AvrTestState,
    post: &AvrTestState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let d = ops[0] as usize;
    let r = ops[1] as usize;
    let (_, _, overflow) = sub_with_borrow_u8(pre.cpu.r[d], pre.cpu.r[r], pre.cpu.flag(SREG_C));
    if post.cpu.flag(SREG_V) == overflow {
        Ok(())
    } else {
        Err(PropFailure::new("AVR SBC V flag mismatch"))
    }
}

pub(super) fn prop_avr_sbc_h(
    pre: &AvrTestState,
    post: &AvrTestState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let d = ops[0] as usize;
    let r = ops[1] as usize;
    let rd = pre.cpu.r[d];
    let rr = pre.cpu.r[r];
    let (result, _, _) = sub_with_borrow_u8(rd, rr, pre.cpu.flag(SREG_C));
    let expected = half_borrow_sub_u8(rd, rr, result);
    if post.cpu.flag(SREG_H) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("AVR SBC H flag mismatch"))
    }
}

const AVR_SBC_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "result == Rd - Rr - C (mod 256)",
        check: PropertyCheck::Custom(prop_avr_sbc_result),
    },
    Property {
        name: "Z preserved when result == 0",
        check: PropertyCheck::Custom(prop_avr_sbc_z_preserve),
    },
    Property {
        name: "N flag",
        check: PropertyCheck::Custom(prop_avr_sbc_n),
    },
    Property {
        name: "C flag (borrow)",
        check: PropertyCheck::Custom(prop_avr_sbc_c),
    },
    Property {
        name: "V flag",
        check: PropertyCheck::Custom(prop_avr_sbc_v),
    },
    Property {
        name: "H flag (half borrow)",
        check: PropertyCheck::Custom(prop_avr_sbc_h),
    },
    Property {
        name: "S flag (S == N XOR V)",
        check: PropertyCheck::Custom(prop_avr_carry_s),
    },
    Property {
        name: "T unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_T),
    },
    Property {
        name: "I unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_I),
    },
    Property {
        name: "PC advances by 1 word",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

avr_carry_rd_rr_spec!(AVR_SBC, "AVR SBC (Rd, Rr)", 0x0800, AVR_SBC_PROPERTIES);

// ---------------------------------------------------------------------------
// Phase S-2 Step 57 — AVR MUL Rd, Rr (8x8 → 16-bit unsigned, R1:R0)
// ---------------------------------------------------------------------------
//
// Encoding `1001_11rd_dddd_rrrr` (0x9C00). Implicit destination pair
// R1:R0 — the only AVR specs (so far) where the result lands in
// fixed registers rather than the encoded `d`. Rd and Rr are
// restricted to 2..=31 to avoid aliasing with the result registers;
// the aliased forms are valid AVR but the post-state `Rd unchanged`
// invariant doesn't hold for d ∈ {0, 1}, so a separate spec would
// be needed.
//
// Per ATmega328P datasheet §6.4.94:
//   R1:R0 ← Rd × Rr (unsigned)
//   C ← R1[7]   (= bit 15 of the 16-bit result)
//   Z ← (R1:R0 == 0)
//   N, V, S, H, T, I unchanged
//   PC += 2
//
// Cycle count is 2 but the spec doesn't model cycles; it asserts
// state.

fn prop_mul_r0(pre: &AvrTestState, post: &AvrTestState, ops: &[u64]) -> Result<(), PropFailure> {
    let d = ops[0] as usize;
    let r = ops[1] as usize;
    let result = (pre.cpu.r[d] as u16) * (pre.cpu.r[r] as u16);
    let expected = result as u8;
    if post.cpu.r[0] == expected {
        Ok(())
    } else {
        Err(PropFailure::new_owned(format!(
            "MUL r0 (low byte): expected {:#04X}, got {:#04X}",
            expected, post.cpu.r[0]
        )))
    }
}

fn prop_mul_r1(pre: &AvrTestState, post: &AvrTestState, ops: &[u64]) -> Result<(), PropFailure> {
    let d = ops[0] as usize;
    let r = ops[1] as usize;
    let result = (pre.cpu.r[d] as u16) * (pre.cpu.r[r] as u16);
    let expected = (result >> 8) as u8;
    if post.cpu.r[1] == expected {
        Ok(())
    } else {
        Err(PropFailure::new_owned(format!(
            "MUL r1 (high byte): expected {:#04X}, got {:#04X}",
            expected, post.cpu.r[1]
        )))
    }
}

/// All GPRs except R0 / R1 unchanged. Rd and Rr are bounded to 2..=31
/// in [`AVR_MUL_OPERANDS`], so they are always disjoint from the
/// result pair — no per-spec aliasing branch needed.
fn prop_mul_other_regs_unchanged(
    pre: &AvrTestState,
    post: &AvrTestState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    for i in 2..32 {
        if pre.cpu.r[i] != post.cpu.r[i] {
            return Err(PropFailure::new_owned(format!(
                "MUL must not modify r{} (only r0/r1 are written)",
                i
            )));
        }
    }
    Ok(())
}

const AVR_MUL_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "r0 == low byte of (Rd * Rr)",
        check: PropertyCheck::Custom(prop_mul_r0),
    },
    Property {
        name: "r1 == high byte of (Rd * Rr)",
        check: PropertyCheck::Custom(prop_mul_r1),
    },
    Property {
        name: "C == bit 15 of result",
        check: PropertyCheck::FlagEq {
            flag: SREG_C,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                let r = ops[1] as usize;
                let result = (pre.cpu.r[d] as u16) * (pre.cpu.r[r] as u16);
                result & 0x8000 != 0
            },
        },
    },
    Property {
        name: "Z == (result == 0)",
        check: PropertyCheck::FlagEq {
            flag: SREG_Z,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                let r = ops[1] as usize;
                let result = (pre.cpu.r[d] as u16) * (pre.cpu.r[r] as u16);
                result == 0
            },
        },
    },
    Property {
        name: "N flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_N),
    },
    Property {
        name: "V flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_V),
    },
    Property {
        name: "S flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_S),
    },
    Property {
        name: "H flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_H),
    },
    Property {
        name: "T flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_T),
    },
    Property {
        name: "I flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_I),
    },
    Property {
        name: "all GPRs except R0/R1 unchanged",
        check: PropertyCheck::Custom(prop_mul_other_regs_unchanged),
    },
    Property {
        name: "PC advances by 1 word",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

pub const AVR_MUL: InstructionSpec<AvrTestState> = InstructionSpec {
    name: "AVR MUL Rd, Rr",
    encoding: Encoding {
        base: 0x0000_9C00,
        width: 2,
        operand_fields: AVR_RD_RR_FIELDS,
    },
    operands: AVR_MUL_OPERANDS,
    setup: setup_avr_rd_rr::<0x9C00>,
    execute: avr_execute_rd_rr,
    properties: AVR_MUL_PROPERTIES,
};

// ---------------------------------------------------------------------------
// Phase S-2 Step 58 — AVR MULS Rd, Rr (signed × signed → 16-bit, R1:R0)
// ---------------------------------------------------------------------------
//
// Encoding `0000_0010_dddd_rrrr` (0x0200). Both Rd and Rr are
// constrained to R16..R31 by the encoding (4-bit fields with an
// implicit +16 offset). Same R1:R0 implicit destination as MUL,
// but with signed semantics:
//
//   R1:R0 ← (i8(Rd) * i8(Rr)) as u16   (sign-extend each byte to i16
//                                         before multiply, low/high
//                                         bytes of the wrapping i16
//                                         product land in R0/R1)
//   C ← bit 15 of result
//   Z ← (result == 0)
//   N, V, S, H, T, I unchanged
//   PC += 2
//
// Aliasing with R0/R1 is impossible (Rd, Rr ∈ R16..R31), so the
// "all GPRs except R0/R1 unchanged" property is straightforward.
//
// Operand convention: ops[0] = d_raw (encoded 0..=15), actual
// register = 16 + d_raw. Property closures resolve the actual
// register via [`muls_d_reg`] / [`muls_r_reg`].

fn prop_muls_signed_result_r0(
    pre: &AvrTestState,
    post: &AvrTestState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let d = muls_d_reg(ops);
    let r = muls_r_reg(ops);
    let result = (pre.cpu.r[d] as i8 as i16).wrapping_mul(pre.cpu.r[r] as i8 as i16) as u16;
    let expected = result as u8;
    if post.cpu.r[0] == expected {
        Ok(())
    } else {
        Err(PropFailure::new_owned(format!(
            "MULS r0 (low byte): expected {:#04X}, got {:#04X}",
            expected, post.cpu.r[0]
        )))
    }
}

fn prop_muls_signed_result_r1(
    pre: &AvrTestState,
    post: &AvrTestState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let d = muls_d_reg(ops);
    let r = muls_r_reg(ops);
    let result = (pre.cpu.r[d] as i8 as i16).wrapping_mul(pre.cpu.r[r] as i8 as i16) as u16;
    let expected = (result >> 8) as u8;
    if post.cpu.r[1] == expected {
        Ok(())
    } else {
        Err(PropFailure::new_owned(format!(
            "MULS r1 (high byte): expected {:#04X}, got {:#04X}",
            expected, post.cpu.r[1]
        )))
    }
}

fn prop_muls_other_regs_unchanged(
    pre: &AvrTestState,
    post: &AvrTestState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    for i in 2..32 {
        if pre.cpu.r[i] != post.cpu.r[i] {
            return Err(PropFailure::new_owned(format!(
                "MULS must not modify r{} (only r0/r1 are written)",
                i
            )));
        }
    }
    Ok(())
}

const AVR_MULS_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "r0 == low byte of (i8(Rd) * i8(Rr))",
        check: PropertyCheck::Custom(prop_muls_signed_result_r0),
    },
    Property {
        name: "r1 == high byte of (i8(Rd) * i8(Rr))",
        check: PropertyCheck::Custom(prop_muls_signed_result_r1),
    },
    Property {
        name: "C == bit 15 of result",
        check: PropertyCheck::FlagEq {
            flag: SREG_C,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = muls_d_reg(ops);
                let r = muls_r_reg(ops);
                let result =
                    (pre.cpu.r[d] as i8 as i16).wrapping_mul(pre.cpu.r[r] as i8 as i16) as u16;
                result & 0x8000 != 0
            },
        },
    },
    Property {
        name: "Z == (result == 0)",
        check: PropertyCheck::FlagEq {
            flag: SREG_Z,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = muls_d_reg(ops);
                let r = muls_r_reg(ops);
                let result =
                    (pre.cpu.r[d] as i8 as i16).wrapping_mul(pre.cpu.r[r] as i8 as i16) as u16;
                result == 0
            },
        },
    },
    Property {
        name: "N flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_N),
    },
    Property {
        name: "V flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_V),
    },
    Property {
        name: "S flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_S),
    },
    Property {
        name: "H flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_H),
    },
    Property {
        name: "T flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_T),
    },
    Property {
        name: "I flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_I),
    },
    Property {
        name: "all GPRs except R0/R1 unchanged",
        check: PropertyCheck::Custom(prop_muls_other_regs_unchanged),
    },
    Property {
        name: "PC advances by 1 word",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

pub const AVR_MULS: InstructionSpec<AvrTestState> = InstructionSpec {
    name: "AVR MULS Rd, Rr",
    encoding: Encoding {
        base: 0x0000_0200,
        width: 2,
        operand_fields: AVR_MULS_FIELDS,
    },
    operands: AVR_MULS_OPERANDS,
    setup: setup_avr_muls,
    execute: avr_execute_rd_rr,
    properties: AVR_MULS_PROPERTIES,
};

// ---------------------------------------------------------------------------
// Phase S-2 Step 59 — AVR MULSU Rd, Rr (signed × unsigned → 16-bit, R1:R0)
// ---------------------------------------------------------------------------
//
// Encoding `0000_0011_0ddd_0rrr` (0x0300). Both Rd and Rr are
// constrained to R16..R23 by the encoding (3-bit fields with implicit
// +16 offset). Mixed-sign multiplication: Rd treated as i8, Rr as u8.
//
// Result formula: `(i8(Rd) as i16) * (u8(Rr) as i16)` (= Rd
// sign-extended × Rr zero-extended), wrapping to i16 then stored
// to R1:R0 as u16.
//
// Same flag effects as MUL/MULS: C ← bit 15, Z ← (result == 0),
// other 6 SREG bits unchanged.

fn prop_mulsu_result_r0(
    pre: &AvrTestState,
    post: &AvrTestState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let d = mulsu_d_reg(ops);
    let r = mulsu_r_reg(ops);
    let result = (pre.cpu.r[d] as i8 as i16).wrapping_mul(pre.cpu.r[r] as i16) as u16;
    let expected = result as u8;
    if post.cpu.r[0] == expected {
        Ok(())
    } else {
        Err(PropFailure::new_owned(format!(
            "MULSU r0 (low byte): expected {:#04X}, got {:#04X}",
            expected, post.cpu.r[0]
        )))
    }
}

fn prop_mulsu_result_r1(
    pre: &AvrTestState,
    post: &AvrTestState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let d = mulsu_d_reg(ops);
    let r = mulsu_r_reg(ops);
    let result = (pre.cpu.r[d] as i8 as i16).wrapping_mul(pre.cpu.r[r] as i16) as u16;
    let expected = (result >> 8) as u8;
    if post.cpu.r[1] == expected {
        Ok(())
    } else {
        Err(PropFailure::new_owned(format!(
            "MULSU r1 (high byte): expected {:#04X}, got {:#04X}",
            expected, post.cpu.r[1]
        )))
    }
}

fn prop_mulsu_other_regs_unchanged(
    pre: &AvrTestState,
    post: &AvrTestState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    for i in 2..32 {
        if pre.cpu.r[i] != post.cpu.r[i] {
            return Err(PropFailure::new_owned(format!(
                "MULSU must not modify r{} (only r0/r1 are written)",
                i
            )));
        }
    }
    Ok(())
}

const AVR_MULSU_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "r0 == low byte of (i8(Rd) * u8(Rr))",
        check: PropertyCheck::Custom(prop_mulsu_result_r0),
    },
    Property {
        name: "r1 == high byte of (i8(Rd) * u8(Rr))",
        check: PropertyCheck::Custom(prop_mulsu_result_r1),
    },
    Property {
        name: "C == bit 15 of result",
        check: PropertyCheck::FlagEq {
            flag: SREG_C,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = mulsu_d_reg(ops);
                let r = mulsu_r_reg(ops);
                let result = (pre.cpu.r[d] as i8 as i16).wrapping_mul(pre.cpu.r[r] as i16) as u16;
                result & 0x8000 != 0
            },
        },
    },
    Property {
        name: "Z == (result == 0)",
        check: PropertyCheck::FlagEq {
            flag: SREG_Z,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = mulsu_d_reg(ops);
                let r = mulsu_r_reg(ops);
                let result = (pre.cpu.r[d] as i8 as i16).wrapping_mul(pre.cpu.r[r] as i16) as u16;
                result == 0
            },
        },
    },
    Property {
        name: "N flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_N),
    },
    Property {
        name: "V flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_V),
    },
    Property {
        name: "S flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_S),
    },
    Property {
        name: "H flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_H),
    },
    Property {
        name: "T flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_T),
    },
    Property {
        name: "I flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_I),
    },
    Property {
        name: "all GPRs except R0/R1 unchanged",
        check: PropertyCheck::Custom(prop_mulsu_other_regs_unchanged),
    },
    Property {
        name: "PC advances by 1 word",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

pub const AVR_MULSU: InstructionSpec<AvrTestState> = InstructionSpec {
    name: "AVR MULSU Rd, Rr",
    encoding: Encoding {
        base: 0x0000_0300,
        width: 2,
        operand_fields: AVR_MULSU_FIELDS,
    },
    operands: AVR_MULSU_OPERANDS,
    setup: setup_avr_mulsu_family::<0x0300>,
    execute: avr_execute_rd_rr,
    properties: AVR_MULSU_PROPERTIES,
};

// ---------------------------------------------------------------------------
// Phase S-2 Step 60 — AVR FMUL / FMULS / FMULSU (fractional × 3 variants)
// ---------------------------------------------------------------------------
//
// Encodings (all share the 0x0300 family):
//   FMUL    Rd, Rr  (0x0308)  unsigned fractional   (Q1.7 × Q1.7 → Q1.15)
//   FMULS   Rd, Rr  (0x0380)  signed × signed fractional
//   FMULSU  Rd, Rr  (0x0388)  signed × unsigned fractional
//
// Same operand layout as MULSU: 3-bit `d_raw`/`r_raw` mapping to
// R16..R23. Result lands in R1:R0 after a 1-bit left shift of the
// underlying multiplication. C is set to bit 15 of the *pre-shift*
// product (= the bit that would have been bit 16 after the shift).
// Z is computed on the *post-shift* result (= R1:R0).
//
// All three reuse `setup_avr_mulsu_family<BASE>` with their own base.

// =============================== FMUL ===============================
//
// (u8 × u8) << 1, all in u16 arithmetic.

fn fmul_unshifted(pre: &AvrTestState, ops: &[u64]) -> u16 {
    let d = mulsu_d_reg(ops);
    let r = mulsu_r_reg(ops);
    (pre.cpu.r[d] as u16).wrapping_mul(pre.cpu.r[r] as u16)
}

fn prop_fmul_r0(pre: &AvrTestState, post: &AvrTestState, ops: &[u64]) -> Result<(), PropFailure> {
    let shifted = fmul_unshifted(pre, ops).wrapping_shl(1);
    if post.cpu.r[0] == shifted as u8 {
        Ok(())
    } else {
        Err(PropFailure::new_owned(format!(
            "FMUL r0: expected {:#04X}, got {:#04X}",
            shifted as u8, post.cpu.r[0]
        )))
    }
}

fn prop_fmul_r1(pre: &AvrTestState, post: &AvrTestState, ops: &[u64]) -> Result<(), PropFailure> {
    let shifted = fmul_unshifted(pre, ops).wrapping_shl(1);
    if post.cpu.r[1] == (shifted >> 8) as u8 {
        Ok(())
    } else {
        Err(PropFailure::new_owned(format!(
            "FMUL r1: expected {:#04X}, got {:#04X}",
            (shifted >> 8) as u8,
            post.cpu.r[1]
        )))
    }
}

const AVR_FMUL_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "r0 == low byte of (Rd * Rr) << 1",
        check: PropertyCheck::Custom(prop_fmul_r0),
    },
    Property {
        name: "r1 == high byte of (Rd * Rr) << 1",
        check: PropertyCheck::Custom(prop_fmul_r1),
    },
    Property {
        name: "C == bit 15 of pre-shift product",
        check: PropertyCheck::FlagEq {
            flag: SREG_C,
            expected: |pre: &AvrTestState, ops: &[u64]| fmul_unshifted(pre, ops) & 0x8000 != 0,
        },
    },
    Property {
        name: "Z == (post-shift result == 0)",
        check: PropertyCheck::FlagEq {
            flag: SREG_Z,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                fmul_unshifted(pre, ops).wrapping_shl(1) == 0
            },
        },
    },
    Property {
        name: "N flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_N),
    },
    Property {
        name: "V flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_V),
    },
    Property {
        name: "S flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_S),
    },
    Property {
        name: "H flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_H),
    },
    Property {
        name: "T flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_T),
    },
    Property {
        name: "I flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_I),
    },
    Property {
        name: "all GPRs except R0/R1 unchanged",
        check: PropertyCheck::Custom(prop_mulsu_other_regs_unchanged),
    },
    Property {
        name: "PC advances by 1 word",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

pub const AVR_FMUL: InstructionSpec<AvrTestState> = InstructionSpec {
    name: "AVR FMUL Rd, Rr",
    encoding: Encoding {
        base: 0x0000_0308,
        width: 2,
        operand_fields: AVR_MULSU_FIELDS,
    },
    operands: AVR_MULSU_OPERANDS,
    setup: setup_avr_mulsu_family::<0x0308>,
    execute: avr_execute_rd_rr,
    properties: AVR_FMUL_PROPERTIES,
};

// =============================== FMULS ===============================
//
// (i8 × i8) << 1, signed-extended to i16 then back to u16 for storage.

fn fmuls_unshifted(pre: &AvrTestState, ops: &[u64]) -> u16 {
    let d = mulsu_d_reg(ops);
    let r = mulsu_r_reg(ops);
    (pre.cpu.r[d] as i8 as i16).wrapping_mul(pre.cpu.r[r] as i8 as i16) as u16
}

fn prop_fmuls_r0(pre: &AvrTestState, post: &AvrTestState, ops: &[u64]) -> Result<(), PropFailure> {
    let shifted = fmuls_unshifted(pre, ops).wrapping_shl(1);
    if post.cpu.r[0] == shifted as u8 {
        Ok(())
    } else {
        Err(PropFailure::new_owned(format!(
            "FMULS r0: expected {:#04X}, got {:#04X}",
            shifted as u8, post.cpu.r[0]
        )))
    }
}

fn prop_fmuls_r1(pre: &AvrTestState, post: &AvrTestState, ops: &[u64]) -> Result<(), PropFailure> {
    let shifted = fmuls_unshifted(pre, ops).wrapping_shl(1);
    if post.cpu.r[1] == (shifted >> 8) as u8 {
        Ok(())
    } else {
        Err(PropFailure::new_owned(format!(
            "FMULS r1: expected {:#04X}, got {:#04X}",
            (shifted >> 8) as u8,
            post.cpu.r[1]
        )))
    }
}

const AVR_FMULS_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "r0 == low byte of (i8(Rd) * i8(Rr)) << 1",
        check: PropertyCheck::Custom(prop_fmuls_r0),
    },
    Property {
        name: "r1 == high byte of (i8(Rd) * i8(Rr)) << 1",
        check: PropertyCheck::Custom(prop_fmuls_r1),
    },
    Property {
        name: "C == bit 15 of pre-shift product",
        check: PropertyCheck::FlagEq {
            flag: SREG_C,
            expected: |pre: &AvrTestState, ops: &[u64]| fmuls_unshifted(pre, ops) & 0x8000 != 0,
        },
    },
    Property {
        name: "Z == (post-shift result == 0)",
        check: PropertyCheck::FlagEq {
            flag: SREG_Z,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                fmuls_unshifted(pre, ops).wrapping_shl(1) == 0
            },
        },
    },
    Property {
        name: "N flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_N),
    },
    Property {
        name: "V flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_V),
    },
    Property {
        name: "S flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_S),
    },
    Property {
        name: "H flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_H),
    },
    Property {
        name: "T flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_T),
    },
    Property {
        name: "I flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_I),
    },
    Property {
        name: "all GPRs except R0/R1 unchanged",
        check: PropertyCheck::Custom(prop_mulsu_other_regs_unchanged),
    },
    Property {
        name: "PC advances by 1 word",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

pub const AVR_FMULS: InstructionSpec<AvrTestState> = InstructionSpec {
    name: "AVR FMULS Rd, Rr",
    encoding: Encoding {
        base: 0x0000_0380,
        width: 2,
        operand_fields: AVR_MULSU_FIELDS,
    },
    operands: AVR_MULSU_OPERANDS,
    setup: setup_avr_mulsu_family::<0x0380>,
    execute: avr_execute_rd_rr,
    properties: AVR_FMULS_PROPERTIES,
};

// =============================== FMULSU ===============================
//
// (i8 × u8) << 1, mixed-sign fractional.

fn fmulsu_unshifted(pre: &AvrTestState, ops: &[u64]) -> u16 {
    let d = mulsu_d_reg(ops);
    let r = mulsu_r_reg(ops);
    (pre.cpu.r[d] as i8 as i16).wrapping_mul(pre.cpu.r[r] as i16) as u16
}

fn prop_fmulsu_r0(pre: &AvrTestState, post: &AvrTestState, ops: &[u64]) -> Result<(), PropFailure> {
    let shifted = fmulsu_unshifted(pre, ops).wrapping_shl(1);
    if post.cpu.r[0] == shifted as u8 {
        Ok(())
    } else {
        Err(PropFailure::new_owned(format!(
            "FMULSU r0: expected {:#04X}, got {:#04X}",
            shifted as u8, post.cpu.r[0]
        )))
    }
}

fn prop_fmulsu_r1(pre: &AvrTestState, post: &AvrTestState, ops: &[u64]) -> Result<(), PropFailure> {
    let shifted = fmulsu_unshifted(pre, ops).wrapping_shl(1);
    if post.cpu.r[1] == (shifted >> 8) as u8 {
        Ok(())
    } else {
        Err(PropFailure::new_owned(format!(
            "FMULSU r1: expected {:#04X}, got {:#04X}",
            (shifted >> 8) as u8,
            post.cpu.r[1]
        )))
    }
}

const AVR_FMULSU_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "r0 == low byte of (i8(Rd) * u8(Rr)) << 1",
        check: PropertyCheck::Custom(prop_fmulsu_r0),
    },
    Property {
        name: "r1 == high byte of (i8(Rd) * u8(Rr)) << 1",
        check: PropertyCheck::Custom(prop_fmulsu_r1),
    },
    Property {
        name: "C == bit 15 of pre-shift product",
        check: PropertyCheck::FlagEq {
            flag: SREG_C,
            expected: |pre: &AvrTestState, ops: &[u64]| fmulsu_unshifted(pre, ops) & 0x8000 != 0,
        },
    },
    Property {
        name: "Z == (post-shift result == 0)",
        check: PropertyCheck::FlagEq {
            flag: SREG_Z,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                fmulsu_unshifted(pre, ops).wrapping_shl(1) == 0
            },
        },
    },
    Property {
        name: "N flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_N),
    },
    Property {
        name: "V flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_V),
    },
    Property {
        name: "S flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_S),
    },
    Property {
        name: "H flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_H),
    },
    Property {
        name: "T flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_T),
    },
    Property {
        name: "I flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_I),
    },
    Property {
        name: "all GPRs except R0/R1 unchanged",
        check: PropertyCheck::Custom(prop_mulsu_other_regs_unchanged),
    },
    Property {
        name: "PC advances by 1 word",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

pub const AVR_FMULSU: InstructionSpec<AvrTestState> = InstructionSpec {
    name: "AVR FMULSU Rd, Rr",
    encoding: Encoding {
        base: 0x0000_0388,
        width: 2,
        operand_fields: AVR_MULSU_FIELDS,
    },
    operands: AVR_MULSU_OPERANDS,
    setup: setup_avr_mulsu_family::<0x0388>,
    execute: avr_execute_rd_rr,
    properties: AVR_FMULSU_PROPERTIES,
};
