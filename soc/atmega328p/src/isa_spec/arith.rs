use super::*;

// ---------------------------------------------------------------------------
// Per-spec setup wrappers (thin; each one bakes in the opcode's base)
// ---------------------------------------------------------------------------

/// Setup wrapper for AVR `ADD Rd, Rr`.
fn setup_avr_add(state: &mut AvrTestState, _bus: &mut MockBus, ops: &[u64]) {
    avr_setup_rd_rr(state, ops, 0x0C00);
}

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

/// ATmega328P `ADD Rd, Rr` specification.
pub const AVR_ADD: InstructionSpec<AvrTestState> = InstructionSpec {
    name: "AVR ADD (Rd, Rr)",
    encoding: Encoding {
        base: 0x0000_0C00,
        width: 2,
        operand_fields: AVR_RD_RR_FIELDS,
    },
    operands: AVR_RD_RR_OPERANDS,
    setup: setup_avr_add,
    execute: avr_execute_rd_rr,
    properties: AVR_ADD_PROPERTIES,
};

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

/// Setup wrapper for AVR `SUB Rd, Rr`. See [`avr_setup_rd_rr`] for the
/// shared assembly logic.
fn setup_avr_sub(state: &mut AvrTestState, _bus: &mut MockBus, ops: &[u64]) {
    avr_setup_rd_rr(state, ops, 0x1800);
}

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

/// ATmega328P `SUB Rd, Rr` specification.
pub const AVR_SUB: InstructionSpec<AvrTestState> = InstructionSpec {
    name: "AVR SUB (Rd, Rr)",
    encoding: Encoding {
        base: 0x0000_1800,
        width: 2,
        operand_fields: AVR_RD_RR_FIELDS,
    },
    operands: AVR_RD_RR_OPERANDS,
    setup: setup_avr_sub,
    execute: avr_execute_rd_rr,
    properties: AVR_SUB_PROPERTIES,
};

// ===== ADC =====

fn setup_avr_adc(state: &mut AvrTestState, _bus: &mut MockBus, ops: &[u64]) {
    avr_setup_carry_rd_rr(state, ops, 0x1C00);
}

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

pub const AVR_ADC: InstructionSpec<AvrTestState> = InstructionSpec {
    name: "AVR ADC (Rd, Rr)",
    encoding: Encoding {
        base: 0x0000_1C00,
        width: 2,
        operand_fields: AVR_RD_RR_FIELDS,
    },
    operands: AVR_CARRY_OPERANDS,
    setup: setup_avr_adc,
    execute: avr_execute_rd_rr,
    properties: AVR_ADC_PROPERTIES,
};

// ===== SBC =====

fn setup_avr_sbc(state: &mut AvrTestState, _bus: &mut MockBus, ops: &[u64]) {
    avr_setup_carry_rd_rr(state, ops, 0x0800);
}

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

pub const AVR_SBC: InstructionSpec<AvrTestState> = InstructionSpec {
    name: "AVR SBC (Rd, Rr)",
    encoding: Encoding {
        base: 0x0000_0800,
        width: 2,
        operand_fields: AVR_RD_RR_FIELDS,
    },
    operands: AVR_CARRY_OPERANDS,
    setup: setup_avr_sbc,
    execute: avr_execute_rd_rr,
    properties: AVR_SBC_PROPERTIES,
};
