use super::*;

// ---------------------------------------------------------------------------
// Per-spec setup wrappers
// ---------------------------------------------------------------------------

/// Setup wrapper for `ADDS Rd, Rn, Rm`. See [`setup_reg3`].
fn setup_adds_reg3(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    setup_reg3(state, ops);
}

// ---------------------------------------------------------------------------
// ADDS Rd, Rn, Rm (Thumb-16, T1) — typed PropertyCheck PoC
// ---------------------------------------------------------------------------

const ADDS_REG3_ENCODING: Encoding = Encoding {
    // ADDS Rd, Rn, Rm (Thumb-16 T1): 0001100_Rm_Rn_Rd → 0x1800 base
    base: 0x0000_1800,
    width: 2,
    operand_fields: &[
        OperandField {
            name: "Rd",
            bits: &[BitRange { lsb: 0, width: 3 }],
        },
        OperandField {
            name: "Rn",
            bits: &[BitRange { lsb: 3, width: 3 }],
        },
        OperandField {
            name: "Rm",
            bits: &[BitRange { lsb: 6, width: 3 }],
        },
    ],
};

const ADDS_REG3_OPERANDS: &[OperandDef] = &[
    // Encoded operands (in the 16-bit instruction word)
    OperandDef {
        name: "Rd",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "Rm",
        kind: OperandKind::Register { max: 7 },
    },
    // Environment operands (initial register values)
    OperandDef {
        name: "init_Rn",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
    OperandDef {
        name: "init_Rm",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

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

/// RP2040 Thumb-16 `ADDS Rd, Rn, Rm` (3-register form) specification.
pub const ADDS_REG3: InstructionSpec<CpuState> = InstructionSpec {
    name: "ADDS (Thumb-16, 3-register)",
    encoding: ADDS_REG3_ENCODING,
    operands: ADDS_REG3_OPERANDS,
    setup: setup_adds_reg3,
    execute: execute_thumb16,
    properties: ADDS_REG3_PROPERTIES,
};

// ---------------------------------------------------------------------------
// SUBS Rd, Rn, Rm (Thumb-16, T1) — Phase S-2 Step 3
// ---------------------------------------------------------------------------
//
// Encoding: `0001 101m mmNN Nddd` → 0x1A00 base. Same shape as ADDS reg3
// with the operation bit flipped. The reference formula for SUBS is
// `AddWithCarry(Rn, NOT(Rm), '1')` (ARM ARM A8.8.222), so the property
// side calls `add_with_carry_u32(rn, !rm, true)` and reuses the same
// carry/overflow extraction as ADDS.
//
// Key contrast vs ADDS: ARM's C flag on SUBS is the *carry-out* of the
// AddWithCarry formulation, which equals "no borrow" (C=1 when the
// subtraction did NOT underflow). This is the opposite semantic of
// AVR's SUB C flag — see `core/src/isa_spec/bv.rs::sub_with_borrow_u8`.

/// Setup wrapper for `SUBS Rd, Rn, Rm`. See [`setup_reg3`] for the
/// shared 3-register layout and aliasing handling.
fn setup_subs_reg3(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    setup_reg3(state, ops);
}

const SUBS_REG3_ENCODING: Encoding = Encoding {
    // SUBS Rd, Rn, Rm (Thumb-16 T1): 0001 101m mmNN Nddd → 0x1A00 base.
    base: 0x0000_1A00,
    width: 2,
    operand_fields: &[
        OperandField {
            name: "Rd",
            bits: &[BitRange { lsb: 0, width: 3 }],
        },
        OperandField {
            name: "Rn",
            bits: &[BitRange { lsb: 3, width: 3 }],
        },
        OperandField {
            name: "Rm",
            bits: &[BitRange { lsb: 6, width: 3 }],
        },
    ],
};

const SUBS_REG3_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "Rm",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "init_Rn",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
    OperandDef {
        name: "init_Rm",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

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
        name: "C == !borrow(Rn - Rm) (ARM convention)",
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

/// RP2040 Thumb-16 `SUBS Rd, Rn, Rm` (3-register form) specification.
pub const SUBS_REG3: InstructionSpec<CpuState> = InstructionSpec {
    name: "SUBS (Thumb-16, 3-register)",
    encoding: SUBS_REG3_ENCODING,
    operands: SUBS_REG3_OPERANDS,
    setup: setup_subs_reg3,
    execute: execute_thumb16,
    properties: SUBS_REG3_PROPERTIES,
};

// ---------------------------------------------------------------------------
// ADCS Rdn, Rm (Thumb-16, T1) — Phase S-2 Step 9
// ---------------------------------------------------------------------------
//
// Encoding: `0100 0001 01 Rm Rdn` → 0x4140 base (op=0b0101). Add with
// carry-in from APSR.C: `Rdn = AddWithCarry(Rdn, Rm, pre.APSR.C)`.
// **First spec where the result depends on a pre-state flag.**
// Properties must read `pre.apsr.c` when computing the reference result.

fn setup_adcs(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    setup_reg2(state, ops);
}

const ADCS_ENCODING: Encoding = Encoding {
    base: 0x0000_4140,
    width: 2,
    operand_fields: &[
        OperandField {
            name: "Rdn",
            bits: &[BitRange { lsb: 0, width: 3 }],
        },
        OperandField {
            name: "Rm",
            bits: &[BitRange { lsb: 3, width: 3 }],
        },
    ],
};

const ADCS_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rdn",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "Rm",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "init_Rdn",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
    OperandDef {
        name: "init_Rm",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

const ADCS_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "result == Rdn + Rm + pre.C",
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
        name: "C == unsigned_carry(Rdn + Rm + pre.C)",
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
        name: "V == signed_overflow(Rdn + Rm + pre.C)",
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

/// RP2040 Thumb-16 `ADCS Rdn, Rm` (add with carry-in) specification.
pub const ADCS: InstructionSpec<CpuState> = InstructionSpec {
    name: "ADCS (Thumb-16, 2-register)",
    encoding: ADCS_ENCODING,
    operands: ADCS_OPERANDS,
    setup: setup_adcs,
    execute: execute_thumb16,
    properties: ADCS_PROPERTIES,
};

// ---------------------------------------------------------------------------
// SBCS Rdn, Rm (Thumb-16, T1) — Phase S-2 Step 9
// ---------------------------------------------------------------------------
//
// Encoding: `0100 0001 10 Rm Rdn` → 0x4180 base (op=0b0110). Subtract
// with borrow-in: `Rdn = AddWithCarry(Rdn, !Rm, pre.APSR.C)`. ARM
// convention: pre.C=1 means "no borrow-in", pre.C=0 means "borrow-in".
// Same predicate shape as ADCS (result depends on pre.apsr.c).

fn setup_sbcs(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    setup_reg2(state, ops);
}

const SBCS_ENCODING: Encoding = Encoding {
    base: 0x0000_4180,
    width: 2,
    operand_fields: &[
        OperandField {
            name: "Rdn",
            bits: &[BitRange { lsb: 0, width: 3 }],
        },
        OperandField {
            name: "Rm",
            bits: &[BitRange { lsb: 3, width: 3 }],
        },
    ],
};

const SBCS_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rdn",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "Rm",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "init_Rdn",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
    OperandDef {
        name: "init_Rm",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

const SBCS_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "result == Rdn - Rm - (1 - pre.C)",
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
        name: "C == !borrow(Rdn - Rm - !pre.C)",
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
        name: "V == signed_overflow(Rdn - Rm - !pre.C)",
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

/// RP2040 Thumb-16 `SBCS Rdn, Rm` (subtract with borrow-in) specification.
pub const SBCS: InstructionSpec<CpuState> = InstructionSpec {
    name: "SBCS (Thumb-16, 2-register)",
    encoding: SBCS_ENCODING,
    operands: SBCS_OPERANDS,
    setup: setup_sbcs,
    execute: execute_thumb16,
    properties: SBCS_PROPERTIES,
};

// ---------------------------------------------------------------------------
// RSBS Rd, Rn, #0 (Thumb-16, T1) — Phase S-2 Step 9
// ---------------------------------------------------------------------------
//
// Encoding: `0100 0010 01 Rn Rd` → 0x4240 base (op=0b1001). Reverse
// subtract from zero — canonical negation: `Rd = 0 - Rn`, computed
// as `AddWithCarry(NOT(Rn), 0, 1)`. All 4 flags updated.
//
// Asymmetric operand layout like MVNS: Rd is destination-only
// (written but not read), Rn is the sole source. Operand vector is
// `[Rd, Rn, init_Rn]` — only one environment operand.

fn setup_rsbs(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as usize;
    state.reg.r[rn] = ops[2] as u32;
}

const RSBS_ENCODING: Encoding = Encoding {
    base: 0x0000_4240,
    width: 2,
    operand_fields: &[
        OperandField {
            name: "Rd",
            bits: &[BitRange { lsb: 0, width: 3 }],
        },
        OperandField {
            name: "Rn",
            bits: &[BitRange { lsb: 3, width: 3 }],
        },
    ],
};

const RSBS_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 7 },
    },
    // Only one env operand — Rd is destination-only.
    OperandDef {
        name: "init_Rn",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

const RSBS_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "result == 0 - Rn",
        check: PropertyCheck::RegEq {
            reg_op: 0,
            expected: |pre: &CpuState, ops: &[u64]| {
                let (r, _, _) = add_with_carry_u32(!pre.reg.r[ops[1] as usize], 0, true);
                r as u64
            },
        },
    },
    Property {
        name: "N == bit31(result)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_N,
            expected: |pre: &CpuState, ops: &[u64]| {
                let (r, _, _) = add_with_carry_u32(!pre.reg.r[ops[1] as usize], 0, true);
                nz_u32(r).0
            },
        },
    },
    Property {
        name: "Z == (result == 0)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_Z,
            expected: |pre: &CpuState, ops: &[u64]| {
                let (r, _, _) = add_with_carry_u32(!pre.reg.r[ops[1] as usize], 0, true);
                nz_u32(r).1
            },
        },
    },
    Property {
        name: "C from AddWithCarry(NOT(Rn), 0, 1)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_C,
            expected: |pre: &CpuState, ops: &[u64]| {
                add_with_carry_u32(!pre.reg.r[ops[1] as usize], 0, true).1
            },
        },
    },
    Property {
        name: "V == signed_overflow(0 - Rn)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_V,
            expected: |pre: &CpuState, ops: &[u64]| {
                add_with_carry_u32(!pre.reg.r[ops[1] as usize], 0, true).2
            },
        },
    },
    Property {
        name: "PC advances by 2",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

/// RP2040 Thumb-16 `RSBS Rd, Rn, #0` (NEG) specification.
pub const RSBS: InstructionSpec<CpuState> = InstructionSpec {
    name: "RSBS (Thumb-16, NEG)",
    encoding: RSBS_ENCODING,
    operands: RSBS_OPERANDS,
    setup: setup_rsbs,
    execute: execute_thumb16,
    properties: RSBS_PROPERTIES,
};

// ---------------------------------------------------------------------------
// MULS Rdn, Rm (Thumb-16, T1) — Phase S-2 Step 9
// ---------------------------------------------------------------------------
//
// Encoding: `0100 0011 01 Rm Rdn` → 0x4340 base (op=0b1101). 32x32→32
// multiply (low 32 bits of the product) with N/Z updated from the
// result. C and V are unchanged on Cortex-M0+ (per ARM ARM A8.8.114
// on ARMv6-M; the hot path confirms this by only calling `update_nz`).

fn setup_muls(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    setup_reg2(state, ops);
}

const MULS_ENCODING: Encoding = Encoding {
    base: 0x0000_4340,
    width: 2,
    operand_fields: &[
        OperandField {
            name: "Rdn",
            bits: &[BitRange { lsb: 0, width: 3 }],
        },
        OperandField {
            name: "Rm",
            bits: &[BitRange { lsb: 3, width: 3 }],
        },
    ],
};

const MULS_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rdn",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "Rm",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "init_Rdn",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
    OperandDef {
        name: "init_Rm",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

const MULS_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "result == Rdn * Rm (mod 2^32)",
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

/// RP2040 Thumb-16 `MULS Rdn, Rm` (32x32→32 multiply) specification.
pub const MULS: InstructionSpec<CpuState> = InstructionSpec {
    name: "MULS (Thumb-16, 2-register)",
    encoding: MULS_ENCODING,
    operands: MULS_OPERANDS,
    setup: setup_muls,
    execute: execute_thumb16,
    properties: MULS_PROPERTIES,
};
