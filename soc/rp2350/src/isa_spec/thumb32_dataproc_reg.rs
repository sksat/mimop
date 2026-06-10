//! Thumb-32 register-form data-processing specs.
//!
//! Phase S-2 Steps 93-99 (MOV/MVN/AND/ORR/EOR/BIC/ORN/ADD/SUB/ADC/SBC/RSB.W
//! register form, S=0), Steps 110-114 (ANDS/ORRS/EORS/ADDS/SUBS/CMN/CMP/
//! TST/TEQ.W register form, S=1), and Steps 134-135 (BICS/ADCS/SBCS/RSBS/
//! MOVS/MVNS/ORNS.W register form S=1). Shared helpers live in the parent
//! module (`use super::*`).

use super::*;

// ---------------------------------------------------------------------------
// Phase S-2 Step 93 — MOV.W Rd, Rm (Thumb-32, M33-only)
// ---------------------------------------------------------------------------
//
// Wide register-form move. Special case of the Thumb-32 data-processing
// shifted-register family with op = MOV (op4 = 0010, Rn = 1111),
// shift type = LSL, and imm5 = 0 — i.e., no shift, no flag update.
// Other shift types (LSR/ASR/ROR) and S=1 forms are deferred.
//
// Encoding (T3, restricted to plain register move):
//   hw1 = 1110 1010 0100 1111  = 0xEA4F   (S=0, Rn=15)
//   hw2 = 0 000 Rd 00 00 Rm                (type=LSL, imm5=0)
//
// In u32 (hw2 << 16) | hw1:
//   - Rm at [19:16]  (4 bits)
//   - Rd at [27:24]  (4 bits)
//
// Base: u32 = 0x0000_EA4F.
//
// Operation:
//   Rd = Rm   (no shift, no flag updates)
// PC += 4. Rm is unchanged when not aliased with Rd.

const MOV_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 24, width: 4 }],
    },
    OperandField {
        name: "Rm",
        bits: &[BitRange { lsb: 16, width: 4 }],
    },
];

const MOV_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rm",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "init_Rm",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

fn setup_mov_w(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    // write_reg (not direct r[] indexing): the domain includes LR (r14),
    // which lives outside the r[0..=12] array.
    let rm = ops[1] as u8;
    state.reg.write_reg(rm, ops[2] as u32);
}

fn prop_mov_w_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rm = ops[1] as u8;
    if post.reg.read_reg(rd) == pre.reg.read_reg(rm) {
        Ok(())
    } else {
        Err(PropFailure::new("MOV.W Rd != pre.Rm"))
    }
}

fn prop_mov_w_rm_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rm = ops[1] as u8;
    if rd == rm {
        return Ok(());
    }
    if post.reg.read_reg(rm) == pre.reg.read_reg(rm) {
        Ok(())
    } else {
        Err(PropFailure::new("MOV.W must not modify Rm (Rd != Rm)"))
    }
}

const MOV_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == pre.Rm",
        check: PropertyCheck::Custom(prop_mov_w_result),
    },
    Property {
        name: "Rm unchanged (unless Rd == Rm)",
        check: PropertyCheck::Custom(prop_mov_w_rm_unchanged_unless_aliased),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const MOV_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "MOV.W Rd, Rm (Thumb-32, plain register move)",
    encoding: Encoding {
        base: 0x0000_EA4F,
        width: 4,
        operand_fields: MOV_W_FIELDS,
    },
    operands: MOV_W_OPERANDS,
    setup: setup_mov_w,
    execute: execute_thumb16,
    properties: MOV_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 94 — MVN.W Rd, Rm (Thumb-32, M33-only)
// ---------------------------------------------------------------------------
//
// Wide register-form bitwise NOT — companion to Step 93's MOV.W.
// Special case of the Thumb-32 DataProcReg family with op4 = 0011
// (which dispatches as MVN when Rn = 15, otherwise ORN), Rn = 15,
// shift type = LSL, imm5 = 0, S = 0 (no flag update).
//
// Encoding (T2, plain register form):
//   hw1 = 1110 1010 0110 1111  = 0xEA6F   (S=0, Rn=15)
//   hw2 = 0 000 Rd 00 00 Rm                (type=LSL, imm5=0)
//
// In u32: Rm at [19:16], Rd at [27:24].
// Base: 0x0000_EA6F.
//
// Operation:
//   Rd = NOT(Rm)   (no flag updates)
// PC += 4.

const MVN_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 24, width: 4 }],
    },
    OperandField {
        name: "Rm",
        bits: &[BitRange { lsb: 16, width: 4 }],
    },
];

const MVN_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rm",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "init_Rm",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

fn setup_mvn_w(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    // write_reg (not direct r[] indexing): the domain includes LR (r14),
    // which lives outside the r[0..=12] array.
    let rm = ops[1] as u8;
    state.reg.write_reg(rm, ops[2] as u32);
}

fn prop_mvn_w_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rm = ops[1] as u8;
    if post.reg.read_reg(rd) == !pre.reg.read_reg(rm) {
        Ok(())
    } else {
        Err(PropFailure::new("MVN.W Rd != !pre.Rm"))
    }
}

fn prop_mvn_w_rm_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rm = ops[1] as u8;
    if rd == rm {
        return Ok(());
    }
    if post.reg.read_reg(rm) == pre.reg.read_reg(rm) {
        Ok(())
    } else {
        Err(PropFailure::new("MVN.W must not modify Rm (Rd != Rm)"))
    }
}

const MVN_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == !pre.Rm",
        check: PropertyCheck::Custom(prop_mvn_w_result),
    },
    Property {
        name: "Rm unchanged (unless Rd == Rm)",
        check: PropertyCheck::Custom(prop_mvn_w_rm_unchanged_unless_aliased),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const MVN_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "MVN.W Rd, Rm (Thumb-32, plain register form)",
    encoding: Encoding {
        base: 0x0000_EA6F,
        width: 4,
        operand_fields: MVN_W_FIELDS,
    },
    operands: MVN_W_OPERANDS,
    setup: setup_mvn_w,
    execute: execute_thumb16,
    properties: MVN_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 95 — AND.W / ORR.W / EOR.W register form (Thumb-32)
// ---------------------------------------------------------------------------
//
// M33-specific Thumb-32 wide register-form bitwise logic. Members of
// the DataProcReg family: same encoding shape as MOV.W (Step 93) and
// MVN.W (Step 94) but with Rn != 15 (so op4 dispatches to AND/ORR/EOR
// instead of TST/MOV/MVN, and Rn is the LHS operand).
//
// Encoding (T2, plain register form, S=0, type=LSL imm5=0):
//   hw1 = 1110 1010 op4 0 0 Rn
//   hw2 = 0 000 Rd 00 00 Rm
//
// op4 → mnemonic:
//   0000 → AND.W   (with Rn != 15)
//   0010 → ORR.W   (with Rn != 15)
//   0100 → EOR.W   (with Rn != 15 || S=0)
//
// Bases (u32):
//   AND.W: 0x0000_EA00
//   ORR.W: 0x0000_EA40
//   EOR.W: 0x0000_EA80
//
// Variables:
//   Rn at u32 [3:0]
//   Rm at u32 [19:16]
//   Rd at u32 [27:24]
//
// Operations (S=0 → no flag updates):
//   AND.W: Rd = Rn & Rm
//   ORR.W: Rd = Rn | Rm
//   EOR.W: Rd = Rn ^ Rm

const LOGIC_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 24, width: 4 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "Rm",
        bits: &[BitRange { lsb: 16, width: 4 }],
    },
];

const LOGIC_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rn",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rm",
        kind: T32_REG_NO_SP,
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

fn setup_logic_w(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    // Seed Rn first then Rm, so under Rn==Rm aliasing the register
    // ends up holding init_Rm — both sources read the same value.
    // write_reg (not direct r[] indexing): the domain includes LR (r14),
    // which lives outside the r[0..=12] array.
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    state.reg.write_reg(rn, ops[3] as u32);
    state.reg.write_reg(rm, ops[4] as u32);
}

fn prop_and_w_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let expected = pre.reg.read_reg(rn) & pre.reg.read_reg(rm);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("AND.W Rd != pre.Rn & pre.Rm"))
    }
}

fn prop_orr_w_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let expected = pre.reg.read_reg(rn) | pre.reg.read_reg(rm);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("ORR.W Rd != pre.Rn | pre.Rm"))
    }
}

fn prop_eor_w_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let expected = pre.reg.read_reg(rn) ^ pre.reg.read_reg(rm);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("EOR.W Rd != pre.Rn ^ pre.Rm"))
    }
}

fn prop_logic_w_rn_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    if rd == rn {
        return Ok(());
    }
    if post.reg.read_reg(rn) == pre.reg.read_reg(rn) {
        Ok(())
    } else {
        Err(PropFailure::new("logic.W must not modify Rn (Rd != Rn)"))
    }
}

fn prop_logic_w_rm_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rm = ops[2] as u8;
    if rd == rm {
        return Ok(());
    }
    if post.reg.read_reg(rm) == pre.reg.read_reg(rm) {
        Ok(())
    } else {
        Err(PropFailure::new("logic.W must not modify Rm (Rd != Rm)"))
    }
}

const AND_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == pre.Rn & pre.Rm",
        check: PropertyCheck::Custom(prop_and_w_result),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_logic_w_rn_unchanged_unless_aliased),
    },
    Property {
        name: "Rm unchanged (unless Rd == Rm)",
        check: PropertyCheck::Custom(prop_logic_w_rm_unchanged_unless_aliased),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const ORR_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == pre.Rn | pre.Rm",
        check: PropertyCheck::Custom(prop_orr_w_result),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_logic_w_rn_unchanged_unless_aliased),
    },
    Property {
        name: "Rm unchanged (unless Rd == Rm)",
        check: PropertyCheck::Custom(prop_logic_w_rm_unchanged_unless_aliased),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const EOR_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == pre.Rn ^ pre.Rm",
        check: PropertyCheck::Custom(prop_eor_w_result),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_logic_w_rn_unchanged_unless_aliased),
    },
    Property {
        name: "Rm unchanged (unless Rd == Rm)",
        check: PropertyCheck::Custom(prop_logic_w_rm_unchanged_unless_aliased),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const AND_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "AND.W Rd, Rn, Rm (Thumb-32, plain register)",
    encoding: Encoding {
        base: 0x0000_EA00,
        width: 4,
        operand_fields: LOGIC_W_FIELDS,
    },
    operands: LOGIC_W_OPERANDS,
    setup: setup_logic_w,
    execute: execute_thumb16,
    properties: AND_W_PROPERTIES,
};

pub const ORR_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "ORR.W Rd, Rn, Rm (Thumb-32, plain register)",
    encoding: Encoding {
        base: 0x0000_EA40,
        width: 4,
        operand_fields: LOGIC_W_FIELDS,
    },
    operands: LOGIC_W_OPERANDS,
    setup: setup_logic_w,
    execute: execute_thumb16,
    properties: ORR_W_PROPERTIES,
};

pub const EOR_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "EOR.W Rd, Rn, Rm (Thumb-32, plain register)",
    encoding: Encoding {
        base: 0x0000_EA80,
        width: 4,
        operand_fields: LOGIC_W_FIELDS,
    },
    operands: LOGIC_W_OPERANDS,
    setup: setup_logic_w,
    execute: execute_thumb16,
    properties: EOR_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 96 — BIC.W / ORN.W register form (Thumb-32, M33-only)
// ---------------------------------------------------------------------------
//
// M33-specific Thumb-32 wide register-form "AND-NOT" / "OR-NOT".
// Companion logical ops to AND.W / ORR.W / EOR.W (Step 95).
//
// Encoding (T2, plain register form, S=0, type=LSL imm5=0):
//   hw1 = 1110 1010 op4 0 0 Rn
//   hw2 = 0 000 Rd 00 00 Rm
//
// op4 → mnemonic:
//   0001 → BIC.W   (always BIC; no special case)
//   0011 → ORN.W   (with Rn != 15; Rn=15 dispatches as MVN.W)
//
// Bases (u32):
//   BIC.W: 0x0000_EA20
//   ORN.W: 0x0000_EA60
//
// Operations (S=0 → no flag updates):
//   BIC.W: Rd = Rn & !Rm
//   ORN.W: Rd = Rn | !Rm

const BIC_ORN_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 24, width: 4 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "Rm",
        bits: &[BitRange { lsb: 16, width: 4 }],
    },
];

const BIC_ORN_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rn",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rm",
        kind: T32_REG_NO_SP,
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

fn setup_bic_orn_w(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    // write_reg (not direct r[] indexing): the domain includes LR (r14),
    // which lives outside the r[0..=12] array.
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    state.reg.write_reg(rn, ops[3] as u32);
    state.reg.write_reg(rm, ops[4] as u32);
}

fn prop_bic_w_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let expected = pre.reg.read_reg(rn) & !pre.reg.read_reg(rm);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("BIC.W Rd != pre.Rn & !pre.Rm"))
    }
}

fn prop_orn_w_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let expected = pre.reg.read_reg(rn) | !pre.reg.read_reg(rm);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("ORN.W Rd != pre.Rn | !pre.Rm"))
    }
}

fn prop_bic_orn_w_rn_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    if rd == rn {
        return Ok(());
    }
    if post.reg.read_reg(rn) == pre.reg.read_reg(rn) {
        Ok(())
    } else {
        Err(PropFailure::new(
            "BIC.W/ORN.W must not modify Rn (Rd != Rn)",
        ))
    }
}

fn prop_bic_orn_w_rm_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rm = ops[2] as u8;
    if rd == rm {
        return Ok(());
    }
    if post.reg.read_reg(rm) == pre.reg.read_reg(rm) {
        Ok(())
    } else {
        Err(PropFailure::new(
            "BIC.W/ORN.W must not modify Rm (Rd != Rm)",
        ))
    }
}

const BIC_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == pre.Rn & !pre.Rm",
        check: PropertyCheck::Custom(prop_bic_w_result),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_bic_orn_w_rn_unchanged_unless_aliased),
    },
    Property {
        name: "Rm unchanged (unless Rd == Rm)",
        check: PropertyCheck::Custom(prop_bic_orn_w_rm_unchanged_unless_aliased),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const ORN_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == pre.Rn | !pre.Rm",
        check: PropertyCheck::Custom(prop_orn_w_result),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_bic_orn_w_rn_unchanged_unless_aliased),
    },
    Property {
        name: "Rm unchanged (unless Rd == Rm)",
        check: PropertyCheck::Custom(prop_bic_orn_w_rm_unchanged_unless_aliased),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const BIC_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "BIC.W Rd, Rn, Rm (Thumb-32, plain register)",
    encoding: Encoding {
        base: 0x0000_EA20,
        width: 4,
        operand_fields: BIC_ORN_W_FIELDS,
    },
    operands: BIC_ORN_W_OPERANDS,
    setup: setup_bic_orn_w,
    execute: execute_thumb16,
    properties: BIC_W_PROPERTIES,
};

pub const ORN_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "ORN.W Rd, Rn, Rm (Thumb-32, plain register)",
    encoding: Encoding {
        base: 0x0000_EA60,
        width: 4,
        operand_fields: BIC_ORN_W_FIELDS,
    },
    operands: BIC_ORN_W_OPERANDS,
    setup: setup_bic_orn_w,
    execute: execute_thumb16,
    properties: ORN_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 97 — ADD.W / SUB.W register form (Thumb-32, M33-only)
// ---------------------------------------------------------------------------
//
// M33-specific Thumb-32 wide register-form arithmetic. Members of the
// DataProcReg family with Rn != 15 (so op4 dispatches to ADD/SUB
// instead of CMN/CMP variants). S = 0 throughout, so no flag updates;
// the flag-setting variants would be ADDS.W / SUBS.W.
//
// Encoding (T3, plain register form, S=0, type=LSL imm5=0):
//   hw1 = 1110 1010 op4 0 0 Rn
//   hw2 = 0 000 Rd 00 00 Rm
//
// op4 → mnemonic:
//   1000 → ADD.W   (Rn != 15)
//   1101 → SUB.W   (Rn != 15)
//
// Bases (u32):
//   ADD.W: 0x0000_EB00
//   SUB.W: 0x0000_EBA0
//
// Variables: Rn at u32 [3:0], Rm at [19:16], Rd at [27:24].
//
// Operations (S=0, no flag updates):
//   ADD.W: Rd = Rn + Rm   (wrapping)
//   SUB.W: Rd = Rn - Rm   (wrapping)

const ARITH_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 24, width: 4 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "Rm",
        bits: &[BitRange { lsb: 16, width: 4 }],
    },
];

const ARITH_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rn",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rm",
        kind: T32_REG_NO_SP,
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

fn setup_arith_w(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    // write_reg (not direct r[] indexing): the domain includes LR (r14),
    // which lives outside the r[0..=12] array.
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    state.reg.write_reg(rn, ops[3] as u32);
    state.reg.write_reg(rm, ops[4] as u32);
}

fn prop_add_w_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let expected = pre.reg.read_reg(rn).wrapping_add(pre.reg.read_reg(rm));
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("ADD.W Rd != pre.Rn + pre.Rm (wrapping)"))
    }
}

fn prop_sub_w_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let expected = pre.reg.read_reg(rn).wrapping_sub(pre.reg.read_reg(rm));
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("SUB.W Rd != pre.Rn - pre.Rm (wrapping)"))
    }
}

fn prop_arith_w_rn_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    if rd == rn {
        return Ok(());
    }
    if post.reg.read_reg(rn) == pre.reg.read_reg(rn) {
        Ok(())
    } else {
        Err(PropFailure::new(
            "ADD.W/SUB.W must not modify Rn (Rd != Rn)",
        ))
    }
}

fn prop_arith_w_rm_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rm = ops[2] as u8;
    if rd == rm {
        return Ok(());
    }
    if post.reg.read_reg(rm) == pre.reg.read_reg(rm) {
        Ok(())
    } else {
        Err(PropFailure::new(
            "ADD.W/SUB.W must not modify Rm (Rd != Rm)",
        ))
    }
}

const ADD_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == pre.Rn + pre.Rm (wrapping)",
        check: PropertyCheck::Custom(prop_add_w_result),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_arith_w_rn_unchanged_unless_aliased),
    },
    Property {
        name: "Rm unchanged (unless Rd == Rm)",
        check: PropertyCheck::Custom(prop_arith_w_rm_unchanged_unless_aliased),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const SUB_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == pre.Rn - pre.Rm (wrapping)",
        check: PropertyCheck::Custom(prop_sub_w_result),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_arith_w_rn_unchanged_unless_aliased),
    },
    Property {
        name: "Rm unchanged (unless Rd == Rm)",
        check: PropertyCheck::Custom(prop_arith_w_rm_unchanged_unless_aliased),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const ADD_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "ADD.W Rd, Rn, Rm (Thumb-32, plain register)",
    encoding: Encoding {
        base: 0x0000_EB00,
        width: 4,
        operand_fields: ARITH_W_FIELDS,
    },
    operands: ARITH_W_OPERANDS,
    setup: setup_arith_w,
    execute: execute_thumb16,
    properties: ADD_W_PROPERTIES,
};

pub const SUB_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "SUB.W Rd, Rn, Rm (Thumb-32, plain register)",
    encoding: Encoding {
        base: 0x0000_EBA0,
        width: 4,
        operand_fields: ARITH_W_FIELDS,
    },
    operands: ARITH_W_OPERANDS,
    setup: setup_arith_w,
    execute: execute_thumb16,
    properties: SUB_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 98 — ADC.W / SBC.W register form (Thumb-32, M33-only)
// ---------------------------------------------------------------------------
//
// Carry-aware arithmetic. The result depends on pre.APSR.C, so the
// init_C env operand toggles the carry polarity.
//
// Encoding (T2, plain register form, S=0, type=LSL imm5=0):
//   hw1 = 1110 1010 op4 0 0 Rn
//   hw2 = 0 000 Rd 00 00 Rm
//
// op4 → mnemonic:
//   1010 → ADC.W   (Rd = Rn + Rm + pre.C)
//   1011 → SBC.W   (Rd = Rn - Rm - !pre.C, via AddWithCarry(Rn, !Rm, pre.C))
//
// Bases (u32):
//   ADC.W: 0x0000_EB40
//   SBC.W: 0x0000_EB60
//
// S=0 → no flag updates (the result depends on pre.C but does not
// modify any flag).

const ADC_SBC_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 24, width: 4 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "Rm",
        bits: &[BitRange { lsb: 16, width: 4 }],
    },
];

const ADC_SBC_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rn",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rm",
        kind: T32_REG_NO_SP,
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
    OperandDef {
        name: "init_C",
        kind: OperandKind::Immediate { min: 0, max: 1 },
    },
];

fn setup_adc_sbc_w(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    // write_reg (not direct r[] indexing): the domain includes LR (r14),
    // which lives outside the r[0..=12] array.
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    state.reg.write_reg(rn, ops[3] as u32);
    state.reg.write_reg(rm, ops[4] as u32);
    state.reg.apsr.c = ops[5] != 0;
}

fn prop_adc_w_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let (expected, _, _) =
        add_with_carry_u32(pre.reg.read_reg(rn), pre.reg.read_reg(rm), pre.reg.apsr.c);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "ADC.W Rd != AddWithCarry(pre.Rn, pre.Rm, pre.C)",
        ))
    }
}

fn prop_sbc_w_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let (expected, _, _) =
        add_with_carry_u32(pre.reg.read_reg(rn), !pre.reg.read_reg(rm), pre.reg.apsr.c);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "SBC.W Rd != AddWithCarry(pre.Rn, !pre.Rm, pre.C)",
        ))
    }
}

fn prop_adc_sbc_w_rn_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    if rd == rn {
        return Ok(());
    }
    if post.reg.read_reg(rn) == pre.reg.read_reg(rn) {
        Ok(())
    } else {
        Err(PropFailure::new(
            "ADC.W/SBC.W must not modify Rn (Rd != Rn)",
        ))
    }
}

fn prop_adc_sbc_w_rm_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rm = ops[2] as u8;
    if rd == rm {
        return Ok(());
    }
    if post.reg.read_reg(rm) == pre.reg.read_reg(rm) {
        Ok(())
    } else {
        Err(PropFailure::new(
            "ADC.W/SBC.W must not modify Rm (Rd != Rm)",
        ))
    }
}

const ADC_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == AddWithCarry(Rn, Rm, pre.C)",
        check: PropertyCheck::Custom(prop_adc_w_result),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_adc_sbc_w_rn_unchanged_unless_aliased),
    },
    Property {
        name: "Rm unchanged (unless Rd == Rm)",
        check: PropertyCheck::Custom(prop_adc_sbc_w_rm_unchanged_unless_aliased),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const SBC_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == AddWithCarry(Rn, !Rm, pre.C)",
        check: PropertyCheck::Custom(prop_sbc_w_result),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_adc_sbc_w_rn_unchanged_unless_aliased),
    },
    Property {
        name: "Rm unchanged (unless Rd == Rm)",
        check: PropertyCheck::Custom(prop_adc_sbc_w_rm_unchanged_unless_aliased),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const ADC_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "ADC.W Rd, Rn, Rm (Thumb-32, plain register)",
    encoding: Encoding {
        base: 0x0000_EB40,
        width: 4,
        operand_fields: ADC_SBC_W_FIELDS,
    },
    operands: ADC_SBC_W_OPERANDS,
    setup: setup_adc_sbc_w,
    execute: execute_thumb16,
    properties: ADC_W_PROPERTIES,
};

pub const SBC_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "SBC.W Rd, Rn, Rm (Thumb-32, plain register)",
    encoding: Encoding {
        base: 0x0000_EB60,
        width: 4,
        operand_fields: ADC_SBC_W_FIELDS,
    },
    operands: ADC_SBC_W_OPERANDS,
    setup: setup_adc_sbc_w,
    execute: execute_thumb16,
    properties: SBC_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 99 — RSB.W register form (Thumb-32, M33-only)
// ---------------------------------------------------------------------------
//
// Reverse subtract — companion to SUB.W. The Thumb-16 RSBS spec
// (Step 76) handled Rd = -Rn, which is RSB Rd, Rn, #0; this spec
// covers the wider Thumb-32 register form Rd = Rm - Rn.
//
// Encoding (T1, S=0, type=LSL imm5=0):
//   hw1 = 1110 1010 1110 0 0 Rn   = 0xEBC0 + Rn
//   hw2 = 0 000 Rd 00 00 Rm
//
// Base: u32 = 0x0000_EBC0.
//
// Operation (S=0, no flag updates):
//   Rd = AddWithCarry(!Rn, Rm, 1) = Rm - Rn (wrapping)

const RSB_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 24, width: 4 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "Rm",
        bits: &[BitRange { lsb: 16, width: 4 }],
    },
];

const RSB_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rn",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rm",
        kind: T32_REG_NO_SP,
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

fn setup_rsb_w(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    // write_reg (not direct r[] indexing): the domain includes LR (r14),
    // which lives outside the r[0..=12] array.
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    state.reg.write_reg(rn, ops[3] as u32);
    state.reg.write_reg(rm, ops[4] as u32);
}

fn prop_rsb_w_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let expected = pre.reg.read_reg(rm).wrapping_sub(pre.reg.read_reg(rn));
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("RSB.W Rd != pre.Rm - pre.Rn (wrapping)"))
    }
}

fn prop_rsb_w_rn_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    if rd == rn {
        return Ok(());
    }
    if post.reg.read_reg(rn) == pre.reg.read_reg(rn) {
        Ok(())
    } else {
        Err(PropFailure::new("RSB.W must not modify Rn (Rd != Rn)"))
    }
}

fn prop_rsb_w_rm_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rm = ops[2] as u8;
    if rd == rm {
        return Ok(());
    }
    if post.reg.read_reg(rm) == pre.reg.read_reg(rm) {
        Ok(())
    } else {
        Err(PropFailure::new("RSB.W must not modify Rm (Rd != Rm)"))
    }
}

const RSB_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == pre.Rm - pre.Rn (wrapping)",
        check: PropertyCheck::Custom(prop_rsb_w_result),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_rsb_w_rn_unchanged_unless_aliased),
    },
    Property {
        name: "Rm unchanged (unless Rd == Rm)",
        check: PropertyCheck::Custom(prop_rsb_w_rm_unchanged_unless_aliased),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const RSB_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "RSB.W Rd, Rn, Rm (Thumb-32, plain register)",
    encoding: Encoding {
        base: 0x0000_EBC0,
        width: 4,
        operand_fields: RSB_W_FIELDS,
    },
    operands: RSB_W_OPERANDS,
    setup: setup_rsb_w,
    execute: execute_thumb16,
    properties: RSB_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 110 — ANDS.W register form (Thumb-32, M33-only)
// ---------------------------------------------------------------------------
//
// Flag-setting variant of AND.W (Step 95). First Thumb-32 DataProcReg
// spec with S = 1, exercising the setflags path:
//   - N = bit31(result)
//   - Z = (result == 0)
//   - C = shifter_carry = pre.APSR.C  (since shift type LSL with imm5 = 0
//     returns carry_in unchanged from lsl_c)
//   - V unchanged
//
// Encoding (T1 with S=1, type=LSL imm5=0):
//   hw1 = 1110 1010 0001 Rn   = 0xEA10 + Rn
//   hw2 = 0 000 Rd 00 00 Rm
//
// Constraint: Rd != 15 — Rd=15 with S=1 dispatches as TST (no register
// write, just flag update). Restrict Rd to 0..=12.
//
// Base: u32 = 0x0000_EA10.
//
// Operation:
//   Rd = Rn & Rm
//   N, Z updated from result; C preserved (LSL 0 carry_out = pre.C); V unchanged

const ANDS_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 24, width: 4 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "Rm",
        bits: &[BitRange { lsb: 16, width: 4 }],
    },
];

const ANDS_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rn",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rm",
        kind: T32_REG_NO_SP,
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
    OperandDef {
        name: "init_C",
        kind: OperandKind::Immediate { min: 0, max: 1 },
    },
];

fn setup_ands_w(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    // write_reg (not direct r[] indexing): the domain includes LR (r14),
    // which lives outside the r[0..=12] array.
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    state.reg.write_reg(rn, ops[3] as u32);
    state.reg.write_reg(rm, ops[4] as u32);
    state.reg.apsr.c = ops[5] != 0;
}

fn prop_ands_w_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let expected = pre.reg.read_reg(rn) & pre.reg.read_reg(rm);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("ANDS.W Rd != pre.Rn & pre.Rm"))
    }
}

fn prop_ands_w_n_flag(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let result = pre.reg.read_reg(rn) & pre.reg.read_reg(rm);
    let expected = (result >> 31) != 0;
    if post.reg.apsr.n == expected {
        Ok(())
    } else {
        Err(PropFailure::new("ANDS.W N != bit31(result)"))
    }
}

fn prop_ands_w_z_flag(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let result = pre.reg.read_reg(rn) & pre.reg.read_reg(rm);
    let expected = result == 0;
    if post.reg.apsr.z == expected {
        Ok(())
    } else {
        Err(PropFailure::new("ANDS.W Z != (result == 0)"))
    }
}

fn prop_ands_w_c_preserved(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    // For LSL with imm5 = 0, lsl_c returns carry_in unchanged, so
    // execute_data_proc_imm copies pre.APSR.C to post.APSR.C.
    if post.reg.apsr.c == pre.reg.apsr.c {
        Ok(())
    } else {
        Err(PropFailure::new(
            "ANDS.W C != pre.C (LSL 0 preserves shifter carry)",
        ))
    }
}

fn prop_ands_w_rn_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    if rd == rn {
        return Ok(());
    }
    if post.reg.read_reg(rn) == pre.reg.read_reg(rn) {
        Ok(())
    } else {
        Err(PropFailure::new("ANDS.W must not modify Rn (Rd != Rn)"))
    }
}

fn prop_ands_w_rm_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rm = ops[2] as u8;
    if rd == rm {
        return Ok(());
    }
    if post.reg.read_reg(rm) == pre.reg.read_reg(rm) {
        Ok(())
    } else {
        Err(PropFailure::new("ANDS.W must not modify Rm (Rd != Rm)"))
    }
}

const ANDS_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == pre.Rn & pre.Rm",
        check: PropertyCheck::Custom(prop_ands_w_result),
    },
    Property {
        name: "N == bit31(result)",
        check: PropertyCheck::Custom(prop_ands_w_n_flag),
    },
    Property {
        name: "Z == (result == 0)",
        check: PropertyCheck::Custom(prop_ands_w_z_flag),
    },
    Property {
        name: "C preserved (LSL 0 carry_out = pre.C)",
        check: PropertyCheck::Custom(prop_ands_w_c_preserved),
    },
    Property {
        name: "V unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_V),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_ands_w_rn_unchanged_unless_aliased),
    },
    Property {
        name: "Rm unchanged (unless Rd == Rm)",
        check: PropertyCheck::Custom(prop_ands_w_rm_unchanged_unless_aliased),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const ANDS_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "ANDS.W Rd, Rn, Rm (Thumb-32, S=1)",
    encoding: Encoding {
        base: 0x0000_EA10,
        width: 4,
        operand_fields: ANDS_W_FIELDS,
    },
    operands: ANDS_W_OPERANDS,
    setup: setup_ands_w,
    execute: execute_thumb16,
    properties: ANDS_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 111 — ORRS.W / EORS.W register form (Thumb-32, S=1)
// ---------------------------------------------------------------------------
//
// Flag-setting siblings of ANDS.W (Step 110), ORR.W / EOR.W (Step 95).
//
// Encoding (T1 with S=1, type=LSL imm5=0):
//   hw1 = 1110 1010 op4 1 Rn
//   hw2 = 0 000 Rd 00 00 Rm
//
// op4 → mnemonic:
//   0010 → ORRS.W   (Rn != 15; Rn=15 dispatches as MOVS.W)
//   0100 → EORS.W   (Rd != 15; Rd=15 dispatches as TEQ)
//
// Bases: ORRS.W = 0xEA50, EORS.W = 0xEA90.
//
// Operations (S=1, with N/Z/C update; V unchanged):
//   ORRS.W: Rd = Rn | Rm
//   EORS.W: Rd = Rn ^ Rm
// C preserved (LSL with imm5 = 0 carry_out = carry_in = pre.C).

const ORRS_EORS_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 24, width: 4 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "Rm",
        bits: &[BitRange { lsb: 16, width: 4 }],
    },
];

const ORRS_EORS_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rn",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rm",
        kind: T32_REG_NO_SP,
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
    OperandDef {
        name: "init_C",
        kind: OperandKind::Immediate { min: 0, max: 1 },
    },
];

fn setup_orrs_eors_w(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    // write_reg (not direct r[] indexing): the domain includes LR (r14),
    // which lives outside the r[0..=12] array.
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    state.reg.write_reg(rn, ops[3] as u32);
    state.reg.write_reg(rm, ops[4] as u32);
    state.reg.apsr.c = ops[5] != 0;
}

fn prop_orrs_w_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let expected = pre.reg.read_reg(rn) | pre.reg.read_reg(rm);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("ORRS.W Rd != pre.Rn | pre.Rm"))
    }
}

fn prop_eors_w_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let expected = pre.reg.read_reg(rn) ^ pre.reg.read_reg(rm);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("EORS.W Rd != pre.Rn ^ pre.Rm"))
    }
}

fn prop_logic_setflags_w_n_flag_orr(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let result = pre.reg.read_reg(rn) | pre.reg.read_reg(rm);
    let expected = (result >> 31) != 0;
    if post.reg.apsr.n == expected {
        Ok(())
    } else {
        Err(PropFailure::new("ORRS.W N != bit31(result)"))
    }
}

fn prop_logic_setflags_w_z_flag_orr(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let result = pre.reg.read_reg(rn) | pre.reg.read_reg(rm);
    let expected = result == 0;
    if post.reg.apsr.z == expected {
        Ok(())
    } else {
        Err(PropFailure::new("ORRS.W Z != (result == 0)"))
    }
}

fn prop_logic_setflags_w_n_flag_eor(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let result = pre.reg.read_reg(rn) ^ pre.reg.read_reg(rm);
    let expected = (result >> 31) != 0;
    if post.reg.apsr.n == expected {
        Ok(())
    } else {
        Err(PropFailure::new("EORS.W N != bit31(result)"))
    }
}

fn prop_logic_setflags_w_z_flag_eor(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let result = pre.reg.read_reg(rn) ^ pre.reg.read_reg(rm);
    let expected = result == 0;
    if post.reg.apsr.z == expected {
        Ok(())
    } else {
        Err(PropFailure::new("EORS.W Z != (result == 0)"))
    }
}

fn prop_logic_setflags_w_c_preserved(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if post.reg.apsr.c == pre.reg.apsr.c {
        Ok(())
    } else {
        Err(PropFailure::new(
            "ORRS.W/EORS.W C != pre.C (LSL 0 preserves shifter carry)",
        ))
    }
}

fn prop_logic_setflags_w_rn_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    if rd == rn {
        return Ok(());
    }
    if post.reg.read_reg(rn) == pre.reg.read_reg(rn) {
        Ok(())
    } else {
        Err(PropFailure::new(
            "ORRS.W/EORS.W must not modify Rn (Rd != Rn)",
        ))
    }
}

fn prop_logic_setflags_w_rm_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rm = ops[2] as u8;
    if rd == rm {
        return Ok(());
    }
    if post.reg.read_reg(rm) == pre.reg.read_reg(rm) {
        Ok(())
    } else {
        Err(PropFailure::new(
            "ORRS.W/EORS.W must not modify Rm (Rd != Rm)",
        ))
    }
}

const ORRS_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == pre.Rn | pre.Rm",
        check: PropertyCheck::Custom(prop_orrs_w_result),
    },
    Property {
        name: "N == bit31(result)",
        check: PropertyCheck::Custom(prop_logic_setflags_w_n_flag_orr),
    },
    Property {
        name: "Z == (result == 0)",
        check: PropertyCheck::Custom(prop_logic_setflags_w_z_flag_orr),
    },
    Property {
        name: "C preserved",
        check: PropertyCheck::Custom(prop_logic_setflags_w_c_preserved),
    },
    Property {
        name: "V unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_V),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_logic_setflags_w_rn_unchanged_unless_aliased),
    },
    Property {
        name: "Rm unchanged (unless Rd == Rm)",
        check: PropertyCheck::Custom(prop_logic_setflags_w_rm_unchanged_unless_aliased),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const EORS_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == pre.Rn ^ pre.Rm",
        check: PropertyCheck::Custom(prop_eors_w_result),
    },
    Property {
        name: "N == bit31(result)",
        check: PropertyCheck::Custom(prop_logic_setflags_w_n_flag_eor),
    },
    Property {
        name: "Z == (result == 0)",
        check: PropertyCheck::Custom(prop_logic_setflags_w_z_flag_eor),
    },
    Property {
        name: "C preserved",
        check: PropertyCheck::Custom(prop_logic_setflags_w_c_preserved),
    },
    Property {
        name: "V unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_V),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_logic_setflags_w_rn_unchanged_unless_aliased),
    },
    Property {
        name: "Rm unchanged (unless Rd == Rm)",
        check: PropertyCheck::Custom(prop_logic_setflags_w_rm_unchanged_unless_aliased),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const ORRS_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "ORRS.W Rd, Rn, Rm (Thumb-32, S=1)",
    encoding: Encoding {
        base: 0x0000_EA50,
        width: 4,
        operand_fields: ORRS_EORS_W_FIELDS,
    },
    operands: ORRS_EORS_W_OPERANDS,
    setup: setup_orrs_eors_w,
    execute: execute_thumb16,
    properties: ORRS_W_PROPERTIES,
};

pub const EORS_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "EORS.W Rd, Rn, Rm (Thumb-32, S=1)",
    encoding: Encoding {
        base: 0x0000_EA90,
        width: 4,
        operand_fields: ORRS_EORS_W_FIELDS,
    },
    operands: ORRS_EORS_W_OPERANDS,
    setup: setup_orrs_eors_w,
    execute: execute_thumb16,
    properties: EORS_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 112 — ADDS.W / SUBS.W register form (Thumb-32, S=1)
// ---------------------------------------------------------------------------
//
// Flag-setting arithmetic siblings of ADD.W / SUB.W (Step 97). Full
// NZCV updates from AddWithCarry — the first Thumb-32 specs that
// exercise both C and V flag computation.
//
// Encoding (T3, S=1, type=LSL imm5=0):
//   hw1 = 1110 1010 op4 1 Rn
//   hw2 = 0 000 Rd 00 00 Rm
//
// op4 → mnemonic:
//   1000 → ADDS.W   (Rn != 15, Rd != 15; otherwise CMN)
//   1101 → SUBS.W   (Rn != 15, Rd != 15; otherwise CMP)
//
// Bases: ADDS.W = 0xEB10, SUBS.W = 0xEBB0.
//
// Operations (S=1, full NZCV update):
//   ADDS.W: (Rd, C, V) = AddWithCarry(Rn, Rm, false)
//   SUBS.W: (Rd, C, V) = AddWithCarry(Rn, !Rm, true)
// N = bit31(Rd), Z = (Rd == 0).

const ADDS_SUBS_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 24, width: 4 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "Rm",
        bits: &[BitRange { lsb: 16, width: 4 }],
    },
];

const ADDS_SUBS_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rn",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rm",
        kind: T32_REG_NO_SP,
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

fn setup_adds_subs_w(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    // write_reg (not direct r[] indexing): the domain includes LR (r14),
    // which lives outside the r[0..=12] array.
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    state.reg.write_reg(rn, ops[3] as u32);
    state.reg.write_reg(rm, ops[4] as u32);
}

fn prop_adds_w_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let (expected, _, _) = add_with_carry_u32(pre.reg.read_reg(rn), pre.reg.read_reg(rm), false);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "ADDS.W Rd != AddWithCarry(Rn, Rm, false).result",
        ))
    }
}

fn prop_adds_w_n(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let (r, _, _) = add_with_carry_u32(pre.reg.read_reg(rn), pre.reg.read_reg(rm), false);
    let expected = (r >> 31) != 0;
    if post.reg.apsr.n == expected {
        Ok(())
    } else {
        Err(PropFailure::new("ADDS.W N != bit31(result)"))
    }
}

fn prop_adds_w_z(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let (r, _, _) = add_with_carry_u32(pre.reg.read_reg(rn), pre.reg.read_reg(rm), false);
    let expected = r == 0;
    if post.reg.apsr.z == expected {
        Ok(())
    } else {
        Err(PropFailure::new("ADDS.W Z != (result == 0)"))
    }
}

fn prop_adds_w_c(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let (_, expected, _) = add_with_carry_u32(pre.reg.read_reg(rn), pre.reg.read_reg(rm), false);
    if post.reg.apsr.c == expected {
        Ok(())
    } else {
        Err(PropFailure::new("ADDS.W C != AddWithCarry carry"))
    }
}

fn prop_adds_w_v(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let (_, _, expected) = add_with_carry_u32(pre.reg.read_reg(rn), pre.reg.read_reg(rm), false);
    if post.reg.apsr.v == expected {
        Ok(())
    } else {
        Err(PropFailure::new("ADDS.W V != AddWithCarry overflow"))
    }
}

fn prop_subs_w_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let (expected, _, _) = add_with_carry_u32(pre.reg.read_reg(rn), !pre.reg.read_reg(rm), true);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "SUBS.W Rd != AddWithCarry(Rn, !Rm, true).result",
        ))
    }
}

fn prop_subs_w_n(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let (r, _, _) = add_with_carry_u32(pre.reg.read_reg(rn), !pre.reg.read_reg(rm), true);
    let expected = (r >> 31) != 0;
    if post.reg.apsr.n == expected {
        Ok(())
    } else {
        Err(PropFailure::new("SUBS.W N != bit31(result)"))
    }
}

fn prop_subs_w_z(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let (r, _, _) = add_with_carry_u32(pre.reg.read_reg(rn), !pre.reg.read_reg(rm), true);
    let expected = r == 0;
    if post.reg.apsr.z == expected {
        Ok(())
    } else {
        Err(PropFailure::new("SUBS.W Z != (result == 0)"))
    }
}

fn prop_subs_w_c(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let (_, expected, _) = add_with_carry_u32(pre.reg.read_reg(rn), !pre.reg.read_reg(rm), true);
    if post.reg.apsr.c == expected {
        Ok(())
    } else {
        Err(PropFailure::new("SUBS.W C != AddWithCarry carry"))
    }
}

fn prop_subs_w_v(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let (_, _, expected) = add_with_carry_u32(pre.reg.read_reg(rn), !pre.reg.read_reg(rm), true);
    if post.reg.apsr.v == expected {
        Ok(())
    } else {
        Err(PropFailure::new("SUBS.W V != AddWithCarry overflow"))
    }
}

fn prop_arith_setflags_w_rn_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    if rd == rn {
        return Ok(());
    }
    if post.reg.read_reg(rn) == pre.reg.read_reg(rn) {
        Ok(())
    } else {
        Err(PropFailure::new(
            "ADDS.W/SUBS.W must not modify Rn (Rd != Rn)",
        ))
    }
}

fn prop_arith_setflags_w_rm_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rm = ops[2] as u8;
    if rd == rm {
        return Ok(());
    }
    if post.reg.read_reg(rm) == pre.reg.read_reg(rm) {
        Ok(())
    } else {
        Err(PropFailure::new(
            "ADDS.W/SUBS.W must not modify Rm (Rd != Rm)",
        ))
    }
}

const ADDS_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn + Rm (wrapping)",
        check: PropertyCheck::Custom(prop_adds_w_result),
    },
    Property {
        name: "N == bit31(result)",
        check: PropertyCheck::Custom(prop_adds_w_n),
    },
    Property {
        name: "Z == (result == 0)",
        check: PropertyCheck::Custom(prop_adds_w_z),
    },
    Property {
        name: "C == unsigned_carry(Rn + Rm)",
        check: PropertyCheck::Custom(prop_adds_w_c),
    },
    Property {
        name: "V == signed_overflow(Rn + Rm)",
        check: PropertyCheck::Custom(prop_adds_w_v),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_arith_setflags_w_rn_unchanged_unless_aliased),
    },
    Property {
        name: "Rm unchanged (unless Rd == Rm)",
        check: PropertyCheck::Custom(prop_arith_setflags_w_rm_unchanged_unless_aliased),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const SUBS_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn - Rm (wrapping)",
        check: PropertyCheck::Custom(prop_subs_w_result),
    },
    Property {
        name: "N == bit31(result)",
        check: PropertyCheck::Custom(prop_subs_w_n),
    },
    Property {
        name: "Z == (result == 0)",
        check: PropertyCheck::Custom(prop_subs_w_z),
    },
    Property {
        name: "C == !borrow(Rn - Rm)",
        check: PropertyCheck::Custom(prop_subs_w_c),
    },
    Property {
        name: "V == signed_overflow(Rn - Rm)",
        check: PropertyCheck::Custom(prop_subs_w_v),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_arith_setflags_w_rn_unchanged_unless_aliased),
    },
    Property {
        name: "Rm unchanged (unless Rd == Rm)",
        check: PropertyCheck::Custom(prop_arith_setflags_w_rm_unchanged_unless_aliased),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const ADDS_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "ADDS.W Rd, Rn, Rm (Thumb-32, S=1)",
    encoding: Encoding {
        base: 0x0000_EB10,
        width: 4,
        operand_fields: ADDS_SUBS_W_FIELDS,
    },
    operands: ADDS_SUBS_W_OPERANDS,
    setup: setup_adds_subs_w,
    execute: execute_thumb16,
    properties: ADDS_W_PROPERTIES,
};

pub const SUBS_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "SUBS.W Rd, Rn, Rm (Thumb-32, S=1)",
    encoding: Encoding {
        base: 0x0000_EBB0,
        width: 4,
        operand_fields: ADDS_SUBS_W_FIELDS,
    },
    operands: ADDS_SUBS_W_OPERANDS,
    setup: setup_adds_subs_w,
    execute: execute_thumb16,
    properties: SUBS_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 113 — CMN.W / CMP.W register form (Thumb-32, M33-only)
// ---------------------------------------------------------------------------
//
// Flag-only arithmetic compares — companions to the Thumb-16 CMN/CMP.
// Encoded as ADDS.W / SUBS.W with Rd = 15 (which the decoder
// dispatches as Cmn / Cmp).
//
// Encoding (T2, S=1, Rd=15 baked, type=LSL imm5=0):
//   hw1 = 1110 1010 op4 1 Rn
//   hw2 = 0 000 1111 00 00 Rm
//
// op4 → mnemonic:
//   1000 → CMN.W   (decoder: ADDS dispatches as CMN when Rd=15 & S=1)
//   1101 → CMP.W   (decoder: SUBS dispatches as CMP when Rd=15 & S=1)
//
// Bases (u32, hw2 = 0x0F00 with Rd=15 baked in):
//   CMN.W: 0x0F00_EB10
//   CMP.W: 0x0F00_EBB0
//
// Operations (full NZCV update, no register write):
//   CMN.W: NZCV from AddWithCarry(Rn, Rm, false)
//   CMP.W: NZCV from AddWithCarry(Rn, !Rm, true)

const CMN_CMP_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "Rm",
        bits: &[BitRange { lsb: 16, width: 4 }],
    },
];

const CMN_CMP_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rn",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rm",
        kind: T32_REG_NO_SP,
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

fn setup_cmn_cmp_w(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    // write_reg (not direct r[] indexing): the domain includes LR (r14),
    // which lives outside the r[0..=12] array.
    let rn = ops[0] as u8;
    let rm = ops[1] as u8;
    state.reg.write_reg(rn, ops[2] as u32);
    state.reg.write_reg(rm, ops[3] as u32);
}

fn prop_cmn_w_n(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as u8;
    let rm = ops[1] as u8;
    let (r, _, _) = add_with_carry_u32(pre.reg.read_reg(rn), pre.reg.read_reg(rm), false);
    let expected = (r >> 31) != 0;
    if post.reg.apsr.n == expected {
        Ok(())
    } else {
        Err(PropFailure::new("CMN.W N != bit31(Rn + Rm)"))
    }
}

fn prop_cmn_w_z(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as u8;
    let rm = ops[1] as u8;
    let (r, _, _) = add_with_carry_u32(pre.reg.read_reg(rn), pre.reg.read_reg(rm), false);
    let expected = r == 0;
    if post.reg.apsr.z == expected {
        Ok(())
    } else {
        Err(PropFailure::new("CMN.W Z != (Rn + Rm == 0)"))
    }
}

fn prop_cmn_w_c(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as u8;
    let rm = ops[1] as u8;
    let (_, expected, _) = add_with_carry_u32(pre.reg.read_reg(rn), pre.reg.read_reg(rm), false);
    if post.reg.apsr.c == expected {
        Ok(())
    } else {
        Err(PropFailure::new("CMN.W C != unsigned_carry(Rn + Rm)"))
    }
}

fn prop_cmn_w_v(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as u8;
    let rm = ops[1] as u8;
    let (_, _, expected) = add_with_carry_u32(pre.reg.read_reg(rn), pre.reg.read_reg(rm), false);
    if post.reg.apsr.v == expected {
        Ok(())
    } else {
        Err(PropFailure::new("CMN.W V != signed_overflow(Rn + Rm)"))
    }
}

fn prop_cmp_w_n(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as u8;
    let rm = ops[1] as u8;
    let (r, _, _) = add_with_carry_u32(pre.reg.read_reg(rn), !pre.reg.read_reg(rm), true);
    let expected = (r >> 31) != 0;
    if post.reg.apsr.n == expected {
        Ok(())
    } else {
        Err(PropFailure::new("CMP.W N != bit31(Rn - Rm)"))
    }
}

fn prop_cmp_w_z(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as u8;
    let rm = ops[1] as u8;
    let (r, _, _) = add_with_carry_u32(pre.reg.read_reg(rn), !pre.reg.read_reg(rm), true);
    let expected = r == 0;
    if post.reg.apsr.z == expected {
        Ok(())
    } else {
        Err(PropFailure::new("CMP.W Z != (Rn - Rm == 0)"))
    }
}

fn prop_cmp_w_c(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as u8;
    let rm = ops[1] as u8;
    let (_, expected, _) = add_with_carry_u32(pre.reg.read_reg(rn), !pre.reg.read_reg(rm), true);
    if post.reg.apsr.c == expected {
        Ok(())
    } else {
        Err(PropFailure::new("CMP.W C != !borrow(Rn - Rm)"))
    }
}

fn prop_cmp_w_v(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as u8;
    let rm = ops[1] as u8;
    let (_, _, expected) = add_with_carry_u32(pre.reg.read_reg(rn), !pre.reg.read_reg(rm), true);
    if post.reg.apsr.v == expected {
        Ok(())
    } else {
        Err(PropFailure::new("CMP.W V != signed_overflow(Rn - Rm)"))
    }
}

const CMN_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "N == bit31(Rn + Rm)",
        check: PropertyCheck::Custom(prop_cmn_w_n),
    },
    Property {
        name: "Z == (Rn + Rm == 0)",
        check: PropertyCheck::Custom(prop_cmn_w_z),
    },
    Property {
        name: "C == unsigned_carry(Rn + Rm)",
        check: PropertyCheck::Custom(prop_cmn_w_c),
    },
    Property {
        name: "V == signed_overflow(Rn + Rm)",
        check: PropertyCheck::Custom(prop_cmn_w_v),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const CMP_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "N == bit31(Rn - Rm)",
        check: PropertyCheck::Custom(prop_cmp_w_n),
    },
    Property {
        name: "Z == (Rn - Rm == 0)",
        check: PropertyCheck::Custom(prop_cmp_w_z),
    },
    Property {
        name: "C == !borrow(Rn - Rm)",
        check: PropertyCheck::Custom(prop_cmp_w_c),
    },
    Property {
        name: "V == signed_overflow(Rn - Rm)",
        check: PropertyCheck::Custom(prop_cmp_w_v),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const CMN_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "CMN.W Rn, Rm (Thumb-32, flag-only)",
    encoding: Encoding {
        base: 0x0F00_EB10,
        width: 4,
        operand_fields: CMN_CMP_W_FIELDS,
    },
    operands: CMN_CMP_W_OPERANDS,
    setup: setup_cmn_cmp_w,
    execute: execute_thumb16,
    properties: CMN_W_PROPERTIES,
};

pub const CMP_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "CMP.W Rn, Rm (Thumb-32, flag-only)",
    encoding: Encoding {
        base: 0x0F00_EBB0,
        width: 4,
        operand_fields: CMN_CMP_W_FIELDS,
    },
    operands: CMN_CMP_W_OPERANDS,
    setup: setup_cmn_cmp_w,
    execute: execute_thumb16,
    properties: CMP_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 114 — TST.W / TEQ.W register form (Thumb-32, M33-only)
// ---------------------------------------------------------------------------
//
// Flag-only logical compares — Thumb-32 wide companions to Thumb-16
// TST. Encoded as ANDS.W / EORS.W with Rd = 15 (decoder dispatches
// as Tst / Teq).
//
// Encoding (T2, S=1, Rd=15 baked, type=LSL imm5=0):
//   hw1 = 1110 1010 op4 1 Rn
//   hw2 = 0 000 1111 00 00 Rm
//
// op4 → mnemonic:
//   0000 → TST.W   (ANDS dispatches as TST when Rd=15 & S=1)
//   0100 → TEQ.W   (EORS dispatches as TEQ when Rd=15 & S=1)
//
// Bases (u32, hw2 = 0x0F00 with Rd=15 baked in):
//   TST.W: 0x0F00_EA10
//   TEQ.W: 0x0F00_EA90
//
// Operations (N/Z update, C preserved via LSL 0, V unchanged, no
// register write):
//   TST.W: result = Rn AND Rm
//   TEQ.W: result = Rn XOR Rm

const TST_TEQ_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "Rm",
        bits: &[BitRange { lsb: 16, width: 4 }],
    },
];

const TST_TEQ_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rn",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rm",
        kind: T32_REG_NO_SP,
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
    OperandDef {
        name: "init_C",
        kind: OperandKind::Immediate { min: 0, max: 1 },
    },
];

fn setup_tst_teq_w(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    // write_reg (not direct r[] indexing): the domain includes LR (r14),
    // which lives outside the r[0..=12] array.
    let rn = ops[0] as u8;
    let rm = ops[1] as u8;
    state.reg.write_reg(rn, ops[2] as u32);
    state.reg.write_reg(rm, ops[3] as u32);
    state.reg.apsr.c = ops[4] != 0;
}

fn prop_tst_w_n(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as u8;
    let rm = ops[1] as u8;
    let result = pre.reg.read_reg(rn) & pre.reg.read_reg(rm);
    let expected = (result >> 31) != 0;
    if post.reg.apsr.n == expected {
        Ok(())
    } else {
        Err(PropFailure::new("TST.W N != bit31(Rn & Rm)"))
    }
}

fn prop_tst_w_z(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as u8;
    let rm = ops[1] as u8;
    let result = pre.reg.read_reg(rn) & pre.reg.read_reg(rm);
    let expected = result == 0;
    if post.reg.apsr.z == expected {
        Ok(())
    } else {
        Err(PropFailure::new("TST.W Z != (Rn & Rm == 0)"))
    }
}

fn prop_teq_w_n(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as u8;
    let rm = ops[1] as u8;
    let result = pre.reg.read_reg(rn) ^ pre.reg.read_reg(rm);
    let expected = (result >> 31) != 0;
    if post.reg.apsr.n == expected {
        Ok(())
    } else {
        Err(PropFailure::new("TEQ.W N != bit31(Rn ^ Rm)"))
    }
}

fn prop_teq_w_z(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as u8;
    let rm = ops[1] as u8;
    let result = pre.reg.read_reg(rn) ^ pre.reg.read_reg(rm);
    let expected = result == 0;
    if post.reg.apsr.z == expected {
        Ok(())
    } else {
        Err(PropFailure::new("TEQ.W Z != (Rn ^ Rm == 0)"))
    }
}

fn prop_tst_teq_w_c_preserved(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if post.reg.apsr.c == pre.reg.apsr.c {
        Ok(())
    } else {
        Err(PropFailure::new(
            "TST.W/TEQ.W C != pre.C (LSL 0 preserves shifter carry)",
        ))
    }
}

const TST_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "N == bit31(Rn & Rm)",
        check: PropertyCheck::Custom(prop_tst_w_n),
    },
    Property {
        name: "Z == (Rn & Rm == 0)",
        check: PropertyCheck::Custom(prop_tst_w_z),
    },
    Property {
        name: "C preserved",
        check: PropertyCheck::Custom(prop_tst_teq_w_c_preserved),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const TEQ_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "N == bit31(Rn ^ Rm)",
        check: PropertyCheck::Custom(prop_teq_w_n),
    },
    Property {
        name: "Z == (Rn ^ Rm == 0)",
        check: PropertyCheck::Custom(prop_teq_w_z),
    },
    Property {
        name: "C preserved",
        check: PropertyCheck::Custom(prop_tst_teq_w_c_preserved),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const TST_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "TST.W Rn, Rm (Thumb-32, flag-only)",
    encoding: Encoding {
        base: 0x0F00_EA10,
        width: 4,
        operand_fields: TST_TEQ_W_FIELDS,
    },
    operands: TST_TEQ_W_OPERANDS,
    setup: setup_tst_teq_w,
    execute: execute_thumb16,
    properties: TST_W_PROPERTIES,
};

pub const TEQ_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "TEQ.W Rn, Rm (Thumb-32, flag-only)",
    encoding: Encoding {
        base: 0x0F00_EA90,
        width: 4,
        operand_fields: TST_TEQ_W_FIELDS,
    },
    operands: TST_TEQ_W_OPERANDS,
    setup: setup_tst_teq_w,
    execute: execute_thumb16,
    properties: TEQ_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 134 — BICS/ADCS/SBCS/RSBS.W register form S=1 (4 specs)
// ---------------------------------------------------------------------------
//
// Flag-setting register-form siblings to BIC/ADC/SBC/RSB.W (Steps
// covered earlier). Same encoding shape as the existing S=0 forms,
// only the S bit (hw1[4]) differs.
//
// Bases (hw2 = 0:imm3=0:Rd:imm2=0:type=LSL:Rm, S=1):
//   BICS.W: 0x0000_EA30  (Rd = Rn & !Rm; updates NZ; C unchanged for type=LSL imm5=0)
//   ADCS.W: 0x0000_EB50  (Rd, NZCV from AddWithCarry(Rn, Rm, pre.C))
//   SBCS.W: 0x0000_EB70  (Rd, NZCV from AddWithCarry(Rn, !Rm, pre.C))
//   RSBS.W: 0x0000_EBD0  (Rd, NZCV from AddWithCarry(!Rn, Rm, true))
//
// For LSL #0 (no shift), the shifter carry_out equals carry_in (= pre.C),
// so the C flag is preserved for BICS.W. ADCS/SBCS/RSBS derive their
// C/V from the AddWithCarry result.

const REG_W_S1_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 24, width: 4 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "Rm",
        bits: &[BitRange { lsb: 16, width: 4 }],
    },
];

const REG_W_S1_OPERANDS_NO_C: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rn",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rm",
        kind: T32_REG_NO_SP,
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

const REG_W_S1_OPERANDS_WITH_C: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rn",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rm",
        kind: T32_REG_NO_SP,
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
    OperandDef {
        name: "init_C",
        kind: OperandKind::Immediate { min: 0, max: 1 },
    },
];

fn setup_reg_w_s1_no_c(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    // write_reg (not direct r[] indexing): the domain includes LR (r14),
    // which lives outside the r[0..=12] array.
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    state.reg.write_reg(rn, ops[3] as u32);
    state.reg.write_reg(rm, ops[4] as u32);
}

fn setup_reg_w_s1_with_c(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    // write_reg (not direct r[] indexing): the domain includes LR (r14),
    // which lives outside the r[0..=12] array.
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    state.reg.write_reg(rn, ops[3] as u32);
    state.reg.write_reg(rm, ops[4] as u32);
    state.reg.apsr.c = ops[5] != 0;
}

// ===== BICS.W register form (no C dep) =====

fn prop_bics_w_full(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let result = pre.reg.read_reg(rn) & !pre.reg.read_reg(rm);
    if post.reg.read_reg(rd) != result
        || post.reg.apsr.n != ((result >> 31) != 0)
        || post.reg.apsr.z != (result == 0)
    {
        return Err(PropFailure::new("BICS.W Rd/NZ != (Rn & !Rm) / bit31 / ==0"));
    }
    Ok(())
}

const BICS_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd, NZ == (Rn & !Rm, bit31, ==0)",
        check: PropertyCheck::Custom(prop_bics_w_full),
    },
    Property {
        name: "C unchanged (LSL #0 preserves C)",
        check: PropertyCheck::FlagUnchanged(FLAG_C),
    },
    Property {
        name: "V unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_V),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const BICS_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "BICS.W Rd, Rn, Rm (Thumb-32, register form, S=1)",
    encoding: Encoding {
        base: 0x0000_EA30,
        width: 4,
        operand_fields: REG_W_S1_FIELDS,
    },
    operands: REG_W_S1_OPERANDS_NO_C,
    setup: setup_reg_w_s1_no_c,
    execute: execute_thumb16,
    properties: BICS_W_PROPERTIES,
};

// ===== ADCS/SBCS/RSBS.W register form (NZCV from AddWithCarry) =====

#[inline]
fn reg_w_s1_arith_compute(op_kind: u8, rn_val: u32, rm_val: u32, cin: bool) -> (u32, bool, bool) {
    match op_kind {
        0 => add_with_carry_u32(rn_val, rm_val, cin),   // ADCS
        1 => add_with_carry_u32(rn_val, !rm_val, cin),  // SBCS
        2 => add_with_carry_u32(!rn_val, rm_val, true), // RSBS
        _ => (0, false, false),
    }
}

fn prop_reg_w_s1_arith_full(
    op_kind: u8,
    name: &'static str,
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let (r, c, v) = reg_w_s1_arith_compute(
        op_kind,
        pre.reg.read_reg(rn),
        pre.reg.read_reg(rm),
        pre.reg.apsr.c,
    );
    if post.reg.read_reg(rd) != r
        || post.reg.apsr.n != ((r >> 31) != 0)
        || post.reg.apsr.z != (r == 0)
        || post.reg.apsr.c != c
        || post.reg.apsr.v != v
    {
        return Err(PropFailure::new(name));
    }
    Ok(())
}

fn prop_adcs_w(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
    prop_reg_w_s1_arith_full(0, "ADCS.W Rd/NZCV != AddWithCarry(Rn, Rm, pre.C)", p, q, o)
}
fn prop_sbcs_w(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
    prop_reg_w_s1_arith_full(1, "SBCS.W Rd/NZCV != AddWithCarry(Rn, !Rm, pre.C)", p, q, o)
}
fn prop_rsbs_w(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
    prop_reg_w_s1_arith_full(2, "RSBS.W Rd/NZCV != AddWithCarry(!Rn, Rm, true)", p, q, o)
}

const ADCS_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd, NZCV == AddWithCarry(Rn, Rm, pre.C)",
        check: PropertyCheck::Custom(prop_adcs_w),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const SBCS_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd, NZCV == AddWithCarry(Rn, !Rm, pre.C)",
        check: PropertyCheck::Custom(prop_sbcs_w),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const RSBS_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd, NZCV == AddWithCarry(!Rn, Rm, true)",
        check: PropertyCheck::Custom(prop_rsbs_w),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const ADCS_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "ADCS.W Rd, Rn, Rm (Thumb-32, register form, S=1)",
    encoding: Encoding {
        base: 0x0000_EB50,
        width: 4,
        operand_fields: REG_W_S1_FIELDS,
    },
    operands: REG_W_S1_OPERANDS_WITH_C,
    setup: setup_reg_w_s1_with_c,
    execute: execute_thumb16,
    properties: ADCS_W_PROPERTIES,
};

pub const SBCS_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "SBCS.W Rd, Rn, Rm (Thumb-32, register form, S=1)",
    encoding: Encoding {
        base: 0x0000_EB70,
        width: 4,
        operand_fields: REG_W_S1_FIELDS,
    },
    operands: REG_W_S1_OPERANDS_WITH_C,
    setup: setup_reg_w_s1_with_c,
    execute: execute_thumb16,
    properties: SBCS_W_PROPERTIES,
};

pub const RSBS_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "RSBS.W Rd, Rn, Rm (Thumb-32, register form, S=1)",
    encoding: Encoding {
        base: 0x0000_EBD0,
        width: 4,
        operand_fields: REG_W_S1_FIELDS,
    },
    operands: REG_W_S1_OPERANDS_WITH_C,
    setup: setup_reg_w_s1_with_c,
    execute: execute_thumb16,
    properties: RSBS_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 135 — MOVS/MVNS/ORNS.W register form S=1 (3 specs)
// ---------------------------------------------------------------------------
//
// Flag-setting register-form siblings to MOV/MVN/ORN.W. Same DataProcReg
// encoding shape with S=1 (hw1 bit 4 = 1).
//
// Bases (LSL #0 baked, hw2 = 0:imm3=0:Rd:imm2=0:type=00:Rm):
//   MOVS.W: 0x0000_EA5F  (Rn=15 baked; Rd = Rm; updates NZ; C preserved for LSL #0)
//   MVNS.W: 0x0000_EA7F  (Rn=15 baked; Rd = !Rm)
//   ORNS.W: 0x0000_EA70  (Rn variable; Rd = Rn | !Rm)
//
// Flag updates (LSL #0): N = bit31(result), Z = (result == 0),
//   C unchanged (shifter carry_out = carry_in), V unchanged.

// ===== MOVS.W / MVNS.W register form (Rn=15 baked) =====

const MOV_MVN_S_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 24, width: 4 }],
    },
    OperandField {
        name: "Rm",
        bits: &[BitRange { lsb: 16, width: 4 }],
    },
];

const MOV_MVN_S_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rm",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "init_Rm",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

fn setup_mov_mvn_s_w(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    // write_reg (not direct r[] indexing): the domain includes LR (r14),
    // which lives outside the r[0..=12] array.
    let rm = ops[1] as u8;
    state.reg.write_reg(rm, ops[2] as u32);
}

fn prop_movs_w_full(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rm = ops[1] as u8;
    let result = pre.reg.read_reg(rm);
    if post.reg.read_reg(rd) != result
        || post.reg.apsr.n != ((result >> 31) != 0)
        || post.reg.apsr.z != (result == 0)
    {
        return Err(PropFailure::new("MOVS.W Rd/NZ != Rm / bit31 / ==0"));
    }
    Ok(())
}

fn prop_mvns_w_full(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rm = ops[1] as u8;
    let result = !pre.reg.read_reg(rm);
    if post.reg.read_reg(rd) != result
        || post.reg.apsr.n != ((result >> 31) != 0)
        || post.reg.apsr.z != (result == 0)
    {
        return Err(PropFailure::new("MVNS.W Rd/NZ != !Rm / bit31 / ==0"));
    }
    Ok(())
}

const MOVS_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd, NZ == (Rm, bit31, ==0)",
        check: PropertyCheck::Custom(prop_movs_w_full),
    },
    Property {
        name: "C unchanged (LSL #0 preserves C)",
        check: PropertyCheck::FlagUnchanged(FLAG_C),
    },
    Property {
        name: "V unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_V),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const MVNS_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd, NZ == (!Rm, bit31, ==0)",
        check: PropertyCheck::Custom(prop_mvns_w_full),
    },
    Property {
        name: "C unchanged (LSL #0 preserves C)",
        check: PropertyCheck::FlagUnchanged(FLAG_C),
    },
    Property {
        name: "V unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_V),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const MOVS_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "MOVS.W Rd, Rm (Thumb-32, register form, S=1)",
    encoding: Encoding {
        base: 0x0000_EA5F,
        width: 4,
        operand_fields: MOV_MVN_S_W_FIELDS,
    },
    operands: MOV_MVN_S_W_OPERANDS,
    setup: setup_mov_mvn_s_w,
    execute: execute_thumb16,
    properties: MOVS_W_PROPERTIES,
};

pub const MVNS_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "MVNS.W Rd, Rm (Thumb-32, register form, S=1)",
    encoding: Encoding {
        base: 0x0000_EA7F,
        width: 4,
        operand_fields: MOV_MVN_S_W_FIELDS,
    },
    operands: MOV_MVN_S_W_OPERANDS,
    setup: setup_mov_mvn_s_w,
    execute: execute_thumb16,
    properties: MVNS_W_PROPERTIES,
};

// ===== ORNS.W register form (Rn variable) =====

const ORNS_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 24, width: 4 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "Rm",
        bits: &[BitRange { lsb: 16, width: 4 }],
    },
];

const ORNS_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rn",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rm",
        kind: T32_REG_NO_SP,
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

fn setup_orns_w(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    // write_reg (not direct r[] indexing): the domain includes LR (r14),
    // which lives outside the r[0..=12] array.
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    state.reg.write_reg(rn, ops[3] as u32);
    state.reg.write_reg(rm, ops[4] as u32);
}

fn prop_orns_w_full(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let result = pre.reg.read_reg(rn) | !pre.reg.read_reg(rm);
    if post.reg.read_reg(rd) != result
        || post.reg.apsr.n != ((result >> 31) != 0)
        || post.reg.apsr.z != (result == 0)
    {
        return Err(PropFailure::new("ORNS.W Rd/NZ != (Rn | !Rm) / bit31 / ==0"));
    }
    Ok(())
}

const ORNS_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd, NZ == (Rn | !Rm, bit31, ==0)",
        check: PropertyCheck::Custom(prop_orns_w_full),
    },
    Property {
        name: "C unchanged (LSL #0 preserves C)",
        check: PropertyCheck::FlagUnchanged(FLAG_C),
    },
    Property {
        name: "V unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_V),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const ORNS_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "ORNS.W Rd, Rn, Rm (Thumb-32, register form, S=1)",
    encoding: Encoding {
        base: 0x0000_EA70,
        width: 4,
        operand_fields: ORNS_W_FIELDS,
    },
    operands: ORNS_W_OPERANDS,
    setup: setup_orns_w,
    execute: execute_thumb16,
    properties: ORNS_W_PROPERTIES,
};

/// Matcher wiring for this family. Co-located with the spec consts so a
/// new spec without a `MatchEntry` is visible in the same diff (S-D1;
/// a missing wiring once hid a 2.06M-word decoder-only gap).
pub const THUMB32_DATAPROC_REG_MATCH_ENTRIES: &[MatchEntry<CpuState>] = &[
    match_entry(&MOV_W),
    match_entry(&MVN_W),
    match_entry(&AND_W),
    match_entry(&ORR_W),
    match_entry(&EOR_W),
    match_entry(&BIC_W),
    match_entry(&ORN_W),
    match_entry(&ADD_W),
    match_entry(&SUB_W),
    match_entry(&ADC_W),
    match_entry(&SBC_W),
    match_entry(&RSB_W),
    match_entry(&ANDS_W),
    match_entry(&ORRS_W),
    match_entry(&EORS_W),
    match_entry(&ADDS_W),
    match_entry(&SUBS_W),
    match_entry(&CMN_W),
    match_entry(&CMP_W),
    match_entry(&TST_W),
    match_entry(&TEQ_W),
    match_entry(&BICS_W),
    match_entry(&ADCS_W),
    match_entry(&SBCS_W),
    match_entry(&RSBS_W),
    match_entry(&MOVS_W),
    match_entry(&MVNS_W),
    match_entry(&ORNS_W),
];
