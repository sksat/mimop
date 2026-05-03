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

// RP2040 Thumb-16 `ANDS Rdn, Rm` (2-register, data-processing) specification.
reg2_spec!(
    ANDS,
    "ANDS (Thumb-16, 2-register)",
    0x0000_4000,
    REG2_RDN_FIELDS,
    REG2_RDN_OPERANDS,
    ANDS_PROPERTIES
);

// ---------------------------------------------------------------------------
// EORS Rdn, Rm (Thumb-16, T1) — Phase S-2 Step 5
// ---------------------------------------------------------------------------
//
// Encoding: `0100 0001 Rm Rdn` → 0x4040 base (data-processing register
// op=0b0001). Identical layout to ANDS with a different op field, so
// re-uses [`setup_reg2`] and [`execute_thumb16`]. Same flag semantics
// as ANDS: N/Z updated from result, C and V unchanged.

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

// RP2040 Thumb-16 `EORS Rdn, Rm` specification.
reg2_spec!(
    EORS,
    "EORS (Thumb-16, 2-register)",
    0x0000_4040,
    REG2_RDN_FIELDS,
    REG2_RDN_OPERANDS,
    EORS_PROPERTIES
);

// ---------------------------------------------------------------------------
// ORRS Rdn, Rm (Thumb-16, T1) — Phase S-2 Step 5
// ---------------------------------------------------------------------------
//
// Encoding: `0100 0011 00 Rm Rdn` → 0x4300 base (data-processing
// register op=0b1100). Same 2-register layout and N/Z-only flag
// semantics as ANDS/EORS.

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

// RP2040 Thumb-16 `ORRS Rdn, Rm` specification.
reg2_spec!(
    ORRS,
    "ORRS (Thumb-16, 2-register)",
    0x0000_4300,
    REG2_RDN_FIELDS,
    REG2_RDN_OPERANDS,
    ORRS_PROPERTIES
);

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
// result; C, V unchanged`. Uses the shared dest-only-Rm layout +
// `setup_dest_only_src` via the `reg2_dest_only_spec!` family macro.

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

// RP2040 Thumb-16 `MVNS Rd, Rm` (bitwise NOT) specification.
reg2_dest_only_spec!(
    MVNS,
    "MVNS (Thumb-16, 2-register)",
    0x0000_43C0,
    REG2_DEST_ONLY_RM_FIELDS,
    REG2_DEST_ONLY_RM_OPERANDS,
    MVNS_PROPERTIES
);
// ---------------------------------------------------------------------------
// BICS Rdn, Rm (Thumb-16, T1) — Phase S-2 Step 6
// ---------------------------------------------------------------------------
//
// Encoding: `0100 0011 10 Rm Rdn` → 0x4380 base (data-processing
// register op=0b1110). Bit-Clear: `Rdn = Rdn AND NOT(Rm)`. Same
// 2-register layout and N/Z-only flag semantics as ANDS/EORS/ORRS,
// so reuses [`setup_reg2`] + [`execute_thumb16`].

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

// RP2040 Thumb-16 `BICS Rdn, Rm` (bit-clear) specification.
reg2_spec!(
    BICS,
    "BICS (Thumb-16, 2-register)",
    0x0000_4380,
    REG2_RDN_FIELDS,
    REG2_RDN_OPERANDS,
    BICS_PROPERTIES
);
