use super::*;

// ---------------------------------------------------------------------------
// ANDS Rd, Rm (Thumb-16, T1) — Phase S-2 Step 3
// ---------------------------------------------------------------------------
//
// Encoding: `0100 0000 00mm mRdn` → 0x4000 base. Two-register form: Rdn
// is both source and destination, Rm is the second source. Operation is
// `Rdn = Rdn & Rm` (bit-wise AND). Flags: N and Z updated from the
// result; **C and V are unchanged** (preserved from pre-state). This
// is the first spec in the Phase S framework with "flag unchanged"
// properties, exercising a predicate shape that ADDS/SUBS/UXTB did not.
//
// Operand layout:
// - `[0]` Rdn (encoded, 3 bits)
// - `[1]` Rm  (encoded, 3 bits)
// - `[2]` init_Rdn (env, u32)
// - `[3]` init_Rm  (env, u32)

/// Setup wrapper for `ANDS Rdn, Rm`. See [`setup_reg2`].
fn setup_ands(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    setup_reg2(state, ops);
}

const ANDS_ENCODING: Encoding = Encoding {
    // ANDS Rdn, Rm (Thumb-16 T1): 0100 0000 00mm mRdn → 0x4000 base.
    base: 0x0000_4000,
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

const ANDS_OPERANDS: &[OperandDef] = &[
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

/// RP2040 Thumb-16 `ANDS Rdn, Rm` (2-register, data-processing) specification.
pub const ANDS: InstructionSpec<CpuState> = InstructionSpec {
    name: "ANDS (Thumb-16, 2-register)",
    encoding: ANDS_ENCODING,
    operands: ANDS_OPERANDS,
    setup: setup_ands,
    execute: execute_thumb16,
    properties: ANDS_PROPERTIES,
};

// ---------------------------------------------------------------------------
// EORS Rdn, Rm (Thumb-16, T1) — Phase S-2 Step 5
// ---------------------------------------------------------------------------
//
// Encoding: `0100 0001 Rm Rdn` → 0x4040 base (data-processing register
// op=0b0001). Identical layout to ANDS with a different op field, so
// re-uses [`setup_reg2`] and [`execute_thumb16`]. Same flag semantics
// as ANDS: N/Z updated from result, C and V unchanged.

fn setup_eors(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    setup_reg2(state, ops);
}

const EORS_ENCODING: Encoding = Encoding {
    // EORS Rdn, Rm (Thumb-16 T1): 0100 0001 00mm mRdn → 0x4040 base
    base: 0x0000_4040,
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

const EORS_OPERANDS: &[OperandDef] = &[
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

/// RP2040 Thumb-16 `EORS Rdn, Rm` specification.
pub const EORS: InstructionSpec<CpuState> = InstructionSpec {
    name: "EORS (Thumb-16, 2-register)",
    encoding: EORS_ENCODING,
    operands: EORS_OPERANDS,
    setup: setup_eors,
    execute: execute_thumb16,
    properties: EORS_PROPERTIES,
};

// ---------------------------------------------------------------------------
// ORRS Rdn, Rm (Thumb-16, T1) — Phase S-2 Step 5
// ---------------------------------------------------------------------------
//
// Encoding: `0100 0011 00 Rm Rdn` → 0x4300 base (data-processing
// register op=0b1100). Same 2-register layout and N/Z-only flag
// semantics as ANDS/EORS.

fn setup_orrs(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    setup_reg2(state, ops);
}

const ORRS_ENCODING: Encoding = Encoding {
    // ORRS Rdn, Rm (Thumb-16 T1): 0100 0011 00mm mRdn → 0x4300 base
    base: 0x0000_4300,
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

const ORRS_OPERANDS: &[OperandDef] = &[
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

/// RP2040 Thumb-16 `ORRS Rdn, Rm` specification.
pub const ORRS: InstructionSpec<CpuState> = InstructionSpec {
    name: "ORRS (Thumb-16, 2-register)",
    encoding: ORRS_ENCODING,
    operands: ORRS_OPERANDS,
    setup: setup_orrs,
    execute: execute_thumb16,
    properties: ORRS_PROPERTIES,
};

// ---------------------------------------------------------------------------
// MVNS Rd, Rm (Thumb-16, T1) — Phase S-2 Step 6
// ---------------------------------------------------------------------------
//
// Encoding: `0100 0011 11 Rm Rd` → 0x43C0 base (data-processing
// register op=0b1111). Unlike ANDS/EORS/ORRS/BICS, MVNS has a
// destination-only `Rd` (not `Rdn`): Rd is written but never read,
// and Rm is the sole source. The operand layout is therefore
// `[Rd, Rm, init_Rm]` — only one environment operand, not two.
//
// Semantics (ARM ARM A8.8.117): `Rd = NOT(Rm); APSR.NZ updated from
// result; C, V unchanged`. This is the first S-2 spec with an
// asymmetric operand shape (source and destination are distinct
// registers), so it uses its own setup wrapper rather than reusing
// [`setup_reg2`].

fn setup_mvns(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    // Rd = ops[0] is destination-only (overwritten by execute); no init needed.
    // Rm = ops[1], init_Rm = ops[2].
    let rm = ops[1] as usize;
    state.reg.r[rm] = ops[2] as u32;
}

const MVNS_ENCODING: Encoding = Encoding {
    // MVNS Rd, Rm (Thumb-16 T1): 0100 0011 11mm mRdd → 0x43C0 base
    base: 0x0000_43C0,
    width: 2,
    operand_fields: &[
        OperandField {
            name: "Rd",
            bits: &[BitRange { lsb: 0, width: 3 }],
        },
        OperandField {
            name: "Rm",
            bits: &[BitRange { lsb: 3, width: 3 }],
        },
    ],
};

const MVNS_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "Rm",
        kind: OperandKind::Register { max: 7 },
    },
    // Only one environment operand — Rd doesn't need init (destination-only).
    OperandDef {
        name: "init_Rm",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

const MVNS_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "result == NOT(Rm)",
        check: PropertyCheck::RegEq {
            reg_op: 0,
            expected: |pre: &CpuState, ops: &[u64]| !pre.reg.r[ops[1] as usize] as u64,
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

/// RP2040 Thumb-16 `MVNS Rd, Rm` (bitwise NOT) specification.
pub const MVNS: InstructionSpec<CpuState> = InstructionSpec {
    name: "MVNS (Thumb-16, 2-register)",
    encoding: MVNS_ENCODING,
    operands: MVNS_OPERANDS,
    setup: setup_mvns,
    execute: execute_thumb16,
    properties: MVNS_PROPERTIES,
};
// ---------------------------------------------------------------------------
// BICS Rdn, Rm (Thumb-16, T1) — Phase S-2 Step 6
// ---------------------------------------------------------------------------
//
// Encoding: `0100 0011 10 Rm Rdn` → 0x4380 base (data-processing
// register op=0b1110). Bit-Clear: `Rdn = Rdn AND NOT(Rm)`. Same
// 2-register layout and N/Z-only flag semantics as ANDS/EORS/ORRS,
// so reuses [`setup_reg2`] + [`execute_thumb16`].

fn setup_bics(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    setup_reg2(state, ops);
}

const BICS_ENCODING: Encoding = Encoding {
    // BICS Rdn, Rm (Thumb-16 T1): 0100 0011 10mm mRdn → 0x4380 base
    base: 0x0000_4380,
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

const BICS_OPERANDS: &[OperandDef] = &[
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

const BICS_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "result == Rdn & NOT(Rm)",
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

/// RP2040 Thumb-16 `BICS Rdn, Rm` (bit-clear) specification.
pub const BICS: InstructionSpec<CpuState> = InstructionSpec {
    name: "BICS (Thumb-16, 2-register)",
    encoding: BICS_ENCODING,
    operands: BICS_OPERANDS,
    setup: setup_bics,
    execute: execute_thumb16,
    properties: BICS_PROPERTIES,
};
