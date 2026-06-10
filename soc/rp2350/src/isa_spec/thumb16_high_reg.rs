//! Thumb-16 high-register operation specs.
//!
//! Phase S-2 Step 70: ADD/CMP/MOV with high registers (r8-r14 access via
//! the DN/N:Rm encodings). Shared helpers live in the parent module
//! (`use super::*`).

use super::*;

// ---------------------------------------------------------------------------
// Phase S-2 Step 70 — Thumb-16 high register operations (ADD/CMP/MOV high)
// ---------------------------------------------------------------------------
//
// `010001 op[1:0] D Rm[3:0] Rd_low[2:0]`. Encoding-identical between
// Cortex-M0+ and M33; ported from soc/rp2040/src/isa_spec/high_reg.rs.
//
// Operand fields restrict Rd / Rn / Rm to r0..=r12 to keep PC-write
// (branch) and SP/LR-bank routing out of scope.

const HIGH_REG_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 7, width: 1 }, BitRange { lsb: 0, width: 3 }],
    },
    OperandField {
        name: "Rm",
        bits: &[BitRange { lsb: 3, width: 4 }],
    },
];

const HIGH_REG_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "Rm",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "init_Rd",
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

fn prop_add_high_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let rm = ops[1] as usize;
    let expected = pre.reg.r[rd].wrapping_add(pre.reg.r[rm]);
    if post.reg.r[rd] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("ADD (high) Rd != Rd + Rm"))
    }
}

fn prop_high_rm_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let rm = ops[1] as usize;
    if rd == rm {
        return Ok(());
    }
    if post.reg.r[rm] == pre.reg.r[rm] {
        Ok(())
    } else {
        Err(PropFailure::new("Rm must not change (high reg, Rd != Rm)"))
    }
}

const ADD_HIGH_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rd + Rm",
        check: PropertyCheck::Custom(prop_add_high_result),
    },
    Property {
        name: "Rm unchanged (unless Rd == Rm)",
        check: PropertyCheck::Custom(prop_high_rm_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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

pub const ADD_REG_HIGH: InstructionSpec<CpuState> = InstructionSpec {
    name: "ADD (high register)",
    encoding: Encoding {
        base: 0x0000_4400,
        width: 2,
        operand_fields: HIGH_REG_FIELDS,
    },
    operands: HIGH_REG_OPERANDS,
    setup: setup_reg2,
    execute: execute_thumb16,
    properties: ADD_HIGH_PROPERTIES,
};

fn prop_cmp_high_flag_n(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as usize;
    let rm = ops[1] as usize;
    let (result, _, _) = add_with_carry_u32(pre.reg.r[rn], !pre.reg.r[rm], true);
    let (n, _) = nz_u32(result);
    if post.reg.apsr.n == n {
        Ok(())
    } else {
        Err(PropFailure::new("CMP (high) N flag mismatch"))
    }
}

fn prop_cmp_high_flag_z(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as usize;
    let rm = ops[1] as usize;
    let (result, _, _) = add_with_carry_u32(pre.reg.r[rn], !pre.reg.r[rm], true);
    let (_, z) = nz_u32(result);
    if post.reg.apsr.z == z {
        Ok(())
    } else {
        Err(PropFailure::new("CMP (high) Z flag mismatch"))
    }
}

fn prop_cmp_high_flag_c(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as usize;
    let rm = ops[1] as usize;
    let (_, carry, _) = add_with_carry_u32(pre.reg.r[rn], !pre.reg.r[rm], true);
    if post.reg.apsr.c == carry {
        Ok(())
    } else {
        Err(PropFailure::new("CMP (high) C flag mismatch"))
    }
}

fn prop_cmp_high_flag_v(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as usize;
    let rm = ops[1] as usize;
    let (_, _, overflow) = add_with_carry_u32(pre.reg.r[rn], !pre.reg.r[rm], true);
    if post.reg.apsr.v == overflow {
        Ok(())
    } else {
        Err(PropFailure::new("CMP (high) V flag mismatch"))
    }
}

const CMP_HIGH_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rn unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "Rm unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 1 },
    },
    Property {
        name: "N flag matches Rn - Rm",
        check: PropertyCheck::Custom(prop_cmp_high_flag_n),
    },
    Property {
        name: "Z flag matches Rn - Rm",
        check: PropertyCheck::Custom(prop_cmp_high_flag_z),
    },
    Property {
        name: "C flag matches Rn - Rm",
        check: PropertyCheck::Custom(prop_cmp_high_flag_c),
    },
    Property {
        name: "V flag matches Rn - Rm",
        check: PropertyCheck::Custom(prop_cmp_high_flag_v),
    },
    Property {
        name: "PC advances by 2",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

pub const CMP_REG_HIGH: InstructionSpec<CpuState> = InstructionSpec {
    name: "CMP (high register)",
    encoding: Encoding {
        base: 0x0000_4500,
        width: 2,
        operand_fields: HIGH_REG_FIELDS,
    },
    operands: HIGH_REG_OPERANDS,
    setup: setup_reg2,
    execute: execute_thumb16,
    properties: CMP_HIGH_PROPERTIES,
};

fn prop_mov_high_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let rm = ops[1] as usize;
    if post.reg.r[rd] == pre.reg.r[rm] {
        Ok(())
    } else {
        Err(PropFailure::new("MOV (high) Rd != Rm"))
    }
}

const MOV_HIGH_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rm",
        check: PropertyCheck::Custom(prop_mov_high_result),
    },
    Property {
        name: "Rm unchanged (unless Rd == Rm)",
        check: PropertyCheck::Custom(prop_high_rm_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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

pub const MOV_REG_HIGH: InstructionSpec<CpuState> = InstructionSpec {
    name: "MOV (high register)",
    encoding: Encoding {
        base: 0x0000_4600,
        width: 2,
        operand_fields: HIGH_REG_FIELDS,
    },
    operands: HIGH_REG_OPERANDS,
    setup: setup_reg2,
    execute: execute_thumb16,
    properties: MOV_HIGH_PROPERTIES,
};

/// Matcher wiring for this family. Co-located with the spec consts so a
/// new spec without a `MatchEntry` is visible in the same diff (S-D1;
/// a missing wiring once hid a 2.06M-word decoder-only gap).
pub const THUMB16_HIGH_REG_MATCH_ENTRIES: &[MatchEntry<CpuState>] = &[
    // High-register variants — Rd/Rm restricted to low registers
    // (max=12) at the spec level; decoder accepts SP/LR/PC.
    // Shared `HIGH_REG_OPERANDS` const labels both operands "Rd"/"Rm"
    // (CMP reuses the ADD/MOV layout).
    match_entry_annotated(
        &ADD_REG_HIGH,
        &[
            CoverageGapReason::RegisterDomainNarrowing { operand: "Rd" },
            CoverageGapReason::RegisterDomainNarrowing { operand: "Rm" },
        ],
    ),
    match_entry_annotated(
        &CMP_REG_HIGH,
        &[
            CoverageGapReason::RegisterDomainNarrowing { operand: "Rd" },
            CoverageGapReason::RegisterDomainNarrowing { operand: "Rm" },
        ],
    ),
    match_entry_annotated(
        &MOV_REG_HIGH,
        &[
            CoverageGapReason::RegisterDomainNarrowing { operand: "Rd" },
            CoverageGapReason::RegisterDomainNarrowing { operand: "Rm" },
        ],
    ),
];
