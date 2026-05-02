use super::*;

use super::arith::{
    prop_avr_sbc_c, prop_avr_sbc_h, prop_avr_sbc_n, prop_avr_sbc_v, prop_avr_sbc_z_preserve,
};

// ---------------------------------------------------------------------------
// AVR `CP Rd, Rr` — Phase S-2 Step 6 (flag-only compare)
// ---------------------------------------------------------------------------
//
// Encoding: `0001 01rd dddd rrrr` → 0x1400 base. Operation: compute
// `Rd - Rr` and update H/S/V/N/Z/C flags **without writing the
// result**. Shares [`sub_with_borrow_u8`] + [`half_borrow_sub_u8`]
// with AVR SUB for the reference formulas; the only differences are
// (a) no register writeback, (b) C uses AVR's "borrow happened"
// convention (same as SUB), and (c) the spec explicitly asserts both
// `r[d]` and `r[r]` are unchanged — the latter only fails if there's
// an impl bug.

fn setup_avr_cp(state: &mut AvrTestState, _bus: &mut MockBus, ops: &[u64]) {
    avr_setup_rd_rr(state, ops, 0x1400);
}

const AVR_CP_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "Rd unchanged (flag-only op)",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "Rr unchanged (flag-only op)",
        check: PropertyCheck::RegUnchanged { reg_op: 1 },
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
        name: "T flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_T),
    },
    Property {
        name: "I flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_I),
    },
    Property {
        name: "PC advances by 1 word",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

/// ATmega328P `CP Rd, Rr` (flag-only compare) specification.
pub const AVR_CP: InstructionSpec<AvrTestState> = InstructionSpec {
    name: "AVR CP (Rd, Rr)",
    encoding: Encoding {
        base: 0x0000_1400,
        width: 2,
        operand_fields: AVR_RD_RR_FIELDS,
    },
    operands: AVR_RD_RR_OPERANDS,
    setup: setup_avr_cp,
    execute: avr_execute_rd_rr,
    properties: AVR_CP_PROPERTIES,
};

// ===== CPC =====
//
// Like SBC but no register writeback. Reuses the SBC reference flag
// computations (borrow + half-borrow + N/Z/V/S) and adds a Custom
// property that Rd is unchanged.

fn setup_avr_cpc(state: &mut AvrTestState, _bus: &mut MockBus, ops: &[u64]) {
    avr_setup_carry_rd_rr(state, ops, 0x0400);
}

fn prop_avr_cpc_rd_unchanged(
    pre: &AvrTestState,
    post: &AvrTestState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let d = ops[0] as usize;
    if pre.cpu.r[d] == post.cpu.r[d] {
        Ok(())
    } else {
        Err(PropFailure::new("AVR CPC must not modify Rd"))
    }
}

const AVR_CPC_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "Rd unchanged (no register writeback)",
        check: PropertyCheck::Custom(prop_avr_cpc_rd_unchanged),
    },
    Property {
        name: "Rr unchanged (flag-only op)",
        check: PropertyCheck::RegUnchanged { reg_op: 1 },
    },
    Property {
        name: "Z preserved when Rd - Rr - C == 0",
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

pub const AVR_CPC: InstructionSpec<AvrTestState> = InstructionSpec {
    name: "AVR CPC (Rd, Rr)",
    encoding: Encoding {
        base: 0x0000_0400,
        width: 2,
        operand_fields: AVR_RD_RR_FIELDS,
    },
    operands: AVR_CARRY_OPERANDS,
    setup: setup_avr_cpc,
    execute: avr_execute_rd_rr,
    properties: AVR_CPC_PROPERTIES,
};
