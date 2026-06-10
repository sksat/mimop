//! Thumb-16 extend / byte-reverse family specs.
//!
//! Phase S-2 Step 64: SXTB / SXTH / UXTH / REV / REV16 / REVSH.
//! (UXTB itself lives in the parent module as the Phase S-0 sample.)
//! Shared helpers live in the parent module (`use super::*`).

use super::*;

// ===========================================================================
// Phase S-2 Step 64 — RP2350 extend / byte-reverse family (6 specs)
// ===========================================================================
//
// SXTH / SXTB / UXTH plus REV / REV16 / REVSH. All six share the
// 2-register Rd/Rm layout already used by UXTB and have no flag
// effects (APSR fully preserved). Encoding bases:
//
//   SXTH   0xB200    Rd ← (Rm[15:0] sign-extended to 32)
//   SXTB   0xB240    Rd ← (Rm[7:0]  sign-extended to 32)
//   UXTH   0xB280    Rd ← (Rm[15:0] zero-extended)
//   REV    0xBA00    Rd ← Rm.swap_bytes()             (full 32-bit reverse)
//   REV16  0xBA40    Rd ← byte-swap within each halfword
//   REVSH  0xBAC0    Rd ← byte-swap low halfword, sign-extend to 32

const EXTEND_REVERSE_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 0, width: 3 }],
    },
    OperandField {
        name: "Rm",
        bits: &[BitRange { lsb: 3, width: 3 }],
    },
];

const EXTEND_REVERSE_OPERANDS: &[OperandDef] = &[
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

fn setup_extend_reverse(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rm = ops[1] as usize;
    state.reg.r[rm] = ops[2] as u32;
}

/// All six extend/reverse specs assert APSR is fully preserved.
fn prop_extend_reverse_apsr_unchanged(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if pre.reg.apsr == post.reg.apsr {
        Ok(())
    } else {
        Err(PropFailure::new(
            "extend/reverse instruction must not modify APSR",
        ))
    }
}

// =============================== SXTH ===============================

const SXTH_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == sign_extend(Rm[15:0])",
        check: PropertyCheck::RegEq {
            reg_op: 0,
            expected: |pre: &CpuState, ops: &[u64]| {
                ((pre.reg.r[ops[1] as usize] as i16 as i32) as u32) as u64
            },
        },
    },
    Property {
        name: "APSR unchanged",
        check: PropertyCheck::Custom(prop_extend_reverse_apsr_unchanged),
    },
    Property {
        name: "PC advances by 2",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

pub const SXTH: InstructionSpec<CpuState> = InstructionSpec {
    name: "SXTH Rd, Rm (Thumb-16)",
    encoding: Encoding {
        base: 0x0000_B200,
        width: 2,
        operand_fields: EXTEND_REVERSE_FIELDS,
    },
    operands: EXTEND_REVERSE_OPERANDS,
    setup: setup_extend_reverse,
    execute: execute_thumb16,
    properties: SXTH_PROPERTIES,
};

// =============================== SXTB ===============================

const SXTB_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == sign_extend(Rm[7:0])",
        check: PropertyCheck::RegEq {
            reg_op: 0,
            expected: |pre: &CpuState, ops: &[u64]| {
                ((pre.reg.r[ops[1] as usize] as i8 as i32) as u32) as u64
            },
        },
    },
    Property {
        name: "APSR unchanged",
        check: PropertyCheck::Custom(prop_extend_reverse_apsr_unchanged),
    },
    Property {
        name: "PC advances by 2",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

pub const SXTB: InstructionSpec<CpuState> = InstructionSpec {
    name: "SXTB Rd, Rm (Thumb-16)",
    encoding: Encoding {
        base: 0x0000_B240,
        width: 2,
        operand_fields: EXTEND_REVERSE_FIELDS,
    },
    operands: EXTEND_REVERSE_OPERANDS,
    setup: setup_extend_reverse,
    execute: execute_thumb16,
    properties: SXTB_PROPERTIES,
};

// =============================== UXTH ===============================

const UXTH_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rm & 0xFFFF",
        check: PropertyCheck::RegEq {
            reg_op: 0,
            expected: |pre: &CpuState, ops: &[u64]| (pre.reg.r[ops[1] as usize] & 0xFFFF) as u64,
        },
    },
    Property {
        name: "APSR unchanged",
        check: PropertyCheck::Custom(prop_extend_reverse_apsr_unchanged),
    },
    Property {
        name: "PC advances by 2",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

pub const UXTH: InstructionSpec<CpuState> = InstructionSpec {
    name: "UXTH Rd, Rm (Thumb-16)",
    encoding: Encoding {
        base: 0x0000_B280,
        width: 2,
        operand_fields: EXTEND_REVERSE_FIELDS,
    },
    operands: EXTEND_REVERSE_OPERANDS,
    setup: setup_extend_reverse,
    execute: execute_thumb16,
    properties: UXTH_PROPERTIES,
};

// =============================== REV ===============================
//
// 32-bit byte reverse: result[31:24] = Rm[7:0], etc.

const REV_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rm.swap_bytes()",
        check: PropertyCheck::RegEq {
            reg_op: 0,
            expected: |pre: &CpuState, ops: &[u64]| pre.reg.r[ops[1] as usize].swap_bytes() as u64,
        },
    },
    Property {
        name: "APSR unchanged",
        check: PropertyCheck::Custom(prop_extend_reverse_apsr_unchanged),
    },
    Property {
        name: "PC advances by 2",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

pub const REV: InstructionSpec<CpuState> = InstructionSpec {
    name: "REV Rd, Rm (Thumb-16)",
    encoding: Encoding {
        base: 0x0000_BA00,
        width: 2,
        operand_fields: EXTEND_REVERSE_FIELDS,
    },
    operands: EXTEND_REVERSE_OPERANDS,
    setup: setup_extend_reverse,
    execute: execute_thumb16,
    properties: REV_PROPERTIES,
};

// =============================== REV16 ===============================
//
// Byte-swap within each halfword: high halfword bytes swap, low halfword
// bytes swap. Equivalent to swapping byte-pairs (1↔0, 3↔2).

fn rev16_u32(v: u32) -> u32 {
    ((v & 0x00FF_00FF) << 8) | ((v >> 8) & 0x00FF_00FF)
}

const REV16_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == byte-swap each halfword of Rm",
        check: PropertyCheck::RegEq {
            reg_op: 0,
            expected: |pre: &CpuState, ops: &[u64]| rev16_u32(pre.reg.r[ops[1] as usize]) as u64,
        },
    },
    Property {
        name: "APSR unchanged",
        check: PropertyCheck::Custom(prop_extend_reverse_apsr_unchanged),
    },
    Property {
        name: "PC advances by 2",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

pub const REV16: InstructionSpec<CpuState> = InstructionSpec {
    name: "REV16 Rd, Rm (Thumb-16)",
    encoding: Encoding {
        base: 0x0000_BA40,
        width: 2,
        operand_fields: EXTEND_REVERSE_FIELDS,
    },
    operands: EXTEND_REVERSE_OPERANDS,
    setup: setup_extend_reverse,
    execute: execute_thumb16,
    properties: REV16_PROPERTIES,
};

// =============================== REVSH ===============================
//
// Byte-swap the low halfword of Rm and sign-extend to 32 bits:
//   result[15:8] = Rm[7:0]
//   result[7:0]  = Rm[15:8]
//   result[31:16] = sign extension of result[15]

fn revsh_u32(v: u32) -> u32 {
    let swapped = (((v & 0xFF) as u16) << 8) | (((v >> 8) & 0xFF) as u16);
    (swapped as i16 as i32) as u32
}

const REVSH_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == sign_extend(byte-swap(Rm[15:0]))",
        check: PropertyCheck::RegEq {
            reg_op: 0,
            expected: |pre: &CpuState, ops: &[u64]| revsh_u32(pre.reg.r[ops[1] as usize]) as u64,
        },
    },
    Property {
        name: "APSR unchanged",
        check: PropertyCheck::Custom(prop_extend_reverse_apsr_unchanged),
    },
    Property {
        name: "PC advances by 2",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

pub const REVSH: InstructionSpec<CpuState> = InstructionSpec {
    name: "REVSH Rd, Rm (Thumb-16)",
    encoding: Encoding {
        base: 0x0000_BAC0,
        width: 2,
        operand_fields: EXTEND_REVERSE_FIELDS,
    },
    operands: EXTEND_REVERSE_OPERANDS,
    setup: setup_extend_reverse,
    execute: execute_thumb16,
    properties: REVSH_PROPERTIES,
};

/// Matcher wiring for this family. Co-located with the spec consts so a
/// new spec without a `MatchEntry` is visible in the same diff (S-D1;
/// a missing wiring once hid a 2.06M-word decoder-only gap).
pub const THUMB16_EXTEND_REVERSE_MATCH_ENTRIES: &[MatchEntry<CpuState>] = &[
    match_entry(&REV16),
    match_entry(&SXTH),
    match_entry(&SXTB),
    match_entry(&UXTH),
    match_entry(&REV),
    match_entry(&REVSH),
];
