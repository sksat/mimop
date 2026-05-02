use super::*;

// ---------------------------------------------------------------------------
// Phase S-2 Step 20 — Thumb-16 High register operations
// ---------------------------------------------------------------------------
//
// Three specs sharing the encoding `010001 op[1:0] D Rm[3:0] Rd_low[2:0]`,
// with `Rd = (D << 3) | Rd_low` (4-bit register identifier):
//
// | Mnemonic   | Base   | Operation                               | Flags |
// |------------|--------|-----------------------------------------|-------|
// | ADD (high) | 0x4400 | Rd = Rd + Rm                            | none  |
// | CMP (high) | 0x4500 | NZCV from Rn - Rm; no register write    | NZCV  |
// | MOV (high) | 0x4600 | Rd = Rm                                 | none  |
//
// # Operand domain restriction
//
// The encoded register fields (Rd / Rn / Rm) are 4 bits wide and can
// in principle reach r0..r15. The specs here restrict them to
// r0..r12 (low + high core GPRs) for two reasons:
//
// 1. Writing PC (Rd == 15) for ADD / MOV turns the instruction into
//    a branch, which the runner's "PC += 2" property would flag.
//    Branch semantics are out of scope for this group.
// 2. SP (r13) and LR (r14) need separate read/write routing (sp_main
//    vs sp_process, mode-dependent). Including them here would force
//    setup helpers to specialise per register, multiplying the
//    boilerplate without proportional coverage gain.
//
// PC-target ADD/MOV and SP/LR variants are deferred to a follow-up
// step (combined with the branch family, where PC-write semantics
// already drive the design).
//
// # Encoding field layout
//
// `Rd` is split: high bit at instruction[7], low 3 bits at
// instruction[2:0]. The runner's `OperandField` understands
// multi-range bit positions and assembles MSB-first across the
// `bits` slice, so a single `OperandDef` covers the full 4-bit Rd.

/// Shared encoding fields for ADD/CMP/MOV high. Rd uses the split
/// `D | Rd_low` layout; Rm is a contiguous 4-bit field.
const HIGH_REG_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[
            BitRange { lsb: 7, width: 1 }, // D bit (MSB of Rd)
            BitRange { lsb: 0, width: 3 }, // Rd_low (LSBs)
        ],
    },
    OperandField {
        name: "Rm",
        bits: &[BitRange { lsb: 3, width: 4 }],
    },
];

/// Operand layout: `[Rd, Rm, init_Rd, init_Rm]`. Same shape as
/// `setup_reg2` (Rdn / Rm / init_Rdn / init_Rm), so the existing
/// shared setup helper is reused verbatim.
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

fn setup_high(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    setup_reg2(state, ops);
}

// ===================== ADD (high register) =====================
//
// Rd = Rd + Rm. No flag side effects. PC += 2.
//
// Aliasing: when Rd == Rm, both writes land in the same register and
// the second (init_Rm) wins, so pre.r[Rd] == pre.r[Rm] == init_Rm.
// The result is therefore `2 * init_Rm`, which the property's
// `pre.r[Rd] + pre.r[Rm]` formula computes correctly.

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

/// Rm unchanged unless it aliases Rd (the destination write would
/// overwrite the shared register).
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
    setup: setup_high,
    execute: execute_thumb16,
    properties: ADD_HIGH_PROPERTIES,
};

// ===================== CMP (high register) =====================
//
// CMP Rn, Rm. No register write; NZCV reflect Rn - Rm using the ARM
// AddWithCarry(Rn, NOT(Rm), 1) formulation.
//
// Operand layout: `[Rn, Rm, init_Rn, init_Rm]` (same shape as
// HIGH_REG_OPERANDS — the encoded field that holds Rn is the
// `D | Rd_low` split that ADD/MOV use for Rd; the decoder yields
// `rn` for the CMP arm).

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
    setup: setup_high,
    execute: execute_thumb16,
    properties: CMP_HIGH_PROPERTIES,
};

// ===================== MOV (high register) =====================
//
// Rd = Rm. No flag side effects. PC += 2.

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
    setup: setup_high,
    execute: execute_thumb16,
    properties: MOV_HIGH_PROPERTIES,
};
