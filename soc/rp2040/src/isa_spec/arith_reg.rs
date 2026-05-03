use super::*;

// ---------------------------------------------------------------------------
// ADDS Rd, Rn, Rm (Thumb-16, T1) — typed PropertyCheck PoC
// ---------------------------------------------------------------------------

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

// RP2040 Thumb-16 `ADDS Rd, Rn, Rm` (3-register form) specification.
reg3_spec!(
    ADDS_REG3,
    "ADDS (Thumb-16, 3-register)",
    0x0000_1800,
    ADDS_REG3_PROPERTIES
);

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

// RP2040 Thumb-16 `SUBS Rd, Rn, Rm` (3-register form) specification.
reg3_spec!(
    SUBS_REG3,
    "SUBS (Thumb-16, 3-register)",
    0x0000_1A00,
    SUBS_REG3_PROPERTIES
);

// ---------------------------------------------------------------------------
// ADCS Rdn, Rm (Thumb-16, T1) — Phase S-2 Step 9
// ---------------------------------------------------------------------------
//
// Encoding: `0100 0001 01 Rm Rdn` → 0x4140 base (op=0b0101). Add with
// carry-in from APSR.C: `Rdn = AddWithCarry(Rdn, Rm, pre.APSR.C)`.
// **First spec where the result depends on a pre-state flag.**
// Properties must read `pre.apsr.c` when computing the reference result.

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

// RP2040 Thumb-16 `ADCS Rdn, Rm` (add with carry-in) specification.
reg2_spec!(
    ADCS,
    "ADCS (Thumb-16, 2-register)",
    0x0000_4140,
    REG2_RDN_FIELDS,
    REG2_RDN_OPERANDS,
    ADCS_PROPERTIES
);

// ---------------------------------------------------------------------------
// SBCS Rdn, Rm (Thumb-16, T1) — Phase S-2 Step 9
// ---------------------------------------------------------------------------
//
// Encoding: `0100 0001 10 Rm Rdn` → 0x4180 base (op=0b0110). Subtract
// with borrow-in: `Rdn = AddWithCarry(Rdn, !Rm, pre.APSR.C)`. ARM
// convention: pre.C=1 means "no borrow-in", pre.C=0 means "borrow-in".
// Same predicate shape as ADCS (result depends on pre.apsr.c).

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

// RP2040 Thumb-16 `SBCS Rdn, Rm` (subtract with borrow-in) specification.
reg2_spec!(
    SBCS,
    "SBCS (Thumb-16, 2-register)",
    0x0000_4180,
    REG2_RDN_FIELDS,
    REG2_RDN_OPERANDS,
    SBCS_PROPERTIES
);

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

// RP2040 Thumb-16 `MULS Rdn, Rm` (32x32→32 multiply) specification.
reg2_spec!(
    MULS,
    "MULS (Thumb-16, 2-register)",
    0x0000_4340,
    REG2_RDN_FIELDS,
    REG2_RDN_OPERANDS,
    MULS_PROPERTIES
);
