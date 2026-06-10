//! Thumb-16 base ALU specs.
//!
//! Phase S-2 Step 48 (ADDS/SUBS reg3, ANDS/EORS/ORRS reg2), Step 62
//! (add/sub imm + CMP imm8 + TST) and Step 63 (ADCS/SBCS/BICS/MVNS/MULS).
//! The reg2/reg3 scaffolding (FIELDS/OPERANDS consts, setup fns) and
//! `execute_thumb16` live in the parent module (`use super::*`).

use super::*;

// =============================== ADDS reg3 ===============================
//
// Encoding: `0001 100M MMNN NDDD` → 0x1800. Rd, Rn, Rm at bits[2:0],
// bits[5:3], bits[8:6]. Result = Rn + Rm with N/Z/C/V flag updates.

const ADDS_REG3_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "result == Rn + Rm",
        check: PropertyCheck::RegEq {
            reg_op: 0,
            expected: |pre: &CpuState, ops: &[u64]| {
                pre.reg.r[ops[1] as usize].wrapping_add(pre.reg.r[ops[2] as usize]) as u64
            },
        },
    },
    Property {
        name: "N == bit31(result)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_N,
            expected: |pre: &CpuState, ops: &[u64]| {
                let (r, _, _) = add_with_carry_u32(
                    pre.reg.r[ops[1] as usize],
                    pre.reg.r[ops[2] as usize],
                    false,
                );
                nz_u32(r).0
            },
        },
    },
    Property {
        name: "Z == (result == 0)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_Z,
            expected: |pre: &CpuState, ops: &[u64]| {
                let (r, _, _) = add_with_carry_u32(
                    pre.reg.r[ops[1] as usize],
                    pre.reg.r[ops[2] as usize],
                    false,
                );
                nz_u32(r).1
            },
        },
    },
    Property {
        name: "C == unsigned_overflow(Rn + Rm)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_C,
            expected: |pre: &CpuState, ops: &[u64]| {
                add_with_carry_u32(
                    pre.reg.r[ops[1] as usize],
                    pre.reg.r[ops[2] as usize],
                    false,
                )
                .1
            },
        },
    },
    Property {
        name: "V == signed_overflow(Rn + Rm)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_V,
            expected: |pre: &CpuState, ops: &[u64]| {
                add_with_carry_u32(
                    pre.reg.r[ops[1] as usize],
                    pre.reg.r[ops[2] as usize],
                    false,
                )
                .2
            },
        },
    },
    Property {
        name: "PC advances by 2",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

thumb16_spec!(
    ADDS_REG3,
    "ADDS (Thumb-16, 3-register)",
    0x0000_1800,
    REG3_FIELDS,
    REG3_OPERANDS,
    setup_reg3,
    ADDS_REG3_PROPERTIES
);

// =============================== SUBS reg3 ===============================
//
// Encoding: 0x1A00. SUBS = AddWithCarry(Rn, !Rm, '1') per ARM ARM
// A8.8.222 — same C/V semantics as ADDS but with NOT(Rm) and carry-in
// '1', so the borrow comes out as ARM's "no-borrow" form.

const SUBS_REG3_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "result == Rn - Rm",
        check: PropertyCheck::RegEq {
            reg_op: 0,
            expected: |pre: &CpuState, ops: &[u64]| {
                pre.reg.r[ops[1] as usize].wrapping_sub(pre.reg.r[ops[2] as usize]) as u64
            },
        },
    },
    Property {
        name: "N == bit31(result)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_N,
            expected: |pre: &CpuState, ops: &[u64]| {
                let (r, _, _) = add_with_carry_u32(
                    pre.reg.r[ops[1] as usize],
                    !pre.reg.r[ops[2] as usize],
                    true,
                );
                nz_u32(r).0
            },
        },
    },
    Property {
        name: "Z == (result == 0)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_Z,
            expected: |pre: &CpuState, ops: &[u64]| {
                let (r, _, _) = add_with_carry_u32(
                    pre.reg.r[ops[1] as usize],
                    !pre.reg.r[ops[2] as usize],
                    true,
                );
                nz_u32(r).1
            },
        },
    },
    Property {
        name: "C == !borrow(Rn - Rm)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_C,
            expected: |pre: &CpuState, ops: &[u64]| {
                add_with_carry_u32(
                    pre.reg.r[ops[1] as usize],
                    !pre.reg.r[ops[2] as usize],
                    true,
                )
                .1
            },
        },
    },
    Property {
        name: "V == signed_overflow(Rn - Rm)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_V,
            expected: |pre: &CpuState, ops: &[u64]| {
                add_with_carry_u32(
                    pre.reg.r[ops[1] as usize],
                    !pre.reg.r[ops[2] as usize],
                    true,
                )
                .2
            },
        },
    },
    Property {
        name: "PC advances by 2",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

thumb16_spec!(
    SUBS_REG3,
    "SUBS (Thumb-16, 3-register)",
    0x0000_1A00,
    REG3_FIELDS,
    REG3_OPERANDS,
    setup_reg3,
    SUBS_REG3_PROPERTIES
);

// =============================== ANDS / EORS / ORRS ===============================
//
// 2-register data-processing form: Rdn = Rdn op Rm. N/Z updated from
// result; C/V unchanged (logic ops don't touch carry/overflow flags).

const ANDS_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "result == Rdn & Rm",
        check: PropertyCheck::RegEq {
            reg_op: 0,
            expected: |pre: &CpuState, ops: &[u64]| {
                (pre.reg.r[ops[0] as usize] & pre.reg.r[ops[1] as usize]) as u64
            },
        },
    },
    Property {
        name: "N == bit31(result)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_N,
            expected: |pre: &CpuState, ops: &[u64]| {
                nz_u32(pre.reg.r[ops[0] as usize] & pre.reg.r[ops[1] as usize]).0
            },
        },
    },
    Property {
        name: "Z == (result == 0)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_Z,
            expected: |pre: &CpuState, ops: &[u64]| {
                nz_u32(pre.reg.r[ops[0] as usize] & pre.reg.r[ops[1] as usize]).1
            },
        },
    },
    Property {
        name: "C unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_C),
    },
    Property {
        name: "V unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_V),
    },
    Property {
        name: "PC advances by 2",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

thumb16_spec!(
    ANDS,
    "ANDS (Thumb-16, 2-register)",
    0x0000_4000,
    REG2_RDN_FIELDS,
    REG2_RDN_OPERANDS,
    setup_reg2,
    ANDS_PROPERTIES
);

const EORS_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "result == Rdn ^ Rm",
        check: PropertyCheck::RegEq {
            reg_op: 0,
            expected: |pre: &CpuState, ops: &[u64]| {
                (pre.reg.r[ops[0] as usize] ^ pre.reg.r[ops[1] as usize]) as u64
            },
        },
    },
    Property {
        name: "N == bit31(result)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_N,
            expected: |pre: &CpuState, ops: &[u64]| {
                nz_u32(pre.reg.r[ops[0] as usize] ^ pre.reg.r[ops[1] as usize]).0
            },
        },
    },
    Property {
        name: "Z == (result == 0)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_Z,
            expected: |pre: &CpuState, ops: &[u64]| {
                nz_u32(pre.reg.r[ops[0] as usize] ^ pre.reg.r[ops[1] as usize]).1
            },
        },
    },
    Property {
        name: "C unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_C),
    },
    Property {
        name: "V unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_V),
    },
    Property {
        name: "PC advances by 2",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

thumb16_spec!(
    EORS,
    "EORS (Thumb-16, 2-register)",
    0x0000_4040,
    REG2_RDN_FIELDS,
    REG2_RDN_OPERANDS,
    setup_reg2,
    EORS_PROPERTIES
);

const ORRS_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "result == Rdn | Rm",
        check: PropertyCheck::RegEq {
            reg_op: 0,
            expected: |pre: &CpuState, ops: &[u64]| {
                (pre.reg.r[ops[0] as usize] | pre.reg.r[ops[1] as usize]) as u64
            },
        },
    },
    Property {
        name: "N == bit31(result)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_N,
            expected: |pre: &CpuState, ops: &[u64]| {
                nz_u32(pre.reg.r[ops[0] as usize] | pre.reg.r[ops[1] as usize]).0
            },
        },
    },
    Property {
        name: "Z == (result == 0)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_Z,
            expected: |pre: &CpuState, ops: &[u64]| {
                nz_u32(pre.reg.r[ops[0] as usize] | pre.reg.r[ops[1] as usize]).1
            },
        },
    },
    Property {
        name: "C unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_C),
    },
    Property {
        name: "V unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_V),
    },
    Property {
        name: "PC advances by 2",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

thumb16_spec!(
    ORRS,
    "ORRS (Thumb-16, 2-register)",
    0x0000_4300,
    REG2_RDN_FIELDS,
    REG2_RDN_OPERANDS,
    setup_reg2,
    ORRS_PROPERTIES
);
// ===========================================================================
// Phase S-2 Step 62 — RP2350 Thumb-16 add/sub imm + CMP imm8 + TST (6 specs)
// ===========================================================================

// =============================== ADDS Rd, Rn, #imm3 ===============================
//
// Encoding `0001_110i_iiNN_NDDD` (0x1C00). Rd ← Rn + zero_extend(imm3).
// Sets N, Z, C, V from `add_with_carry_u32(Rn, imm3, false)`.

const REG2_IMM3_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 0, width: 3 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 3, width: 3 }],
    },
    OperandField {
        name: "imm3",
        bits: &[BitRange { lsb: 6, width: 3 }],
    },
];

const REG2_IMM3_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "imm3",
        kind: OperandKind::Immediate { min: 0, max: 7 },
    },
    OperandDef {
        name: "init_Rn",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

fn setup_imm3(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as usize;
    state.reg.r[rn] = ops[3] as u32;
}

const ADDS_IMM3_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn + imm3",
        check: PropertyCheck::RegEq {
            reg_op: 0,
            expected: |pre: &CpuState, ops: &[u64]| {
                pre.reg.r[ops[1] as usize].wrapping_add(ops[2] as u32) as u64
            },
        },
    },
    Property {
        name: "N == bit31(result)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_N,
            expected: |pre: &CpuState, ops: &[u64]| {
                let (r, _, _) =
                    add_with_carry_u32(pre.reg.r[ops[1] as usize], ops[2] as u32, false);
                nz_u32(r).0
            },
        },
    },
    Property {
        name: "Z == (result == 0)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_Z,
            expected: |pre: &CpuState, ops: &[u64]| {
                let (r, _, _) =
                    add_with_carry_u32(pre.reg.r[ops[1] as usize], ops[2] as u32, false);
                nz_u32(r).1
            },
        },
    },
    Property {
        name: "C == unsigned_overflow",
        check: PropertyCheck::FlagEq {
            flag: FLAG_C,
            expected: |pre: &CpuState, ops: &[u64]| {
                add_with_carry_u32(pre.reg.r[ops[1] as usize], ops[2] as u32, false).1
            },
        },
    },
    Property {
        name: "V == signed_overflow",
        check: PropertyCheck::FlagEq {
            flag: FLAG_V,
            expected: |pre: &CpuState, ops: &[u64]| {
                add_with_carry_u32(pre.reg.r[ops[1] as usize], ops[2] as u32, false).2
            },
        },
    },
    Property {
        name: "PC advances by 2",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

thumb16_spec!(
    ADDS_IMM3,
    "ADDS Rd, Rn, #imm3 (Thumb-16)",
    0x0000_1C00,
    REG2_IMM3_FIELDS,
    REG2_IMM3_OPERANDS,
    setup_imm3,
    ADDS_IMM3_PROPERTIES
);

// =============================== SUBS Rd, Rn, #imm3 ===============================
//
// Encoding 0x1E00. Rd ← Rn - imm3 via `add_with_carry_u32(Rn, !imm3, true)`.

const SUBS_IMM3_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn - imm3",
        check: PropertyCheck::RegEq {
            reg_op: 0,
            expected: |pre: &CpuState, ops: &[u64]| {
                pre.reg.r[ops[1] as usize].wrapping_sub(ops[2] as u32) as u64
            },
        },
    },
    Property {
        name: "N == bit31(result)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_N,
            expected: |pre: &CpuState, ops: &[u64]| {
                let (r, _, _) =
                    add_with_carry_u32(pre.reg.r[ops[1] as usize], !(ops[2] as u32), true);
                nz_u32(r).0
            },
        },
    },
    Property {
        name: "Z == (result == 0)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_Z,
            expected: |pre: &CpuState, ops: &[u64]| {
                let (r, _, _) =
                    add_with_carry_u32(pre.reg.r[ops[1] as usize], !(ops[2] as u32), true);
                nz_u32(r).1
            },
        },
    },
    Property {
        name: "C (no-borrow)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_C,
            expected: |pre: &CpuState, ops: &[u64]| {
                add_with_carry_u32(pre.reg.r[ops[1] as usize], !(ops[2] as u32), true).1
            },
        },
    },
    Property {
        name: "V (signed overflow)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_V,
            expected: |pre: &CpuState, ops: &[u64]| {
                add_with_carry_u32(pre.reg.r[ops[1] as usize], !(ops[2] as u32), true).2
            },
        },
    },
    Property {
        name: "PC advances by 2",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

thumb16_spec!(
    SUBS_IMM3,
    "SUBS Rd, Rn, #imm3 (Thumb-16)",
    0x0000_1E00,
    REG2_IMM3_FIELDS,
    REG2_IMM3_OPERANDS,
    setup_imm3,
    SUBS_IMM3_PROPERTIES
);

// =============================== ADDS Rdn, #imm8 ===============================
//
// Encoding `0011_0NNN_iiii_iiii` (0x3000). Rdn ← Rdn + imm8.

const RDN_IMM8_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rdn",
        bits: &[BitRange { lsb: 8, width: 3 }],
    },
    OperandField {
        name: "imm8",
        bits: &[BitRange { lsb: 0, width: 8 }],
    },
];

const RDN_IMM8_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rdn",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "imm8",
        kind: OperandKind::Immediate { min: 0, max: 0xFF },
    },
    OperandDef {
        name: "init_Rdn",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

fn setup_rdn_imm8(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rdn = ops[0] as usize;
    state.reg.r[rdn] = ops[2] as u32;
}

const ADDS_IMM8_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rdn == Rdn + imm8",
        check: PropertyCheck::RegEq {
            reg_op: 0,
            expected: |pre: &CpuState, ops: &[u64]| {
                pre.reg.r[ops[0] as usize].wrapping_add(ops[1] as u32) as u64
            },
        },
    },
    Property {
        name: "N == bit31(result)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_N,
            expected: |pre: &CpuState, ops: &[u64]| {
                let (r, _, _) =
                    add_with_carry_u32(pre.reg.r[ops[0] as usize], ops[1] as u32, false);
                nz_u32(r).0
            },
        },
    },
    Property {
        name: "Z == (result == 0)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_Z,
            expected: |pre: &CpuState, ops: &[u64]| {
                let (r, _, _) =
                    add_with_carry_u32(pre.reg.r[ops[0] as usize], ops[1] as u32, false);
                nz_u32(r).1
            },
        },
    },
    Property {
        name: "C == unsigned_overflow",
        check: PropertyCheck::FlagEq {
            flag: FLAG_C,
            expected: |pre: &CpuState, ops: &[u64]| {
                add_with_carry_u32(pre.reg.r[ops[0] as usize], ops[1] as u32, false).1
            },
        },
    },
    Property {
        name: "V == signed_overflow",
        check: PropertyCheck::FlagEq {
            flag: FLAG_V,
            expected: |pre: &CpuState, ops: &[u64]| {
                add_with_carry_u32(pre.reg.r[ops[0] as usize], ops[1] as u32, false).2
            },
        },
    },
    Property {
        name: "PC advances by 2",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

thumb16_spec!(
    ADDS_IMM8,
    "ADDS Rdn, #imm8 (Thumb-16)",
    0x0000_3000,
    RDN_IMM8_FIELDS,
    RDN_IMM8_OPERANDS,
    setup_rdn_imm8,
    ADDS_IMM8_PROPERTIES
);

// =============================== SUBS Rdn, #imm8 ===============================

const SUBS_IMM8_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rdn == Rdn - imm8",
        check: PropertyCheck::RegEq {
            reg_op: 0,
            expected: |pre: &CpuState, ops: &[u64]| {
                pre.reg.r[ops[0] as usize].wrapping_sub(ops[1] as u32) as u64
            },
        },
    },
    Property {
        name: "N == bit31(result)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_N,
            expected: |pre: &CpuState, ops: &[u64]| {
                let (r, _, _) =
                    add_with_carry_u32(pre.reg.r[ops[0] as usize], !(ops[1] as u32), true);
                nz_u32(r).0
            },
        },
    },
    Property {
        name: "Z == (result == 0)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_Z,
            expected: |pre: &CpuState, ops: &[u64]| {
                let (r, _, _) =
                    add_with_carry_u32(pre.reg.r[ops[0] as usize], !(ops[1] as u32), true);
                nz_u32(r).1
            },
        },
    },
    Property {
        name: "C (no-borrow)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_C,
            expected: |pre: &CpuState, ops: &[u64]| {
                add_with_carry_u32(pre.reg.r[ops[0] as usize], !(ops[1] as u32), true).1
            },
        },
    },
    Property {
        name: "V (signed overflow)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_V,
            expected: |pre: &CpuState, ops: &[u64]| {
                add_with_carry_u32(pre.reg.r[ops[0] as usize], !(ops[1] as u32), true).2
            },
        },
    },
    Property {
        name: "PC advances by 2",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

thumb16_spec!(
    SUBS_IMM8,
    "SUBS Rdn, #imm8 (Thumb-16)",
    0x0000_3800,
    RDN_IMM8_FIELDS,
    RDN_IMM8_OPERANDS,
    setup_rdn_imm8,
    SUBS_IMM8_PROPERTIES
);

// =============================== CMP Rn, #imm8 ===============================
//
// Encoding `0010_1NNN_iiii_iiii` (0x2800). Flags from Rn − imm8; no register write.

const RN_IMM8_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 8, width: 3 }],
    },
    OperandField {
        name: "imm8",
        bits: &[BitRange { lsb: 0, width: 8 }],
    },
];

const RN_IMM8_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "imm8",
        kind: OperandKind::Immediate { min: 0, max: 0xFF },
    },
    OperandDef {
        name: "init_Rn",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

fn setup_rn_imm8(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[0] as usize;
    state.reg.r[rn] = ops[2] as u32;
}

const CMP_IMM8_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rn unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "N == bit31(Rn - imm8)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_N,
            expected: |pre: &CpuState, ops: &[u64]| {
                let (r, _, _) =
                    add_with_carry_u32(pre.reg.r[ops[0] as usize], !(ops[1] as u32), true);
                nz_u32(r).0
            },
        },
    },
    Property {
        name: "Z == (Rn - imm8 == 0)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_Z,
            expected: |pre: &CpuState, ops: &[u64]| {
                let (r, _, _) =
                    add_with_carry_u32(pre.reg.r[ops[0] as usize], !(ops[1] as u32), true);
                nz_u32(r).1
            },
        },
    },
    Property {
        name: "C (no-borrow)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_C,
            expected: |pre: &CpuState, ops: &[u64]| {
                add_with_carry_u32(pre.reg.r[ops[0] as usize], !(ops[1] as u32), true).1
            },
        },
    },
    Property {
        name: "V (signed overflow)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_V,
            expected: |pre: &CpuState, ops: &[u64]| {
                add_with_carry_u32(pre.reg.r[ops[0] as usize], !(ops[1] as u32), true).2
            },
        },
    },
    Property {
        name: "PC advances by 2",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

thumb16_spec!(
    CMP_IMM8,
    "CMP Rn, #imm8 (Thumb-16)",
    0x0000_2800,
    RN_IMM8_FIELDS,
    RN_IMM8_OPERANDS,
    setup_rn_imm8,
    CMP_IMM8_PROPERTIES
);

// =============================== TST Rn, Rm ===============================
//
// Encoding 0x4200. Flags from Rn AND Rm; no register write. C, V unchanged.

const TST_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rn unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "Rm unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 1 },
    },
    Property {
        name: "N == bit31(Rn & Rm)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_N,
            expected: |pre: &CpuState, ops: &[u64]| {
                nz_u32(pre.reg.r[ops[0] as usize] & pre.reg.r[ops[1] as usize]).0
            },
        },
    },
    Property {
        name: "Z == (Rn & Rm == 0)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_Z,
            expected: |pre: &CpuState, ops: &[u64]| {
                nz_u32(pre.reg.r[ops[0] as usize] & pre.reg.r[ops[1] as usize]).1
            },
        },
    },
    Property {
        name: "C unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_C),
    },
    Property {
        name: "V unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_V),
    },
    Property {
        name: "PC advances by 2",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

// TST uses Rn/Rm naming (source-only) but bit layout matches REG2_RDN.
// Reuse REG2_RDN_FIELDS — operand-name "Rdn" vs "Rn" is just a label;
// the encoding bit positions are identical.
thumb16_spec!(
    TST,
    "TST Rn, Rm (Thumb-16)",
    0x0000_4200,
    REG2_RDN_FIELDS,
    REG2_RDN_OPERANDS,
    setup_reg2,
    TST_PROPERTIES
);

// ===========================================================================
// Phase S-2 Step 63 — RP2350 ADCS / SBCS / BICS / MVNS / MULS (5 specs)
// ===========================================================================

// =============================== ADCS Rdn, Rm ===============================
//
// Encoding 0x4140. Rdn ← Rdn + Rm + C. All 4 flags from
// `add_with_carry_u32(Rdn, Rm, pre.C)`.

const ADCS_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rdn == Rdn + Rm + pre.C",
        check: PropertyCheck::RegEq {
            reg_op: 0,
            expected: |pre: &CpuState, ops: &[u64]| {
                let (r, _, _) = add_with_carry_u32(
                    pre.reg.r[ops[0] as usize],
                    pre.reg.r[ops[1] as usize],
                    pre.reg.apsr.c,
                );
                r as u64
            },
        },
    },
    Property {
        name: "N == bit31(result)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_N,
            expected: |pre: &CpuState, ops: &[u64]| {
                let (r, _, _) = add_with_carry_u32(
                    pre.reg.r[ops[0] as usize],
                    pre.reg.r[ops[1] as usize],
                    pre.reg.apsr.c,
                );
                nz_u32(r).0
            },
        },
    },
    Property {
        name: "Z == (result == 0)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_Z,
            expected: |pre: &CpuState, ops: &[u64]| {
                let (r, _, _) = add_with_carry_u32(
                    pre.reg.r[ops[0] as usize],
                    pre.reg.r[ops[1] as usize],
                    pre.reg.apsr.c,
                );
                nz_u32(r).1
            },
        },
    },
    Property {
        name: "C == carry-out",
        check: PropertyCheck::FlagEq {
            flag: FLAG_C,
            expected: |pre: &CpuState, ops: &[u64]| {
                add_with_carry_u32(
                    pre.reg.r[ops[0] as usize],
                    pre.reg.r[ops[1] as usize],
                    pre.reg.apsr.c,
                )
                .1
            },
        },
    },
    Property {
        name: "V == signed_overflow",
        check: PropertyCheck::FlagEq {
            flag: FLAG_V,
            expected: |pre: &CpuState, ops: &[u64]| {
                add_with_carry_u32(
                    pre.reg.r[ops[0] as usize],
                    pre.reg.r[ops[1] as usize],
                    pre.reg.apsr.c,
                )
                .2
            },
        },
    },
    Property {
        name: "PC advances by 2",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

thumb16_spec!(
    ADCS,
    "ADCS Rdn, Rm (Thumb-16)",
    0x0000_4140,
    REG2_RDN_FIELDS,
    REG2_RDN_OPERANDS,
    setup_reg2,
    ADCS_PROPERTIES
);

// =============================== SBCS Rdn, Rm ===============================
//
// Encoding 0x4180. Rdn ← Rdn - Rm - !C via
// `add_with_carry_u32(Rdn, !Rm, pre.C)`.

const SBCS_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rdn == Rdn - Rm - !pre.C",
        check: PropertyCheck::RegEq {
            reg_op: 0,
            expected: |pre: &CpuState, ops: &[u64]| {
                let (r, _, _) = add_with_carry_u32(
                    pre.reg.r[ops[0] as usize],
                    !pre.reg.r[ops[1] as usize],
                    pre.reg.apsr.c,
                );
                r as u64
            },
        },
    },
    Property {
        name: "N == bit31(result)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_N,
            expected: |pre: &CpuState, ops: &[u64]| {
                let (r, _, _) = add_with_carry_u32(
                    pre.reg.r[ops[0] as usize],
                    !pre.reg.r[ops[1] as usize],
                    pre.reg.apsr.c,
                );
                nz_u32(r).0
            },
        },
    },
    Property {
        name: "Z == (result == 0)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_Z,
            expected: |pre: &CpuState, ops: &[u64]| {
                let (r, _, _) = add_with_carry_u32(
                    pre.reg.r[ops[0] as usize],
                    !pre.reg.r[ops[1] as usize],
                    pre.reg.apsr.c,
                );
                nz_u32(r).1
            },
        },
    },
    Property {
        name: "C (no-borrow)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_C,
            expected: |pre: &CpuState, ops: &[u64]| {
                add_with_carry_u32(
                    pre.reg.r[ops[0] as usize],
                    !pre.reg.r[ops[1] as usize],
                    pre.reg.apsr.c,
                )
                .1
            },
        },
    },
    Property {
        name: "V (signed overflow)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_V,
            expected: |pre: &CpuState, ops: &[u64]| {
                add_with_carry_u32(
                    pre.reg.r[ops[0] as usize],
                    !pre.reg.r[ops[1] as usize],
                    pre.reg.apsr.c,
                )
                .2
            },
        },
    },
    Property {
        name: "PC advances by 2",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

thumb16_spec!(
    SBCS,
    "SBCS Rdn, Rm (Thumb-16)",
    0x0000_4180,
    REG2_RDN_FIELDS,
    REG2_RDN_OPERANDS,
    setup_reg2,
    SBCS_PROPERTIES
);

// =============================== BICS Rdn, Rm ===============================
//
// Encoding 0x4380. Rdn ← Rdn AND NOT(Rm). N/Z from result; C/V unchanged.

const BICS_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rdn == Rdn & !Rm",
        check: PropertyCheck::RegEq {
            reg_op: 0,
            expected: |pre: &CpuState, ops: &[u64]| {
                (pre.reg.r[ops[0] as usize] & !pre.reg.r[ops[1] as usize]) as u64
            },
        },
    },
    Property {
        name: "N == bit31(result)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_N,
            expected: |pre: &CpuState, ops: &[u64]| {
                nz_u32(pre.reg.r[ops[0] as usize] & !pre.reg.r[ops[1] as usize]).0
            },
        },
    },
    Property {
        name: "Z == (result == 0)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_Z,
            expected: |pre: &CpuState, ops: &[u64]| {
                nz_u32(pre.reg.r[ops[0] as usize] & !pre.reg.r[ops[1] as usize]).1
            },
        },
    },
    Property {
        name: "C unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_C),
    },
    Property {
        name: "V unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_V),
    },
    Property {
        name: "PC advances by 2",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

thumb16_spec!(
    BICS,
    "BICS Rdn, Rm (Thumb-16)",
    0x0000_4380,
    REG2_RDN_FIELDS,
    REG2_RDN_OPERANDS,
    setup_reg2,
    BICS_PROPERTIES
);

// =============================== MVNS Rd, Rm ===============================
//
// Encoding 0x43C0. Rd ← NOT(Rm). Dest-only Rd (not seeded by setup —
// execute overwrites it). Operand layout differs from the standard
// REG2_RDN: only one env operand (init_Rm), no init_Rd.

const MVNS_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 0, width: 3 }],
    },
    OperandField {
        name: "Rm",
        bits: &[BitRange { lsb: 3, width: 3 }],
    },
];

const MVNS_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "Rm",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "init_Rm",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

fn setup_mvns(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rm = ops[1] as usize;
    state.reg.r[rm] = ops[2] as u32;
}

const MVNS_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == !Rm",
        check: PropertyCheck::RegEq {
            reg_op: 0,
            expected: |pre: &CpuState, ops: &[u64]| (!pre.reg.r[ops[1] as usize]) as u64,
        },
    },
    Property {
        name: "N == bit31(result)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_N,
            expected: |pre: &CpuState, ops: &[u64]| nz_u32(!pre.reg.r[ops[1] as usize]).0,
        },
    },
    Property {
        name: "Z == (result == 0)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_Z,
            expected: |pre: &CpuState, ops: &[u64]| nz_u32(!pre.reg.r[ops[1] as usize]).1,
        },
    },
    Property {
        name: "C unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_C),
    },
    Property {
        name: "V unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_V),
    },
    Property {
        name: "PC advances by 2",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

thumb16_spec!(
    MVNS,
    "MVNS Rd, Rm (Thumb-16)",
    0x0000_43C0,
    MVNS_FIELDS,
    MVNS_OPERANDS,
    setup_mvns,
    MVNS_PROPERTIES
);

// =============================== MULS Rdm, Rn ===============================
//
// Encoding 0x4340. Rdm ← (Rdm * Rn) low 32 bits. N/Z updated; C/V
// unchanged in ARMv6-M (the ARMv7-M architecture leaves C/V
// unpredictable but ARMv6-M says unchanged).
//
// Bit layout matches REG2_RDN (Rdm at bits[2:0], Rn at bits[5:3]),
// so `setup_reg2` (which seeds both registers from operand env vals)
// works directly: Rdm = init_Rdn (treated as init_Rdm), Rn = init_Rm
// (treated as init_Rn).

const MULS_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rdm == Rdm * Rn (low 32 bits)",
        check: PropertyCheck::RegEq {
            reg_op: 0,
            expected: |pre: &CpuState, ops: &[u64]| {
                pre.reg.r[ops[0] as usize].wrapping_mul(pre.reg.r[ops[1] as usize]) as u64
            },
        },
    },
    Property {
        name: "N == bit31(result)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_N,
            expected: |pre: &CpuState, ops: &[u64]| {
                nz_u32(pre.reg.r[ops[0] as usize].wrapping_mul(pre.reg.r[ops[1] as usize])).0
            },
        },
    },
    Property {
        name: "Z == (result == 0)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_Z,
            expected: |pre: &CpuState, ops: &[u64]| {
                nz_u32(pre.reg.r[ops[0] as usize].wrapping_mul(pre.reg.r[ops[1] as usize])).1
            },
        },
    },
    Property {
        name: "C unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_C),
    },
    Property {
        name: "V unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_V),
    },
    Property {
        name: "PC advances by 2",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

thumb16_spec!(
    MULS,
    "MULS Rdm, Rn (Thumb-16)",
    0x0000_4340,
    REG2_RDN_FIELDS,
    REG2_RDN_OPERANDS,
    setup_reg2,
    MULS_PROPERTIES
);

/// Matcher wiring for this family. Co-located with the spec consts so a
/// new spec without a `MatchEntry` is visible in the same diff (S-D1;
/// a missing wiring once hid a 2.06M-word decoder-only gap).
pub const THUMB16_ALU_MATCH_ENTRIES: &[MatchEntry<CpuState>] = &[
    match_entry(&ADDS_REG3),
    match_entry(&SUBS_REG3),
    match_entry(&ADDS_IMM3),
    match_entry(&SUBS_IMM3),
    match_entry(&CMP_IMM8),
    match_entry(&ADDS_IMM8),
    match_entry(&SUBS_IMM8),
    match_entry(&ANDS),
    match_entry(&EORS),
    match_entry(&ORRS),
    match_entry(&TST),
    match_entry(&ADCS),
    match_entry(&SBCS),
    match_entry(&BICS),
    match_entry(&MVNS),
    match_entry(&MULS),
];
