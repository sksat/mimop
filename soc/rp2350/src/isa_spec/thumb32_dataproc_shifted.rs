//! Thumb-32 data-processing (shifted register) specs.
//!
//! Phase S-2 Steps 150-170: ADD/SUB/AND/ORR/EOR/BIC/ADC/SBC/RSB/MVN/ORN/
//! CMP/CMN/TST/TEQ .W with LSL/LSR/ASR/ROR #imm5 shifted-register forms,
//! S=0 and S=1 variants. Shared helpers (`execute_thumb16`, `FLAG_*`,
//! `T32_REG_NO_SP`) live in the parent module (`use super::*`).

use super::*;

// Phase S-2 Step 150 — ADD.W Rd, Rn, Rm, LSL #imm5 shifted-register (1 spec)
// ---------------------------------------------------------------------------
//
// Companion to ADD_W (LSL #0, Step covering plain register form). Same
// DataProcReg op4=1000 encoding with non-zero LSL shift applied to Rm.
//
// Encoding (T3, S=0, type=00 LSL):
//   hw1 = 1110 1011 0000 Rn
//   hw2 = 0 imm3 Rd imm2 00 Rm
//
// In u32 (hw2 << 16) | hw1:
//   - Rn   at [3:0]
//   - Rm   at [19:16]
//   - imm5 split across [30:28] (imm3) and [23:22] (imm2)
//   - type at [21:20] = 00 (LSL, baked into base)
//   - Rd   at [27:24]
//
// Base: u32 = 0x0000_EB00.
//
// Operation: Rd = Rn + (Rm << imm5)
// imm5 in 1..=31 (imm5=0 is the no-shift form covered by ADD_W).
// S=0 → no flag updates.

const ADD_W_LSL_FIELDS: &[OperandField] = &[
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
    OperandField {
        name: "imm5",
        bits: &[
            BitRange { lsb: 28, width: 3 },
            BitRange { lsb: 22, width: 2 },
        ],
    },
];

const ADD_W_LSL_OPERANDS: &[OperandDef] = &[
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
        name: "imm5",
        kind: OperandKind::Immediate { min: 1, max: 31 },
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

fn setup_add_w_lsl(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    // write_reg (not direct r[] indexing): the domain includes LR (r14),
    // which lives outside the r[0..=12] array.
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    state.reg.write_reg(rn, ops[4] as u32);
    state.reg.write_reg(rm, ops[5] as u32);
}

fn prop_add_w_lsl_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let expected = pre
        .reg
        .read_reg(rn)
        .wrapping_add(pre.reg.read_reg(rm) << imm5);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "ADD.W LSL Rd != Rn + (Rm << imm5) (wrapping)",
        ))
    }
}

fn prop_add_w_lsl_rn_rm_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    if rn != rd && post.reg.read_reg(rn) != pre.reg.read_reg(rn) {
        return Err(PropFailure::new("ADD.W LSL must not modify Rn (Rd != Rn)"));
    }
    if rm != rd && post.reg.read_reg(rm) != pre.reg.read_reg(rm) {
        return Err(PropFailure::new("ADD.W LSL must not modify Rm (Rd != Rm)"));
    }
    Ok(())
}

const ADD_W_LSL_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn + (Rm << imm5)",
        check: PropertyCheck::Custom(prop_add_w_lsl_result),
    },
    Property {
        name: "Rn / Rm unchanged (unless aliased to Rd)",
        check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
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

pub const ADD_W_LSL: InstructionSpec<CpuState> = InstructionSpec {
    name: "ADD.W Rd, Rn, Rm, LSL #imm5 (Thumb-32, T3 shifted register)",
    encoding: Encoding {
        base: 0x0000_EB00,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADD_W_LSL_OPERANDS,
    setup: setup_add_w_lsl,
    execute: execute_thumb16,
    properties: ADD_W_LSL_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 151 — SUB.W / AND.W with LSL #imm5 shifted register (2 specs)
// ---------------------------------------------------------------------------
//
// Companions to ADD_W_LSL (Step 150). Same DataProcReg shape with
// op4 selecting the operation:
//
//   op4 = 1101 (SUB):  base 0x0000_EBA0
//   op4 = 0000 (AND):  base 0x0000_EA00
//
// Operations (S=0, imm5 in 1..=31):
//   SUB.W: Rd = Rn - (Rm << imm5)  (wrapping)
//   AND.W: Rd = Rn & (Rm << imm5)
//
// Same operand layout / setup as ADD_W_LSL.

fn prop_sub_w_lsl_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let expected = pre
        .reg
        .read_reg(rn)
        .wrapping_sub(pre.reg.read_reg(rm) << imm5);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "SUB.W LSL Rd != Rn - (Rm << imm5) (wrapping)",
        ))
    }
}

fn prop_and_w_lsl_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let expected = pre.reg.read_reg(rn) & (pre.reg.read_reg(rm) << imm5);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("AND.W LSL Rd != Rn & (Rm << imm5)"))
    }
}

const SUB_W_LSL_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn - (Rm << imm5)",
        check: PropertyCheck::Custom(prop_sub_w_lsl_result),
    },
    Property {
        name: "Rn / Rm unchanged (unless aliased to Rd)",
        check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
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

const AND_W_LSL_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn & (Rm << imm5)",
        check: PropertyCheck::Custom(prop_and_w_lsl_result),
    },
    Property {
        name: "Rn / Rm unchanged (unless aliased to Rd)",
        check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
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

pub const SUB_W_LSL: InstructionSpec<CpuState> = InstructionSpec {
    name: "SUB.W Rd, Rn, Rm, LSL #imm5 (Thumb-32, T3 shifted register)",
    encoding: Encoding {
        base: 0x0000_EBA0,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADD_W_LSL_OPERANDS,
    setup: setup_add_w_lsl,
    execute: execute_thumb16,
    properties: SUB_W_LSL_PROPERTIES,
};

pub const AND_W_LSL: InstructionSpec<CpuState> = InstructionSpec {
    name: "AND.W Rd, Rn, Rm, LSL #imm5 (Thumb-32, T3 shifted register)",
    encoding: Encoding {
        base: 0x0000_EA00,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADD_W_LSL_OPERANDS,
    setup: setup_add_w_lsl,
    execute: execute_thumb16,
    properties: AND_W_LSL_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 152 — ORR.W / EOR.W / BIC.W with LSL #imm5 (3 specs)
// ---------------------------------------------------------------------------
//
// Companions to ADD/SUB/AND.W LSL (Steps 150-151). Same DataProcReg
// shape with op4 selecting the operation:
//
//   op4 = 0010 (ORR):  base 0x0000_EA40
//   op4 = 0100 (EOR):  base 0x0000_EA80
//   op4 = 0001 (BIC):  base 0x0000_EA20
//
// Operations (S=0, imm5 in 1..=31):
//   ORR.W: Rd = Rn | (Rm << imm5)
//   EOR.W: Rd = Rn ^ (Rm << imm5)
//   BIC.W: Rd = Rn & !(Rm << imm5)

fn prop_orr_w_lsl_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let expected = pre.reg.read_reg(rn) | (pre.reg.read_reg(rm) << imm5);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("ORR.W LSL Rd != Rn | (Rm << imm5)"))
    }
}

fn prop_eor_w_lsl_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let expected = pre.reg.read_reg(rn) ^ (pre.reg.read_reg(rm) << imm5);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("EOR.W LSL Rd != Rn ^ (Rm << imm5)"))
    }
}

fn prop_bic_w_lsl_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let expected = pre.reg.read_reg(rn) & !(pre.reg.read_reg(rm) << imm5);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("BIC.W LSL Rd != Rn & !(Rm << imm5)"))
    }
}

const ORR_W_LSL_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn | (Rm << imm5)",
        check: PropertyCheck::Custom(prop_orr_w_lsl_result),
    },
    Property {
        name: "Rn / Rm unchanged (unless aliased to Rd)",
        check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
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

const EOR_W_LSL_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn ^ (Rm << imm5)",
        check: PropertyCheck::Custom(prop_eor_w_lsl_result),
    },
    Property {
        name: "Rn / Rm unchanged (unless aliased to Rd)",
        check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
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

const BIC_W_LSL_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn & !(Rm << imm5)",
        check: PropertyCheck::Custom(prop_bic_w_lsl_result),
    },
    Property {
        name: "Rn / Rm unchanged (unless aliased to Rd)",
        check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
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

pub const ORR_W_LSL: InstructionSpec<CpuState> = InstructionSpec {
    name: "ORR.W Rd, Rn, Rm, LSL #imm5 (Thumb-32, T2 shifted register)",
    encoding: Encoding {
        base: 0x0000_EA40,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADD_W_LSL_OPERANDS,
    setup: setup_add_w_lsl,
    execute: execute_thumb16,
    properties: ORR_W_LSL_PROPERTIES,
};

pub const EOR_W_LSL: InstructionSpec<CpuState> = InstructionSpec {
    name: "EOR.W Rd, Rn, Rm, LSL #imm5 (Thumb-32, T2 shifted register)",
    encoding: Encoding {
        base: 0x0000_EA80,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADD_W_LSL_OPERANDS,
    setup: setup_add_w_lsl,
    execute: execute_thumb16,
    properties: EOR_W_LSL_PROPERTIES,
};

pub const BIC_W_LSL: InstructionSpec<CpuState> = InstructionSpec {
    name: "BIC.W Rd, Rn, Rm, LSL #imm5 (Thumb-32, T2 shifted register)",
    encoding: Encoding {
        base: 0x0000_EA20,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADD_W_LSL_OPERANDS,
    setup: setup_add_w_lsl,
    execute: execute_thumb16,
    properties: BIC_W_LSL_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 153 — ADC/SBC/RSB.W with LSL #imm5 (3 specs)
// ---------------------------------------------------------------------------
//
// Carry-aware companions to Step 150-152. Same DataProcReg shape with
// op4 selecting the operation:
//
//   op4 = 1010 (ADC):  base 0x0000_EB40
//   op4 = 1011 (SBC):  base 0x0000_EB60
//   op4 = 1110 (RSB):  base 0x0000_EBC0
//
// Operations (S=0, imm5 in 1..=31):
//   ADC.W: Rd = AddWithCarry(Rn, Rm << imm5, pre.C)
//   SBC.W: Rd = AddWithCarry(Rn, !(Rm << imm5), pre.C)
//   RSB.W: Rd = (Rm << imm5) - Rn  (= AddWithCarry(!Rn, Rm << imm5, true))
//
// Operands include init_C for ADC/SBC (RSB ignores it; carry_in is
// fixed true).

const ADC_SBC_RSB_W_LSL_OPERANDS: &[OperandDef] = &[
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
        name: "imm5",
        kind: OperandKind::Immediate { min: 1, max: 31 },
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

fn setup_adc_sbc_rsb_w_lsl(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    state.reg.write_reg(rn, ops[4] as u32);
    state.reg.write_reg(rm, ops[5] as u32);
    state.reg.apsr.c = ops[6] != 0;
}

fn prop_adc_w_lsl_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let shifted = pre.reg.read_reg(rm) << imm5;
    let (expected, _, _) = add_with_carry_u32(pre.reg.read_reg(rn), shifted, pre.reg.apsr.c);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "ADC.W LSL Rd != AddWithCarry(Rn, Rm<<imm5, pre.C)",
        ))
    }
}

fn prop_sbc_w_lsl_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let shifted = pre.reg.read_reg(rm) << imm5;
    let (expected, _, _) = add_with_carry_u32(pre.reg.read_reg(rn), !shifted, pre.reg.apsr.c);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "SBC.W LSL Rd != AddWithCarry(Rn, !(Rm<<imm5), pre.C)",
        ))
    }
}

fn prop_rsb_w_lsl_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let shifted = pre.reg.read_reg(rm) << imm5;
    let expected = shifted.wrapping_sub(pre.reg.read_reg(rn));
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("RSB.W LSL Rd != (Rm << imm5) - Rn"))
    }
}

const ADC_W_LSL_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == AddWithCarry(Rn, Rm << imm5, pre.C)",
        check: PropertyCheck::Custom(prop_adc_w_lsl_result),
    },
    Property {
        name: "Rn / Rm unchanged (unless aliased to Rd)",
        check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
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

const SBC_W_LSL_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == AddWithCarry(Rn, !(Rm << imm5), pre.C)",
        check: PropertyCheck::Custom(prop_sbc_w_lsl_result),
    },
    Property {
        name: "Rn / Rm unchanged (unless aliased to Rd)",
        check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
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

const RSB_W_LSL_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == (Rm << imm5) - Rn (wrapping)",
        check: PropertyCheck::Custom(prop_rsb_w_lsl_result),
    },
    Property {
        name: "Rn / Rm unchanged (unless aliased to Rd)",
        check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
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

pub const ADC_W_LSL: InstructionSpec<CpuState> = InstructionSpec {
    name: "ADC.W Rd, Rn, Rm, LSL #imm5 (Thumb-32, T1 shifted register)",
    encoding: Encoding {
        base: 0x0000_EB40,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADC_SBC_RSB_W_LSL_OPERANDS,
    setup: setup_adc_sbc_rsb_w_lsl,
    execute: execute_thumb16,
    properties: ADC_W_LSL_PROPERTIES,
};

pub const SBC_W_LSL: InstructionSpec<CpuState> = InstructionSpec {
    name: "SBC.W Rd, Rn, Rm, LSL #imm5 (Thumb-32, T2 shifted register)",
    encoding: Encoding {
        base: 0x0000_EB60,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADC_SBC_RSB_W_LSL_OPERANDS,
    setup: setup_adc_sbc_rsb_w_lsl,
    execute: execute_thumb16,
    properties: SBC_W_LSL_PROPERTIES,
};

pub const RSB_W_LSL: InstructionSpec<CpuState> = InstructionSpec {
    name: "RSB.W Rd, Rn, Rm, LSL #imm5 (Thumb-32, T1 shifted register)",
    encoding: Encoding {
        base: 0x0000_EBC0,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADC_SBC_RSB_W_LSL_OPERANDS,
    setup: setup_adc_sbc_rsb_w_lsl,
    execute: execute_thumb16,
    properties: RSB_W_LSL_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 154 — MVN.W / ORN.W with LSL #imm5 (2 specs)
// ---------------------------------------------------------------------------
//
// Companions to AND/ORR/EOR/BIC.W LSL (Step 151-152). Same DataProcReg
// shape with op4 = 0011 selecting MVN (Rn=15) or ORN (Rn variable).
// Note: MOV.W with non-zero LSL imm5 is just LSL.W (already covered by
// LSL_W_IMM at Step 147), so we skip it here.
//
// Bases:
//   MVN.W: 0x0000_EA6F (op4=0011, Rn=15 baked)
//   ORN.W: 0x0000_EA60 (op4=0011, Rn variable)
//
// Operations (S=0, imm5 in 1..=31):
//   MVN.W: Rd = !(Rm << imm5)
//   ORN.W: Rd = Rn | !(Rm << imm5)

// ===== MVN.W LSL (Rn=15 baked, only Rd/Rm/imm5 are operands) =====

const MVN_W_LSL_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 24, width: 4 }],
    },
    OperandField {
        name: "Rm",
        bits: &[BitRange { lsb: 16, width: 4 }],
    },
    OperandField {
        name: "imm5",
        bits: &[
            BitRange { lsb: 28, width: 3 },
            BitRange { lsb: 22, width: 2 },
        ],
    },
];

const MVN_W_LSL_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rm",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "imm5",
        kind: OperandKind::Immediate { min: 1, max: 31 },
    },
    OperandDef {
        name: "init_Rm",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

fn setup_mvn_w_lsl(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rm = ops[1] as u8;
    state.reg.write_reg(rm, ops[3] as u32);
}

fn prop_mvn_w_lsl_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rm = ops[1] as u8;
    let imm5 = ops[2] as u32;
    let expected = !(pre.reg.read_reg(rm) << imm5);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("MVN.W LSL Rd != !(Rm << imm5)"))
    }
}

fn prop_mvn_w_lsl_rm_unchanged_unless_aliased(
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
        Err(PropFailure::new("MVN.W LSL must not modify Rm (Rd != Rm)"))
    }
}

const MVN_W_LSL_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == !(Rm << imm5)",
        check: PropertyCheck::Custom(prop_mvn_w_lsl_result),
    },
    Property {
        name: "Rm unchanged (unless Rd == Rm)",
        check: PropertyCheck::Custom(prop_mvn_w_lsl_rm_unchanged_unless_aliased),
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

pub const MVN_W_LSL: InstructionSpec<CpuState> = InstructionSpec {
    name: "MVN.W Rd, Rm, LSL #imm5 (Thumb-32, T1 shifted register)",
    encoding: Encoding {
        base: 0x0000_EA6F,
        width: 4,
        operand_fields: MVN_W_LSL_FIELDS,
    },
    operands: MVN_W_LSL_OPERANDS,
    setup: setup_mvn_w_lsl,
    execute: execute_thumb16,
    properties: MVN_W_LSL_PROPERTIES,
};

// ===== ORN.W LSL (Rn variable) =====

fn prop_orn_w_lsl_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let expected = pre.reg.read_reg(rn) | !(pre.reg.read_reg(rm) << imm5);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("ORN.W LSL Rd != Rn | !(Rm << imm5)"))
    }
}

const ORN_W_LSL_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn | !(Rm << imm5)",
        check: PropertyCheck::Custom(prop_orn_w_lsl_result),
    },
    Property {
        name: "Rn / Rm unchanged (unless aliased to Rd)",
        check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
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

pub const ORN_W_LSL: InstructionSpec<CpuState> = InstructionSpec {
    name: "ORN.W Rd, Rn, Rm, LSL #imm5 (Thumb-32, T2 shifted register)",
    encoding: Encoding {
        base: 0x0000_EA60,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADD_W_LSL_OPERANDS,
    setup: setup_add_w_lsl,
    execute: execute_thumb16,
    properties: ORN_W_LSL_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 155 — CMP.W / CMN.W with LSL #imm5 (2 specs)
// ---------------------------------------------------------------------------
//
// Flag-only compare companions to ADD/SUB.W LSL (Step 150-151). Same
// DataProcReg shape with S=1 and Rd=15 baked, dispatching the result
// to APSR rather than a register.
//
// Bases (S=1, Rd=15 in hw2[11:8] = 1111 → u32[27:24] = 0xF):
//   CMP.W (op4=1101): 0x0F00_EBB0
//   CMN.W (op4=1000): 0x0F00_EB10
//
// Operations (imm5 in 1..=31):
//   CMP.W: NZCV = AddWithCarry(Rn, !(Rm << imm5), true)
//   CMN.W: NZCV = AddWithCarry(Rn, Rm << imm5, false)

const CMP_CMN_W_LSL_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "Rm",
        bits: &[BitRange { lsb: 16, width: 4 }],
    },
    OperandField {
        name: "imm5",
        bits: &[
            BitRange { lsb: 28, width: 3 },
            BitRange { lsb: 22, width: 2 },
        ],
    },
];

const CMP_CMN_W_LSL_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rn",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rm",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "imm5",
        kind: OperandKind::Immediate { min: 1, max: 31 },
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

fn setup_cmp_cmn_w_lsl(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[0] as u8;
    let rm = ops[1] as u8;
    state.reg.write_reg(rn, ops[3] as u32);
    state.reg.write_reg(rm, ops[4] as u32);
}

fn prop_cmp_w_lsl_nzcv(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as u8;
    let rm = ops[1] as u8;
    let imm5 = ops[2] as u32;
    let shifted = pre.reg.read_reg(rm) << imm5;
    let (r, c, v) = add_with_carry_u32(pre.reg.read_reg(rn), !shifted, true);
    let exp_n = (r >> 31) != 0;
    let exp_z = r == 0;
    if post.reg.apsr.n != exp_n
        || post.reg.apsr.z != exp_z
        || post.reg.apsr.c != c
        || post.reg.apsr.v != v
    {
        return Err(PropFailure::new(
            "CMP.W LSL NZCV != AddWithCarry(Rn, !(Rm<<imm5), true)",
        ));
    }
    Ok(())
}

fn prop_cmn_w_lsl_nzcv(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as u8;
    let rm = ops[1] as u8;
    let imm5 = ops[2] as u32;
    let shifted = pre.reg.read_reg(rm) << imm5;
    let (r, c, v) = add_with_carry_u32(pre.reg.read_reg(rn), shifted, false);
    let exp_n = (r >> 31) != 0;
    let exp_z = r == 0;
    if post.reg.apsr.n != exp_n
        || post.reg.apsr.z != exp_z
        || post.reg.apsr.c != c
        || post.reg.apsr.v != v
    {
        return Err(PropFailure::new(
            "CMN.W LSL NZCV != AddWithCarry(Rn, Rm<<imm5, false)",
        ));
    }
    Ok(())
}

const CMP_W_LSL_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "NZCV == AddWithCarry(Rn, !(Rm << imm5), true)",
        check: PropertyCheck::Custom(prop_cmp_w_lsl_nzcv),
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

const CMN_W_LSL_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "NZCV == AddWithCarry(Rn, Rm << imm5, false)",
        check: PropertyCheck::Custom(prop_cmn_w_lsl_nzcv),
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

pub const CMP_W_LSL: InstructionSpec<CpuState> = InstructionSpec {
    name: "CMP.W Rn, Rm, LSL #imm5 (Thumb-32, T2 shifted register)",
    encoding: Encoding {
        base: 0x0F00_EBB0,
        width: 4,
        operand_fields: CMP_CMN_W_LSL_FIELDS,
    },
    operands: CMP_CMN_W_LSL_OPERANDS,
    setup: setup_cmp_cmn_w_lsl,
    execute: execute_thumb16,
    properties: CMP_W_LSL_PROPERTIES,
};

pub const CMN_W_LSL: InstructionSpec<CpuState> = InstructionSpec {
    name: "CMN.W Rn, Rm, LSL #imm5 (Thumb-32, T2 shifted register)",
    encoding: Encoding {
        base: 0x0F00_EB10,
        width: 4,
        operand_fields: CMP_CMN_W_LSL_FIELDS,
    },
    operands: CMP_CMN_W_LSL_OPERANDS,
    setup: setup_cmp_cmn_w_lsl,
    execute: execute_thumb16,
    properties: CMN_W_LSL_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 156 — TST.W / TEQ.W with LSL #imm5 (2 specs)
// ---------------------------------------------------------------------------
//
// Flag-only logical compare companions to AND/EOR.W LSL (Steps 151-152).
// Same DataProcReg shape with S=1 and Rd=15 baked.
//
// Bases (S=1, Rd=15 in u32[27:24] = 0xF):
//   TST.W (op4=0000): 0x0F00_EA10
//   TEQ.W (op4=0100): 0x0F00_EA90
//
// Operations (imm5 in 1..=31, type=LSL):
//   TST.W: result = Rn & (Rm << imm5)
//   TEQ.W: result = Rn ^ (Rm << imm5)
//
// Flag updates:
//   N = bit31(result), Z = (result == 0)
//   C = (Rm >> (32 - imm5)) & 1   (LSL shifter carry_out)
//   V unchanged

fn prop_tst_w_lsl_full(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as u8;
    let rm = ops[1] as u8;
    let imm5 = ops[2] as u32;
    let shifted = pre.reg.read_reg(rm) << imm5;
    let result = pre.reg.read_reg(rn) & shifted;
    let exp_c = ((pre.reg.read_reg(rm) >> (32 - imm5)) & 1) != 0;
    if post.reg.apsr.n != ((result >> 31) != 0)
        || post.reg.apsr.z != (result == 0)
        || post.reg.apsr.c != exp_c
    {
        return Err(PropFailure::new(
            "TST.W LSL NZC != bit31/==0/(Rm>>(32-imm5))",
        ));
    }
    Ok(())
}

fn prop_teq_w_lsl_full(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as u8;
    let rm = ops[1] as u8;
    let imm5 = ops[2] as u32;
    let shifted = pre.reg.read_reg(rm) << imm5;
    let result = pre.reg.read_reg(rn) ^ shifted;
    let exp_c = ((pre.reg.read_reg(rm) >> (32 - imm5)) & 1) != 0;
    if post.reg.apsr.n != ((result >> 31) != 0)
        || post.reg.apsr.z != (result == 0)
        || post.reg.apsr.c != exp_c
    {
        return Err(PropFailure::new(
            "TEQ.W LSL NZC != bit31/==0/(Rm>>(32-imm5))",
        ));
    }
    Ok(())
}

const TST_W_LSL_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "NZC == (bit31(Rn & (Rm<<imm5)), result==0, Rm[32-imm5])",
        check: PropertyCheck::Custom(prop_tst_w_lsl_full),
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

const TEQ_W_LSL_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "NZC == (bit31(Rn ^ (Rm<<imm5)), result==0, Rm[32-imm5])",
        check: PropertyCheck::Custom(prop_teq_w_lsl_full),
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

pub const TST_W_LSL: InstructionSpec<CpuState> = InstructionSpec {
    name: "TST.W Rn, Rm, LSL #imm5 (Thumb-32, T1 shifted register)",
    encoding: Encoding {
        base: 0x0F00_EA10,
        width: 4,
        operand_fields: CMP_CMN_W_LSL_FIELDS,
    },
    operands: CMP_CMN_W_LSL_OPERANDS,
    setup: setup_cmp_cmn_w_lsl,
    execute: execute_thumb16,
    properties: TST_W_LSL_PROPERTIES,
};

pub const TEQ_W_LSL: InstructionSpec<CpuState> = InstructionSpec {
    name: "TEQ.W Rn, Rm, LSL #imm5 (Thumb-32, T1 shifted register)",
    encoding: Encoding {
        base: 0x0F00_EA90,
        width: 4,
        operand_fields: CMP_CMN_W_LSL_FIELDS,
    },
    operands: CMP_CMN_W_LSL_OPERANDS,
    setup: setup_cmp_cmn_w_lsl,
    execute: execute_thumb16,
    properties: TEQ_W_LSL_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 157 — ADDS.W / SUBS.W with LSL #imm5 (2 specs)
// ---------------------------------------------------------------------------
//
// S=1 (flag-updating) companions to ADD/SUB.W LSL (Step 150-151). Same
// DataProcReg shape with hw1 bit 4 = 1.
//
// Bases (S=1):
//   ADDS.W: 0x0000_EB10 (op4=1000; CMN when Rd=15, framework restricts Rd to 0..=12)
//   SUBS.W: 0x0000_EBB0 (op4=1101; CMP when Rd=15)
//
// Operations (imm5 in 1..=31):
//   ADDS.W: (Rd, NZCV) = AddWithCarry(Rn, Rm << imm5, false)
//   SUBS.W: (Rd, NZCV) = AddWithCarry(Rn, !(Rm << imm5), true)

fn prop_adds_w_lsl_full(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let shifted = pre.reg.read_reg(rm) << imm5;
    let (r, c, v) = add_with_carry_u32(pre.reg.read_reg(rn), shifted, false);
    let exp_n = (r >> 31) != 0;
    let exp_z = r == 0;
    if post.reg.read_reg(rd) != r
        || post.reg.apsr.n != exp_n
        || post.reg.apsr.z != exp_z
        || post.reg.apsr.c != c
        || post.reg.apsr.v != v
    {
        return Err(PropFailure::new(
            "ADDS.W LSL Rd/NZCV != AddWithCarry(Rn, Rm<<imm5, false)",
        ));
    }
    Ok(())
}

fn prop_subs_w_lsl_full(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let shifted = pre.reg.read_reg(rm) << imm5;
    let (r, c, v) = add_with_carry_u32(pre.reg.read_reg(rn), !shifted, true);
    let exp_n = (r >> 31) != 0;
    let exp_z = r == 0;
    if post.reg.read_reg(rd) != r
        || post.reg.apsr.n != exp_n
        || post.reg.apsr.z != exp_z
        || post.reg.apsr.c != c
        || post.reg.apsr.v != v
    {
        return Err(PropFailure::new(
            "SUBS.W LSL Rd/NZCV != AddWithCarry(Rn, !(Rm<<imm5), true)",
        ));
    }
    Ok(())
}

const ADDS_W_LSL_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd/NZCV == AddWithCarry(Rn, Rm << imm5, false)",
        check: PropertyCheck::Custom(prop_adds_w_lsl_full),
    },
    Property {
        name: "Rn / Rm unchanged (unless aliased to Rd)",
        check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const SUBS_W_LSL_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd/NZCV == AddWithCarry(Rn, !(Rm << imm5), true)",
        check: PropertyCheck::Custom(prop_subs_w_lsl_full),
    },
    Property {
        name: "Rn / Rm unchanged (unless aliased to Rd)",
        check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const ADDS_W_LSL: InstructionSpec<CpuState> = InstructionSpec {
    name: "ADDS.W Rd, Rn, Rm, LSL #imm5 (Thumb-32, T3 shifted register, S=1)",
    encoding: Encoding {
        base: 0x0000_EB10,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADD_W_LSL_OPERANDS,
    setup: setup_add_w_lsl,
    execute: execute_thumb16,
    properties: ADDS_W_LSL_PROPERTIES,
};

pub const SUBS_W_LSL: InstructionSpec<CpuState> = InstructionSpec {
    name: "SUBS.W Rd, Rn, Rm, LSL #imm5 (Thumb-32, T3 shifted register, S=1)",
    encoding: Encoding {
        base: 0x0000_EBB0,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADD_W_LSL_OPERANDS,
    setup: setup_add_w_lsl,
    execute: execute_thumb16,
    properties: SUBS_W_LSL_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 158 — ANDS/ORRS/EORS/BICS.W with LSL #imm5 (4 specs)
// ---------------------------------------------------------------------------
//
// S=1 logic family with LSL #imm5 shift applied to Rm. Same DataProcReg
// shape as Step 152 (S=0 logic LSL) with hw1 bit 4 = 1.
//
// Bases (S=1):
//   ANDS.W: 0x0000_EA10 (op4=0000)
//   ORRS.W: 0x0000_EA50 (op4=0010)
//   EORS.W: 0x0000_EA90 (op4=0100)
//   BICS.W: 0x0000_EA30 (op4=0001)
//
// Operations (imm5 in 1..=31):
//   ANDS: result = Rn & (Rm << imm5)
//   ORRS: result = Rn | (Rm << imm5)
//   EORS: result = Rn ^ (Rm << imm5)
//   BICS: result = Rn & !(Rm << imm5)
//
// Flag updates:
//   N = bit31(result), Z = (result == 0)
//   C = (Rm >> (32 - imm5)) & 1   (LSL shifter carry_out)
//   V unchanged

#[inline]
fn logic_w_lsl_s1_compute(op_kind: u8, rn_val: u32, shifted: u32) -> u32 {
    match op_kind {
        0 => rn_val & shifted,
        1 => rn_val | shifted,
        2 => rn_val ^ shifted,
        3 => rn_val & !shifted,
        _ => 0,
    }
}

fn prop_logic_w_lsl_s1_full(
    op_kind: u8,
    name: &'static str,
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let shifted = pre.reg.read_reg(rm) << imm5;
    let result = logic_w_lsl_s1_compute(op_kind, pre.reg.read_reg(rn), shifted);
    let exp_c = ((pre.reg.read_reg(rm) >> (32 - imm5)) & 1) != 0;
    if post.reg.read_reg(rd) != result
        || post.reg.apsr.n != ((result >> 31) != 0)
        || post.reg.apsr.z != (result == 0)
        || post.reg.apsr.c != exp_c
    {
        return Err(PropFailure::new(name));
    }
    Ok(())
}

fn prop_ands_w_lsl(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
    prop_logic_w_lsl_s1_full(
        0,
        "ANDS.W LSL Rd/NZC != Rn&(Rm<<imm5) / NZ / Rm[32-imm5]",
        p,
        q,
        o,
    )
}
fn prop_orrs_w_lsl(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
    prop_logic_w_lsl_s1_full(
        1,
        "ORRS.W LSL Rd/NZC != Rn|(Rm<<imm5) / NZ / Rm[32-imm5]",
        p,
        q,
        o,
    )
}
fn prop_eors_w_lsl(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
    prop_logic_w_lsl_s1_full(
        2,
        "EORS.W LSL Rd/NZC != Rn^(Rm<<imm5) / NZ / Rm[32-imm5]",
        p,
        q,
        o,
    )
}
fn prop_bics_w_lsl(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
    prop_logic_w_lsl_s1_full(
        3,
        "BICS.W LSL Rd/NZC != Rn&!(Rm<<imm5) / NZ / Rm[32-imm5]",
        p,
        q,
        o,
    )
}

const ANDS_W_LSL_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd/NZC == (Rn & (Rm<<imm5), NZ, Rm[32-imm5])",
        check: PropertyCheck::Custom(prop_ands_w_lsl),
    },
    Property {
        name: "V unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_V),
    },
    Property {
        name: "Rn / Rm unchanged (unless aliased to Rd)",
        check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const ORRS_W_LSL_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd/NZC == (Rn | (Rm<<imm5), NZ, Rm[32-imm5])",
        check: PropertyCheck::Custom(prop_orrs_w_lsl),
    },
    Property {
        name: "V unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_V),
    },
    Property {
        name: "Rn / Rm unchanged (unless aliased to Rd)",
        check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const EORS_W_LSL_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd/NZC == (Rn ^ (Rm<<imm5), NZ, Rm[32-imm5])",
        check: PropertyCheck::Custom(prop_eors_w_lsl),
    },
    Property {
        name: "V unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_V),
    },
    Property {
        name: "Rn / Rm unchanged (unless aliased to Rd)",
        check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const BICS_W_LSL_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd/NZC == (Rn & !(Rm<<imm5), NZ, Rm[32-imm5])",
        check: PropertyCheck::Custom(prop_bics_w_lsl),
    },
    Property {
        name: "V unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_V),
    },
    Property {
        name: "Rn / Rm unchanged (unless aliased to Rd)",
        check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const ANDS_W_LSL: InstructionSpec<CpuState> = InstructionSpec {
    name: "ANDS.W Rd, Rn, Rm, LSL #imm5 (Thumb-32, T2 shifted, S=1)",
    encoding: Encoding {
        base: 0x0000_EA10,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADD_W_LSL_OPERANDS,
    setup: setup_add_w_lsl,
    execute: execute_thumb16,
    properties: ANDS_W_LSL_PROPERTIES,
};

pub const ORRS_W_LSL: InstructionSpec<CpuState> = InstructionSpec {
    name: "ORRS.W Rd, Rn, Rm, LSL #imm5 (Thumb-32, T2 shifted, S=1)",
    encoding: Encoding {
        base: 0x0000_EA50,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADD_W_LSL_OPERANDS,
    setup: setup_add_w_lsl,
    execute: execute_thumb16,
    properties: ORRS_W_LSL_PROPERTIES,
};

pub const EORS_W_LSL: InstructionSpec<CpuState> = InstructionSpec {
    name: "EORS.W Rd, Rn, Rm, LSL #imm5 (Thumb-32, T2 shifted, S=1)",
    encoding: Encoding {
        base: 0x0000_EA90,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADD_W_LSL_OPERANDS,
    setup: setup_add_w_lsl,
    execute: execute_thumb16,
    properties: EORS_W_LSL_PROPERTIES,
};

pub const BICS_W_LSL: InstructionSpec<CpuState> = InstructionSpec {
    name: "BICS.W Rd, Rn, Rm, LSL #imm5 (Thumb-32, T2 shifted, S=1)",
    encoding: Encoding {
        base: 0x0000_EA30,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADD_W_LSL_OPERANDS,
    setup: setup_add_w_lsl,
    execute: execute_thumb16,
    properties: BICS_W_LSL_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 159 — ADCS/SBCS/RSBS.W with LSL #imm5 (3 specs)
// ---------------------------------------------------------------------------
//
// S=1 carry-aware arithmetic family with LSL #imm5 shift applied to Rm.
// Same DataProcReg shape as Step 153 (S=0) with hw1 bit 4 = 1.
//
// Bases (S=1):
//   ADCS.W: 0x0000_EB50 (op4=1010)
//   SBCS.W: 0x0000_EB70 (op4=1011)
//   RSBS.W: 0x0000_EBD0 (op4=1110)
//
// Operations (imm5 in 1..=31):
//   ADCS.W: (Rd, NZCV) = AddWithCarry(Rn, Rm << imm5, pre.C)
//   SBCS.W: (Rd, NZCV) = AddWithCarry(Rn, !(Rm << imm5), pre.C)
//   RSBS.W: (Rd, NZCV) = AddWithCarry(!Rn, Rm << imm5, true)

#[inline]
fn arith_s1_w_lsl_compute(op_kind: u8, rn_val: u32, shifted: u32, cin: bool) -> (u32, bool, bool) {
    match op_kind {
        0 => add_with_carry_u32(rn_val, shifted, cin),  // ADCS
        1 => add_with_carry_u32(rn_val, !shifted, cin), // SBCS
        2 => add_with_carry_u32(!rn_val, shifted, true), // RSBS
        _ => (0, false, false),
    }
}

fn prop_arith_s1_w_lsl_full(
    op_kind: u8,
    name: &'static str,
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let shifted = pre.reg.read_reg(rm) << imm5;
    let (r, c, v) = arith_s1_w_lsl_compute(op_kind, pre.reg.read_reg(rn), shifted, pre.reg.apsr.c);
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

fn prop_adcs_w_lsl(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
    prop_arith_s1_w_lsl_full(
        0,
        "ADCS.W LSL Rd/NZCV != AddWithCarry(Rn, Rm<<imm5, pre.C)",
        p,
        q,
        o,
    )
}
fn prop_sbcs_w_lsl(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
    prop_arith_s1_w_lsl_full(
        1,
        "SBCS.W LSL Rd/NZCV != AddWithCarry(Rn, !(Rm<<imm5), pre.C)",
        p,
        q,
        o,
    )
}
fn prop_rsbs_w_lsl(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
    prop_arith_s1_w_lsl_full(
        2,
        "RSBS.W LSL Rd/NZCV != AddWithCarry(!Rn, Rm<<imm5, true)",
        p,
        q,
        o,
    )
}

const ADCS_W_LSL_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd/NZCV == AddWithCarry(Rn, Rm << imm5, pre.C)",
        check: PropertyCheck::Custom(prop_adcs_w_lsl),
    },
    Property {
        name: "Rn / Rm unchanged (unless aliased to Rd)",
        check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const SBCS_W_LSL_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd/NZCV == AddWithCarry(Rn, !(Rm << imm5), pre.C)",
        check: PropertyCheck::Custom(prop_sbcs_w_lsl),
    },
    Property {
        name: "Rn / Rm unchanged (unless aliased to Rd)",
        check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const RSBS_W_LSL_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd/NZCV == AddWithCarry(!Rn, Rm << imm5, true)",
        check: PropertyCheck::Custom(prop_rsbs_w_lsl),
    },
    Property {
        name: "Rn / Rm unchanged (unless aliased to Rd)",
        check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const ADCS_W_LSL: InstructionSpec<CpuState> = InstructionSpec {
    name: "ADCS.W Rd, Rn, Rm, LSL #imm5 (Thumb-32, T1 shifted, S=1)",
    encoding: Encoding {
        base: 0x0000_EB50,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADC_SBC_RSB_W_LSL_OPERANDS,
    setup: setup_adc_sbc_rsb_w_lsl,
    execute: execute_thumb16,
    properties: ADCS_W_LSL_PROPERTIES,
};

pub const SBCS_W_LSL: InstructionSpec<CpuState> = InstructionSpec {
    name: "SBCS.W Rd, Rn, Rm, LSL #imm5 (Thumb-32, T2 shifted, S=1)",
    encoding: Encoding {
        base: 0x0000_EB70,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADC_SBC_RSB_W_LSL_OPERANDS,
    setup: setup_adc_sbc_rsb_w_lsl,
    execute: execute_thumb16,
    properties: SBCS_W_LSL_PROPERTIES,
};

pub const RSBS_W_LSL: InstructionSpec<CpuState> = InstructionSpec {
    name: "RSBS.W Rd, Rn, Rm, LSL #imm5 (Thumb-32, T1 shifted, S=1)",
    encoding: Encoding {
        base: 0x0000_EBD0,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADC_SBC_RSB_W_LSL_OPERANDS,
    setup: setup_adc_sbc_rsb_w_lsl,
    execute: execute_thumb16,
    properties: RSBS_W_LSL_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 160 — MVNS.W / ORNS.W with LSL #imm5 (2 specs)
// ---------------------------------------------------------------------------
//
// S=1 companions to MVN/ORN.W LSL (Step 154). MOVS.W with non-zero LSL
// imm5 is just LSLS.W (already covered by LSLS_W_IMM at Step 149).
//
// Bases (S=1):
//   MVNS.W: 0x0000_EA7F (op4=0011, Rn=15 baked)
//   ORNS.W: 0x0000_EA70 (op4=0011, Rn variable)
//
// Operations (imm5 in 1..=31):
//   MVNS.W: result = !(Rm << imm5)
//   ORNS.W: result = Rn | !(Rm << imm5)
//
// Flag updates:
//   N = bit31(result), Z = (result == 0)
//   C = (Rm >> (32 - imm5)) & 1   (LSL shifter carry_out)
//   V unchanged

fn prop_mvns_w_lsl_full(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rm = ops[1] as u8;
    let imm5 = ops[2] as u32;
    let shifted = pre.reg.read_reg(rm) << imm5;
    let result = !shifted;
    let exp_c = ((pre.reg.read_reg(rm) >> (32 - imm5)) & 1) != 0;
    if post.reg.read_reg(rd) != result
        || post.reg.apsr.n != ((result >> 31) != 0)
        || post.reg.apsr.z != (result == 0)
        || post.reg.apsr.c != exp_c
    {
        return Err(PropFailure::new(
            "MVNS.W LSL Rd/NZC != !(Rm<<imm5) / NZ / Rm[32-imm5]",
        ));
    }
    Ok(())
}

fn prop_orns_w_lsl_full(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let shifted = pre.reg.read_reg(rm) << imm5;
    let result = pre.reg.read_reg(rn) | !shifted;
    let exp_c = ((pre.reg.read_reg(rm) >> (32 - imm5)) & 1) != 0;
    if post.reg.read_reg(rd) != result
        || post.reg.apsr.n != ((result >> 31) != 0)
        || post.reg.apsr.z != (result == 0)
        || post.reg.apsr.c != exp_c
    {
        return Err(PropFailure::new(
            "ORNS.W LSL Rd/NZC != Rn|!(Rm<<imm5) / NZ / Rm[32-imm5]",
        ));
    }
    Ok(())
}

const MVNS_W_LSL_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd/NZC == (!(Rm<<imm5), NZ, Rm[32-imm5])",
        check: PropertyCheck::Custom(prop_mvns_w_lsl_full),
    },
    Property {
        name: "V unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_V),
    },
    Property {
        name: "Rm unchanged (unless Rd == Rm)",
        check: PropertyCheck::Custom(prop_mvn_w_lsl_rm_unchanged_unless_aliased),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const ORNS_W_LSL_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd/NZC == (Rn|!(Rm<<imm5), NZ, Rm[32-imm5])",
        check: PropertyCheck::Custom(prop_orns_w_lsl_full),
    },
    Property {
        name: "V unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_V),
    },
    Property {
        name: "Rn / Rm unchanged (unless aliased to Rd)",
        check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const MVNS_W_LSL: InstructionSpec<CpuState> = InstructionSpec {
    name: "MVNS.W Rd, Rm, LSL #imm5 (Thumb-32, T1 shifted, S=1)",
    encoding: Encoding {
        base: 0x0000_EA7F,
        width: 4,
        operand_fields: MVN_W_LSL_FIELDS,
    },
    operands: MVN_W_LSL_OPERANDS,
    setup: setup_mvn_w_lsl,
    execute: execute_thumb16,
    properties: MVNS_W_LSL_PROPERTIES,
};

pub const ORNS_W_LSL: InstructionSpec<CpuState> = InstructionSpec {
    name: "ORNS.W Rd, Rn, Rm, LSL #imm5 (Thumb-32, T2 shifted, S=1)",
    encoding: Encoding {
        base: 0x0000_EA70,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADD_W_LSL_OPERANDS,
    setup: setup_add_w_lsl,
    execute: execute_thumb16,
    properties: ORNS_W_LSL_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 161 — ADD.W with LSR/ASR/ROR #imm5 shifts (3 specs)
// ---------------------------------------------------------------------------
//
// Companions to ADD_W_LSL (Step 150) covering the remaining shift types
// at u32[21:20]:
//
//   type=00 LSL (Step 150)
//   type=01 LSR  → base 0x0010_EB00
//   type=10 ASR  → base 0x0020_EB00
//   type=11 ROR  → base 0x0030_EB00
//
// Operations (S=0, imm5 in 1..=31):
//   ADD.W LSR: Rd = Rn + (Rm >> imm5)
//   ADD.W ASR: Rd = Rn + (((Rm as i32) >> imm5) as u32)
//   ADD.W ROR: Rd = Rn + ROR(Rm, imm5)

fn prop_add_w_lsr_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let expected = pre
        .reg
        .read_reg(rn)
        .wrapping_add(pre.reg.read_reg(rm) >> imm5);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "ADD.W LSR Rd != Rn + (Rm >> imm5) (wrapping)",
        ))
    }
}

fn prop_add_w_asr_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let asr_val = ((pre.reg.read_reg(rm) as i32) >> imm5) as u32;
    let expected = pre.reg.read_reg(rn).wrapping_add(asr_val);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "ADD.W ASR Rd != Rn + ((Rm as i32) >> imm5) (wrapping)",
        ))
    }
}

fn prop_add_w_ror_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let expected = pre
        .reg
        .read_reg(rn)
        .wrapping_add(pre.reg.read_reg(rm).rotate_right(imm5));
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "ADD.W ROR Rd != Rn + ROR(Rm, imm5) (wrapping)",
        ))
    }
}

const ADD_W_LSR_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn + (Rm >> imm5)",
        check: PropertyCheck::Custom(prop_add_w_lsr_result),
    },
    Property {
        name: "Rn / Rm unchanged (unless aliased to Rd)",
        check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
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

const ADD_W_ASR_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn + ((Rm as i32) >> imm5)",
        check: PropertyCheck::Custom(prop_add_w_asr_result),
    },
    Property {
        name: "Rn / Rm unchanged (unless aliased to Rd)",
        check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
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

const ADD_W_ROR_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn + ROR(Rm, imm5)",
        check: PropertyCheck::Custom(prop_add_w_ror_result),
    },
    Property {
        name: "Rn / Rm unchanged (unless aliased to Rd)",
        check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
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

pub const ADD_W_LSR: InstructionSpec<CpuState> = InstructionSpec {
    name: "ADD.W Rd, Rn, Rm, LSR #imm5 (Thumb-32, T3 shifted)",
    encoding: Encoding {
        base: 0x0010_EB00,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADD_W_LSL_OPERANDS,
    setup: setup_add_w_lsl,
    execute: execute_thumb16,
    properties: ADD_W_LSR_PROPERTIES,
};

pub const ADD_W_ASR: InstructionSpec<CpuState> = InstructionSpec {
    name: "ADD.W Rd, Rn, Rm, ASR #imm5 (Thumb-32, T3 shifted)",
    encoding: Encoding {
        base: 0x0020_EB00,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADD_W_LSL_OPERANDS,
    setup: setup_add_w_lsl,
    execute: execute_thumb16,
    properties: ADD_W_ASR_PROPERTIES,
};

pub const ADD_W_ROR: InstructionSpec<CpuState> = InstructionSpec {
    name: "ADD.W Rd, Rn, Rm, ROR #imm5 (Thumb-32, T3 shifted)",
    encoding: Encoding {
        base: 0x0030_EB00,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADD_W_LSL_OPERANDS,
    setup: setup_add_w_lsl,
    execute: execute_thumb16,
    properties: ADD_W_ROR_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 162 — SUB.W with LSR/ASR/ROR #imm5 shifts (3 specs)
// ---------------------------------------------------------------------------
//
// Companions to ADD.W LSR/ASR/ROR (Step 161). Same DataProcReg shape
// with op4 = 1101 (SUB).
//
// Bases:
//   SUB.W LSR: 0x0010_EBA0
//   SUB.W ASR: 0x0020_EBA0
//   SUB.W ROR: 0x0030_EBA0
//
// Operations (S=0, imm5 in 1..=31):
//   SUB.W LSR: Rd = Rn - (Rm >> imm5)
//   SUB.W ASR: Rd = Rn - (((Rm as i32) >> imm5) as u32)
//   SUB.W ROR: Rd = Rn - ROR(Rm, imm5)

fn prop_sub_w_lsr_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let expected = pre
        .reg
        .read_reg(rn)
        .wrapping_sub(pre.reg.read_reg(rm) >> imm5);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "SUB.W LSR Rd != Rn - (Rm >> imm5) (wrapping)",
        ))
    }
}

fn prop_sub_w_asr_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let asr_val = ((pre.reg.read_reg(rm) as i32) >> imm5) as u32;
    let expected = pre.reg.read_reg(rn).wrapping_sub(asr_val);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "SUB.W ASR Rd != Rn - ((Rm as i32) >> imm5) (wrapping)",
        ))
    }
}

fn prop_sub_w_ror_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let expected = pre
        .reg
        .read_reg(rn)
        .wrapping_sub(pre.reg.read_reg(rm).rotate_right(imm5));
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "SUB.W ROR Rd != Rn - ROR(Rm, imm5) (wrapping)",
        ))
    }
}

const SUB_W_LSR_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn - (Rm >> imm5)",
        check: PropertyCheck::Custom(prop_sub_w_lsr_result),
    },
    Property {
        name: "Rn / Rm unchanged (unless aliased to Rd)",
        check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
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

const SUB_W_ASR_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn - ((Rm as i32) >> imm5)",
        check: PropertyCheck::Custom(prop_sub_w_asr_result),
    },
    Property {
        name: "Rn / Rm unchanged (unless aliased to Rd)",
        check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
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

const SUB_W_ROR_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn - ROR(Rm, imm5)",
        check: PropertyCheck::Custom(prop_sub_w_ror_result),
    },
    Property {
        name: "Rn / Rm unchanged (unless aliased to Rd)",
        check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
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

pub const SUB_W_LSR: InstructionSpec<CpuState> = InstructionSpec {
    name: "SUB.W Rd, Rn, Rm, LSR #imm5 (Thumb-32, T3 shifted)",
    encoding: Encoding {
        base: 0x0010_EBA0,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADD_W_LSL_OPERANDS,
    setup: setup_add_w_lsl,
    execute: execute_thumb16,
    properties: SUB_W_LSR_PROPERTIES,
};

pub const SUB_W_ASR: InstructionSpec<CpuState> = InstructionSpec {
    name: "SUB.W Rd, Rn, Rm, ASR #imm5 (Thumb-32, T3 shifted)",
    encoding: Encoding {
        base: 0x0020_EBA0,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADD_W_LSL_OPERANDS,
    setup: setup_add_w_lsl,
    execute: execute_thumb16,
    properties: SUB_W_ASR_PROPERTIES,
};

pub const SUB_W_ROR: InstructionSpec<CpuState> = InstructionSpec {
    name: "SUB.W Rd, Rn, Rm, ROR #imm5 (Thumb-32, T3 shifted)",
    encoding: Encoding {
        base: 0x0030_EBA0,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADD_W_LSL_OPERANDS,
    setup: setup_add_w_lsl,
    execute: execute_thumb16,
    properties: SUB_W_ROR_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 163 — AND.W with LSR/ASR/ROR #imm5 shifts (3 specs)
// ---------------------------------------------------------------------------
//
// Companions to AND_W_LSL (Step 151). Same DataProcReg shape with
// op4 = 0000 (AND).
//
// Bases:
//   AND.W LSR: 0x0010_EA00
//   AND.W ASR: 0x0020_EA00
//   AND.W ROR: 0x0030_EA00
//
// Operations (S=0, imm5 in 1..=31):
//   AND.W LSR: Rd = Rn & (Rm >> imm5)
//   AND.W ASR: Rd = Rn & (((Rm as i32) >> imm5) as u32)
//   AND.W ROR: Rd = Rn & ROR(Rm, imm5)

fn prop_and_w_lsr_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let expected = pre.reg.read_reg(rn) & (pre.reg.read_reg(rm) >> imm5);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("AND.W LSR Rd != Rn & (Rm >> imm5)"))
    }
}

fn prop_and_w_asr_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let asr_val = ((pre.reg.read_reg(rm) as i32) >> imm5) as u32;
    let expected = pre.reg.read_reg(rn) & asr_val;
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "AND.W ASR Rd != Rn & ((Rm as i32) >> imm5)",
        ))
    }
}

fn prop_and_w_ror_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let expected = pre.reg.read_reg(rn) & pre.reg.read_reg(rm).rotate_right(imm5);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("AND.W ROR Rd != Rn & ROR(Rm, imm5)"))
    }
}

const AND_W_LSR_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn & (Rm >> imm5)",
        check: PropertyCheck::Custom(prop_and_w_lsr_result),
    },
    Property {
        name: "Rn / Rm unchanged (unless aliased to Rd)",
        check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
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

const AND_W_ASR_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn & ((Rm as i32) >> imm5)",
        check: PropertyCheck::Custom(prop_and_w_asr_result),
    },
    Property {
        name: "Rn / Rm unchanged (unless aliased to Rd)",
        check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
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

const AND_W_ROR_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn & ROR(Rm, imm5)",
        check: PropertyCheck::Custom(prop_and_w_ror_result),
    },
    Property {
        name: "Rn / Rm unchanged (unless aliased to Rd)",
        check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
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

pub const AND_W_LSR: InstructionSpec<CpuState> = InstructionSpec {
    name: "AND.W Rd, Rn, Rm, LSR #imm5 (Thumb-32, T2 shifted)",
    encoding: Encoding {
        base: 0x0010_EA00,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADD_W_LSL_OPERANDS,
    setup: setup_add_w_lsl,
    execute: execute_thumb16,
    properties: AND_W_LSR_PROPERTIES,
};

pub const AND_W_ASR: InstructionSpec<CpuState> = InstructionSpec {
    name: "AND.W Rd, Rn, Rm, ASR #imm5 (Thumb-32, T2 shifted)",
    encoding: Encoding {
        base: 0x0020_EA00,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADD_W_LSL_OPERANDS,
    setup: setup_add_w_lsl,
    execute: execute_thumb16,
    properties: AND_W_ASR_PROPERTIES,
};

pub const AND_W_ROR: InstructionSpec<CpuState> = InstructionSpec {
    name: "AND.W Rd, Rn, Rm, ROR #imm5 (Thumb-32, T2 shifted)",
    encoding: Encoding {
        base: 0x0030_EA00,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADD_W_LSL_OPERANDS,
    setup: setup_add_w_lsl,
    execute: execute_thumb16,
    properties: AND_W_ROR_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 164 — ORR.W with LSR/ASR/ROR #imm5 shifts (3 specs)
// ---------------------------------------------------------------------------
//
// Companions to ORR_W_LSL (Step 152). Same DataProcReg shape with
// op4 = 0010 (ORR).
//
// Bases:
//   ORR.W LSR: 0x0010_EA40
//   ORR.W ASR: 0x0020_EA40
//   ORR.W ROR: 0x0030_EA40
//
// Operations (S=0, imm5 in 1..=31):
//   ORR.W LSR: Rd = Rn | (Rm >> imm5)
//   ORR.W ASR: Rd = Rn | (((Rm as i32) >> imm5) as u32)
//   ORR.W ROR: Rd = Rn | ROR(Rm, imm5)

fn prop_orr_w_lsr_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let expected = pre.reg.read_reg(rn) | (pre.reg.read_reg(rm) >> imm5);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("ORR.W LSR Rd != Rn | (Rm >> imm5)"))
    }
}

fn prop_orr_w_asr_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let asr_val = ((pre.reg.read_reg(rm) as i32) >> imm5) as u32;
    let expected = pre.reg.read_reg(rn) | asr_val;
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "ORR.W ASR Rd != Rn | ((Rm as i32) >> imm5)",
        ))
    }
}

fn prop_orr_w_ror_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let expected = pre.reg.read_reg(rn) | pre.reg.read_reg(rm).rotate_right(imm5);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("ORR.W ROR Rd != Rn | ROR(Rm, imm5)"))
    }
}

const ORR_W_LSR_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn | (Rm >> imm5)",
        check: PropertyCheck::Custom(prop_orr_w_lsr_result),
    },
    Property {
        name: "Rn / Rm unchanged (unless aliased to Rd)",
        check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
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

const ORR_W_ASR_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn | ((Rm as i32) >> imm5)",
        check: PropertyCheck::Custom(prop_orr_w_asr_result),
    },
    Property {
        name: "Rn / Rm unchanged (unless aliased to Rd)",
        check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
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

const ORR_W_ROR_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn | ROR(Rm, imm5)",
        check: PropertyCheck::Custom(prop_orr_w_ror_result),
    },
    Property {
        name: "Rn / Rm unchanged (unless aliased to Rd)",
        check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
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

pub const ORR_W_LSR: InstructionSpec<CpuState> = InstructionSpec {
    name: "ORR.W Rd, Rn, Rm, LSR #imm5 (Thumb-32, T2 shifted)",
    encoding: Encoding {
        base: 0x0010_EA40,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADD_W_LSL_OPERANDS,
    setup: setup_add_w_lsl,
    execute: execute_thumb16,
    properties: ORR_W_LSR_PROPERTIES,
};

pub const ORR_W_ASR: InstructionSpec<CpuState> = InstructionSpec {
    name: "ORR.W Rd, Rn, Rm, ASR #imm5 (Thumb-32, T2 shifted)",
    encoding: Encoding {
        base: 0x0020_EA40,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADD_W_LSL_OPERANDS,
    setup: setup_add_w_lsl,
    execute: execute_thumb16,
    properties: ORR_W_ASR_PROPERTIES,
};

pub const ORR_W_ROR: InstructionSpec<CpuState> = InstructionSpec {
    name: "ORR.W Rd, Rn, Rm, ROR #imm5 (Thumb-32, T2 shifted)",
    encoding: Encoding {
        base: 0x0030_EA40,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADD_W_LSL_OPERANDS,
    setup: setup_add_w_lsl,
    execute: execute_thumb16,
    properties: ORR_W_ROR_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 165 — EOR.W / BIC.W with LSR/ASR/ROR #imm5 (6 specs)
// ---------------------------------------------------------------------------
//
// Companions to EOR/BIC.W LSL (Step 152). Same DataProcReg shape with
// op4 = 0100 (EOR) or op4 = 0001 (BIC).
//
// Bases:
//   EOR.W LSR: 0x0010_EA80   BIC.W LSR: 0x0010_EA20
//   EOR.W ASR: 0x0020_EA80   BIC.W ASR: 0x0020_EA20
//   EOR.W ROR: 0x0030_EA80   BIC.W ROR: 0x0030_EA20
//
// Operations (S=0, imm5 in 1..=31): result = Rn op shift(Rm, imm5)

#[inline]
fn eor_bic_w_shift_value(shift_type: u8, rm_val: u32, imm5: u32) -> u32 {
    match shift_type {
        0 => rm_val << imm5,                   // LSL (not used here)
        1 => rm_val >> imm5,                   // LSR
        2 => ((rm_val as i32) >> imm5) as u32, // ASR
        3 => rm_val.rotate_right(imm5),        // ROR
        _ => 0,
    }
}

fn prop_eor_w_lsr_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let expected = pre.reg.read_reg(rn) ^ eor_bic_w_shift_value(1, pre.reg.read_reg(rm), imm5);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("EOR.W LSR Rd != Rn ^ (Rm >> imm5)"))
    }
}

fn prop_eor_w_asr_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let expected = pre.reg.read_reg(rn) ^ eor_bic_w_shift_value(2, pre.reg.read_reg(rm), imm5);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "EOR.W ASR Rd != Rn ^ ((Rm as i32) >> imm5)",
        ))
    }
}

fn prop_eor_w_ror_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let expected = pre.reg.read_reg(rn) ^ eor_bic_w_shift_value(3, pre.reg.read_reg(rm), imm5);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("EOR.W ROR Rd != Rn ^ ROR(Rm, imm5)"))
    }
}

fn prop_bic_w_lsr_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let expected = pre.reg.read_reg(rn) & !eor_bic_w_shift_value(1, pre.reg.read_reg(rm), imm5);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("BIC.W LSR Rd != Rn & !(Rm >> imm5)"))
    }
}

fn prop_bic_w_asr_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let expected = pre.reg.read_reg(rn) & !eor_bic_w_shift_value(2, pre.reg.read_reg(rm), imm5);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "BIC.W ASR Rd != Rn & !((Rm as i32) >> imm5)",
        ))
    }
}

fn prop_bic_w_ror_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let expected = pre.reg.read_reg(rn) & !eor_bic_w_shift_value(3, pre.reg.read_reg(rm), imm5);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("BIC.W ROR Rd != Rn & !ROR(Rm, imm5)"))
    }
}

const EOR_W_LSR_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn ^ (Rm >> imm5)",
        check: PropertyCheck::Custom(prop_eor_w_lsr_result),
    },
    Property {
        name: "Rn / Rm unchanged (unless aliased to Rd)",
        check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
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

const EOR_W_ASR_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn ^ ((Rm as i32) >> imm5)",
        check: PropertyCheck::Custom(prop_eor_w_asr_result),
    },
    Property {
        name: "Rn / Rm unchanged (unless aliased to Rd)",
        check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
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

const EOR_W_ROR_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn ^ ROR(Rm, imm5)",
        check: PropertyCheck::Custom(prop_eor_w_ror_result),
    },
    Property {
        name: "Rn / Rm unchanged (unless aliased to Rd)",
        check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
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

const BIC_W_LSR_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn & !(Rm >> imm5)",
        check: PropertyCheck::Custom(prop_bic_w_lsr_result),
    },
    Property {
        name: "Rn / Rm unchanged (unless aliased to Rd)",
        check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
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

const BIC_W_ASR_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn & !((Rm as i32) >> imm5)",
        check: PropertyCheck::Custom(prop_bic_w_asr_result),
    },
    Property {
        name: "Rn / Rm unchanged (unless aliased to Rd)",
        check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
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

const BIC_W_ROR_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn & !ROR(Rm, imm5)",
        check: PropertyCheck::Custom(prop_bic_w_ror_result),
    },
    Property {
        name: "Rn / Rm unchanged (unless aliased to Rd)",
        check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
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

pub const EOR_W_LSR: InstructionSpec<CpuState> = InstructionSpec {
    name: "EOR.W Rd, Rn, Rm, LSR #imm5 (Thumb-32, T2 shifted)",
    encoding: Encoding {
        base: 0x0010_EA80,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADD_W_LSL_OPERANDS,
    setup: setup_add_w_lsl,
    execute: execute_thumb16,
    properties: EOR_W_LSR_PROPERTIES,
};

pub const EOR_W_ASR: InstructionSpec<CpuState> = InstructionSpec {
    name: "EOR.W Rd, Rn, Rm, ASR #imm5 (Thumb-32, T2 shifted)",
    encoding: Encoding {
        base: 0x0020_EA80,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADD_W_LSL_OPERANDS,
    setup: setup_add_w_lsl,
    execute: execute_thumb16,
    properties: EOR_W_ASR_PROPERTIES,
};

pub const EOR_W_ROR: InstructionSpec<CpuState> = InstructionSpec {
    name: "EOR.W Rd, Rn, Rm, ROR #imm5 (Thumb-32, T2 shifted)",
    encoding: Encoding {
        base: 0x0030_EA80,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADD_W_LSL_OPERANDS,
    setup: setup_add_w_lsl,
    execute: execute_thumb16,
    properties: EOR_W_ROR_PROPERTIES,
};

pub const BIC_W_LSR: InstructionSpec<CpuState> = InstructionSpec {
    name: "BIC.W Rd, Rn, Rm, LSR #imm5 (Thumb-32, T2 shifted)",
    encoding: Encoding {
        base: 0x0010_EA20,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADD_W_LSL_OPERANDS,
    setup: setup_add_w_lsl,
    execute: execute_thumb16,
    properties: BIC_W_LSR_PROPERTIES,
};

pub const BIC_W_ASR: InstructionSpec<CpuState> = InstructionSpec {
    name: "BIC.W Rd, Rn, Rm, ASR #imm5 (Thumb-32, T2 shifted)",
    encoding: Encoding {
        base: 0x0020_EA20,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADD_W_LSL_OPERANDS,
    setup: setup_add_w_lsl,
    execute: execute_thumb16,
    properties: BIC_W_ASR_PROPERTIES,
};

pub const BIC_W_ROR: InstructionSpec<CpuState> = InstructionSpec {
    name: "BIC.W Rd, Rn, Rm, ROR #imm5 (Thumb-32, T2 shifted)",
    encoding: Encoding {
        base: 0x0030_EA20,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADD_W_LSL_OPERANDS,
    setup: setup_add_w_lsl,
    execute: execute_thumb16,
    properties: BIC_W_ROR_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 166 — ADC/SBC/RSB.W with LSR/ASR/ROR #imm5 (9 specs)
// ---------------------------------------------------------------------------
//
// Companions to ADC/SBC/RSB.W LSL (Step 153). Same DataProcReg shape
// with op4 selecting the operation and shift type at u32[21:20].
//
// Bases:
//   ADC.W LSR/ASR/ROR: 0x0010_EB40 / 0x0020_EB40 / 0x0030_EB40
//   SBC.W LSR/ASR/ROR: 0x0010_EB60 / 0x0020_EB60 / 0x0030_EB60
//   RSB.W LSR/ASR/ROR: 0x0010_EBC0 / 0x0020_EBC0 / 0x0030_EBC0
//
// Operations (S=0, imm5 in 1..=31):
//   ADC.W: Rd = AddWithCarry(Rn, shift(Rm, imm5), pre.C)
//   SBC.W: Rd = AddWithCarry(Rn, !shift(Rm, imm5), pre.C)
//   RSB.W: Rd = shift(Rm, imm5) - Rn (= AddWithCarry(!Rn, shift, true))

fn prop_adc_w_lsr_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let shifted = pre.reg.read_reg(rm) >> imm5;
    let (expected, _, _) = add_with_carry_u32(pre.reg.read_reg(rn), shifted, pre.reg.apsr.c);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "ADC.W LSR Rd != AddWithCarry(Rn, Rm>>imm5, pre.C)",
        ))
    }
}

fn prop_adc_w_asr_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let shifted = ((pre.reg.read_reg(rm) as i32) >> imm5) as u32;
    let (expected, _, _) = add_with_carry_u32(pre.reg.read_reg(rn), shifted, pre.reg.apsr.c);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "ADC.W ASR Rd != AddWithCarry(Rn, ASR(Rm,imm5), pre.C)",
        ))
    }
}

fn prop_adc_w_ror_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let shifted = pre.reg.read_reg(rm).rotate_right(imm5);
    let (expected, _, _) = add_with_carry_u32(pre.reg.read_reg(rn), shifted, pre.reg.apsr.c);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "ADC.W ROR Rd != AddWithCarry(Rn, ROR(Rm,imm5), pre.C)",
        ))
    }
}

fn prop_sbc_w_lsr_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let shifted = pre.reg.read_reg(rm) >> imm5;
    let (expected, _, _) = add_with_carry_u32(pre.reg.read_reg(rn), !shifted, pre.reg.apsr.c);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "SBC.W LSR Rd != AddWithCarry(Rn, !(Rm>>imm5), pre.C)",
        ))
    }
}

fn prop_sbc_w_asr_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let shifted = ((pre.reg.read_reg(rm) as i32) >> imm5) as u32;
    let (expected, _, _) = add_with_carry_u32(pre.reg.read_reg(rn), !shifted, pre.reg.apsr.c);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "SBC.W ASR Rd != AddWithCarry(Rn, !ASR(Rm,imm5), pre.C)",
        ))
    }
}

fn prop_sbc_w_ror_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let shifted = pre.reg.read_reg(rm).rotate_right(imm5);
    let (expected, _, _) = add_with_carry_u32(pre.reg.read_reg(rn), !shifted, pre.reg.apsr.c);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "SBC.W ROR Rd != AddWithCarry(Rn, !ROR(Rm,imm5), pre.C)",
        ))
    }
}

fn prop_rsb_w_lsr_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let shifted = pre.reg.read_reg(rm) >> imm5;
    let expected = shifted.wrapping_sub(pre.reg.read_reg(rn));
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("RSB.W LSR Rd != (Rm >> imm5) - Rn"))
    }
}

fn prop_rsb_w_asr_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let shifted = ((pre.reg.read_reg(rm) as i32) >> imm5) as u32;
    let expected = shifted.wrapping_sub(pre.reg.read_reg(rn));
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "RSB.W ASR Rd != ((Rm as i32) >> imm5) - Rn",
        ))
    }
}

fn prop_rsb_w_ror_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let shifted = pre.reg.read_reg(rm).rotate_right(imm5);
    let expected = shifted.wrapping_sub(pre.reg.read_reg(rn));
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("RSB.W ROR Rd != ROR(Rm, imm5) - Rn"))
    }
}

macro_rules! adc_sbc_rsb_w_shift_props {
    ($name:ident, $title:expr, $check:ident) => {
        const $name: &[Property<CpuState>] = &[
            Property {
                name: $title,
                check: PropertyCheck::Custom($check),
            },
            Property {
                name: "Rn / Rm unchanged (unless aliased to Rd)",
                check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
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
    };
}

adc_sbc_rsb_w_shift_props!(
    ADC_W_LSR_PROPERTIES,
    "Rd == AddWithCarry(Rn, Rm >> imm5, pre.C)",
    prop_adc_w_lsr_result
);
adc_sbc_rsb_w_shift_props!(
    ADC_W_ASR_PROPERTIES,
    "Rd == AddWithCarry(Rn, ASR(Rm,imm5), pre.C)",
    prop_adc_w_asr_result
);
adc_sbc_rsb_w_shift_props!(
    ADC_W_ROR_PROPERTIES,
    "Rd == AddWithCarry(Rn, ROR(Rm,imm5), pre.C)",
    prop_adc_w_ror_result
);
adc_sbc_rsb_w_shift_props!(
    SBC_W_LSR_PROPERTIES,
    "Rd == AddWithCarry(Rn, !(Rm >> imm5), pre.C)",
    prop_sbc_w_lsr_result
);
adc_sbc_rsb_w_shift_props!(
    SBC_W_ASR_PROPERTIES,
    "Rd == AddWithCarry(Rn, !ASR(Rm,imm5), pre.C)",
    prop_sbc_w_asr_result
);
adc_sbc_rsb_w_shift_props!(
    SBC_W_ROR_PROPERTIES,
    "Rd == AddWithCarry(Rn, !ROR(Rm,imm5), pre.C)",
    prop_sbc_w_ror_result
);
adc_sbc_rsb_w_shift_props!(
    RSB_W_LSR_PROPERTIES,
    "Rd == (Rm >> imm5) - Rn (wrapping)",
    prop_rsb_w_lsr_result
);
adc_sbc_rsb_w_shift_props!(
    RSB_W_ASR_PROPERTIES,
    "Rd == ASR(Rm, imm5) - Rn (wrapping)",
    prop_rsb_w_asr_result
);
adc_sbc_rsb_w_shift_props!(
    RSB_W_ROR_PROPERTIES,
    "Rd == ROR(Rm, imm5) - Rn (wrapping)",
    prop_rsb_w_ror_result
);

pub const ADC_W_LSR: InstructionSpec<CpuState> = InstructionSpec {
    name: "ADC.W Rd, Rn, Rm, LSR #imm5 (Thumb-32, T1 shifted)",
    encoding: Encoding {
        base: 0x0010_EB40,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADC_SBC_RSB_W_LSL_OPERANDS,
    setup: setup_adc_sbc_rsb_w_lsl,
    execute: execute_thumb16,
    properties: ADC_W_LSR_PROPERTIES,
};

pub const ADC_W_ASR: InstructionSpec<CpuState> = InstructionSpec {
    name: "ADC.W Rd, Rn, Rm, ASR #imm5 (Thumb-32, T1 shifted)",
    encoding: Encoding {
        base: 0x0020_EB40,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADC_SBC_RSB_W_LSL_OPERANDS,
    setup: setup_adc_sbc_rsb_w_lsl,
    execute: execute_thumb16,
    properties: ADC_W_ASR_PROPERTIES,
};

pub const ADC_W_ROR: InstructionSpec<CpuState> = InstructionSpec {
    name: "ADC.W Rd, Rn, Rm, ROR #imm5 (Thumb-32, T1 shifted)",
    encoding: Encoding {
        base: 0x0030_EB40,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADC_SBC_RSB_W_LSL_OPERANDS,
    setup: setup_adc_sbc_rsb_w_lsl,
    execute: execute_thumb16,
    properties: ADC_W_ROR_PROPERTIES,
};

pub const SBC_W_LSR: InstructionSpec<CpuState> = InstructionSpec {
    name: "SBC.W Rd, Rn, Rm, LSR #imm5 (Thumb-32, T2 shifted)",
    encoding: Encoding {
        base: 0x0010_EB60,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADC_SBC_RSB_W_LSL_OPERANDS,
    setup: setup_adc_sbc_rsb_w_lsl,
    execute: execute_thumb16,
    properties: SBC_W_LSR_PROPERTIES,
};

pub const SBC_W_ASR: InstructionSpec<CpuState> = InstructionSpec {
    name: "SBC.W Rd, Rn, Rm, ASR #imm5 (Thumb-32, T2 shifted)",
    encoding: Encoding {
        base: 0x0020_EB60,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADC_SBC_RSB_W_LSL_OPERANDS,
    setup: setup_adc_sbc_rsb_w_lsl,
    execute: execute_thumb16,
    properties: SBC_W_ASR_PROPERTIES,
};

pub const SBC_W_ROR: InstructionSpec<CpuState> = InstructionSpec {
    name: "SBC.W Rd, Rn, Rm, ROR #imm5 (Thumb-32, T2 shifted)",
    encoding: Encoding {
        base: 0x0030_EB60,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADC_SBC_RSB_W_LSL_OPERANDS,
    setup: setup_adc_sbc_rsb_w_lsl,
    execute: execute_thumb16,
    properties: SBC_W_ROR_PROPERTIES,
};

pub const RSB_W_LSR: InstructionSpec<CpuState> = InstructionSpec {
    name: "RSB.W Rd, Rn, Rm, LSR #imm5 (Thumb-32, T1 shifted)",
    encoding: Encoding {
        base: 0x0010_EBC0,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADC_SBC_RSB_W_LSL_OPERANDS,
    setup: setup_adc_sbc_rsb_w_lsl,
    execute: execute_thumb16,
    properties: RSB_W_LSR_PROPERTIES,
};

pub const RSB_W_ASR: InstructionSpec<CpuState> = InstructionSpec {
    name: "RSB.W Rd, Rn, Rm, ASR #imm5 (Thumb-32, T1 shifted)",
    encoding: Encoding {
        base: 0x0020_EBC0,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADC_SBC_RSB_W_LSL_OPERANDS,
    setup: setup_adc_sbc_rsb_w_lsl,
    execute: execute_thumb16,
    properties: RSB_W_ASR_PROPERTIES,
};

pub const RSB_W_ROR: InstructionSpec<CpuState> = InstructionSpec {
    name: "RSB.W Rd, Rn, Rm, ROR #imm5 (Thumb-32, T1 shifted)",
    encoding: Encoding {
        base: 0x0030_EBC0,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADC_SBC_RSB_W_LSL_OPERANDS,
    setup: setup_adc_sbc_rsb_w_lsl,
    execute: execute_thumb16,
    properties: RSB_W_ROR_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 167 — MVN.W / ORN.W with LSR/ASR/ROR #imm5 (6 specs)
// ---------------------------------------------------------------------------
//
// Companions to MVN/ORN.W LSL (Step 154). Same DataProcReg shape with
// op4 = 0011, shift type at u32[21:20].
//
// Bases:
//   MVN.W LSR/ASR/ROR: 0x0010_EA6F / 0x0020_EA6F / 0x0030_EA6F (Rn=15 baked)
//   ORN.W LSR/ASR/ROR: 0x0010_EA60 / 0x0020_EA60 / 0x0030_EA60 (Rn variable)
//
// Operations (S=0, imm5 in 1..=31):
//   MVN.W: Rd = !shift(Rm, imm5)
//   ORN.W: Rd = Rn | !shift(Rm, imm5)

fn prop_mvn_w_lsr_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rm = ops[1] as u8;
    let imm5 = ops[2] as u32;
    let expected = !(pre.reg.read_reg(rm) >> imm5);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("MVN.W LSR Rd != !(Rm >> imm5)"))
    }
}

fn prop_mvn_w_asr_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rm = ops[1] as u8;
    let imm5 = ops[2] as u32;
    let asr_val = ((pre.reg.read_reg(rm) as i32) >> imm5) as u32;
    let expected = !asr_val;
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("MVN.W ASR Rd != !((Rm as i32) >> imm5)"))
    }
}

fn prop_mvn_w_ror_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rm = ops[1] as u8;
    let imm5 = ops[2] as u32;
    let expected = !pre.reg.read_reg(rm).rotate_right(imm5);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("MVN.W ROR Rd != !ROR(Rm, imm5)"))
    }
}

fn prop_orn_w_lsr_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let expected = pre.reg.read_reg(rn) | !(pre.reg.read_reg(rm) >> imm5);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("ORN.W LSR Rd != Rn | !(Rm >> imm5)"))
    }
}

fn prop_orn_w_asr_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let asr_val = ((pre.reg.read_reg(rm) as i32) >> imm5) as u32;
    let expected = pre.reg.read_reg(rn) | !asr_val;
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "ORN.W ASR Rd != Rn | !((Rm as i32) >> imm5)",
        ))
    }
}

fn prop_orn_w_ror_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let expected = pre.reg.read_reg(rn) | !pre.reg.read_reg(rm).rotate_right(imm5);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("ORN.W ROR Rd != Rn | !ROR(Rm, imm5)"))
    }
}

macro_rules! mvn_w_shift_props {
    ($name:ident, $title:expr, $check:ident) => {
        const $name: &[Property<CpuState>] = &[
            Property {
                name: $title,
                check: PropertyCheck::Custom($check),
            },
            Property {
                name: "Rm unchanged (unless Rd == Rm)",
                check: PropertyCheck::Custom(prop_mvn_w_lsl_rm_unchanged_unless_aliased),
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
    };
}

macro_rules! orn_w_shift_props {
    ($name:ident, $title:expr, $check:ident) => {
        const $name: &[Property<CpuState>] = &[
            Property {
                name: $title,
                check: PropertyCheck::Custom($check),
            },
            Property {
                name: "Rn / Rm unchanged (unless aliased to Rd)",
                check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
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
    };
}

mvn_w_shift_props!(
    MVN_W_LSR_PROPERTIES,
    "Rd == !(Rm >> imm5)",
    prop_mvn_w_lsr_result
);
mvn_w_shift_props!(
    MVN_W_ASR_PROPERTIES,
    "Rd == !((Rm as i32) >> imm5)",
    prop_mvn_w_asr_result
);
mvn_w_shift_props!(
    MVN_W_ROR_PROPERTIES,
    "Rd == !ROR(Rm, imm5)",
    prop_mvn_w_ror_result
);
orn_w_shift_props!(
    ORN_W_LSR_PROPERTIES,
    "Rd == Rn | !(Rm >> imm5)",
    prop_orn_w_lsr_result
);
orn_w_shift_props!(
    ORN_W_ASR_PROPERTIES,
    "Rd == Rn | !((Rm as i32) >> imm5)",
    prop_orn_w_asr_result
);
orn_w_shift_props!(
    ORN_W_ROR_PROPERTIES,
    "Rd == Rn | !ROR(Rm, imm5)",
    prop_orn_w_ror_result
);

pub const MVN_W_LSR: InstructionSpec<CpuState> = InstructionSpec {
    name: "MVN.W Rd, Rm, LSR #imm5 (Thumb-32, T1 shifted)",
    encoding: Encoding {
        base: 0x0010_EA6F,
        width: 4,
        operand_fields: MVN_W_LSL_FIELDS,
    },
    operands: MVN_W_LSL_OPERANDS,
    setup: setup_mvn_w_lsl,
    execute: execute_thumb16,
    properties: MVN_W_LSR_PROPERTIES,
};

pub const MVN_W_ASR: InstructionSpec<CpuState> = InstructionSpec {
    name: "MVN.W Rd, Rm, ASR #imm5 (Thumb-32, T1 shifted)",
    encoding: Encoding {
        base: 0x0020_EA6F,
        width: 4,
        operand_fields: MVN_W_LSL_FIELDS,
    },
    operands: MVN_W_LSL_OPERANDS,
    setup: setup_mvn_w_lsl,
    execute: execute_thumb16,
    properties: MVN_W_ASR_PROPERTIES,
};

pub const MVN_W_ROR: InstructionSpec<CpuState> = InstructionSpec {
    name: "MVN.W Rd, Rm, ROR #imm5 (Thumb-32, T1 shifted)",
    encoding: Encoding {
        base: 0x0030_EA6F,
        width: 4,
        operand_fields: MVN_W_LSL_FIELDS,
    },
    operands: MVN_W_LSL_OPERANDS,
    setup: setup_mvn_w_lsl,
    execute: execute_thumb16,
    properties: MVN_W_ROR_PROPERTIES,
};

pub const ORN_W_LSR: InstructionSpec<CpuState> = InstructionSpec {
    name: "ORN.W Rd, Rn, Rm, LSR #imm5 (Thumb-32, T2 shifted)",
    encoding: Encoding {
        base: 0x0010_EA60,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADD_W_LSL_OPERANDS,
    setup: setup_add_w_lsl,
    execute: execute_thumb16,
    properties: ORN_W_LSR_PROPERTIES,
};

pub const ORN_W_ASR: InstructionSpec<CpuState> = InstructionSpec {
    name: "ORN.W Rd, Rn, Rm, ASR #imm5 (Thumb-32, T2 shifted)",
    encoding: Encoding {
        base: 0x0020_EA60,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADD_W_LSL_OPERANDS,
    setup: setup_add_w_lsl,
    execute: execute_thumb16,
    properties: ORN_W_ASR_PROPERTIES,
};

pub const ORN_W_ROR: InstructionSpec<CpuState> = InstructionSpec {
    name: "ORN.W Rd, Rn, Rm, ROR #imm5 (Thumb-32, T2 shifted)",
    encoding: Encoding {
        base: 0x0030_EA60,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADD_W_LSL_OPERANDS,
    setup: setup_add_w_lsl,
    execute: execute_thumb16,
    properties: ORN_W_ROR_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 168 — CMP/CMN/TST/TEQ.W with LSR/ASR/ROR #imm5 (12 specs)
// ---------------------------------------------------------------------------
//
// Companions to Step 155-156 (LSL form). Same DataProcReg shape with
// shift type at u32[21:20], S=1, Rd=15 baked.
//
// Bases (Rd=15 in u32[27:24] = 0xF):
//   CMP.W LSR/ASR/ROR: 0x0F10_EBB0 / 0x0F20_EBB0 / 0x0F30_EBB0
//   CMN.W LSR/ASR/ROR: 0x0F10_EB10 / 0x0F20_EB10 / 0x0F30_EB10
//   TST.W LSR/ASR/ROR: 0x0F10_EA10 / 0x0F20_EA10 / 0x0F30_EA10
//   TEQ.W LSR/ASR/ROR: 0x0F10_EA90 / 0x0F20_EA90 / 0x0F30_EA90
//
// Operations:
//   CMP.W: NZCV = AddWithCarry(Rn, !shift(Rm, imm5), true)
//   CMN.W: NZCV = AddWithCarry(Rn, shift(Rm, imm5), false)
//   TST.W: result = Rn & shift(Rm, imm5);
//          C = shifter carry_out (Rm[imm5-1] for LSR/ASR/ROR)
//   TEQ.W: result = Rn ^ shift(Rm, imm5); C = same as TST

const COMPARE_W_LSR_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "Rm",
        bits: &[BitRange { lsb: 16, width: 4 }],
    },
    OperandField {
        name: "imm5",
        bits: &[
            BitRange { lsb: 28, width: 3 },
            BitRange { lsb: 22, width: 2 },
        ],
    },
];

// Same operand layout as CMP_CMN_W_LSL (Rn, Rm, imm5, init_Rn, init_Rm).

fn prop_cmp_w_lsr_nzcv(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as u8;
    let rm = ops[1] as u8;
    let imm5 = ops[2] as u32;
    let shifted = pre.reg.read_reg(rm) >> imm5;
    let (r, c, v) = add_with_carry_u32(pre.reg.read_reg(rn), !shifted, true);
    if post.reg.apsr.n != ((r >> 31) != 0)
        || post.reg.apsr.z != (r == 0)
        || post.reg.apsr.c != c
        || post.reg.apsr.v != v
    {
        return Err(PropFailure::new(
            "CMP.W LSR NZCV != AddWithCarry(Rn, !(Rm>>imm5), true)",
        ));
    }
    Ok(())
}

fn prop_cmp_w_asr_nzcv(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as u8;
    let rm = ops[1] as u8;
    let imm5 = ops[2] as u32;
    let shifted = ((pre.reg.read_reg(rm) as i32) >> imm5) as u32;
    let (r, c, v) = add_with_carry_u32(pre.reg.read_reg(rn), !shifted, true);
    if post.reg.apsr.n != ((r >> 31) != 0)
        || post.reg.apsr.z != (r == 0)
        || post.reg.apsr.c != c
        || post.reg.apsr.v != v
    {
        return Err(PropFailure::new(
            "CMP.W ASR NZCV != AddWithCarry(Rn, !ASR(Rm,imm5), true)",
        ));
    }
    Ok(())
}

fn prop_cmp_w_ror_nzcv(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as u8;
    let rm = ops[1] as u8;
    let imm5 = ops[2] as u32;
    let shifted = pre.reg.read_reg(rm).rotate_right(imm5);
    let (r, c, v) = add_with_carry_u32(pre.reg.read_reg(rn), !shifted, true);
    if post.reg.apsr.n != ((r >> 31) != 0)
        || post.reg.apsr.z != (r == 0)
        || post.reg.apsr.c != c
        || post.reg.apsr.v != v
    {
        return Err(PropFailure::new(
            "CMP.W ROR NZCV != AddWithCarry(Rn, !ROR(Rm,imm5), true)",
        ));
    }
    Ok(())
}

fn prop_cmn_w_lsr_nzcv(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as u8;
    let rm = ops[1] as u8;
    let imm5 = ops[2] as u32;
    let shifted = pre.reg.read_reg(rm) >> imm5;
    let (r, c, v) = add_with_carry_u32(pre.reg.read_reg(rn), shifted, false);
    if post.reg.apsr.n != ((r >> 31) != 0)
        || post.reg.apsr.z != (r == 0)
        || post.reg.apsr.c != c
        || post.reg.apsr.v != v
    {
        return Err(PropFailure::new(
            "CMN.W LSR NZCV != AddWithCarry(Rn, Rm>>imm5, false)",
        ));
    }
    Ok(())
}

fn prop_cmn_w_asr_nzcv(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as u8;
    let rm = ops[1] as u8;
    let imm5 = ops[2] as u32;
    let shifted = ((pre.reg.read_reg(rm) as i32) >> imm5) as u32;
    let (r, c, v) = add_with_carry_u32(pre.reg.read_reg(rn), shifted, false);
    if post.reg.apsr.n != ((r >> 31) != 0)
        || post.reg.apsr.z != (r == 0)
        || post.reg.apsr.c != c
        || post.reg.apsr.v != v
    {
        return Err(PropFailure::new(
            "CMN.W ASR NZCV != AddWithCarry(Rn, ASR(Rm,imm5), false)",
        ));
    }
    Ok(())
}

fn prop_cmn_w_ror_nzcv(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as u8;
    let rm = ops[1] as u8;
    let imm5 = ops[2] as u32;
    let shifted = pre.reg.read_reg(rm).rotate_right(imm5);
    let (r, c, v) = add_with_carry_u32(pre.reg.read_reg(rn), shifted, false);
    if post.reg.apsr.n != ((r >> 31) != 0)
        || post.reg.apsr.z != (r == 0)
        || post.reg.apsr.c != c
        || post.reg.apsr.v != v
    {
        return Err(PropFailure::new(
            "CMN.W ROR NZCV != AddWithCarry(Rn, ROR(Rm,imm5), false)",
        ));
    }
    Ok(())
}

#[inline]
fn tst_teq_w_other_shift_carry(shift_type: u8, rm_val: u32, imm5: u32) -> bool {
    // For LSR/ASR/ROR with imm5 in 1..=31, shifter carry_out = Rm[imm5-1].
    let _ = shift_type;
    ((rm_val >> (imm5 - 1)) & 1) != 0
}

fn prop_tst_w_lsr_full(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as u8;
    let rm = ops[1] as u8;
    let imm5 = ops[2] as u32;
    let shifted = pre.reg.read_reg(rm) >> imm5;
    let result = pre.reg.read_reg(rn) & shifted;
    let exp_c = tst_teq_w_other_shift_carry(1, pre.reg.read_reg(rm), imm5);
    if post.reg.apsr.n != ((result >> 31) != 0)
        || post.reg.apsr.z != (result == 0)
        || post.reg.apsr.c != exp_c
    {
        return Err(PropFailure::new("TST.W LSR NZC != bit31/==0/Rm[imm5-1]"));
    }
    Ok(())
}

fn prop_tst_w_asr_full(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as u8;
    let rm = ops[1] as u8;
    let imm5 = ops[2] as u32;
    let shifted = ((pre.reg.read_reg(rm) as i32) >> imm5) as u32;
    let result = pre.reg.read_reg(rn) & shifted;
    let exp_c = tst_teq_w_other_shift_carry(2, pre.reg.read_reg(rm), imm5);
    if post.reg.apsr.n != ((result >> 31) != 0)
        || post.reg.apsr.z != (result == 0)
        || post.reg.apsr.c != exp_c
    {
        return Err(PropFailure::new("TST.W ASR NZC != bit31/==0/Rm[imm5-1]"));
    }
    Ok(())
}

fn prop_tst_w_ror_full(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as u8;
    let rm = ops[1] as u8;
    let imm5 = ops[2] as u32;
    let shifted = pre.reg.read_reg(rm).rotate_right(imm5);
    let result = pre.reg.read_reg(rn) & shifted;
    let exp_c = tst_teq_w_other_shift_carry(3, pre.reg.read_reg(rm), imm5);
    if post.reg.apsr.n != ((result >> 31) != 0)
        || post.reg.apsr.z != (result == 0)
        || post.reg.apsr.c != exp_c
    {
        return Err(PropFailure::new("TST.W ROR NZC != bit31/==0/Rm[imm5-1]"));
    }
    Ok(())
}

fn prop_teq_w_lsr_full(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as u8;
    let rm = ops[1] as u8;
    let imm5 = ops[2] as u32;
    let shifted = pre.reg.read_reg(rm) >> imm5;
    let result = pre.reg.read_reg(rn) ^ shifted;
    let exp_c = tst_teq_w_other_shift_carry(1, pre.reg.read_reg(rm), imm5);
    if post.reg.apsr.n != ((result >> 31) != 0)
        || post.reg.apsr.z != (result == 0)
        || post.reg.apsr.c != exp_c
    {
        return Err(PropFailure::new("TEQ.W LSR NZC != bit31/==0/Rm[imm5-1]"));
    }
    Ok(())
}

fn prop_teq_w_asr_full(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as u8;
    let rm = ops[1] as u8;
    let imm5 = ops[2] as u32;
    let shifted = ((pre.reg.read_reg(rm) as i32) >> imm5) as u32;
    let result = pre.reg.read_reg(rn) ^ shifted;
    let exp_c = tst_teq_w_other_shift_carry(2, pre.reg.read_reg(rm), imm5);
    if post.reg.apsr.n != ((result >> 31) != 0)
        || post.reg.apsr.z != (result == 0)
        || post.reg.apsr.c != exp_c
    {
        return Err(PropFailure::new("TEQ.W ASR NZC != bit31/==0/Rm[imm5-1]"));
    }
    Ok(())
}

fn prop_teq_w_ror_full(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as u8;
    let rm = ops[1] as u8;
    let imm5 = ops[2] as u32;
    let shifted = pre.reg.read_reg(rm).rotate_right(imm5);
    let result = pre.reg.read_reg(rn) ^ shifted;
    let exp_c = tst_teq_w_other_shift_carry(3, pre.reg.read_reg(rm), imm5);
    if post.reg.apsr.n != ((result >> 31) != 0)
        || post.reg.apsr.z != (result == 0)
        || post.reg.apsr.c != exp_c
    {
        return Err(PropFailure::new("TEQ.W ROR NZC != bit31/==0/Rm[imm5-1]"));
    }
    Ok(())
}

macro_rules! cmp_cmn_w_shift_props {
    ($name:ident, $title:expr, $check:ident) => {
        const $name: &[Property<CpuState>] = &[
            Property {
                name: $title,
                check: PropertyCheck::Custom($check),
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
    };
}

macro_rules! tst_teq_w_shift_props {
    ($name:ident, $title:expr, $check:ident) => {
        const $name: &[Property<CpuState>] = &[
            Property {
                name: $title,
                check: PropertyCheck::Custom($check),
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
    };
}

cmp_cmn_w_shift_props!(
    CMP_W_LSR_PROPERTIES,
    "NZCV == AddWithCarry(Rn, !(Rm >> imm5), true)",
    prop_cmp_w_lsr_nzcv
);
cmp_cmn_w_shift_props!(
    CMP_W_ASR_PROPERTIES,
    "NZCV == AddWithCarry(Rn, !ASR(Rm,imm5), true)",
    prop_cmp_w_asr_nzcv
);
cmp_cmn_w_shift_props!(
    CMP_W_ROR_PROPERTIES,
    "NZCV == AddWithCarry(Rn, !ROR(Rm,imm5), true)",
    prop_cmp_w_ror_nzcv
);
cmp_cmn_w_shift_props!(
    CMN_W_LSR_PROPERTIES,
    "NZCV == AddWithCarry(Rn, Rm >> imm5, false)",
    prop_cmn_w_lsr_nzcv
);
cmp_cmn_w_shift_props!(
    CMN_W_ASR_PROPERTIES,
    "NZCV == AddWithCarry(Rn, ASR(Rm,imm5), false)",
    prop_cmn_w_asr_nzcv
);
cmp_cmn_w_shift_props!(
    CMN_W_ROR_PROPERTIES,
    "NZCV == AddWithCarry(Rn, ROR(Rm,imm5), false)",
    prop_cmn_w_ror_nzcv
);
tst_teq_w_shift_props!(
    TST_W_LSR_PROPERTIES,
    "NZC == (bit31(Rn & (Rm>>imm5)), result==0, Rm[imm5-1])",
    prop_tst_w_lsr_full
);
tst_teq_w_shift_props!(
    TST_W_ASR_PROPERTIES,
    "NZC == (bit31(Rn & ASR(Rm,imm5)), result==0, Rm[imm5-1])",
    prop_tst_w_asr_full
);
tst_teq_w_shift_props!(
    TST_W_ROR_PROPERTIES,
    "NZC == (bit31(Rn & ROR(Rm,imm5)), result==0, Rm[imm5-1])",
    prop_tst_w_ror_full
);
tst_teq_w_shift_props!(
    TEQ_W_LSR_PROPERTIES,
    "NZC == (bit31(Rn ^ (Rm>>imm5)), result==0, Rm[imm5-1])",
    prop_teq_w_lsr_full
);
tst_teq_w_shift_props!(
    TEQ_W_ASR_PROPERTIES,
    "NZC == (bit31(Rn ^ ASR(Rm,imm5)), result==0, Rm[imm5-1])",
    prop_teq_w_asr_full
);
tst_teq_w_shift_props!(
    TEQ_W_ROR_PROPERTIES,
    "NZC == (bit31(Rn ^ ROR(Rm,imm5)), result==0, Rm[imm5-1])",
    prop_teq_w_ror_full
);

pub const CMP_W_LSR: InstructionSpec<CpuState> = InstructionSpec {
    name: "CMP.W Rn, Rm, LSR #imm5 (Thumb-32, T2 shifted)",
    encoding: Encoding {
        base: 0x0F10_EBB0,
        width: 4,
        operand_fields: COMPARE_W_LSR_FIELDS,
    },
    operands: CMP_CMN_W_LSL_OPERANDS,
    setup: setup_cmp_cmn_w_lsl,
    execute: execute_thumb16,
    properties: CMP_W_LSR_PROPERTIES,
};

pub const CMP_W_ASR: InstructionSpec<CpuState> = InstructionSpec {
    name: "CMP.W Rn, Rm, ASR #imm5 (Thumb-32, T2 shifted)",
    encoding: Encoding {
        base: 0x0F20_EBB0,
        width: 4,
        operand_fields: COMPARE_W_LSR_FIELDS,
    },
    operands: CMP_CMN_W_LSL_OPERANDS,
    setup: setup_cmp_cmn_w_lsl,
    execute: execute_thumb16,
    properties: CMP_W_ASR_PROPERTIES,
};

pub const CMP_W_ROR: InstructionSpec<CpuState> = InstructionSpec {
    name: "CMP.W Rn, Rm, ROR #imm5 (Thumb-32, T2 shifted)",
    encoding: Encoding {
        base: 0x0F30_EBB0,
        width: 4,
        operand_fields: COMPARE_W_LSR_FIELDS,
    },
    operands: CMP_CMN_W_LSL_OPERANDS,
    setup: setup_cmp_cmn_w_lsl,
    execute: execute_thumb16,
    properties: CMP_W_ROR_PROPERTIES,
};

pub const CMN_W_LSR: InstructionSpec<CpuState> = InstructionSpec {
    name: "CMN.W Rn, Rm, LSR #imm5 (Thumb-32, T2 shifted)",
    encoding: Encoding {
        base: 0x0F10_EB10,
        width: 4,
        operand_fields: COMPARE_W_LSR_FIELDS,
    },
    operands: CMP_CMN_W_LSL_OPERANDS,
    setup: setup_cmp_cmn_w_lsl,
    execute: execute_thumb16,
    properties: CMN_W_LSR_PROPERTIES,
};

pub const CMN_W_ASR: InstructionSpec<CpuState> = InstructionSpec {
    name: "CMN.W Rn, Rm, ASR #imm5 (Thumb-32, T2 shifted)",
    encoding: Encoding {
        base: 0x0F20_EB10,
        width: 4,
        operand_fields: COMPARE_W_LSR_FIELDS,
    },
    operands: CMP_CMN_W_LSL_OPERANDS,
    setup: setup_cmp_cmn_w_lsl,
    execute: execute_thumb16,
    properties: CMN_W_ASR_PROPERTIES,
};

pub const CMN_W_ROR: InstructionSpec<CpuState> = InstructionSpec {
    name: "CMN.W Rn, Rm, ROR #imm5 (Thumb-32, T2 shifted)",
    encoding: Encoding {
        base: 0x0F30_EB10,
        width: 4,
        operand_fields: COMPARE_W_LSR_FIELDS,
    },
    operands: CMP_CMN_W_LSL_OPERANDS,
    setup: setup_cmp_cmn_w_lsl,
    execute: execute_thumb16,
    properties: CMN_W_ROR_PROPERTIES,
};

pub const TST_W_LSR: InstructionSpec<CpuState> = InstructionSpec {
    name: "TST.W Rn, Rm, LSR #imm5 (Thumb-32, T1 shifted)",
    encoding: Encoding {
        base: 0x0F10_EA10,
        width: 4,
        operand_fields: COMPARE_W_LSR_FIELDS,
    },
    operands: CMP_CMN_W_LSL_OPERANDS,
    setup: setup_cmp_cmn_w_lsl,
    execute: execute_thumb16,
    properties: TST_W_LSR_PROPERTIES,
};

pub const TST_W_ASR: InstructionSpec<CpuState> = InstructionSpec {
    name: "TST.W Rn, Rm, ASR #imm5 (Thumb-32, T1 shifted)",
    encoding: Encoding {
        base: 0x0F20_EA10,
        width: 4,
        operand_fields: COMPARE_W_LSR_FIELDS,
    },
    operands: CMP_CMN_W_LSL_OPERANDS,
    setup: setup_cmp_cmn_w_lsl,
    execute: execute_thumb16,
    properties: TST_W_ASR_PROPERTIES,
};

pub const TST_W_ROR: InstructionSpec<CpuState> = InstructionSpec {
    name: "TST.W Rn, Rm, ROR #imm5 (Thumb-32, T1 shifted)",
    encoding: Encoding {
        base: 0x0F30_EA10,
        width: 4,
        operand_fields: COMPARE_W_LSR_FIELDS,
    },
    operands: CMP_CMN_W_LSL_OPERANDS,
    setup: setup_cmp_cmn_w_lsl,
    execute: execute_thumb16,
    properties: TST_W_ROR_PROPERTIES,
};

pub const TEQ_W_LSR: InstructionSpec<CpuState> = InstructionSpec {
    name: "TEQ.W Rn, Rm, LSR #imm5 (Thumb-32, T1 shifted)",
    encoding: Encoding {
        base: 0x0F10_EA90,
        width: 4,
        operand_fields: COMPARE_W_LSR_FIELDS,
    },
    operands: CMP_CMN_W_LSL_OPERANDS,
    setup: setup_cmp_cmn_w_lsl,
    execute: execute_thumb16,
    properties: TEQ_W_LSR_PROPERTIES,
};

pub const TEQ_W_ASR: InstructionSpec<CpuState> = InstructionSpec {
    name: "TEQ.W Rn, Rm, ASR #imm5 (Thumb-32, T1 shifted)",
    encoding: Encoding {
        base: 0x0F20_EA90,
        width: 4,
        operand_fields: COMPARE_W_LSR_FIELDS,
    },
    operands: CMP_CMN_W_LSL_OPERANDS,
    setup: setup_cmp_cmn_w_lsl,
    execute: execute_thumb16,
    properties: TEQ_W_ASR_PROPERTIES,
};

pub const TEQ_W_ROR: InstructionSpec<CpuState> = InstructionSpec {
    name: "TEQ.W Rn, Rm, ROR #imm5 (Thumb-32, T1 shifted)",
    encoding: Encoding {
        base: 0x0F30_EA90,
        width: 4,
        operand_fields: COMPARE_W_LSR_FIELDS,
    },
    operands: CMP_CMN_W_LSL_OPERANDS,
    setup: setup_cmp_cmn_w_lsl,
    execute: execute_thumb16,
    properties: TEQ_W_ROR_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 169 — ADDS/SUBS/ADCS/SBCS/RSBS.W with LSR/ASR/ROR (15 specs)
// ---------------------------------------------------------------------------
//
// S=1 companions to Steps 157 (ADDS/SUBS LSL) and 159 (ADCS/SBCS/RSBS LSL).
// Shift type at u32[21:20].
//
// Bases:
//   ADDS.W: 0x0010_EB10 / 0x0020_EB10 / 0x0030_EB10
//   SUBS.W: 0x0010_EBB0 / 0x0020_EBB0 / 0x0030_EBB0
//   ADCS.W: 0x0010_EB50 / 0x0020_EB50 / 0x0030_EB50
//   SBCS.W: 0x0010_EB70 / 0x0020_EB70 / 0x0030_EB70
//   RSBS.W: 0x0010_EBD0 / 0x0020_EBD0 / 0x0030_EBD0
//
// Operations (imm5 in 1..=31):
//   ADDS: AddWithCarry(Rn, shift(Rm, imm5), false)
//   SUBS: AddWithCarry(Rn, !shift(Rm, imm5), true)
//   ADCS: AddWithCarry(Rn, shift(Rm, imm5), pre.C)
//   SBCS: AddWithCarry(Rn, !shift(Rm, imm5), pre.C)
//   RSBS: AddWithCarry(!Rn, shift(Rm, imm5), true)

#[inline]
fn arith_s1_other_shift_value(shift_type: u8, rm_val: u32, imm5: u32) -> u32 {
    match shift_type {
        1 => rm_val >> imm5,
        2 => ((rm_val as i32) >> imm5) as u32,
        3 => rm_val.rotate_right(imm5),
        _ => rm_val << imm5,
    }
}

#[inline]
fn arith_s1_w_shift_kind(op_kind: u8, rn_val: u32, shifted: u32, cin: bool) -> (u32, bool, bool) {
    match op_kind {
        0 => add_with_carry_u32(rn_val, shifted, false), // ADDS
        1 => add_with_carry_u32(rn_val, !shifted, true), // SUBS
        2 => add_with_carry_u32(rn_val, shifted, cin),   // ADCS
        3 => add_with_carry_u32(rn_val, !shifted, cin),  // SBCS
        4 => add_with_carry_u32(!rn_val, shifted, true), // RSBS
        _ => (0, false, false),
    }
}

fn prop_arith_s1_w_shift_full(
    op_kind: u8,
    shift_type: u8,
    name: &'static str,
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let shifted = arith_s1_other_shift_value(shift_type, pre.reg.read_reg(rm), imm5);
    let (r, c, v) = arith_s1_w_shift_kind(op_kind, pre.reg.read_reg(rn), shifted, pre.reg.apsr.c);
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

macro_rules! arith_s1_shift_prop {
    ($name:ident, $op_kind:expr, $shift_type:expr, $msg:expr) => {
        fn $name(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
            prop_arith_s1_w_shift_full($op_kind, $shift_type, $msg, p, q, o)
        }
    };
}

arith_s1_shift_prop!(
    prop_adds_w_lsr,
    0,
    1,
    "ADDS.W LSR Rd/NZCV != AddWithCarry(Rn, Rm>>imm5, false)"
);
arith_s1_shift_prop!(
    prop_adds_w_asr,
    0,
    2,
    "ADDS.W ASR Rd/NZCV != AddWithCarry(Rn, ASR(Rm,imm5), false)"
);
arith_s1_shift_prop!(
    prop_adds_w_ror,
    0,
    3,
    "ADDS.W ROR Rd/NZCV != AddWithCarry(Rn, ROR(Rm,imm5), false)"
);
arith_s1_shift_prop!(
    prop_subs_w_lsr,
    1,
    1,
    "SUBS.W LSR Rd/NZCV != AddWithCarry(Rn, !(Rm>>imm5), true)"
);
arith_s1_shift_prop!(
    prop_subs_w_asr,
    1,
    2,
    "SUBS.W ASR Rd/NZCV != AddWithCarry(Rn, !ASR(Rm,imm5), true)"
);
arith_s1_shift_prop!(
    prop_subs_w_ror,
    1,
    3,
    "SUBS.W ROR Rd/NZCV != AddWithCarry(Rn, !ROR(Rm,imm5), true)"
);
arith_s1_shift_prop!(
    prop_adcs_w_lsr,
    2,
    1,
    "ADCS.W LSR Rd/NZCV != AddWithCarry(Rn, Rm>>imm5, pre.C)"
);
arith_s1_shift_prop!(
    prop_adcs_w_asr,
    2,
    2,
    "ADCS.W ASR Rd/NZCV != AddWithCarry(Rn, ASR(Rm,imm5), pre.C)"
);
arith_s1_shift_prop!(
    prop_adcs_w_ror,
    2,
    3,
    "ADCS.W ROR Rd/NZCV != AddWithCarry(Rn, ROR(Rm,imm5), pre.C)"
);
arith_s1_shift_prop!(
    prop_sbcs_w_lsr,
    3,
    1,
    "SBCS.W LSR Rd/NZCV != AddWithCarry(Rn, !(Rm>>imm5), pre.C)"
);
arith_s1_shift_prop!(
    prop_sbcs_w_asr,
    3,
    2,
    "SBCS.W ASR Rd/NZCV != AddWithCarry(Rn, !ASR(Rm,imm5), pre.C)"
);
arith_s1_shift_prop!(
    prop_sbcs_w_ror,
    3,
    3,
    "SBCS.W ROR Rd/NZCV != AddWithCarry(Rn, !ROR(Rm,imm5), pre.C)"
);
arith_s1_shift_prop!(
    prop_rsbs_w_lsr,
    4,
    1,
    "RSBS.W LSR Rd/NZCV != AddWithCarry(!Rn, Rm>>imm5, true)"
);
arith_s1_shift_prop!(
    prop_rsbs_w_asr,
    4,
    2,
    "RSBS.W ASR Rd/NZCV != AddWithCarry(!Rn, ASR(Rm,imm5), true)"
);
arith_s1_shift_prop!(
    prop_rsbs_w_ror,
    4,
    3,
    "RSBS.W ROR Rd/NZCV != AddWithCarry(!Rn, ROR(Rm,imm5), true)"
);

macro_rules! arith_s1_shift_props_set {
    ($name:ident, $title:expr, $check:ident) => {
        const $name: &[Property<CpuState>] = &[
            Property {
                name: $title,
                check: PropertyCheck::Custom($check),
            },
            Property {
                name: "Rn / Rm unchanged (unless aliased to Rd)",
                check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
            },
            Property {
                name: "PC advances by 4",
                check: PropertyCheck::PcAdvanceBytes(4),
            },
        ];
    };
}

arith_s1_shift_props_set!(
    ADDS_W_LSR_PROPERTIES,
    "Rd/NZCV == AddWithCarry(Rn, Rm>>imm5, false)",
    prop_adds_w_lsr
);
arith_s1_shift_props_set!(
    ADDS_W_ASR_PROPERTIES,
    "Rd/NZCV == AddWithCarry(Rn, ASR(Rm,imm5), false)",
    prop_adds_w_asr
);
arith_s1_shift_props_set!(
    ADDS_W_ROR_PROPERTIES,
    "Rd/NZCV == AddWithCarry(Rn, ROR(Rm,imm5), false)",
    prop_adds_w_ror
);
arith_s1_shift_props_set!(
    SUBS_W_LSR_PROPERTIES,
    "Rd/NZCV == AddWithCarry(Rn, !(Rm>>imm5), true)",
    prop_subs_w_lsr
);
arith_s1_shift_props_set!(
    SUBS_W_ASR_PROPERTIES,
    "Rd/NZCV == AddWithCarry(Rn, !ASR(Rm,imm5), true)",
    prop_subs_w_asr
);
arith_s1_shift_props_set!(
    SUBS_W_ROR_PROPERTIES,
    "Rd/NZCV == AddWithCarry(Rn, !ROR(Rm,imm5), true)",
    prop_subs_w_ror
);
arith_s1_shift_props_set!(
    ADCS_W_LSR_PROPERTIES,
    "Rd/NZCV == AddWithCarry(Rn, Rm>>imm5, pre.C)",
    prop_adcs_w_lsr
);
arith_s1_shift_props_set!(
    ADCS_W_ASR_PROPERTIES,
    "Rd/NZCV == AddWithCarry(Rn, ASR(Rm,imm5), pre.C)",
    prop_adcs_w_asr
);
arith_s1_shift_props_set!(
    ADCS_W_ROR_PROPERTIES,
    "Rd/NZCV == AddWithCarry(Rn, ROR(Rm,imm5), pre.C)",
    prop_adcs_w_ror
);
arith_s1_shift_props_set!(
    SBCS_W_LSR_PROPERTIES,
    "Rd/NZCV == AddWithCarry(Rn, !(Rm>>imm5), pre.C)",
    prop_sbcs_w_lsr
);
arith_s1_shift_props_set!(
    SBCS_W_ASR_PROPERTIES,
    "Rd/NZCV == AddWithCarry(Rn, !ASR(Rm,imm5), pre.C)",
    prop_sbcs_w_asr
);
arith_s1_shift_props_set!(
    SBCS_W_ROR_PROPERTIES,
    "Rd/NZCV == AddWithCarry(Rn, !ROR(Rm,imm5), pre.C)",
    prop_sbcs_w_ror
);
arith_s1_shift_props_set!(
    RSBS_W_LSR_PROPERTIES,
    "Rd/NZCV == AddWithCarry(!Rn, Rm>>imm5, true)",
    prop_rsbs_w_lsr
);
arith_s1_shift_props_set!(
    RSBS_W_ASR_PROPERTIES,
    "Rd/NZCV == AddWithCarry(!Rn, ASR(Rm,imm5), true)",
    prop_rsbs_w_asr
);
arith_s1_shift_props_set!(
    RSBS_W_ROR_PROPERTIES,
    "Rd/NZCV == AddWithCarry(!Rn, ROR(Rm,imm5), true)",
    prop_rsbs_w_ror
);

macro_rules! arith_s1_w_shift_spec {
    ($name:ident, $title:expr, $base:expr, $operands:ident, $setup:ident, $props:ident) => {
        pub const $name: InstructionSpec<CpuState> = InstructionSpec {
            name: $title,
            encoding: Encoding {
                base: $base,
                width: 4,
                operand_fields: ADD_W_LSL_FIELDS,
            },
            operands: $operands,
            setup: $setup,
            execute: execute_thumb16,
            properties: $props,
        };
    };
}

arith_s1_w_shift_spec!(
    ADDS_W_LSR,
    "ADDS.W Rd, Rn, Rm, LSR #imm5 (Thumb-32, T3 shifted, S=1)",
    0x0010_EB10,
    ADD_W_LSL_OPERANDS,
    setup_add_w_lsl,
    ADDS_W_LSR_PROPERTIES
);
arith_s1_w_shift_spec!(
    ADDS_W_ASR,
    "ADDS.W Rd, Rn, Rm, ASR #imm5 (Thumb-32, T3 shifted, S=1)",
    0x0020_EB10,
    ADD_W_LSL_OPERANDS,
    setup_add_w_lsl,
    ADDS_W_ASR_PROPERTIES
);
arith_s1_w_shift_spec!(
    ADDS_W_ROR,
    "ADDS.W Rd, Rn, Rm, ROR #imm5 (Thumb-32, T3 shifted, S=1)",
    0x0030_EB10,
    ADD_W_LSL_OPERANDS,
    setup_add_w_lsl,
    ADDS_W_ROR_PROPERTIES
);
arith_s1_w_shift_spec!(
    SUBS_W_LSR,
    "SUBS.W Rd, Rn, Rm, LSR #imm5 (Thumb-32, T3 shifted, S=1)",
    0x0010_EBB0,
    ADD_W_LSL_OPERANDS,
    setup_add_w_lsl,
    SUBS_W_LSR_PROPERTIES
);
arith_s1_w_shift_spec!(
    SUBS_W_ASR,
    "SUBS.W Rd, Rn, Rm, ASR #imm5 (Thumb-32, T3 shifted, S=1)",
    0x0020_EBB0,
    ADD_W_LSL_OPERANDS,
    setup_add_w_lsl,
    SUBS_W_ASR_PROPERTIES
);
arith_s1_w_shift_spec!(
    SUBS_W_ROR,
    "SUBS.W Rd, Rn, Rm, ROR #imm5 (Thumb-32, T3 shifted, S=1)",
    0x0030_EBB0,
    ADD_W_LSL_OPERANDS,
    setup_add_w_lsl,
    SUBS_W_ROR_PROPERTIES
);
arith_s1_w_shift_spec!(
    ADCS_W_LSR,
    "ADCS.W Rd, Rn, Rm, LSR #imm5 (Thumb-32, T1 shifted, S=1)",
    0x0010_EB50,
    ADC_SBC_RSB_W_LSL_OPERANDS,
    setup_adc_sbc_rsb_w_lsl,
    ADCS_W_LSR_PROPERTIES
);
arith_s1_w_shift_spec!(
    ADCS_W_ASR,
    "ADCS.W Rd, Rn, Rm, ASR #imm5 (Thumb-32, T1 shifted, S=1)",
    0x0020_EB50,
    ADC_SBC_RSB_W_LSL_OPERANDS,
    setup_adc_sbc_rsb_w_lsl,
    ADCS_W_ASR_PROPERTIES
);
arith_s1_w_shift_spec!(
    ADCS_W_ROR,
    "ADCS.W Rd, Rn, Rm, ROR #imm5 (Thumb-32, T1 shifted, S=1)",
    0x0030_EB50,
    ADC_SBC_RSB_W_LSL_OPERANDS,
    setup_adc_sbc_rsb_w_lsl,
    ADCS_W_ROR_PROPERTIES
);
arith_s1_w_shift_spec!(
    SBCS_W_LSR,
    "SBCS.W Rd, Rn, Rm, LSR #imm5 (Thumb-32, T2 shifted, S=1)",
    0x0010_EB70,
    ADC_SBC_RSB_W_LSL_OPERANDS,
    setup_adc_sbc_rsb_w_lsl,
    SBCS_W_LSR_PROPERTIES
);
arith_s1_w_shift_spec!(
    SBCS_W_ASR,
    "SBCS.W Rd, Rn, Rm, ASR #imm5 (Thumb-32, T2 shifted, S=1)",
    0x0020_EB70,
    ADC_SBC_RSB_W_LSL_OPERANDS,
    setup_adc_sbc_rsb_w_lsl,
    SBCS_W_ASR_PROPERTIES
);
arith_s1_w_shift_spec!(
    SBCS_W_ROR,
    "SBCS.W Rd, Rn, Rm, ROR #imm5 (Thumb-32, T2 shifted, S=1)",
    0x0030_EB70,
    ADC_SBC_RSB_W_LSL_OPERANDS,
    setup_adc_sbc_rsb_w_lsl,
    SBCS_W_ROR_PROPERTIES
);
arith_s1_w_shift_spec!(
    RSBS_W_LSR,
    "RSBS.W Rd, Rn, Rm, LSR #imm5 (Thumb-32, T1 shifted, S=1)",
    0x0010_EBD0,
    ADC_SBC_RSB_W_LSL_OPERANDS,
    setup_adc_sbc_rsb_w_lsl,
    RSBS_W_LSR_PROPERTIES
);
arith_s1_w_shift_spec!(
    RSBS_W_ASR,
    "RSBS.W Rd, Rn, Rm, ASR #imm5 (Thumb-32, T1 shifted, S=1)",
    0x0020_EBD0,
    ADC_SBC_RSB_W_LSL_OPERANDS,
    setup_adc_sbc_rsb_w_lsl,
    RSBS_W_ASR_PROPERTIES
);
arith_s1_w_shift_spec!(
    RSBS_W_ROR,
    "RSBS.W Rd, Rn, Rm, ROR #imm5 (Thumb-32, T1 shifted, S=1)",
    0x0030_EBD0,
    ADC_SBC_RSB_W_LSL_OPERANDS,
    setup_adc_sbc_rsb_w_lsl,
    RSBS_W_ROR_PROPERTIES
);
// ---------------------------------------------------------------------------
// Phase S-2 Step 170 — S=1 logic family with LSR/ASR/ROR (18 specs)
// ---------------------------------------------------------------------------
//
// Companions to Step 158 (ANDS/ORRS/EORS/BICS LSL) and 160 (MVNS/ORNS LSL).
// Shift type at u32[21:20]. For non-LSL shifts in S=1 logic ops:
//   C = Rm[imm5-1] (shifter carry_out for LSR/ASR/ROR with imm5 in 1..=31)
//
// Bases (S=1):
//   ANDS.W LSR/ASR/ROR: 0x0010_EA10 / 0x0020_EA10 / 0x0030_EA10
//   ORRS.W LSR/ASR/ROR: 0x0010_EA50 / 0x0020_EA50 / 0x0030_EA50
//   EORS.W LSR/ASR/ROR: 0x0010_EA90 / 0x0020_EA90 / 0x0030_EA90
//   BICS.W LSR/ASR/ROR: 0x0010_EA30 / 0x0020_EA30 / 0x0030_EA30
//   MVNS.W LSR/ASR/ROR: 0x0010_EA7F / 0x0020_EA7F / 0x0030_EA7F (Rn=15)
//   ORNS.W LSR/ASR/ROR: 0x0010_EA70 / 0x0020_EA70 / 0x0030_EA70

#[inline]
fn logic_s1_other_shift_value(shift_type: u8, rm_val: u32, imm5: u32) -> u32 {
    match shift_type {
        1 => rm_val >> imm5,
        2 => ((rm_val as i32) >> imm5) as u32,
        3 => rm_val.rotate_right(imm5),
        _ => rm_val << imm5,
    }
}

#[inline]
fn logic_s1_other_shift_carry(rm_val: u32, imm5: u32) -> bool {
    // For LSR/ASR/ROR with imm5 in 1..=31, shifter carry_out = Rm[imm5-1].
    ((rm_val >> (imm5 - 1)) & 1) != 0
}

#[inline]
fn logic_s1_w_compute(op_kind: u8, rn_val: u32, shifted: u32) -> u32 {
    match op_kind {
        0 => rn_val & shifted,  // ANDS
        1 => rn_val | shifted,  // ORRS
        2 => rn_val ^ shifted,  // EORS
        3 => rn_val & !shifted, // BICS
        4 => !shifted,          // MVNS (Rn ignored)
        5 => rn_val | !shifted, // ORNS
        _ => 0,
    }
}

fn prop_logic_s1_w_shift_full(
    op_kind: u8,
    shift_type: u8,
    name: &'static str,
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    // Op layout: ANDS/ORRS/EORS/BICS/ORNS use [Rd, Rn, Rm, imm5, init_Rn]
    // (ADD_W_LSL_OPERANDS); MVNS uses [Rd, Rm, imm5, init_Rm] (MVN_W_LSL_OPERANDS).
    let (rd, rm_idx, imm5_idx) = if op_kind == 4 {
        (ops[0] as u8, ops[1] as u8, 2)
    } else {
        (ops[0] as u8, ops[2] as u8, 3)
    };
    let rn_idx = if op_kind == 4 { 0u8 } else { ops[1] as u8 };
    let imm5 = ops[imm5_idx] as u32;
    let rn_val = if op_kind == 4 {
        0u32
    } else {
        pre.reg.read_reg(rn_idx)
    };
    let shifted = logic_s1_other_shift_value(shift_type, pre.reg.read_reg(rm_idx), imm5);
    let result = logic_s1_w_compute(op_kind, rn_val, shifted);
    let exp_c = logic_s1_other_shift_carry(pre.reg.read_reg(rm_idx), imm5);
    if post.reg.read_reg(rd) != result
        || post.reg.apsr.n != ((result >> 31) != 0)
        || post.reg.apsr.z != (result == 0)
        || post.reg.apsr.c != exp_c
    {
        return Err(PropFailure::new(name));
    }
    Ok(())
}

macro_rules! logic_s1_shift_prop {
    ($name:ident, $op:expr, $stype:expr, $msg:expr) => {
        fn $name(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
            prop_logic_s1_w_shift_full($op, $stype, $msg, p, q, o)
        }
    };
}

logic_s1_shift_prop!(prop_ands_w_lsr, 0, 1, "ANDS.W LSR Rd/NZC mismatch");
logic_s1_shift_prop!(prop_ands_w_asr, 0, 2, "ANDS.W ASR Rd/NZC mismatch");
logic_s1_shift_prop!(prop_ands_w_ror, 0, 3, "ANDS.W ROR Rd/NZC mismatch");
logic_s1_shift_prop!(prop_orrs_w_lsr, 1, 1, "ORRS.W LSR Rd/NZC mismatch");
logic_s1_shift_prop!(prop_orrs_w_asr, 1, 2, "ORRS.W ASR Rd/NZC mismatch");
logic_s1_shift_prop!(prop_orrs_w_ror, 1, 3, "ORRS.W ROR Rd/NZC mismatch");
logic_s1_shift_prop!(prop_eors_w_lsr, 2, 1, "EORS.W LSR Rd/NZC mismatch");
logic_s1_shift_prop!(prop_eors_w_asr, 2, 2, "EORS.W ASR Rd/NZC mismatch");
logic_s1_shift_prop!(prop_eors_w_ror, 2, 3, "EORS.W ROR Rd/NZC mismatch");
logic_s1_shift_prop!(prop_bics_w_lsr, 3, 1, "BICS.W LSR Rd/NZC mismatch");
logic_s1_shift_prop!(prop_bics_w_asr, 3, 2, "BICS.W ASR Rd/NZC mismatch");
logic_s1_shift_prop!(prop_bics_w_ror, 3, 3, "BICS.W ROR Rd/NZC mismatch");
logic_s1_shift_prop!(prop_mvns_w_lsr, 4, 1, "MVNS.W LSR Rd/NZC mismatch");
logic_s1_shift_prop!(prop_mvns_w_asr, 4, 2, "MVNS.W ASR Rd/NZC mismatch");
logic_s1_shift_prop!(prop_mvns_w_ror, 4, 3, "MVNS.W ROR Rd/NZC mismatch");
logic_s1_shift_prop!(prop_orns_w_lsr, 5, 1, "ORNS.W LSR Rd/NZC mismatch");
logic_s1_shift_prop!(prop_orns_w_asr, 5, 2, "ORNS.W ASR Rd/NZC mismatch");
logic_s1_shift_prop!(prop_orns_w_ror, 5, 3, "ORNS.W ROR Rd/NZC mismatch");

macro_rules! logic_s1_shift_props_3op {
    ($name:ident, $title:expr, $check:ident) => {
        const $name: &[Property<CpuState>] = &[
            Property {
                name: $title,
                check: PropertyCheck::Custom($check),
            },
            Property {
                name: "V unchanged",
                check: PropertyCheck::FlagUnchanged(FLAG_V),
            },
            Property {
                name: "Rn / Rm unchanged (unless aliased to Rd)",
                check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
            },
            Property {
                name: "PC advances by 4",
                check: PropertyCheck::PcAdvanceBytes(4),
            },
        ];
    };
}

macro_rules! logic_s1_shift_props_2op {
    ($name:ident, $title:expr, $check:ident) => {
        const $name: &[Property<CpuState>] = &[
            Property {
                name: $title,
                check: PropertyCheck::Custom($check),
            },
            Property {
                name: "V unchanged",
                check: PropertyCheck::FlagUnchanged(FLAG_V),
            },
            Property {
                name: "Rm unchanged (unless Rd == Rm)",
                check: PropertyCheck::Custom(prop_mvn_w_lsl_rm_unchanged_unless_aliased),
            },
            Property {
                name: "PC advances by 4",
                check: PropertyCheck::PcAdvanceBytes(4),
            },
        ];
    };
}

logic_s1_shift_props_3op!(
    ANDS_W_LSR_PROPERTIES,
    "Rd/NZC == (Rn & (Rm>>imm5), NZ, Rm[imm5-1])",
    prop_ands_w_lsr
);
logic_s1_shift_props_3op!(
    ANDS_W_ASR_PROPERTIES,
    "Rd/NZC == (Rn & ASR(Rm,imm5), NZ, Rm[imm5-1])",
    prop_ands_w_asr
);
logic_s1_shift_props_3op!(
    ANDS_W_ROR_PROPERTIES,
    "Rd/NZC == (Rn & ROR(Rm,imm5), NZ, Rm[imm5-1])",
    prop_ands_w_ror
);
logic_s1_shift_props_3op!(
    ORRS_W_LSR_PROPERTIES,
    "Rd/NZC == (Rn | (Rm>>imm5), NZ, Rm[imm5-1])",
    prop_orrs_w_lsr
);
logic_s1_shift_props_3op!(
    ORRS_W_ASR_PROPERTIES,
    "Rd/NZC == (Rn | ASR(Rm,imm5), NZ, Rm[imm5-1])",
    prop_orrs_w_asr
);
logic_s1_shift_props_3op!(
    ORRS_W_ROR_PROPERTIES,
    "Rd/NZC == (Rn | ROR(Rm,imm5), NZ, Rm[imm5-1])",
    prop_orrs_w_ror
);
logic_s1_shift_props_3op!(
    EORS_W_LSR_PROPERTIES,
    "Rd/NZC == (Rn ^ (Rm>>imm5), NZ, Rm[imm5-1])",
    prop_eors_w_lsr
);
logic_s1_shift_props_3op!(
    EORS_W_ASR_PROPERTIES,
    "Rd/NZC == (Rn ^ ASR(Rm,imm5), NZ, Rm[imm5-1])",
    prop_eors_w_asr
);
logic_s1_shift_props_3op!(
    EORS_W_ROR_PROPERTIES,
    "Rd/NZC == (Rn ^ ROR(Rm,imm5), NZ, Rm[imm5-1])",
    prop_eors_w_ror
);
logic_s1_shift_props_3op!(
    BICS_W_LSR_PROPERTIES,
    "Rd/NZC == (Rn & !(Rm>>imm5), NZ, Rm[imm5-1])",
    prop_bics_w_lsr
);
logic_s1_shift_props_3op!(
    BICS_W_ASR_PROPERTIES,
    "Rd/NZC == (Rn & !ASR(Rm,imm5), NZ, Rm[imm5-1])",
    prop_bics_w_asr
);
logic_s1_shift_props_3op!(
    BICS_W_ROR_PROPERTIES,
    "Rd/NZC == (Rn & !ROR(Rm,imm5), NZ, Rm[imm5-1])",
    prop_bics_w_ror
);
logic_s1_shift_props_2op!(
    MVNS_W_LSR_PROPERTIES,
    "Rd/NZC == (!(Rm>>imm5), NZ, Rm[imm5-1])",
    prop_mvns_w_lsr
);
logic_s1_shift_props_2op!(
    MVNS_W_ASR_PROPERTIES,
    "Rd/NZC == (!ASR(Rm,imm5), NZ, Rm[imm5-1])",
    prop_mvns_w_asr
);
logic_s1_shift_props_2op!(
    MVNS_W_ROR_PROPERTIES,
    "Rd/NZC == (!ROR(Rm,imm5), NZ, Rm[imm5-1])",
    prop_mvns_w_ror
);
logic_s1_shift_props_3op!(
    ORNS_W_LSR_PROPERTIES,
    "Rd/NZC == (Rn | !(Rm>>imm5), NZ, Rm[imm5-1])",
    prop_orns_w_lsr
);
logic_s1_shift_props_3op!(
    ORNS_W_ASR_PROPERTIES,
    "Rd/NZC == (Rn | !ASR(Rm,imm5), NZ, Rm[imm5-1])",
    prop_orns_w_asr
);
logic_s1_shift_props_3op!(
    ORNS_W_ROR_PROPERTIES,
    "Rd/NZC == (Rn | !ROR(Rm,imm5), NZ, Rm[imm5-1])",
    prop_orns_w_ror
);

macro_rules! logic_s1_w_3op_spec {
    ($name:ident, $title:expr, $base:expr, $props:ident) => {
        pub const $name: InstructionSpec<CpuState> = InstructionSpec {
            name: $title,
            encoding: Encoding {
                base: $base,
                width: 4,
                operand_fields: ADD_W_LSL_FIELDS,
            },
            operands: ADD_W_LSL_OPERANDS,
            setup: setup_add_w_lsl,
            execute: execute_thumb16,
            properties: $props,
        };
    };
}

macro_rules! logic_s1_w_2op_spec {
    ($name:ident, $title:expr, $base:expr, $props:ident) => {
        pub const $name: InstructionSpec<CpuState> = InstructionSpec {
            name: $title,
            encoding: Encoding {
                base: $base,
                width: 4,
                operand_fields: MVN_W_LSL_FIELDS,
            },
            operands: MVN_W_LSL_OPERANDS,
            setup: setup_mvn_w_lsl,
            execute: execute_thumb16,
            properties: $props,
        };
    };
}

logic_s1_w_3op_spec!(
    ANDS_W_LSR,
    "ANDS.W LSR (Thumb-32, T2 shifted, S=1)",
    0x0010_EA10,
    ANDS_W_LSR_PROPERTIES
);
logic_s1_w_3op_spec!(
    ANDS_W_ASR,
    "ANDS.W ASR (Thumb-32, T2 shifted, S=1)",
    0x0020_EA10,
    ANDS_W_ASR_PROPERTIES
);
logic_s1_w_3op_spec!(
    ANDS_W_ROR,
    "ANDS.W ROR (Thumb-32, T2 shifted, S=1)",
    0x0030_EA10,
    ANDS_W_ROR_PROPERTIES
);
logic_s1_w_3op_spec!(
    ORRS_W_LSR,
    "ORRS.W LSR (Thumb-32, T2 shifted, S=1)",
    0x0010_EA50,
    ORRS_W_LSR_PROPERTIES
);
logic_s1_w_3op_spec!(
    ORRS_W_ASR,
    "ORRS.W ASR (Thumb-32, T2 shifted, S=1)",
    0x0020_EA50,
    ORRS_W_ASR_PROPERTIES
);
logic_s1_w_3op_spec!(
    ORRS_W_ROR,
    "ORRS.W ROR (Thumb-32, T2 shifted, S=1)",
    0x0030_EA50,
    ORRS_W_ROR_PROPERTIES
);
logic_s1_w_3op_spec!(
    EORS_W_LSR,
    "EORS.W LSR (Thumb-32, T2 shifted, S=1)",
    0x0010_EA90,
    EORS_W_LSR_PROPERTIES
);
logic_s1_w_3op_spec!(
    EORS_W_ASR,
    "EORS.W ASR (Thumb-32, T2 shifted, S=1)",
    0x0020_EA90,
    EORS_W_ASR_PROPERTIES
);
logic_s1_w_3op_spec!(
    EORS_W_ROR,
    "EORS.W ROR (Thumb-32, T2 shifted, S=1)",
    0x0030_EA90,
    EORS_W_ROR_PROPERTIES
);
logic_s1_w_3op_spec!(
    BICS_W_LSR,
    "BICS.W LSR (Thumb-32, T2 shifted, S=1)",
    0x0010_EA30,
    BICS_W_LSR_PROPERTIES
);
logic_s1_w_3op_spec!(
    BICS_W_ASR,
    "BICS.W ASR (Thumb-32, T2 shifted, S=1)",
    0x0020_EA30,
    BICS_W_ASR_PROPERTIES
);
logic_s1_w_3op_spec!(
    BICS_W_ROR,
    "BICS.W ROR (Thumb-32, T2 shifted, S=1)",
    0x0030_EA30,
    BICS_W_ROR_PROPERTIES
);
logic_s1_w_2op_spec!(
    MVNS_W_LSR,
    "MVNS.W LSR (Thumb-32, T1 shifted, S=1)",
    0x0010_EA7F,
    MVNS_W_LSR_PROPERTIES
);
logic_s1_w_2op_spec!(
    MVNS_W_ASR,
    "MVNS.W ASR (Thumb-32, T1 shifted, S=1)",
    0x0020_EA7F,
    MVNS_W_ASR_PROPERTIES
);
logic_s1_w_2op_spec!(
    MVNS_W_ROR,
    "MVNS.W ROR (Thumb-32, T1 shifted, S=1)",
    0x0030_EA7F,
    MVNS_W_ROR_PROPERTIES
);
logic_s1_w_3op_spec!(
    ORNS_W_LSR,
    "ORNS.W LSR (Thumb-32, T2 shifted, S=1)",
    0x0010_EA70,
    ORNS_W_LSR_PROPERTIES
);
logic_s1_w_3op_spec!(
    ORNS_W_ASR,
    "ORNS.W ASR (Thumb-32, T2 shifted, S=1)",
    0x0020_EA70,
    ORNS_W_ASR_PROPERTIES
);
logic_s1_w_3op_spec!(
    ORNS_W_ROR,
    "ORNS.W ROR (Thumb-32, T2 shifted, S=1)",
    0x0030_EA70,
    ORNS_W_ROR_PROPERTIES
);

// ===========================================================================
// S=0 shift-by-32 family — {OP}.W Rd, Rn, Rm, LSR/ASR #32
//
// In the shifted-register encoding, imm5 == 0 with type = LSR/ASR encodes a
// shift amount of 32 (ARMv8-M DecodeImmShift): LSR #32 yields 0, ASR #32
// yields the sign fill (0 or 0xFFFF_FFFF). The S=0 specs above exclude
// imm5 = 0 from their domains, leaving these special encodings as the last
// structural DataProcReg gap (manifest: "S=0 LSR/ASR #32"). imm5 = 0 is
// baked into the bases here, so each spec claims exactly the shift-32 row.
// (The S=1 forms are LSRS/ASRS.W #32 alias territory — already covered by
// the S=1 shifted specs' imm5=0 exclusion accounting.)
// ===========================================================================

/// LSR #32: every bit shifted out.
fn lsr32(_x: u32) -> u32 {
    0
}

/// ASR #32: sign-bit fill.
fn asr32(x: u32) -> u32 {
    (((x as i32) >> 31) as u32) as u32
}

const S0_SHIFT32_FIELDS: &[OperandField] = &[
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

const S0_SHIFT32_MVN_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 24, width: 4 }],
    },
    OperandField {
        name: "Rm",
        bits: &[BitRange { lsb: 16, width: 4 }],
    },
];

const S0_SHIFT32_OPERANDS: &[OperandDef] = &[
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

const S0_SHIFT32_C_OPERANDS: &[OperandDef] = &[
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

const S0_SHIFT32_MVN_OPERANDS: &[OperandDef] = &[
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

fn setup_s0_shift32(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    state.reg.write_reg(ops[1] as u8, ops[3] as u32);
    state.reg.write_reg(ops[2] as u8, ops[4] as u32);
}

fn setup_s0_shift32_c(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    state.reg.write_reg(ops[1] as u8, ops[3] as u32);
    state.reg.write_reg(ops[2] as u8, ops[4] as u32);
    state.reg.apsr.c = ops[5] != 0;
}

fn setup_s0_shift32_mvn(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    state.reg.write_reg(ops[1] as u8, ops[2] as u32);
}

fn prop_s0_shift32_mvn_rm_unchanged(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rm = ops[1] as u8;
    if rm != rd && pre.reg.read_reg(rm) != post.reg.read_reg(rm) {
        return Err(PropFailure::new("Rm changed (not aliased to Rd)"));
    }
    Ok(())
}

/// Generate one S=0 shift-32 spec: result prop fn + property list + spec.
/// `$combine` is `fn(&CpuState /*pre*/, u32 /*Rn val*/, u32 /*shifted Rm*/)
/// -> u32` (Rn val is 0 for the MVN form, which has no Rn).
macro_rules! s0_shift32_spec {
    ($name:ident, $display:expr, $base:expr, $fields:ident, $operands:ident,
     $setup:ident, $unchanged:ident, $props:ident, $prop_fn:ident,
     $prop_desc:expr, $shift:ident, $combine:expr) => {
        fn $prop_fn(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
            let rd = ops[0] as u8;
            let rn_val = if $operands.len() >= 5 {
                pre.reg.read_reg(ops[1] as u8)
            } else {
                0
            };
            let rm_idx = if $operands.len() >= 5 { 2 } else { 1 };
            let shifted = $shift(pre.reg.read_reg(ops[rm_idx] as u8));
            let combine: fn(&CpuState, u32, u32) -> u32 = $combine;
            let expected = combine(pre, rn_val, shifted);
            if post.reg.read_reg(rd) == expected {
                Ok(())
            } else {
                Err(PropFailure::new($prop_desc))
            }
        }

        const $props: &[Property<CpuState>] = &[
            Property {
                name: $prop_desc,
                check: PropertyCheck::Custom($prop_fn),
            },
            Property {
                name: "source registers unchanged (unless aliased to Rd)",
                check: PropertyCheck::Custom($unchanged),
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

        thumb32_spec!($name, $display, $base, $fields, $operands, $setup, $props);
    };
}

macro_rules! s0_shift32_bin {
    ($name:ident, $display:expr, $base:expr, $props:ident, $prop_fn:ident,
     $prop_desc:expr, $shift:ident, $combine:expr) => {
        s0_shift32_spec!(
            $name,
            $display,
            $base,
            S0_SHIFT32_FIELDS,
            S0_SHIFT32_OPERANDS,
            setup_s0_shift32,
            prop_add_w_lsl_rn_rm_unchanged_unless_aliased,
            $props,
            $prop_fn,
            $prop_desc,
            $shift,
            $combine
        );
    };
}

macro_rules! s0_shift32_bin_c {
    ($name:ident, $display:expr, $base:expr, $props:ident, $prop_fn:ident,
     $prop_desc:expr, $shift:ident, $combine:expr) => {
        s0_shift32_spec!(
            $name,
            $display,
            $base,
            S0_SHIFT32_FIELDS,
            S0_SHIFT32_C_OPERANDS,
            setup_s0_shift32_c,
            prop_add_w_lsl_rn_rm_unchanged_unless_aliased,
            $props,
            $prop_fn,
            $prop_desc,
            $shift,
            $combine
        );
    };
}

// --- plain binary ops (LSR #32 then ASR #32) ---

s0_shift32_bin!(
    ADD_W_LSR32,
    "ADD.W Rd, Rn, Rm, LSR #32 (Thumb-32, T3 shifted)",
    0x0010_EB00,
    ADD_W_LSR32_PROPERTIES,
    prop_add_w_lsr32,
    "Rd == Rn + LSR32(Rm)",
    lsr32,
    |_, rn, s| rn.wrapping_add(s)
);
s0_shift32_bin!(
    ADD_W_ASR32,
    "ADD.W Rd, Rn, Rm, ASR #32 (Thumb-32, T3 shifted)",
    0x0020_EB00,
    ADD_W_ASR32_PROPERTIES,
    prop_add_w_asr32,
    "Rd == Rn + ASR32(Rm)",
    asr32,
    |_, rn, s| rn.wrapping_add(s)
);
s0_shift32_bin!(
    SUB_W_LSR32,
    "SUB.W Rd, Rn, Rm, LSR #32 (Thumb-32, T2 shifted)",
    0x0010_EBA0,
    SUB_W_LSR32_PROPERTIES,
    prop_sub_w_lsr32,
    "Rd == Rn - LSR32(Rm)",
    lsr32,
    |_, rn, s| rn.wrapping_sub(s)
);
s0_shift32_bin!(
    SUB_W_ASR32,
    "SUB.W Rd, Rn, Rm, ASR #32 (Thumb-32, T2 shifted)",
    0x0020_EBA0,
    SUB_W_ASR32_PROPERTIES,
    prop_sub_w_asr32,
    "Rd == Rn - ASR32(Rm)",
    asr32,
    |_, rn, s| rn.wrapping_sub(s)
);
s0_shift32_bin!(
    AND_W_LSR32,
    "AND.W Rd, Rn, Rm, LSR #32 (Thumb-32, T2 shifted)",
    0x0010_EA00,
    AND_W_LSR32_PROPERTIES,
    prop_and_w_lsr32,
    "Rd == Rn & LSR32(Rm)",
    lsr32,
    |_, rn, s| rn & s
);
s0_shift32_bin!(
    AND_W_ASR32,
    "AND.W Rd, Rn, Rm, ASR #32 (Thumb-32, T2 shifted)",
    0x0020_EA00,
    AND_W_ASR32_PROPERTIES,
    prop_and_w_asr32,
    "Rd == Rn & ASR32(Rm)",
    asr32,
    |_, rn, s| rn & s
);
s0_shift32_bin!(
    ORR_W_LSR32,
    "ORR.W Rd, Rn, Rm, LSR #32 (Thumb-32, T2 shifted)",
    0x0010_EA40,
    ORR_W_LSR32_PROPERTIES,
    prop_orr_w_lsr32,
    "Rd == Rn | LSR32(Rm)",
    lsr32,
    |_, rn, s| rn | s
);
s0_shift32_bin!(
    ORR_W_ASR32,
    "ORR.W Rd, Rn, Rm, ASR #32 (Thumb-32, T2 shifted)",
    0x0020_EA40,
    ORR_W_ASR32_PROPERTIES,
    prop_orr_w_asr32,
    "Rd == Rn | ASR32(Rm)",
    asr32,
    |_, rn, s| rn | s
);
s0_shift32_bin!(
    EOR_W_LSR32,
    "EOR.W Rd, Rn, Rm, LSR #32 (Thumb-32, T2 shifted)",
    0x0010_EA80,
    EOR_W_LSR32_PROPERTIES,
    prop_eor_w_lsr32,
    "Rd == Rn ^ LSR32(Rm)",
    lsr32,
    |_, rn, s| rn ^ s
);
s0_shift32_bin!(
    EOR_W_ASR32,
    "EOR.W Rd, Rn, Rm, ASR #32 (Thumb-32, T2 shifted)",
    0x0020_EA80,
    EOR_W_ASR32_PROPERTIES,
    prop_eor_w_asr32,
    "Rd == Rn ^ ASR32(Rm)",
    asr32,
    |_, rn, s| rn ^ s
);
s0_shift32_bin!(
    BIC_W_LSR32,
    "BIC.W Rd, Rn, Rm, LSR #32 (Thumb-32, T2 shifted)",
    0x0010_EA20,
    BIC_W_LSR32_PROPERTIES,
    prop_bic_w_lsr32,
    "Rd == Rn & !LSR32(Rm)",
    lsr32,
    |_, rn, s| rn & !s
);
s0_shift32_bin!(
    BIC_W_ASR32,
    "BIC.W Rd, Rn, Rm, ASR #32 (Thumb-32, T2 shifted)",
    0x0020_EA20,
    BIC_W_ASR32_PROPERTIES,
    prop_bic_w_asr32,
    "Rd == Rn & !ASR32(Rm)",
    asr32,
    |_, rn, s| rn & !s
);
s0_shift32_bin!(
    ORN_W_LSR32,
    "ORN.W Rd, Rn, Rm, LSR #32 (Thumb-32, T1 shifted)",
    0x0010_EA60,
    ORN_W_LSR32_PROPERTIES,
    prop_orn_w_lsr32,
    "Rd == Rn | !LSR32(Rm)",
    lsr32,
    |_, rn, s| rn | !s
);
s0_shift32_bin!(
    ORN_W_ASR32,
    "ORN.W Rd, Rn, Rm, ASR #32 (Thumb-32, T1 shifted)",
    0x0020_EA60,
    ORN_W_ASR32_PROPERTIES,
    prop_orn_w_asr32,
    "Rd == Rn | !ASR32(Rm)",
    asr32,
    |_, rn, s| rn | !s
);

// --- carry-consuming ops ---

s0_shift32_bin_c!(
    ADC_W_LSR32,
    "ADC.W Rd, Rn, Rm, LSR #32 (Thumb-32, T2 shifted)",
    0x0010_EB40,
    ADC_W_LSR32_PROPERTIES,
    prop_adc_w_lsr32,
    "Rd == Rn + LSR32(Rm) + C",
    lsr32,
    |pre, rn, s| rn.wrapping_add(s).wrapping_add(pre.reg.apsr.c as u32)
);
s0_shift32_bin_c!(
    ADC_W_ASR32,
    "ADC.W Rd, Rn, Rm, ASR #32 (Thumb-32, T2 shifted)",
    0x0020_EB40,
    ADC_W_ASR32_PROPERTIES,
    prop_adc_w_asr32,
    "Rd == Rn + ASR32(Rm) + C",
    asr32,
    |pre, rn, s| rn.wrapping_add(s).wrapping_add(pre.reg.apsr.c as u32)
);
s0_shift32_bin_c!(
    SBC_W_LSR32,
    "SBC.W Rd, Rn, Rm, LSR #32 (Thumb-32, T2 shifted)",
    0x0010_EB60,
    SBC_W_LSR32_PROPERTIES,
    prop_sbc_w_lsr32,
    "Rd == Rn - LSR32(Rm) - !C",
    lsr32,
    |pre, rn, s| rn.wrapping_sub(s).wrapping_sub(1 - pre.reg.apsr.c as u32)
);
s0_shift32_bin_c!(
    SBC_W_ASR32,
    "SBC.W Rd, Rn, Rm, ASR #32 (Thumb-32, T2 shifted)",
    0x0020_EB60,
    SBC_W_ASR32_PROPERTIES,
    prop_sbc_w_asr32,
    "Rd == Rn - ASR32(Rm) - !C",
    asr32,
    |pre, rn, s| rn.wrapping_sub(s).wrapping_sub(1 - pre.reg.apsr.c as u32)
);
s0_shift32_bin_c!(
    RSB_W_LSR32,
    "RSB.W Rd, Rn, Rm, LSR #32 (Thumb-32, T1 shifted)",
    0x0010_EBC0,
    RSB_W_LSR32_PROPERTIES,
    prop_rsb_w_lsr32,
    "Rd == LSR32(Rm) - Rn",
    lsr32,
    |_, rn, s| s.wrapping_sub(rn)
);
s0_shift32_bin_c!(
    RSB_W_ASR32,
    "RSB.W Rd, Rn, Rm, ASR #32 (Thumb-32, T1 shifted)",
    0x0020_EBC0,
    RSB_W_ASR32_PROPERTIES,
    prop_rsb_w_asr32,
    "Rd == ASR32(Rm) - Rn",
    asr32,
    |_, rn, s| s.wrapping_sub(rn)
);

// --- MVN (unary, Rn=15 baked) ---

s0_shift32_spec!(
    MVN_W_LSR32,
    "MVN.W Rd, Rm, LSR #32 (Thumb-32, T2 shifted)",
    0x0010_EA6F,
    S0_SHIFT32_MVN_FIELDS,
    S0_SHIFT32_MVN_OPERANDS,
    setup_s0_shift32_mvn,
    prop_s0_shift32_mvn_rm_unchanged,
    MVN_W_LSR32_PROPERTIES,
    prop_mvn_w_lsr32,
    "Rd == !LSR32(Rm)",
    lsr32,
    |_, _rn, s| !s
);
s0_shift32_spec!(
    MVN_W_ASR32,
    "MVN.W Rd, Rm, ASR #32 (Thumb-32, T2 shifted)",
    0x0020_EA6F,
    S0_SHIFT32_MVN_FIELDS,
    S0_SHIFT32_MVN_OPERANDS,
    setup_s0_shift32_mvn,
    prop_s0_shift32_mvn_rm_unchanged,
    MVN_W_ASR32_PROPERTIES,
    prop_mvn_w_asr32,
    "Rd == !ASR32(Rm)",
    asr32,
    |_, _rn, s| !s
);

/// Matcher wiring for this family. Co-located with the spec consts so a
/// new spec without a `MatchEntry` is visible in the same diff (S-D1;
/// a missing wiring once hid a 2.06M-word decoder-only gap).
pub const THUMB32_DATAPROC_SHIFTED_MATCH_ENTRIES: &[MatchEntry<CpuState>] = &[
    match_entry(&ADD_W_LSR32),
    match_entry(&ADD_W_ASR32),
    match_entry(&SUB_W_LSR32),
    match_entry(&SUB_W_ASR32),
    match_entry(&AND_W_LSR32),
    match_entry(&AND_W_ASR32),
    match_entry(&ORR_W_LSR32),
    match_entry(&ORR_W_ASR32),
    match_entry(&EOR_W_LSR32),
    match_entry(&EOR_W_ASR32),
    match_entry(&BIC_W_LSR32),
    match_entry(&BIC_W_ASR32),
    match_entry(&ORN_W_LSR32),
    match_entry(&ORN_W_ASR32),
    match_entry(&ADC_W_LSR32),
    match_entry(&ADC_W_ASR32),
    match_entry(&SBC_W_LSR32),
    match_entry(&SBC_W_ASR32),
    match_entry(&RSB_W_LSR32),
    match_entry(&RSB_W_ASR32),
    match_entry(&MVN_W_LSR32),
    match_entry(&MVN_W_ASR32),
    match_entry(&ADD_W_LSL),
    match_entry(&SUB_W_LSL),
    match_entry(&AND_W_LSL),
    match_entry(&ORR_W_LSL),
    match_entry(&EOR_W_LSL),
    match_entry(&BIC_W_LSL),
    match_entry(&ADC_W_LSL),
    match_entry(&SBC_W_LSL),
    match_entry(&RSB_W_LSL),
    match_entry(&MVN_W_LSL),
    match_entry(&ORN_W_LSL),
    match_entry(&CMP_W_LSL),
    match_entry(&CMN_W_LSL),
    match_entry(&TST_W_LSL),
    match_entry(&TEQ_W_LSL),
    match_entry(&ADDS_W_LSL),
    match_entry(&SUBS_W_LSL),
    match_entry(&ANDS_W_LSL),
    match_entry(&ORRS_W_LSL),
    match_entry(&EORS_W_LSL),
    match_entry(&BICS_W_LSL),
    match_entry(&ADCS_W_LSL),
    match_entry(&SBCS_W_LSL),
    match_entry(&RSBS_W_LSL),
    match_entry(&MVNS_W_LSL),
    match_entry(&ORNS_W_LSL),
    match_entry(&ADD_W_LSR),
    match_entry(&ADD_W_ASR),
    match_entry(&ADD_W_ROR),
    match_entry(&SUB_W_LSR),
    match_entry(&SUB_W_ASR),
    match_entry(&SUB_W_ROR),
    match_entry(&AND_W_LSR),
    match_entry(&AND_W_ASR),
    match_entry(&AND_W_ROR),
    match_entry(&ORR_W_LSR),
    match_entry(&ORR_W_ASR),
    match_entry(&ORR_W_ROR),
    match_entry(&EOR_W_LSR),
    match_entry(&EOR_W_ASR),
    match_entry(&EOR_W_ROR),
    match_entry(&BIC_W_LSR),
    match_entry(&BIC_W_ASR),
    match_entry(&BIC_W_ROR),
    match_entry(&ADC_W_LSR),
    match_entry(&ADC_W_ASR),
    match_entry(&ADC_W_ROR),
    match_entry(&SBC_W_LSR),
    match_entry(&SBC_W_ASR),
    match_entry(&SBC_W_ROR),
    match_entry(&RSB_W_LSR),
    match_entry(&RSB_W_ASR),
    match_entry(&RSB_W_ROR),
    match_entry(&MVN_W_LSR),
    match_entry(&MVN_W_ASR),
    match_entry(&MVN_W_ROR),
    match_entry(&ORN_W_LSR),
    match_entry(&ORN_W_ASR),
    match_entry(&ORN_W_ROR),
    match_entry(&CMP_W_LSR),
    match_entry(&CMP_W_ASR),
    match_entry(&CMP_W_ROR),
    match_entry(&CMN_W_LSR),
    match_entry(&CMN_W_ASR),
    match_entry(&CMN_W_ROR),
    match_entry(&TST_W_LSR),
    match_entry(&TST_W_ASR),
    match_entry(&TST_W_ROR),
    match_entry(&TEQ_W_LSR),
    match_entry(&TEQ_W_ASR),
    match_entry(&TEQ_W_ROR),
    // S=1 (flag-setting) shifted-register forms with LSR/ASR/ROR. These
    // specs already exist in `isa_spec.rs` (macro-generated) and are
    // semantically proptest-verified in `isa_spec_runner.rs`, but were
    // never wired into this coverage list — so the decoder accepted them
    // while the matcher did not. Wiring closes the uniform ~213,109/op
    // S=1 LSR/ASR/ROR structural gap across all 11 binary/MVN ops
    // (≈2.1M words). The S=1 LSL form and all S=0 shift forms were
    // already covered. (See THUMB32_COVERAGE.md.)
    match_entry(&ADDS_W_LSR),
    match_entry(&ADDS_W_ASR),
    match_entry(&ADDS_W_ROR),
    match_entry(&SUBS_W_LSR),
    match_entry(&SUBS_W_ASR),
    match_entry(&SUBS_W_ROR),
    match_entry(&ADCS_W_LSR),
    match_entry(&ADCS_W_ASR),
    match_entry(&ADCS_W_ROR),
    match_entry(&SBCS_W_LSR),
    match_entry(&SBCS_W_ASR),
    match_entry(&SBCS_W_ROR),
    match_entry(&RSBS_W_LSR),
    match_entry(&RSBS_W_ASR),
    match_entry(&RSBS_W_ROR),
    match_entry(&ANDS_W_LSR),
    match_entry(&ANDS_W_ASR),
    match_entry(&ANDS_W_ROR),
    match_entry(&ORRS_W_LSR),
    match_entry(&ORRS_W_ASR),
    match_entry(&ORRS_W_ROR),
    match_entry(&EORS_W_LSR),
    match_entry(&EORS_W_ASR),
    match_entry(&EORS_W_ROR),
    match_entry(&BICS_W_LSR),
    match_entry(&BICS_W_ASR),
    match_entry(&BICS_W_ROR),
    match_entry(&ORNS_W_LSR),
    match_entry(&ORNS_W_ASR),
    match_entry(&ORNS_W_ROR),
    match_entry(&MVNS_W_LSR),
    match_entry(&MVNS_W_ASR),
    match_entry(&MVNS_W_ROR),
];
