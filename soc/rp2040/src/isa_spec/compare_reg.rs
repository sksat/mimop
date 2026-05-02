use super::*;

// ---------------------------------------------------------------------------
// CMP Rn, Rm (Thumb-16, T1) — Phase S-2 Step 6
// ---------------------------------------------------------------------------
//
// Encoding: `0100 0010 10 Rm Rn` → 0x4280 base (data-processing
// register op=0b1010). **Flag-only instruction**: subtract Rn - Rm and
// set N/Z/C/V but discard the result. Unlike SUBS, *no register is
// written*. Both Rn and Rm are pure sources; the spec has explicit
// "Rn unchanged" / "Rm unchanged" properties to catch a regression
// where the impl accidentally writes back to one of them.
//
// Flag semantics match SUBS: `AddWithCarry(Rn, NOT(Rm), 1)` with the
// same "C = no borrow" ARM convention.

fn setup_cmp(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    // Reuse setup_reg2 — it writes both "destinations" but CMP treats
    // both as pure sources. Since neither is written by execute, the
    // pre-state register values survive and the properties see the
    // expected inputs.
    setup_reg2(state, ops);
}

const CMP_ENCODING: Encoding = Encoding {
    // CMP Rn, Rm (Thumb-16 T1): 0100 0010 10mm mRnn → 0x4280 base
    base: 0x0000_4280,
    width: 2,
    operand_fields: &[
        OperandField {
            name: "Rn",
            bits: &[BitRange { lsb: 0, width: 3 }],
        },
        OperandField {
            name: "Rm",
            bits: &[BitRange { lsb: 3, width: 3 }],
        },
    ],
};

const CMP_OPERANDS: &[OperandDef] = &[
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

const CMP_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "N == bit31(Rn - Rm)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_N,
            expected: |pre: &CpuState, ops: &[u64]| {
                let (r, _, _) = add_with_carry_u32(
                    pre.reg.r[ops[0] as usize],
                    !pre.reg.r[ops[1] as usize],
                    true,
                );
                nz_u32(r).0
            },
        },
    },
    Property {
        name: "Z == (Rn - Rm == 0)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_Z,
            expected: |pre: &CpuState, ops: &[u64]| {
                let (r, _, _) = add_with_carry_u32(
                    pre.reg.r[ops[0] as usize],
                    !pre.reg.r[ops[1] as usize],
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
                    pre.reg.r[ops[0] as usize],
                    !pre.reg.r[ops[1] as usize],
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
                    pre.reg.r[ops[0] as usize],
                    !pre.reg.r[ops[1] as usize],
                    true,
                )
                .2
            },
        },
    },
    Property {
        name: "Rn unchanged (flag-only op)",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "Rm unchanged (flag-only op)",
        check: PropertyCheck::RegUnchanged { reg_op: 1 },
    },
    Property {
        name: "PC advances by 2",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

/// RP2040 Thumb-16 `CMP Rn, Rm` (register-form compare) specification.
pub const CMP: InstructionSpec<CpuState> = InstructionSpec {
    name: "CMP (Thumb-16, 2-register)",
    encoding: CMP_ENCODING,
    operands: CMP_OPERANDS,
    setup: setup_cmp,
    execute: execute_thumb16,
    properties: CMP_PROPERTIES,
};

// ---------------------------------------------------------------------------
// TST Rn, Rm (Thumb-16, T1) — Phase S-2 Step 9
// ---------------------------------------------------------------------------
//
// Encoding: `0100 0010 00 Rm Rn` → 0x4200 base (data-processing
// register op=0b1000). **Flag-only AND** — computes `Rn & Rm` and
// updates N/Z from the result, but discards the result and leaves
// C, V, and both source registers unchanged. Analogous to CMP
// (which is flag-only subtract), but the flag set is narrower:
// only N/Z are touched, not C/V.

fn setup_tst(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    setup_reg2(state, ops);
}

const TST_ENCODING: Encoding = Encoding {
    base: 0x0000_4200,
    width: 2,
    operand_fields: &[
        OperandField {
            name: "Rn",
            bits: &[BitRange { lsb: 0, width: 3 }],
        },
        OperandField {
            name: "Rm",
            bits: &[BitRange { lsb: 3, width: 3 }],
        },
    ],
};

const TST_OPERANDS: &[OperandDef] = &[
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

const TST_PROPERTIES: &[Property<CpuState>] = &[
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
        name: "Rn unchanged (flag-only op)",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "Rm unchanged (flag-only op)",
        check: PropertyCheck::RegUnchanged { reg_op: 1 },
    },
    Property {
        name: "PC advances by 2",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

/// RP2040 Thumb-16 `TST Rn, Rm` (flag-only AND) specification.
pub const TST: InstructionSpec<CpuState> = InstructionSpec {
    name: "TST (Thumb-16, 2-register)",
    encoding: TST_ENCODING,
    operands: TST_OPERANDS,
    setup: setup_tst,
    execute: execute_thumb16,
    properties: TST_PROPERTIES,
};

// ---------------------------------------------------------------------------
// CMN Rn, Rm (Thumb-16, T1) — Phase S-2 Step 9
// ---------------------------------------------------------------------------
//
// Encoding: `0100 0010 11 Rm Rn` → 0x42C0 base (op=0b1011).
// **Flag-only add** — computes `AddWithCarry(Rn, Rm, 0)` and updates
// all 4 flags (N/Z/C/V) but discards the result. Complement of CMP
// (flag-only subtract): CMN uses ADD instead of SUB-via-AWC, so C=1
// here means unsigned carry-out (overflow), not "no borrow" as in
// CMP/SUBS.

fn setup_cmn(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    setup_reg2(state, ops);
}

const CMN_ENCODING: Encoding = Encoding {
    base: 0x0000_42C0,
    width: 2,
    operand_fields: &[
        OperandField {
            name: "Rn",
            bits: &[BitRange { lsb: 0, width: 3 }],
        },
        OperandField {
            name: "Rm",
            bits: &[BitRange { lsb: 3, width: 3 }],
        },
    ],
};

const CMN_OPERANDS: &[OperandDef] = &[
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

const CMN_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "N == bit31(Rn + Rm)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_N,
            expected: |pre: &CpuState, ops: &[u64]| {
                let (r, _, _) = add_with_carry_u32(
                    pre.reg.r[ops[0] as usize],
                    pre.reg.r[ops[1] as usize],
                    false,
                );
                nz_u32(r).0
            },
        },
    },
    Property {
        name: "Z == (Rn + Rm == 0)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_Z,
            expected: |pre: &CpuState, ops: &[u64]| {
                let (r, _, _) = add_with_carry_u32(
                    pre.reg.r[ops[0] as usize],
                    pre.reg.r[ops[1] as usize],
                    false,
                );
                nz_u32(r).1
            },
        },
    },
    Property {
        name: "C == unsigned_carry(Rn + Rm)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_C,
            expected: |pre: &CpuState, ops: &[u64]| {
                add_with_carry_u32(
                    pre.reg.r[ops[0] as usize],
                    pre.reg.r[ops[1] as usize],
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
                    pre.reg.r[ops[0] as usize],
                    pre.reg.r[ops[1] as usize],
                    false,
                )
                .2
            },
        },
    },
    Property {
        name: "Rn unchanged (flag-only op)",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "Rm unchanged (flag-only op)",
        check: PropertyCheck::RegUnchanged { reg_op: 1 },
    },
    Property {
        name: "PC advances by 2",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

/// RP2040 Thumb-16 `CMN Rn, Rm` (flag-only add) specification.
pub const CMN: InstructionSpec<CpuState> = InstructionSpec {
    name: "CMN (Thumb-16, 2-register)",
    encoding: CMN_ENCODING,
    operands: CMN_OPERANDS,
    setup: setup_cmn,
    execute: execute_thumb16,
    properties: CMN_PROPERTIES,
};
