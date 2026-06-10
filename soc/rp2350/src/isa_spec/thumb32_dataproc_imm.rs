//! Thumb-32 modified-immediate data-processing specs.
//!
//! Phase S-2 Steps 116-121 (MOV/MVN/AND/ORR/EOR/BIC/ADD/SUB/ADC/SBC/RSB/
//! TST/TEQ/CMN/CMP.W imm12 modified-immediate, S=0) and Steps 126-133
//! (rotation-case + S=1 byte-rep / rotation variants). Shared helpers live
//! in the parent module (`use super::*`).

use super::*;

// ---------------------------------------------------------------------------
// Phase S-2 Step 116 — MOV (immediate) T2 wide-form (Thumb-32, M33-only)
// ---------------------------------------------------------------------------
//
// First Thumb-32 DataProcModImm spec — exercises the
// modified-immediate (ThumbExpandImm) encoding pipeline.
//
// MOV (immediate) T2 is encoded as ORR-immediate with Rn = 15 (the
// decoder's data_proc_op_from_op4 dispatches op4=0010 with rn=15
// to MOV).
//
// Encoding (T2):
//   hw1 = 11110 i 0 op4 S Rn         (X=0 modified imm; S=0 no flags)
//   hw2 = 0 imm3 Rd imm8
//   imm12 = i : imm3 : imm8
//
// With op4 = 0010, S = 0, Rn = 15 baked: hw1 = 0xF04F.
// hw2 base = 0x0000.
// u32 base = 0x0000_F04F.
//
// Variable bits (operand layout):
//   - Rd at u32 [27:24]
//   - i at u32 bit 10        (imm12[11])
//   - imm3 at u32 [30:28]    (imm12[10:8])
//   - imm8 at u32 [23:16]    (imm12[7:0])
//
// Operand domain: imm12 in 0..=0x3FF restricts the top 2 bits to 0,
// so ThumbExpandImm uses the byte-replication pattern (4 sub-cases by
// imm12[9:8]):
//   00 → byte
//   01 → byte:0:byte:0   (= byte | (byte << 16))
//   10 → 0:byte:0:byte   (= (byte << 8) | (byte << 24))
//   11 → byte:byte:byte:byte
// In all four sub-cases carry_out = carry_in (irrelevant for S=0).
//
// Operation:
//   Rd = ThumbExpandImm(imm12)
// No flag updates. PC += 4.

const MOV_IMM_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 24, width: 4 }],
    },
    OperandField {
        name: "imm12",
        // MSB-first: imm12[11] (i) → bit 10; imm12[10:8] (imm3) → [30:28];
        // imm12[7:0] (imm8) → [23:16].
        bits: &[
            BitRange { lsb: 10, width: 1 },
            BitRange { lsb: 28, width: 3 },
            BitRange { lsb: 16, width: 8 },
        ],
    },
];

const MOV_IMM_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "imm12",
        // 0..=0x3FF restricts imm12[11:10] = 00, giving the four
        // byte-replication sub-cases of ThumbExpandImm.
        kind: OperandKind::Immediate { min: 0, max: 0x3FF },
    },
];

fn setup_mov_imm_w(_state: &mut CpuState, _bus: &mut MockBus, _ops: &[u64]) {}

#[inline]
fn thumb_expand_imm_simple(imm12: u32) -> u32 {
    // Mirrors decode::thumb_expand_imm_c for imm12[11:10] = 00 case.
    let pattern = (imm12 >> 8) & 0x03;
    let byte = imm12 & 0xFF;
    match pattern {
        0b00 => byte,
        0b01 => (byte << 16) | byte,
        0b10 => (byte << 24) | (byte << 8),
        _ => (byte << 24) | (byte << 16) | (byte << 8) | byte,
    }
}

fn prop_mov_imm_w_result(_pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let imm12 = ops[1] as u32;
    let expected = thumb_expand_imm_simple(imm12);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("MOV.W imm Rd != ThumbExpandImm(imm12)"))
    }
}

const MOV_IMM_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == ThumbExpandImm(imm12)",
        check: PropertyCheck::Custom(prop_mov_imm_w_result),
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

pub const MOV_IMM_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "MOV.W Rd, #imm12 (Thumb-32, T2 modified-immediate)",
    encoding: Encoding {
        base: 0x0000_F04F,
        width: 4,
        operand_fields: MOV_IMM_W_FIELDS,
    },
    operands: MOV_IMM_W_OPERANDS,
    setup: setup_mov_imm_w,
    execute: execute_thumb16,
    properties: MOV_IMM_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 117 — MVN.W imm12 T1 modified-immediate (M33-only)
// ---------------------------------------------------------------------------
//
// Companion to Step 116's MOV.W imm12. MVN (immediate) is encoded as
// ORN-immediate with Rn = 15 (the decoder's data_proc_op_from_op4
// dispatches op4=0011 with rn=15 to MVN).
//
// Encoding (T1):
//   hw1 = 11110 i 0 0011 0 1111  = 0xF06F   (Rn=15 baked, S=0)
//   hw2 = 0 imm3 Rd imm8
//   imm12 = i : imm3 : imm8
//
// Same imm12 operand-domain restriction as MOV_IMM_W: imm12[11:10] = 00
// so ThumbExpandImm uses the byte-replication pattern (4 sub-cases by
// imm12[9:8]) and carry_out = carry_in.
//
// Operation:
//   Rd = NOT(ThumbExpandImm(imm12))
// No flag updates. PC += 4.

const MVN_IMM_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 24, width: 4 }],
    },
    OperandField {
        name: "imm12",
        bits: &[
            BitRange { lsb: 10, width: 1 },
            BitRange { lsb: 28, width: 3 },
            BitRange { lsb: 16, width: 8 },
        ],
    },
];

const MVN_IMM_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "imm12",
        kind: OperandKind::Immediate { min: 0, max: 0x3FF },
    },
];

fn setup_mvn_imm_w(_state: &mut CpuState, _bus: &mut MockBus, _ops: &[u64]) {}

#[inline]
fn thumb_expand_imm_simple_mvn(imm12: u32) -> u32 {
    let pattern = (imm12 >> 8) & 0x03;
    let byte = imm12 & 0xFF;
    match pattern {
        0b00 => byte,
        0b01 => (byte << 16) | byte,
        0b10 => (byte << 24) | (byte << 8),
        _ => (byte << 24) | (byte << 16) | (byte << 8) | byte,
    }
}

fn prop_mvn_imm_w_result(_pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let imm12 = ops[1] as u32;
    let expected = !thumb_expand_imm_simple_mvn(imm12);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "MVN.W imm Rd != NOT(ThumbExpandImm(imm12))",
        ))
    }
}

const MVN_IMM_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == NOT(ThumbExpandImm(imm12))",
        check: PropertyCheck::Custom(prop_mvn_imm_w_result),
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

pub const MVN_IMM_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "MVN.W Rd, #imm12 (Thumb-32, T1 modified-immediate)",
    encoding: Encoding {
        base: 0x0000_F06F,
        width: 4,
        operand_fields: MVN_IMM_W_FIELDS,
    },
    operands: MVN_IMM_W_OPERANDS,
    setup: setup_mvn_imm_w,
    execute: execute_thumb16,
    properties: MVN_IMM_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 118 — AND.W / ORR.W / EOR.W imm12 modified-immediate (3 specs)
// ---------------------------------------------------------------------------
//
// Logical Thumb-32 register-with-immediate forms — companions to the
// AND/ORR/EOR.W register form (Step 95). All three follow the same
// encoding pattern as MOV.W imm (Step 116) but with a variable Rn
// operand (Rn != 15 — Rn = 15 dispatches as MOV / MVN / no-such-EOR
// per the decoder's data_proc_op_from_op4).
//
// Encoding (T1, modified-immediate, S=0, X=0):
//   hw1 = 11110 i 0 op4 0 Rn
//   hw2 = 0 imm3 Rd imm8
//   imm12 = i : imm3 : imm8
//
// op4 → mnemonic:
//   0000 → AND.W   (Rd != 15 || S=0; with S=1 && Rd=15 → TST)
//   0010 → ORR.W   (Rn != 15; Rn=15 → MOV)
//   0100 → EOR.W   (Rd != 15 || S=0; with S=1 && Rd=15 → TEQ)
//
// Bases (u32, S=0, Rn variable):
//   AND.W:  0x0000_F000
//   ORR.W:  0x0000_F040
//   EOR.W:  0x0000_F080
//
// Same imm12 operand-domain restriction as MOV_IMM_W: imm12[11:10] = 00,
// byte-replication pattern; carry_out = carry_in.
//
// Operations (S=0, no flag updates):
//   AND.W:  Rd = Rn & ThumbExpandImm(imm12)
//   ORR.W:  Rd = Rn | ThumbExpandImm(imm12)
//   EOR.W:  Rd = Rn ^ ThumbExpandImm(imm12)

const LOGIC_IMM_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 24, width: 4 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "imm12",
        bits: &[
            BitRange { lsb: 10, width: 1 },
            BitRange { lsb: 28, width: 3 },
            BitRange { lsb: 16, width: 8 },
        ],
    },
];

const LOGIC_IMM_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rn",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "imm12",
        kind: OperandKind::Immediate { min: 0, max: 0x3FF },
    },
    OperandDef {
        name: "init_Rn",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

fn setup_logic_imm_w(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as u8;
    state.reg.write_reg(rn, ops[3] as u32);
}

#[inline]
fn thumb_expand_imm_simple_logic(imm12: u32) -> u32 {
    let pattern = (imm12 >> 8) & 0x03;
    let byte = imm12 & 0xFF;
    match pattern {
        0b00 => byte,
        0b01 => (byte << 16) | byte,
        0b10 => (byte << 24) | (byte << 8),
        _ => (byte << 24) | (byte << 16) | (byte << 8) | byte,
    }
}

fn prop_and_imm_w_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let imm12 = ops[2] as u32;
    let expected = pre.reg.read_reg(rn) & thumb_expand_imm_simple_logic(imm12);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "AND.W imm Rd != Rn & ThumbExpandImm(imm12)",
        ))
    }
}

fn prop_orr_imm_w_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let imm12 = ops[2] as u32;
    let expected = pre.reg.read_reg(rn) | thumb_expand_imm_simple_logic(imm12);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "ORR.W imm Rd != Rn | ThumbExpandImm(imm12)",
        ))
    }
}

fn prop_eor_imm_w_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let imm12 = ops[2] as u32;
    let expected = pre.reg.read_reg(rn) ^ thumb_expand_imm_simple_logic(imm12);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "EOR.W imm Rd != Rn ^ ThumbExpandImm(imm12)",
        ))
    }
}

fn prop_logic_imm_w_rn_unchanged_unless_aliased(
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
            "logic.W imm must not modify Rn (Rd != Rn)",
        ))
    }
}

const AND_IMM_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn & ThumbExpandImm(imm12)",
        check: PropertyCheck::Custom(prop_and_imm_w_result),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_logic_imm_w_rn_unchanged_unless_aliased),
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

const ORR_IMM_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn | ThumbExpandImm(imm12)",
        check: PropertyCheck::Custom(prop_orr_imm_w_result),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_logic_imm_w_rn_unchanged_unless_aliased),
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

const EOR_IMM_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn ^ ThumbExpandImm(imm12)",
        check: PropertyCheck::Custom(prop_eor_imm_w_result),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_logic_imm_w_rn_unchanged_unless_aliased),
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

pub const AND_IMM_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "AND.W Rd, Rn, #imm12 (Thumb-32, T1 modified-immediate)",
    encoding: Encoding {
        base: 0x0000_F000,
        width: 4,
        operand_fields: LOGIC_IMM_W_FIELDS,
    },
    operands: LOGIC_IMM_W_OPERANDS,
    setup: setup_logic_imm_w,
    execute: execute_thumb16,
    properties: AND_IMM_W_PROPERTIES,
};

pub const ORR_IMM_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "ORR.W Rd, Rn, #imm12 (Thumb-32, T1 modified-immediate)",
    encoding: Encoding {
        base: 0x0000_F040,
        width: 4,
        operand_fields: LOGIC_IMM_W_FIELDS,
    },
    operands: LOGIC_IMM_W_OPERANDS,
    setup: setup_logic_imm_w,
    execute: execute_thumb16,
    properties: ORR_IMM_W_PROPERTIES,
};

pub const EOR_IMM_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "EOR.W Rd, Rn, #imm12 (Thumb-32, T1 modified-immediate)",
    encoding: Encoding {
        base: 0x0000_F080,
        width: 4,
        operand_fields: LOGIC_IMM_W_FIELDS,
    },
    operands: LOGIC_IMM_W_OPERANDS,
    setup: setup_logic_imm_w,
    execute: execute_thumb16,
    properties: EOR_IMM_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 119 — BIC.W / ADD.W / SUB.W imm12 modified-immediate (3 specs)
// ---------------------------------------------------------------------------
//
// Three more Thumb-32 modified-immediate forms — completes the logic
// family (BIC.W) and extends to arithmetic (ADD.W, SUB.W). Same
// encoding shape as MOV/MVN/AND/ORR/EOR.W imm: hw1[15:11]=11110,
// bit 9 = 0 (X=0 modified-imm), op4 in bits 8:5, S in bit 4, Rn in
// bits 3:0; hw2 = 0:imm3:Rd:imm8.
//
// op4 → mnemonic:
//   0001 → BIC.W   (Rd = Rn AND NOT(imm))
//   1000 → ADD.W   (Rd = Rn + imm; with Rd=15 && S=1 → CMN)
//   1101 → SUB.W   (Rd = Rn - imm; with Rd=15 && S=1 → CMP)
//
// Bases (u32, S=0, Rn variable):
//   BIC.W imm12: 0x0000_F020
//   ADD.W imm12: 0x0000_F100
//   SUB.W imm12: 0x0000_F1A0
//
// Same imm12 operand-domain restriction as MOV/MVN/AND/ORR/EOR.W imm
// (imm12[11:10] = 00, byte-replication patterns; rotation sub-cases
// deferred).
//
// Operations (S=0, no flag updates):
//   BIC.W:  Rd = Rn & !ThumbExpandImm(imm12)
//   ADD.W:  Rd = Rn + ThumbExpandImm(imm12)  (wrapping)
//   SUB.W:  Rd = Rn - ThumbExpandImm(imm12)  (wrapping)

const ARITH_IMM_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 24, width: 4 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "imm12",
        bits: &[
            BitRange { lsb: 10, width: 1 },
            BitRange { lsb: 28, width: 3 },
            BitRange { lsb: 16, width: 8 },
        ],
    },
];

const ARITH_IMM_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rn",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "imm12",
        kind: OperandKind::Immediate { min: 0, max: 0x3FF },
    },
    OperandDef {
        name: "init_Rn",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

fn setup_arith_imm_w(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as u8;
    state.reg.write_reg(rn, ops[3] as u32);
}

#[inline]
fn thumb_expand_imm_simple_arith(imm12: u32) -> u32 {
    let pattern = (imm12 >> 8) & 0x03;
    let byte = imm12 & 0xFF;
    match pattern {
        0b00 => byte,
        0b01 => (byte << 16) | byte,
        0b10 => (byte << 24) | (byte << 8),
        _ => (byte << 24) | (byte << 16) | (byte << 8) | byte,
    }
}

fn prop_bic_imm_w_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let imm12 = ops[2] as u32;
    let expected = pre.reg.read_reg(rn) & !thumb_expand_imm_simple_arith(imm12);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "BIC.W imm Rd != Rn & !ThumbExpandImm(imm12)",
        ))
    }
}

fn prop_add_imm_w_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let imm12 = ops[2] as u32;
    let expected = pre
        .reg
        .read_reg(rn)
        .wrapping_add(thumb_expand_imm_simple_arith(imm12));
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "ADD.W imm Rd != Rn + ThumbExpandImm(imm12)",
        ))
    }
}

fn prop_sub_imm_w_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let imm12 = ops[2] as u32;
    let expected = pre
        .reg
        .read_reg(rn)
        .wrapping_sub(thumb_expand_imm_simple_arith(imm12));
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "SUB.W imm Rd != Rn - ThumbExpandImm(imm12)",
        ))
    }
}

fn prop_arith_imm_w_rn_unchanged_unless_aliased(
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
            "BIC/ADD/SUB.W imm must not modify Rn (Rd != Rn)",
        ))
    }
}

const BIC_IMM_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn & !ThumbExpandImm(imm12)",
        check: PropertyCheck::Custom(prop_bic_imm_w_result),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_arith_imm_w_rn_unchanged_unless_aliased),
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

const ADD_IMM_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn + ThumbExpandImm(imm12) (wrapping)",
        check: PropertyCheck::Custom(prop_add_imm_w_result),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_arith_imm_w_rn_unchanged_unless_aliased),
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

const SUB_IMM_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn - ThumbExpandImm(imm12) (wrapping)",
        check: PropertyCheck::Custom(prop_sub_imm_w_result),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_arith_imm_w_rn_unchanged_unless_aliased),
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

pub const BIC_IMM_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "BIC.W Rd, Rn, #imm12 (Thumb-32, T1 modified-immediate)",
    encoding: Encoding {
        base: 0x0000_F020,
        width: 4,
        operand_fields: ARITH_IMM_W_FIELDS,
    },
    operands: ARITH_IMM_W_OPERANDS,
    setup: setup_arith_imm_w,
    execute: execute_thumb16,
    properties: BIC_IMM_W_PROPERTIES,
};

pub const ADD_IMM_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "ADD.W Rd, Rn, #imm12 (Thumb-32, T3 modified-immediate)",
    encoding: Encoding {
        base: 0x0000_F100,
        width: 4,
        operand_fields: ARITH_IMM_W_FIELDS,
    },
    operands: ARITH_IMM_W_OPERANDS,
    setup: setup_arith_imm_w,
    execute: execute_thumb16,
    properties: ADD_IMM_W_PROPERTIES,
};

pub const SUB_IMM_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "SUB.W Rd, Rn, #imm12 (Thumb-32, T3 modified-immediate)",
    encoding: Encoding {
        base: 0x0000_F1A0,
        width: 4,
        operand_fields: ARITH_IMM_W_FIELDS,
    },
    operands: ARITH_IMM_W_OPERANDS,
    setup: setup_arith_imm_w,
    execute: execute_thumb16,
    properties: SUB_IMM_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 120 — ADC/SBC/RSB.W imm12 modified-immediate (3 specs)
// ---------------------------------------------------------------------------
//
// Carry-aware and reversed arithmetic Thumb-32 modified-immediate
// forms — completing the arithmetic family alongside ADD/SUB.W imm.
//
// op4 → mnemonic:
//   1010 → ADC.W   (Rd = AddWithCarry(Rn, imm, pre.C))
//   1011 → SBC.W   (Rd = AddWithCarry(Rn, !imm, pre.C))
//   1110 → RSB.W   (Rd = AddWithCarry(!Rn, imm, true) = imm - Rn)
//
// Bases (u32, S=0, Rn variable):
//   ADC.W imm12: 0x0000_F140
//   SBC.W imm12: 0x0000_F160
//   RSB.W imm12: 0x0000_F1C0
//
// Same imm12 operand-domain restriction as the rest of the
// modified-imm family (imm12[11:10] = 00, byte-replication patterns).
//
// ADC/SBC depend on pre.APSR.C, so init_C env operand toggles carry
// polarity; RSB has fixed carry_in = true regardless of pre.C.

const ADC_SBC_RSB_IMM_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 24, width: 4 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "imm12",
        bits: &[
            BitRange { lsb: 10, width: 1 },
            BitRange { lsb: 28, width: 3 },
            BitRange { lsb: 16, width: 8 },
        ],
    },
];

const ADC_SBC_RSB_IMM_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rn",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "imm12",
        kind: OperandKind::Immediate { min: 0, max: 0x3FF },
    },
    OperandDef {
        name: "init_Rn",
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

fn setup_adc_sbc_rsb_imm_w(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as u8;
    state.reg.write_reg(rn, ops[3] as u32);
    state.reg.apsr.c = ops[4] != 0;
}

#[inline]
fn thumb_expand_imm_simple_arith2(imm12: u32) -> u32 {
    let pattern = (imm12 >> 8) & 0x03;
    let byte = imm12 & 0xFF;
    match pattern {
        0b00 => byte,
        0b01 => (byte << 16) | byte,
        0b10 => (byte << 24) | (byte << 8),
        _ => (byte << 24) | (byte << 16) | (byte << 8) | byte,
    }
}

fn prop_adc_imm_w_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let imm = thumb_expand_imm_simple_arith2(ops[2] as u32);
    let (expected, _, _) = add_with_carry_u32(pre.reg.read_reg(rn), imm, pre.reg.apsr.c);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "ADC.W imm Rd != AddWithCarry(Rn, ThumbExpandImm(imm12), pre.C)",
        ))
    }
}

fn prop_sbc_imm_w_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let imm = thumb_expand_imm_simple_arith2(ops[2] as u32);
    let (expected, _, _) = add_with_carry_u32(pre.reg.read_reg(rn), !imm, pre.reg.apsr.c);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "SBC.W imm Rd != AddWithCarry(Rn, !ThumbExpandImm(imm12), pre.C)",
        ))
    }
}

fn prop_rsb_imm_w_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let imm = thumb_expand_imm_simple_arith2(ops[2] as u32);
    let expected = imm.wrapping_sub(pre.reg.read_reg(rn));
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "RSB.W imm Rd != ThumbExpandImm(imm12) - Rn",
        ))
    }
}

fn prop_adc_sbc_rsb_imm_w_rn_unchanged_unless_aliased(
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
            "ADC/SBC/RSB.W imm must not modify Rn (Rd != Rn)",
        ))
    }
}

const ADC_IMM_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == AddWithCarry(Rn, imm, pre.C)",
        check: PropertyCheck::Custom(prop_adc_imm_w_result),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_adc_sbc_rsb_imm_w_rn_unchanged_unless_aliased),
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

const SBC_IMM_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == AddWithCarry(Rn, !imm, pre.C)",
        check: PropertyCheck::Custom(prop_sbc_imm_w_result),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_adc_sbc_rsb_imm_w_rn_unchanged_unless_aliased),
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

const RSB_IMM_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == imm - Rn (wrapping)",
        check: PropertyCheck::Custom(prop_rsb_imm_w_result),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_adc_sbc_rsb_imm_w_rn_unchanged_unless_aliased),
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

pub const ADC_IMM_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "ADC.W Rd, Rn, #imm12 (Thumb-32, T1 modified-immediate)",
    encoding: Encoding {
        base: 0x0000_F140,
        width: 4,
        operand_fields: ADC_SBC_RSB_IMM_W_FIELDS,
    },
    operands: ADC_SBC_RSB_IMM_W_OPERANDS,
    setup: setup_adc_sbc_rsb_imm_w,
    execute: execute_thumb16,
    properties: ADC_IMM_W_PROPERTIES,
};

pub const SBC_IMM_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "SBC.W Rd, Rn, #imm12 (Thumb-32, T1 modified-immediate)",
    encoding: Encoding {
        base: 0x0000_F160,
        width: 4,
        operand_fields: ADC_SBC_RSB_IMM_W_FIELDS,
    },
    operands: ADC_SBC_RSB_IMM_W_OPERANDS,
    setup: setup_adc_sbc_rsb_imm_w,
    execute: execute_thumb16,
    properties: SBC_IMM_W_PROPERTIES,
};

pub const RSB_IMM_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "RSB.W Rd, Rn, #imm12 (Thumb-32, T2 modified-immediate)",
    encoding: Encoding {
        base: 0x0000_F1C0,
        width: 4,
        operand_fields: ADC_SBC_RSB_IMM_W_FIELDS,
    },
    operands: ADC_SBC_RSB_IMM_W_OPERANDS,
    setup: setup_adc_sbc_rsb_imm_w,
    execute: execute_thumb16,
    properties: RSB_IMM_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 121 — TST/TEQ/CMN/CMP.W imm12 modified-immediate (4 specs)
// ---------------------------------------------------------------------------
//
// Flag-only compare Thumb-32 modified-immediate forms — Rd = 15
// dispatches as TST/TEQ/CMN/CMP for op4 = 0000/0100/1000/1101 with
// S = 1.
//
// op4 → mnemonic:
//   0000 → TST.W   (result = Rn & imm; NZC update, V unchanged)
//   0100 → TEQ.W   (result = Rn ^ imm; NZC update, V unchanged)
//   1000 → CMN.W   (NZCV from AddWithCarry(Rn, imm, false))
//   1101 → CMP.W   (NZCV from AddWithCarry(Rn, !imm, true))
//
// Bases (u32, S=1, Rd=15 baked in hw2[11:8] = 1111):
//   TST.W imm12: 0x0F00_F010
//   TEQ.W imm12: 0x0F00_F090
//   CMN.W imm12: 0x0F00_F110
//   CMP.W imm12: 0x0F00_F1B0
//
// Same imm12 operand-domain restriction as the rest of the modified-imm
// family (imm12[11:10] = 00, byte-replication patterns). For TST/TEQ
// with top2=0, ThumbExpandImm carry_out = carry_in = pre.C, so the
// C flag is preserved.

const COMPARE_IMM_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "imm12",
        bits: &[
            BitRange { lsb: 10, width: 1 },
            BitRange { lsb: 28, width: 3 },
            BitRange { lsb: 16, width: 8 },
        ],
    },
];

const COMPARE_IMM_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rn",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "imm12",
        kind: OperandKind::Immediate { min: 0, max: 0x3FF },
    },
    OperandDef {
        name: "init_Rn",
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

fn setup_compare_imm_w(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[0] as u8;
    state.reg.write_reg(rn, ops[2] as u32);
    state.reg.apsr.c = ops[3] != 0;
}

#[inline]
fn thumb_expand_imm_simple_cmp(imm12: u32) -> u32 {
    let pattern = (imm12 >> 8) & 0x03;
    let byte = imm12 & 0xFF;
    match pattern {
        0b00 => byte,
        0b01 => (byte << 16) | byte,
        0b10 => (byte << 24) | (byte << 8),
        _ => (byte << 24) | (byte << 16) | (byte << 8) | byte,
    }
}

fn prop_tst_imm_w_n(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as u8;
    let imm = thumb_expand_imm_simple_cmp(ops[1] as u32);
    let result = pre.reg.read_reg(rn) & imm;
    if post.reg.apsr.n == ((result >> 31) != 0) {
        Ok(())
    } else {
        Err(PropFailure::new("TST.W imm N != bit31(Rn & imm)"))
    }
}

fn prop_tst_imm_w_z(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as u8;
    let imm = thumb_expand_imm_simple_cmp(ops[1] as u32);
    let result = pre.reg.read_reg(rn) & imm;
    if post.reg.apsr.z == (result == 0) {
        Ok(())
    } else {
        Err(PropFailure::new("TST.W imm Z != (Rn & imm == 0)"))
    }
}

fn prop_teq_imm_w_n(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as u8;
    let imm = thumb_expand_imm_simple_cmp(ops[1] as u32);
    let result = pre.reg.read_reg(rn) ^ imm;
    if post.reg.apsr.n == ((result >> 31) != 0) {
        Ok(())
    } else {
        Err(PropFailure::new("TEQ.W imm N != bit31(Rn ^ imm)"))
    }
}

fn prop_teq_imm_w_z(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as u8;
    let imm = thumb_expand_imm_simple_cmp(ops[1] as u32);
    let result = pre.reg.read_reg(rn) ^ imm;
    if post.reg.apsr.z == (result == 0) {
        Ok(())
    } else {
        Err(PropFailure::new("TEQ.W imm Z != (Rn ^ imm == 0)"))
    }
}

fn prop_tst_teq_imm_w_c_preserved(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if post.reg.apsr.c == pre.reg.apsr.c {
        Ok(())
    } else {
        Err(PropFailure::new(
            "TST/TEQ.W imm C != pre.C (top2=0 ThumbExpandImm preserves C)",
        ))
    }
}

fn prop_cmn_imm_w_nzcv(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as u8;
    let imm = thumb_expand_imm_simple_cmp(ops[1] as u32);
    let (r, c, v) = add_with_carry_u32(pre.reg.read_reg(rn), imm, false);
    let exp_n = (r >> 31) != 0;
    let exp_z = r == 0;
    if post.reg.apsr.n != exp_n
        || post.reg.apsr.z != exp_z
        || post.reg.apsr.c != c
        || post.reg.apsr.v != v
    {
        return Err(PropFailure::new(
            "CMN.W imm NZCV != AddWithCarry(Rn, imm, false)",
        ));
    }
    Ok(())
}

fn prop_cmp_imm_w_nzcv(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as u8;
    let imm = thumb_expand_imm_simple_cmp(ops[1] as u32);
    let (r, c, v) = add_with_carry_u32(pre.reg.read_reg(rn), !imm, true);
    let exp_n = (r >> 31) != 0;
    let exp_z = r == 0;
    if post.reg.apsr.n != exp_n
        || post.reg.apsr.z != exp_z
        || post.reg.apsr.c != c
        || post.reg.apsr.v != v
    {
        return Err(PropFailure::new(
            "CMP.W imm NZCV != AddWithCarry(Rn, !imm, true)",
        ));
    }
    Ok(())
}

const TST_IMM_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "N == bit31(Rn & imm)",
        check: PropertyCheck::Custom(prop_tst_imm_w_n),
    },
    Property {
        name: "Z == (Rn & imm == 0)",
        check: PropertyCheck::Custom(prop_tst_imm_w_z),
    },
    Property {
        name: "C preserved",
        check: PropertyCheck::Custom(prop_tst_teq_imm_w_c_preserved),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const TEQ_IMM_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "N == bit31(Rn ^ imm)",
        check: PropertyCheck::Custom(prop_teq_imm_w_n),
    },
    Property {
        name: "Z == (Rn ^ imm == 0)",
        check: PropertyCheck::Custom(prop_teq_imm_w_z),
    },
    Property {
        name: "C preserved",
        check: PropertyCheck::Custom(prop_tst_teq_imm_w_c_preserved),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const CMN_IMM_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "NZCV == AddWithCarry(Rn, imm, false)",
        check: PropertyCheck::Custom(prop_cmn_imm_w_nzcv),
    },
    Property {
        name: "Rn unchanged (flag-only op)",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const CMP_IMM_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "NZCV == AddWithCarry(Rn, !imm, true)",
        check: PropertyCheck::Custom(prop_cmp_imm_w_nzcv),
    },
    Property {
        name: "Rn unchanged (flag-only op)",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const TST_IMM_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "TST.W Rn, #imm12 (Thumb-32, T1 modified-immediate)",
    encoding: Encoding {
        base: 0x0F00_F010,
        width: 4,
        operand_fields: COMPARE_IMM_W_FIELDS,
    },
    operands: COMPARE_IMM_W_OPERANDS,
    setup: setup_compare_imm_w,
    execute: execute_thumb16,
    properties: TST_IMM_W_PROPERTIES,
};

pub const TEQ_IMM_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "TEQ.W Rn, #imm12 (Thumb-32, T1 modified-immediate)",
    encoding: Encoding {
        base: 0x0F00_F090,
        width: 4,
        operand_fields: COMPARE_IMM_W_FIELDS,
    },
    operands: COMPARE_IMM_W_OPERANDS,
    setup: setup_compare_imm_w,
    execute: execute_thumb16,
    properties: TEQ_IMM_W_PROPERTIES,
};

pub const CMN_IMM_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "CMN.W Rn, #imm12 (Thumb-32, T1 modified-immediate)",
    encoding: Encoding {
        base: 0x0F00_F110,
        width: 4,
        operand_fields: COMPARE_IMM_W_FIELDS,
    },
    operands: COMPARE_IMM_W_OPERANDS,
    setup: setup_compare_imm_w,
    execute: execute_thumb16,
    properties: CMN_IMM_W_PROPERTIES,
};

pub const CMP_IMM_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "CMP.W Rn, #imm12 (Thumb-32, T2 modified-immediate)",
    encoding: Encoding {
        base: 0x0F00_F1B0,
        width: 4,
        operand_fields: COMPARE_IMM_W_FIELDS,
    },
    operands: COMPARE_IMM_W_OPERANDS,
    setup: setup_compare_imm_w,
    execute: execute_thumb16,
    properties: CMP_IMM_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 126 — MOV.W imm12 rotation case (1 spec)
// ---------------------------------------------------------------------------
//
// Companion to MOV_IMM_W (Step 116) covering the second branch of
// ThumbExpandImm — imm12[11:10] != 00 — where the immediate is the
// 8-bit value `1:imm12[6:0]` rotated right by `imm12[11:7]`.
//
// Same encoding as MOV_IMM_W (T2, op4=0010, S=0, Rn=15), only the
// operand domain differs:
//   imm12 in 0x400..=0xFFF (so imm12[11:10] != 00).
//
// shift_n = UInt(imm12[11:7])
// unrotated = 0x80 | imm12[6:0]   (bit 7 implicitly set)
// result    = ROR(unrotated, shift_n)
// (S=0 → C, N, Z, V unchanged.)

const MOV_IMM_W_ROT_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 24, width: 4 }],
    },
    OperandField {
        name: "imm12",
        bits: &[
            BitRange { lsb: 10, width: 1 },
            BitRange { lsb: 28, width: 3 },
            BitRange { lsb: 16, width: 8 },
        ],
    },
];

const MOV_IMM_W_ROT_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "imm12",
        // 0x400..=0xFFF restricts imm12[11:10] != 00, selecting the
        // ROR(0x80 | imm12[6:0], imm12[11:7]) branch of ThumbExpandImm.
        kind: OperandKind::Immediate {
            min: 0x400,
            max: 0xFFF,
        },
    },
];

fn setup_mov_imm_w_rot(_state: &mut CpuState, _bus: &mut MockBus, _ops: &[u64]) {}

#[inline]
fn thumb_expand_imm_rot(imm12: u32) -> u32 {
    let unrotated = 0x80 | (imm12 & 0x7F);
    let shift_n = (imm12 >> 7) & 0x1F;
    unrotated.rotate_right(shift_n)
}

fn prop_mov_imm_w_rot_result(
    _pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let imm12 = ops[1] as u32;
    let expected = thumb_expand_imm_rot(imm12);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "MOV.W imm (rot) Rd != ROR(0x80|imm12[6:0], imm12[11:7])",
        ))
    }
}

const MOV_IMM_W_ROT_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == ROR(0x80 | imm12[6:0], imm12[11:7])",
        check: PropertyCheck::Custom(prop_mov_imm_w_rot_result),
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

pub const MOV_IMM_W_ROT: InstructionSpec<CpuState> = InstructionSpec {
    name: "MOV.W Rd, #imm12 (Thumb-32, T2 modified-imm rotation case)",
    encoding: Encoding {
        base: 0x0000_F04F,
        width: 4,
        operand_fields: MOV_IMM_W_ROT_FIELDS,
    },
    operands: MOV_IMM_W_ROT_OPERANDS,
    setup: setup_mov_imm_w_rot,
    execute: execute_thumb16,
    properties: MOV_IMM_W_ROT_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 127 — MVN/AND/ORR/EOR.W imm12 rotation case (4 specs)
// ---------------------------------------------------------------------------
//
// Companions to the byte-replication forms (Steps 117-118) covering the
// rotation branch of ThumbExpandImm — imm12[11:10] != 00 — for the
// logic family.
//
// All four share the existing field/operand layout with the base
// specs; only the imm12 domain (0x400..=0xFFF) and the expected-value
// computation differ.
//
//   value = ROR(0x80 | imm12[6:0], imm12[11:7])
//
//   MVN.W: Rd = !value                         (base 0x0000_F06F, Rn=15 baked)
//   AND.W: Rd = Rn & value                     (base 0x0000_F000)
//   ORR.W: Rd = Rn | value                     (base 0x0000_F040)
//   EOR.W: Rd = Rn ^ value                     (base 0x0000_F080)
//
// S=0 → no flag updates. PC += 4.

#[inline]
fn thumb_expand_imm_rot_logic(imm12: u32) -> u32 {
    let unrotated = 0x80 | (imm12 & 0x7F);
    let shift_n = (imm12 >> 7) & 0x1F;
    unrotated.rotate_right(shift_n)
}

// ===== MVN.W imm12 rotation case =====

const MVN_IMM_W_ROT_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 24, width: 4 }],
    },
    OperandField {
        name: "imm12",
        bits: &[
            BitRange { lsb: 10, width: 1 },
            BitRange { lsb: 28, width: 3 },
            BitRange { lsb: 16, width: 8 },
        ],
    },
];

const MVN_IMM_W_ROT_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "imm12",
        kind: OperandKind::Immediate {
            min: 0x400,
            max: 0xFFF,
        },
    },
];

fn setup_mvn_imm_w_rot(_state: &mut CpuState, _bus: &mut MockBus, _ops: &[u64]) {}

fn prop_mvn_imm_w_rot_result(
    _pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let imm12 = ops[1] as u32;
    let expected = !thumb_expand_imm_rot_logic(imm12);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "MVN.W imm (rot) Rd != !ROR(0x80|imm12[6:0], imm12[11:7])",
        ))
    }
}

const MVN_IMM_W_ROT_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == !ROR(0x80 | imm12[6:0], imm12[11:7])",
        check: PropertyCheck::Custom(prop_mvn_imm_w_rot_result),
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

pub const MVN_IMM_W_ROT: InstructionSpec<CpuState> = InstructionSpec {
    name: "MVN.W Rd, #imm12 (Thumb-32, T1 modified-imm rotation case)",
    encoding: Encoding {
        base: 0x0000_F06F,
        width: 4,
        operand_fields: MVN_IMM_W_ROT_FIELDS,
    },
    operands: MVN_IMM_W_ROT_OPERANDS,
    setup: setup_mvn_imm_w_rot,
    execute: execute_thumb16,
    properties: MVN_IMM_W_ROT_PROPERTIES,
};

// ===== AND/ORR/EOR.W imm12 rotation case =====

const LOGIC_IMM_W_ROT_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 24, width: 4 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "imm12",
        bits: &[
            BitRange { lsb: 10, width: 1 },
            BitRange { lsb: 28, width: 3 },
            BitRange { lsb: 16, width: 8 },
        ],
    },
];

const LOGIC_IMM_W_ROT_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rn",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "imm12",
        kind: OperandKind::Immediate {
            min: 0x400,
            max: 0xFFF,
        },
    },
    OperandDef {
        name: "init_Rn",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

fn setup_logic_imm_w_rot(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as u8;
    state.reg.write_reg(rn, ops[3] as u32);
}

fn prop_and_imm_w_rot_result(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let imm12 = ops[2] as u32;
    let expected = pre.reg.read_reg(rn) & thumb_expand_imm_rot_logic(imm12);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("AND.W imm (rot) Rd != Rn & ROR(value)"))
    }
}

fn prop_orr_imm_w_rot_result(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let imm12 = ops[2] as u32;
    let expected = pre.reg.read_reg(rn) | thumb_expand_imm_rot_logic(imm12);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("ORR.W imm (rot) Rd != Rn | ROR(value)"))
    }
}

fn prop_eor_imm_w_rot_result(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let imm12 = ops[2] as u32;
    let expected = pre.reg.read_reg(rn) ^ thumb_expand_imm_rot_logic(imm12);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("EOR.W imm (rot) Rd != Rn ^ ROR(value)"))
    }
}

fn prop_logic_imm_w_rot_rn_unchanged_unless_aliased(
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
            "logic.W imm (rot) must not modify Rn (Rd != Rn)",
        ))
    }
}

const AND_IMM_W_ROT_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn & ROR(0x80 | imm12[6:0], imm12[11:7])",
        check: PropertyCheck::Custom(prop_and_imm_w_rot_result),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_logic_imm_w_rot_rn_unchanged_unless_aliased),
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

const ORR_IMM_W_ROT_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn | ROR(0x80 | imm12[6:0], imm12[11:7])",
        check: PropertyCheck::Custom(prop_orr_imm_w_rot_result),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_logic_imm_w_rot_rn_unchanged_unless_aliased),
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

const EOR_IMM_W_ROT_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn ^ ROR(0x80 | imm12[6:0], imm12[11:7])",
        check: PropertyCheck::Custom(prop_eor_imm_w_rot_result),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_logic_imm_w_rot_rn_unchanged_unless_aliased),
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

pub const AND_IMM_W_ROT: InstructionSpec<CpuState> = InstructionSpec {
    name: "AND.W Rd, Rn, #imm12 (Thumb-32, T1 modified-imm rotation case)",
    encoding: Encoding {
        base: 0x0000_F000,
        width: 4,
        operand_fields: LOGIC_IMM_W_ROT_FIELDS,
    },
    operands: LOGIC_IMM_W_ROT_OPERANDS,
    setup: setup_logic_imm_w_rot,
    execute: execute_thumb16,
    properties: AND_IMM_W_ROT_PROPERTIES,
};

pub const ORR_IMM_W_ROT: InstructionSpec<CpuState> = InstructionSpec {
    name: "ORR.W Rd, Rn, #imm12 (Thumb-32, T1 modified-imm rotation case)",
    encoding: Encoding {
        base: 0x0000_F040,
        width: 4,
        operand_fields: LOGIC_IMM_W_ROT_FIELDS,
    },
    operands: LOGIC_IMM_W_ROT_OPERANDS,
    setup: setup_logic_imm_w_rot,
    execute: execute_thumb16,
    properties: ORR_IMM_W_ROT_PROPERTIES,
};

pub const EOR_IMM_W_ROT: InstructionSpec<CpuState> = InstructionSpec {
    name: "EOR.W Rd, Rn, #imm12 (Thumb-32, T1 modified-imm rotation case)",
    encoding: Encoding {
        base: 0x0000_F080,
        width: 4,
        operand_fields: LOGIC_IMM_W_ROT_FIELDS,
    },
    operands: LOGIC_IMM_W_ROT_OPERANDS,
    setup: setup_logic_imm_w_rot,
    execute: execute_thumb16,
    properties: EOR_IMM_W_ROT_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 128 — BIC/ADD/SUB/ADC/SBC/RSB.W imm12 rotation case (6 specs)
// ---------------------------------------------------------------------------
//
// Rotation-branch (imm12[11:10] != 00) companions to the byte-replication
// forms (Steps 119-120) for the arithmetic / carry-aware family. Same
// encoding bases; only the imm12 domain (0x400..=0xFFF) and the expected
// computation differ.
//
//   value = ROR(0x80 | imm12[6:0], imm12[11:7])
//
//   BIC.W: Rd = Rn & !value                base 0x0000_F020
//   ADD.W: Rd = Rn + value                 base 0x0000_F100
//   SUB.W: Rd = Rn - value                 base 0x0000_F1A0
//   ADC.W: Rd = AddWithCarry(Rn, value, pre.C)  base 0x0000_F140
//   SBC.W: Rd = AddWithCarry(Rn, !value, pre.C) base 0x0000_F160
//   RSB.W: Rd = value - Rn                 base 0x0000_F1C0
//
// S=0 → no flag updates. PC += 4.

#[inline]
fn thumb_expand_imm_rot_arith(imm12: u32) -> u32 {
    let unrotated = 0x80 | (imm12 & 0x7F);
    let shift_n = (imm12 >> 7) & 0x1F;
    unrotated.rotate_right(shift_n)
}

// ===== BIC/ADD/SUB.W (no carry dep) =====

const ARITH_IMM_W_ROT_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 24, width: 4 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "imm12",
        bits: &[
            BitRange { lsb: 10, width: 1 },
            BitRange { lsb: 28, width: 3 },
            BitRange { lsb: 16, width: 8 },
        ],
    },
];

const ARITH_IMM_W_ROT_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rn",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "imm12",
        kind: OperandKind::Immediate {
            min: 0x400,
            max: 0xFFF,
        },
    },
    OperandDef {
        name: "init_Rn",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

fn setup_arith_imm_w_rot(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as u8;
    state.reg.write_reg(rn, ops[3] as u32);
}

fn prop_bic_imm_w_rot_result(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let imm12 = ops[2] as u32;
    let expected = pre.reg.read_reg(rn) & !thumb_expand_imm_rot_arith(imm12);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("BIC.W imm (rot) Rd != Rn & !ROR(value)"))
    }
}

fn prop_add_imm_w_rot_result(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let imm12 = ops[2] as u32;
    let expected = pre
        .reg
        .read_reg(rn)
        .wrapping_add(thumb_expand_imm_rot_arith(imm12));
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("ADD.W imm (rot) Rd != Rn + ROR(value)"))
    }
}

fn prop_sub_imm_w_rot_result(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let imm12 = ops[2] as u32;
    let expected = pre
        .reg
        .read_reg(rn)
        .wrapping_sub(thumb_expand_imm_rot_arith(imm12));
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("SUB.W imm (rot) Rd != Rn - ROR(value)"))
    }
}

fn prop_arith_imm_w_rot_rn_unchanged_unless_aliased(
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
            "BIC/ADD/SUB.W imm (rot) must not modify Rn (Rd != Rn)",
        ))
    }
}

const BIC_IMM_W_ROT_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn & !ROR(0x80|imm12[6:0], imm12[11:7])",
        check: PropertyCheck::Custom(prop_bic_imm_w_rot_result),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_arith_imm_w_rot_rn_unchanged_unless_aliased),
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

const ADD_IMM_W_ROT_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn + ROR(0x80|imm12[6:0], imm12[11:7])",
        check: PropertyCheck::Custom(prop_add_imm_w_rot_result),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_arith_imm_w_rot_rn_unchanged_unless_aliased),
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

const SUB_IMM_W_ROT_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn - ROR(0x80|imm12[6:0], imm12[11:7])",
        check: PropertyCheck::Custom(prop_sub_imm_w_rot_result),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_arith_imm_w_rot_rn_unchanged_unless_aliased),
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

pub const BIC_IMM_W_ROT: InstructionSpec<CpuState> = InstructionSpec {
    name: "BIC.W Rd, Rn, #imm12 (Thumb-32, T1 modified-imm rotation case)",
    encoding: Encoding {
        base: 0x0000_F020,
        width: 4,
        operand_fields: ARITH_IMM_W_ROT_FIELDS,
    },
    operands: ARITH_IMM_W_ROT_OPERANDS,
    setup: setup_arith_imm_w_rot,
    execute: execute_thumb16,
    properties: BIC_IMM_W_ROT_PROPERTIES,
};

pub const ADD_IMM_W_ROT: InstructionSpec<CpuState> = InstructionSpec {
    name: "ADD.W Rd, Rn, #imm12 (Thumb-32, T3 modified-imm rotation case)",
    encoding: Encoding {
        base: 0x0000_F100,
        width: 4,
        operand_fields: ARITH_IMM_W_ROT_FIELDS,
    },
    operands: ARITH_IMM_W_ROT_OPERANDS,
    setup: setup_arith_imm_w_rot,
    execute: execute_thumb16,
    properties: ADD_IMM_W_ROT_PROPERTIES,
};

pub const SUB_IMM_W_ROT: InstructionSpec<CpuState> = InstructionSpec {
    name: "SUB.W Rd, Rn, #imm12 (Thumb-32, T3 modified-imm rotation case)",
    encoding: Encoding {
        base: 0x0000_F1A0,
        width: 4,
        operand_fields: ARITH_IMM_W_ROT_FIELDS,
    },
    operands: ARITH_IMM_W_ROT_OPERANDS,
    setup: setup_arith_imm_w_rot,
    execute: execute_thumb16,
    properties: SUB_IMM_W_ROT_PROPERTIES,
};

// ===== ADC/SBC/RSB.W (carry-aware / reversed) =====

const ADC_SBC_RSB_IMM_W_ROT_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rn",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "imm12",
        kind: OperandKind::Immediate {
            min: 0x400,
            max: 0xFFF,
        },
    },
    OperandDef {
        name: "init_Rn",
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

fn setup_adc_sbc_rsb_imm_w_rot(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as u8;
    state.reg.write_reg(rn, ops[3] as u32);
    state.reg.apsr.c = ops[4] != 0;
}

fn prop_adc_imm_w_rot_result(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let imm12 = ops[2] as u32;
    let value = thumb_expand_imm_rot_arith(imm12);
    let (expected, _, _) = add_with_carry_u32(pre.reg.read_reg(rn), value, pre.reg.apsr.c);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "ADC.W imm (rot) Rd != AddWithCarry(Rn, ROR(value), pre.C)",
        ))
    }
}

fn prop_sbc_imm_w_rot_result(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let imm12 = ops[2] as u32;
    let value = thumb_expand_imm_rot_arith(imm12);
    let (expected, _, _) = add_with_carry_u32(pre.reg.read_reg(rn), !value, pre.reg.apsr.c);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "SBC.W imm (rot) Rd != AddWithCarry(Rn, !ROR(value), pre.C)",
        ))
    }
}

fn prop_rsb_imm_w_rot_result(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let imm12 = ops[2] as u32;
    let value = thumb_expand_imm_rot_arith(imm12);
    let expected = value.wrapping_sub(pre.reg.read_reg(rn));
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("RSB.W imm (rot) Rd != ROR(value) - Rn"))
    }
}

fn prop_adc_sbc_rsb_imm_w_rot_rn_unchanged_unless_aliased(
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
            "ADC/SBC/RSB.W imm (rot) must not modify Rn (Rd != Rn)",
        ))
    }
}

const ADC_IMM_W_ROT_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == AddWithCarry(Rn, ROR(value), pre.C)",
        check: PropertyCheck::Custom(prop_adc_imm_w_rot_result),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_adc_sbc_rsb_imm_w_rot_rn_unchanged_unless_aliased),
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

const SBC_IMM_W_ROT_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == AddWithCarry(Rn, !ROR(value), pre.C)",
        check: PropertyCheck::Custom(prop_sbc_imm_w_rot_result),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_adc_sbc_rsb_imm_w_rot_rn_unchanged_unless_aliased),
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

const RSB_IMM_W_ROT_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == ROR(value) - Rn (wrapping)",
        check: PropertyCheck::Custom(prop_rsb_imm_w_rot_result),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_adc_sbc_rsb_imm_w_rot_rn_unchanged_unless_aliased),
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

pub const ADC_IMM_W_ROT: InstructionSpec<CpuState> = InstructionSpec {
    name: "ADC.W Rd, Rn, #imm12 (Thumb-32, T1 modified-imm rotation case)",
    encoding: Encoding {
        base: 0x0000_F140,
        width: 4,
        operand_fields: ARITH_IMM_W_ROT_FIELDS,
    },
    operands: ADC_SBC_RSB_IMM_W_ROT_OPERANDS,
    setup: setup_adc_sbc_rsb_imm_w_rot,
    execute: execute_thumb16,
    properties: ADC_IMM_W_ROT_PROPERTIES,
};

pub const SBC_IMM_W_ROT: InstructionSpec<CpuState> = InstructionSpec {
    name: "SBC.W Rd, Rn, #imm12 (Thumb-32, T1 modified-imm rotation case)",
    encoding: Encoding {
        base: 0x0000_F160,
        width: 4,
        operand_fields: ARITH_IMM_W_ROT_FIELDS,
    },
    operands: ADC_SBC_RSB_IMM_W_ROT_OPERANDS,
    setup: setup_adc_sbc_rsb_imm_w_rot,
    execute: execute_thumb16,
    properties: SBC_IMM_W_ROT_PROPERTIES,
};

pub const RSB_IMM_W_ROT: InstructionSpec<CpuState> = InstructionSpec {
    name: "RSB.W Rd, Rn, #imm12 (Thumb-32, T2 modified-imm rotation case)",
    encoding: Encoding {
        base: 0x0000_F1C0,
        width: 4,
        operand_fields: ARITH_IMM_W_ROT_FIELDS,
    },
    operands: ADC_SBC_RSB_IMM_W_ROT_OPERANDS,
    setup: setup_adc_sbc_rsb_imm_w_rot,
    execute: execute_thumb16,
    properties: RSB_IMM_W_ROT_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 129 — TST/TEQ/CMN/CMP.W imm12 rotation case (4 specs)
// ---------------------------------------------------------------------------
//
// Rotation-branch (imm12[11:10] != 00) companions to Step 121's
// flag-only modified-immediate compares with Rd=15 and S=1 baked in.
//
//   value = ROR(0x80 | imm12[6:0], imm12[11:7])
//
// op4 → mnemonic:
//   0000 → TST.W   (NZ from Rn & value; C = value[31] from ThumbExpandImm)
//   0100 → TEQ.W   (NZ from Rn ^ value; C = value[31] from ThumbExpandImm)
//   1000 → CMN.W   (NZCV from AddWithCarry(Rn, value, false))
//   1101 → CMP.W   (NZCV from AddWithCarry(Rn, !value, true))
//
// Bases (u32, S=1, Rd=15 baked in hw2[11:8] = 1111):
//   TST.W: 0x0F00_F010
//   TEQ.W: 0x0F00_F090
//   CMN.W: 0x0F00_F110
//   CMP.W: 0x0F00_F1B0
//
// Differences from the byte-replication forms (Step 121):
//   - imm12 domain is 0x400..=0xFFF (rotation branch)
//   - For TST/TEQ, C is no longer preserved: ThumbExpandImm in the
//     rotation branch sets carry_out = result[31], which the S=1 flag
//     update routes into APSR.C.
//   - V is still unchanged for TST/TEQ.

#[inline]
fn thumb_expand_imm_rot_compare(imm12: u32) -> u32 {
    let unrotated = 0x80 | (imm12 & 0x7F);
    let shift_n = (imm12 >> 7) & 0x1F;
    unrotated.rotate_right(shift_n)
}

const COMPARE_IMM_W_ROT_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "imm12",
        bits: &[
            BitRange { lsb: 10, width: 1 },
            BitRange { lsb: 28, width: 3 },
            BitRange { lsb: 16, width: 8 },
        ],
    },
];

const COMPARE_IMM_W_ROT_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rn",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "imm12",
        kind: OperandKind::Immediate {
            min: 0x400,
            max: 0xFFF,
        },
    },
    OperandDef {
        name: "init_Rn",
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

fn setup_compare_imm_w_rot(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[0] as u8;
    state.reg.write_reg(rn, ops[2] as u32);
    state.reg.apsr.c = ops[3] != 0;
}

fn prop_tst_imm_w_rot_n(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as u8;
    let value = thumb_expand_imm_rot_compare(ops[1] as u32);
    let result = pre.reg.read_reg(rn) & value;
    if post.reg.apsr.n == ((result >> 31) != 0) {
        Ok(())
    } else {
        Err(PropFailure::new("TST.W imm (rot) N != bit31(Rn & value)"))
    }
}

fn prop_tst_imm_w_rot_z(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as u8;
    let value = thumb_expand_imm_rot_compare(ops[1] as u32);
    let result = pre.reg.read_reg(rn) & value;
    if post.reg.apsr.z == (result == 0) {
        Ok(())
    } else {
        Err(PropFailure::new("TST.W imm (rot) Z != (Rn & value == 0)"))
    }
}

fn prop_teq_imm_w_rot_n(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as u8;
    let value = thumb_expand_imm_rot_compare(ops[1] as u32);
    let result = pre.reg.read_reg(rn) ^ value;
    if post.reg.apsr.n == ((result >> 31) != 0) {
        Ok(())
    } else {
        Err(PropFailure::new("TEQ.W imm (rot) N != bit31(Rn ^ value)"))
    }
}

fn prop_teq_imm_w_rot_z(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as u8;
    let value = thumb_expand_imm_rot_compare(ops[1] as u32);
    let result = pre.reg.read_reg(rn) ^ value;
    if post.reg.apsr.z == (result == 0) {
        Ok(())
    } else {
        Err(PropFailure::new("TEQ.W imm (rot) Z != (Rn ^ value == 0)"))
    }
}

fn prop_tst_teq_imm_w_rot_c(
    _pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let value = thumb_expand_imm_rot_compare(ops[1] as u32);
    let expected = (value >> 31) != 0;
    if post.reg.apsr.c == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "TST/TEQ.W imm (rot) C != ThumbExpandImm carry_out (= value[31])",
        ))
    }
}

fn prop_cmn_imm_w_rot_nzcv(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rn = ops[0] as u8;
    let value = thumb_expand_imm_rot_compare(ops[1] as u32);
    let (r, c, v) = add_with_carry_u32(pre.reg.read_reg(rn), value, false);
    let exp_n = (r >> 31) != 0;
    let exp_z = r == 0;
    if post.reg.apsr.n != exp_n
        || post.reg.apsr.z != exp_z
        || post.reg.apsr.c != c
        || post.reg.apsr.v != v
    {
        return Err(PropFailure::new(
            "CMN.W imm (rot) NZCV != AddWithCarry(Rn, value, false)",
        ));
    }
    Ok(())
}

fn prop_cmp_imm_w_rot_nzcv(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rn = ops[0] as u8;
    let value = thumb_expand_imm_rot_compare(ops[1] as u32);
    let (r, c, v) = add_with_carry_u32(pre.reg.read_reg(rn), !value, true);
    let exp_n = (r >> 31) != 0;
    let exp_z = r == 0;
    if post.reg.apsr.n != exp_n
        || post.reg.apsr.z != exp_z
        || post.reg.apsr.c != c
        || post.reg.apsr.v != v
    {
        return Err(PropFailure::new(
            "CMP.W imm (rot) NZCV != AddWithCarry(Rn, !value, true)",
        ));
    }
    Ok(())
}

const TST_IMM_W_ROT_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "N == bit31(Rn & ROR(value))",
        check: PropertyCheck::Custom(prop_tst_imm_w_rot_n),
    },
    Property {
        name: "Z == (Rn & ROR(value) == 0)",
        check: PropertyCheck::Custom(prop_tst_imm_w_rot_z),
    },
    Property {
        name: "C == ROR(value)[31]",
        check: PropertyCheck::Custom(prop_tst_teq_imm_w_rot_c),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const TEQ_IMM_W_ROT_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "N == bit31(Rn ^ ROR(value))",
        check: PropertyCheck::Custom(prop_teq_imm_w_rot_n),
    },
    Property {
        name: "Z == (Rn ^ ROR(value) == 0)",
        check: PropertyCheck::Custom(prop_teq_imm_w_rot_z),
    },
    Property {
        name: "C == ROR(value)[31]",
        check: PropertyCheck::Custom(prop_tst_teq_imm_w_rot_c),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const CMN_IMM_W_ROT_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "NZCV == AddWithCarry(Rn, ROR(value), false)",
        check: PropertyCheck::Custom(prop_cmn_imm_w_rot_nzcv),
    },
    Property {
        name: "Rn unchanged (flag-only op)",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const CMP_IMM_W_ROT_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "NZCV == AddWithCarry(Rn, !ROR(value), true)",
        check: PropertyCheck::Custom(prop_cmp_imm_w_rot_nzcv),
    },
    Property {
        name: "Rn unchanged (flag-only op)",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const TST_IMM_W_ROT: InstructionSpec<CpuState> = InstructionSpec {
    name: "TST.W Rn, #imm12 (Thumb-32, T1 modified-imm rotation case)",
    encoding: Encoding {
        base: 0x0F00_F010,
        width: 4,
        operand_fields: COMPARE_IMM_W_ROT_FIELDS,
    },
    operands: COMPARE_IMM_W_ROT_OPERANDS,
    setup: setup_compare_imm_w_rot,
    execute: execute_thumb16,
    properties: TST_IMM_W_ROT_PROPERTIES,
};

pub const TEQ_IMM_W_ROT: InstructionSpec<CpuState> = InstructionSpec {
    name: "TEQ.W Rn, #imm12 (Thumb-32, T1 modified-imm rotation case)",
    encoding: Encoding {
        base: 0x0F00_F090,
        width: 4,
        operand_fields: COMPARE_IMM_W_ROT_FIELDS,
    },
    operands: COMPARE_IMM_W_ROT_OPERANDS,
    setup: setup_compare_imm_w_rot,
    execute: execute_thumb16,
    properties: TEQ_IMM_W_ROT_PROPERTIES,
};

pub const CMN_IMM_W_ROT: InstructionSpec<CpuState> = InstructionSpec {
    name: "CMN.W Rn, #imm12 (Thumb-32, T1 modified-imm rotation case)",
    encoding: Encoding {
        base: 0x0F00_F110,
        width: 4,
        operand_fields: COMPARE_IMM_W_ROT_FIELDS,
    },
    operands: COMPARE_IMM_W_ROT_OPERANDS,
    setup: setup_compare_imm_w_rot,
    execute: execute_thumb16,
    properties: CMN_IMM_W_ROT_PROPERTIES,
};

pub const CMP_IMM_W_ROT: InstructionSpec<CpuState> = InstructionSpec {
    name: "CMP.W Rn, #imm12 (Thumb-32, T2 modified-imm rotation case)",
    encoding: Encoding {
        base: 0x0F00_F1B0,
        width: 4,
        operand_fields: COMPARE_IMM_W_ROT_FIELDS,
    },
    operands: COMPARE_IMM_W_ROT_OPERANDS,
    setup: setup_compare_imm_w_rot,
    execute: execute_thumb16,
    properties: CMP_IMM_W_ROT_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 130 — MOVS/MVNS/ANDS/ORRS/EORS/BICS.W imm12 S=1 byte-rep (6 specs)
// ---------------------------------------------------------------------------
//
// Flag-updating (S=1) logic family modified-immediate. Same byte-
// replication imm12 domain as Step 116-119 (imm12 in 0..=0x3FF), but
// hw1 bit 4 = 1 routes the result through APSR flag updates.
//
// op4 → mnemonic (S=1):
//   0010 → MOVS.W   Rn=15 baked, base 0x0000_F05F
//   0011 → MVNS.W   Rn=15 baked, base 0x0000_F07F
//   0000 → ANDS.W   Rd != 15 (Rd=15 → TST); base 0x0000_F010
//   0010 → ORRS.W   Rn != 15 (Rn=15 → MOVS); base 0x0000_F050
//   0100 → EORS.W   Rd != 15 (Rd=15 → TEQ); base 0x0000_F090
//   0001 → BICS.W   base 0x0000_F030
//
// Operand framework forces Rd in 0..=12 (Register {max:12}), so
// ANDS/EORS never dispatch to TST/TEQ. Likewise ORRS' Rn is variable
// 0..=12 so it never dispatches to MOVS.
//
// Flag updates (top2=00 byte-rep branch):
//   N = bit31(result)
//   Z = (result == 0)
//   C unchanged (ThumbExpandImm carry_out = carry_in = pre.C)
//   V unchanged
//
// imm12 in 0..=0x3FF gives 4 byte-replication sub-cases; thumb_expand_imm
// helper reused locally.

#[inline]
fn thumb_expand_imm_byterep(imm12: u32) -> u32 {
    let pattern = (imm12 >> 8) & 0x03;
    let byte = imm12 & 0xFF;
    match pattern {
        0b00 => byte,
        0b01 => (byte << 16) | byte,
        0b10 => (byte << 24) | (byte << 8),
        _ => (byte << 24) | (byte << 16) | (byte << 8) | byte,
    }
}

// ===== MOVS.W / MVNS.W (Rn=15 baked) =====

const MOV_MVN_S_IMM_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 24, width: 4 }],
    },
    OperandField {
        name: "imm12",
        bits: &[
            BitRange { lsb: 10, width: 1 },
            BitRange { lsb: 28, width: 3 },
            BitRange { lsb: 16, width: 8 },
        ],
    },
];

const MOV_MVN_S_IMM_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "imm12",
        kind: OperandKind::Immediate { min: 0, max: 0x3FF },
    },
    OperandDef {
        name: "init_C",
        kind: OperandKind::Immediate { min: 0, max: 1 },
    },
];

fn setup_mov_mvn_s_imm_w(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    state.reg.apsr.c = ops[2] != 0;
}

fn prop_movs_imm_w_result(
    _pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let imm12 = ops[1] as u32;
    if post.reg.read_reg(rd) == thumb_expand_imm_byterep(imm12) {
        Ok(())
    } else {
        Err(PropFailure::new("MOVS.W imm Rd != ThumbExpandImm(imm12)"))
    }
}

fn prop_mvns_imm_w_result(
    _pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let imm12 = ops[1] as u32;
    if post.reg.read_reg(rd) == !thumb_expand_imm_byterep(imm12) {
        Ok(())
    } else {
        Err(PropFailure::new("MVNS.W imm Rd != !ThumbExpandImm(imm12)"))
    }
}

fn prop_movs_imm_w_n(_pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let imm12 = ops[1] as u32;
    let result = thumb_expand_imm_byterep(imm12);
    if post.reg.apsr.n == ((result >> 31) != 0) {
        Ok(())
    } else {
        Err(PropFailure::new("MOVS.W imm N != bit31(result)"))
    }
}

fn prop_movs_imm_w_z(_pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let imm12 = ops[1] as u32;
    let result = thumb_expand_imm_byterep(imm12);
    if post.reg.apsr.z == (result == 0) {
        Ok(())
    } else {
        Err(PropFailure::new("MOVS.W imm Z != (result == 0)"))
    }
}

fn prop_mvns_imm_w_n(_pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let imm12 = ops[1] as u32;
    let result = !thumb_expand_imm_byterep(imm12);
    if post.reg.apsr.n == ((result >> 31) != 0) {
        Ok(())
    } else {
        Err(PropFailure::new("MVNS.W imm N != bit31(!result)"))
    }
}

fn prop_mvns_imm_w_z(_pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let imm12 = ops[1] as u32;
    let result = !thumb_expand_imm_byterep(imm12);
    if post.reg.apsr.z == (result == 0) {
        Ok(())
    } else {
        Err(PropFailure::new("MVNS.W imm Z != (!result == 0)"))
    }
}

const MOVS_IMM_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == ThumbExpandImm(imm12)",
        check: PropertyCheck::Custom(prop_movs_imm_w_result),
    },
    Property {
        name: "N == bit31(result)",
        check: PropertyCheck::Custom(prop_movs_imm_w_n),
    },
    Property {
        name: "Z == (result == 0)",
        check: PropertyCheck::Custom(prop_movs_imm_w_z),
    },
    Property {
        name: "C unchanged (top2=00 ThumbExpandImm preserves C)",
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

const MVNS_IMM_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == !ThumbExpandImm(imm12)",
        check: PropertyCheck::Custom(prop_mvns_imm_w_result),
    },
    Property {
        name: "N == bit31(!result)",
        check: PropertyCheck::Custom(prop_mvns_imm_w_n),
    },
    Property {
        name: "Z == (!result == 0)",
        check: PropertyCheck::Custom(prop_mvns_imm_w_z),
    },
    Property {
        name: "C unchanged (top2=00 ThumbExpandImm preserves C)",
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

pub const MOVS_IMM_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "MOVS.W Rd, #imm12 (Thumb-32, T2 modified-immediate, S=1)",
    encoding: Encoding {
        base: 0x0000_F05F,
        width: 4,
        operand_fields: MOV_MVN_S_IMM_W_FIELDS,
    },
    operands: MOV_MVN_S_IMM_W_OPERANDS,
    setup: setup_mov_mvn_s_imm_w,
    execute: execute_thumb16,
    properties: MOVS_IMM_W_PROPERTIES,
};

pub const MVNS_IMM_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "MVNS.W Rd, #imm12 (Thumb-32, T1 modified-immediate, S=1)",
    encoding: Encoding {
        base: 0x0000_F07F,
        width: 4,
        operand_fields: MOV_MVN_S_IMM_W_FIELDS,
    },
    operands: MOV_MVN_S_IMM_W_OPERANDS,
    setup: setup_mov_mvn_s_imm_w,
    execute: execute_thumb16,
    properties: MVNS_IMM_W_PROPERTIES,
};

// ===== ANDS/ORRS/EORS/BICS.W (Rn variable) =====

const LOGIC_S_IMM_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 24, width: 4 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "imm12",
        bits: &[
            BitRange { lsb: 10, width: 1 },
            BitRange { lsb: 28, width: 3 },
            BitRange { lsb: 16, width: 8 },
        ],
    },
];

const LOGIC_S_IMM_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rn",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "imm12",
        kind: OperandKind::Immediate { min: 0, max: 0x3FF },
    },
    OperandDef {
        name: "init_Rn",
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

fn setup_logic_s_imm_w(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as u8;
    state.reg.write_reg(rn, ops[3] as u32);
    state.reg.apsr.c = ops[4] != 0;
}

#[inline]
fn logic_s_imm_w_compute(op_kind: u8, rn_val: u32, value: u32) -> u32 {
    match op_kind {
        0 => rn_val & value,  // AND
        1 => rn_val | value,  // ORR
        2 => rn_val ^ value,  // EOR
        3 => rn_val & !value, // BIC
        4 => rn_val | !value, // ORN
        _ => 0,
    }
}

fn prop_ands_imm_w_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let value = thumb_expand_imm_byterep(ops[2] as u32);
    let expected = logic_s_imm_w_compute(0, pre.reg.read_reg(rn), value);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "ANDS.W imm Rd != Rn & ThumbExpandImm(imm12)",
        ))
    }
}

fn prop_orrs_imm_w_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let value = thumb_expand_imm_byterep(ops[2] as u32);
    let expected = logic_s_imm_w_compute(1, pre.reg.read_reg(rn), value);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "ORRS.W imm Rd != Rn | ThumbExpandImm(imm12)",
        ))
    }
}

fn prop_eors_imm_w_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let value = thumb_expand_imm_byterep(ops[2] as u32);
    let expected = logic_s_imm_w_compute(2, pre.reg.read_reg(rn), value);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "EORS.W imm Rd != Rn ^ ThumbExpandImm(imm12)",
        ))
    }
}

fn prop_bics_imm_w_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let value = thumb_expand_imm_byterep(ops[2] as u32);
    let expected = logic_s_imm_w_compute(3, pre.reg.read_reg(rn), value);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "BICS.W imm Rd != Rn & !ThumbExpandImm(imm12)",
        ))
    }
}

fn prop_logic_s_imm_w_n(
    op_kind: u8,
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rn = ops[1] as u8;
    let value = thumb_expand_imm_byterep(ops[2] as u32);
    let result = logic_s_imm_w_compute(op_kind, pre.reg.read_reg(rn), value);
    if post.reg.apsr.n == ((result >> 31) != 0) {
        Ok(())
    } else {
        Err(PropFailure::new("logic S-form imm N != bit31(result)"))
    }
}

fn prop_logic_s_imm_w_z(
    op_kind: u8,
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rn = ops[1] as u8;
    let value = thumb_expand_imm_byterep(ops[2] as u32);
    let result = logic_s_imm_w_compute(op_kind, pre.reg.read_reg(rn), value);
    if post.reg.apsr.z == (result == 0) {
        Ok(())
    } else {
        Err(PropFailure::new("logic S-form imm Z != (result == 0)"))
    }
}

fn prop_ands_imm_w_n(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
    prop_logic_s_imm_w_n(0, p, q, o)
}
fn prop_ands_imm_w_z(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
    prop_logic_s_imm_w_z(0, p, q, o)
}
fn prop_orrs_imm_w_n(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
    prop_logic_s_imm_w_n(1, p, q, o)
}
fn prop_orrs_imm_w_z(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
    prop_logic_s_imm_w_z(1, p, q, o)
}
fn prop_eors_imm_w_n(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
    prop_logic_s_imm_w_n(2, p, q, o)
}
fn prop_eors_imm_w_z(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
    prop_logic_s_imm_w_z(2, p, q, o)
}
fn prop_bics_imm_w_n(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
    prop_logic_s_imm_w_n(3, p, q, o)
}
fn prop_bics_imm_w_z(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
    prop_logic_s_imm_w_z(3, p, q, o)
}

fn prop_logic_s_imm_w_rn_unchanged_unless_aliased(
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
            "logic S-form imm must not modify Rn (Rd != Rn)",
        ))
    }
}

const ANDS_IMM_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn & ThumbExpandImm(imm12)",
        check: PropertyCheck::Custom(prop_ands_imm_w_result),
    },
    Property {
        name: "N == bit31(result)",
        check: PropertyCheck::Custom(prop_ands_imm_w_n),
    },
    Property {
        name: "Z == (result == 0)",
        check: PropertyCheck::Custom(prop_ands_imm_w_z),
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
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_logic_s_imm_w_rn_unchanged_unless_aliased),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const ORRS_IMM_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn | ThumbExpandImm(imm12)",
        check: PropertyCheck::Custom(prop_orrs_imm_w_result),
    },
    Property {
        name: "N == bit31(result)",
        check: PropertyCheck::Custom(prop_orrs_imm_w_n),
    },
    Property {
        name: "Z == (result == 0)",
        check: PropertyCheck::Custom(prop_orrs_imm_w_z),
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
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_logic_s_imm_w_rn_unchanged_unless_aliased),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const EORS_IMM_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn ^ ThumbExpandImm(imm12)",
        check: PropertyCheck::Custom(prop_eors_imm_w_result),
    },
    Property {
        name: "N == bit31(result)",
        check: PropertyCheck::Custom(prop_eors_imm_w_n),
    },
    Property {
        name: "Z == (result == 0)",
        check: PropertyCheck::Custom(prop_eors_imm_w_z),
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
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_logic_s_imm_w_rn_unchanged_unless_aliased),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const BICS_IMM_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn & !ThumbExpandImm(imm12)",
        check: PropertyCheck::Custom(prop_bics_imm_w_result),
    },
    Property {
        name: "N == bit31(result)",
        check: PropertyCheck::Custom(prop_bics_imm_w_n),
    },
    Property {
        name: "Z == (result == 0)",
        check: PropertyCheck::Custom(prop_bics_imm_w_z),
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
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_logic_s_imm_w_rn_unchanged_unless_aliased),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const ANDS_IMM_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "ANDS.W Rd, Rn, #imm12 (Thumb-32, T1 modified-immediate, S=1)",
    encoding: Encoding {
        base: 0x0000_F010,
        width: 4,
        operand_fields: LOGIC_S_IMM_W_FIELDS,
    },
    operands: LOGIC_S_IMM_W_OPERANDS,
    setup: setup_logic_s_imm_w,
    execute: execute_thumb16,
    properties: ANDS_IMM_W_PROPERTIES,
};

pub const ORRS_IMM_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "ORRS.W Rd, Rn, #imm12 (Thumb-32, T1 modified-immediate, S=1)",
    encoding: Encoding {
        base: 0x0000_F050,
        width: 4,
        operand_fields: LOGIC_S_IMM_W_FIELDS,
    },
    operands: LOGIC_S_IMM_W_OPERANDS,
    setup: setup_logic_s_imm_w,
    execute: execute_thumb16,
    properties: ORRS_IMM_W_PROPERTIES,
};

pub const EORS_IMM_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "EORS.W Rd, Rn, #imm12 (Thumb-32, T1 modified-immediate, S=1)",
    encoding: Encoding {
        base: 0x0000_F090,
        width: 4,
        operand_fields: LOGIC_S_IMM_W_FIELDS,
    },
    operands: LOGIC_S_IMM_W_OPERANDS,
    setup: setup_logic_s_imm_w,
    execute: execute_thumb16,
    properties: EORS_IMM_W_PROPERTIES,
};

pub const BICS_IMM_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "BICS.W Rd, Rn, #imm12 (Thumb-32, T1 modified-immediate, S=1)",
    encoding: Encoding {
        base: 0x0000_F030,
        width: 4,
        operand_fields: LOGIC_S_IMM_W_FIELDS,
    },
    operands: LOGIC_S_IMM_W_OPERANDS,
    setup: setup_logic_s_imm_w,
    execute: execute_thumb16,
    properties: BICS_IMM_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 131 — ADDS/SUBS/ADCS/SBCS/RSBS.W imm12 S=1 byte-rep (5 specs)
// ---------------------------------------------------------------------------
//
// S=1 (flag-updating) arithmetic / carry-aware modified-immediate
// family with byte-replication imm12 domain (0..=0x3FF). Same encoding
// shape as the S=0 forms (Steps 119-120) plus hw1 bit 4 = 1.
//
// Bases (S=1):
//   ADDS.W: 0x0000_F110  (Rd = AddWithCarry(Rn, imm, false); CMN when Rd=15)
//   SUBS.W: 0x0000_F1B0  (Rd = AddWithCarry(Rn, !imm, true); CMP when Rd=15)
//   ADCS.W: 0x0000_F150  (Rd = AddWithCarry(Rn, imm, pre.C))
//   SBCS.W: 0x0000_F170  (Rd = AddWithCarry(Rn, !imm, pre.C))
//   RSBS.W: 0x0000_F1D0  (Rd = AddWithCarry(!Rn, imm, true))
//
// Operand framework forces Rd in 0..=12, so ADDS/SUBS never dispatch to
// CMN/CMP.
//
// Flag updates: NZCV all derived from AddWithCarry's full result.

const ARITH_S_IMM_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 24, width: 4 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "imm12",
        bits: &[
            BitRange { lsb: 10, width: 1 },
            BitRange { lsb: 28, width: 3 },
            BitRange { lsb: 16, width: 8 },
        ],
    },
];

const ARITH_S_IMM_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rn",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "imm12",
        kind: OperandKind::Immediate { min: 0, max: 0x3FF },
    },
    OperandDef {
        name: "init_Rn",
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

fn setup_arith_s_imm_w(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as u8;
    state.reg.write_reg(rn, ops[3] as u32);
    state.reg.apsr.c = ops[4] != 0;
}

#[inline]
fn arith_s_imm_w_byterep(imm12: u32) -> u32 {
    let pattern = (imm12 >> 8) & 0x03;
    let byte = imm12 & 0xFF;
    match pattern {
        0b00 => byte,
        0b01 => (byte << 16) | byte,
        0b10 => (byte << 24) | (byte << 8),
        _ => (byte << 24) | (byte << 16) | (byte << 8) | byte,
    }
}

#[inline]
fn arith_s_imm_w_compute(op_kind: u8, rn_val: u32, value: u32, cin: bool) -> (u32, bool, bool) {
    match op_kind {
        0 => add_with_carry_u32(rn_val, value, false), // ADDS
        1 => add_with_carry_u32(rn_val, !value, true), // SUBS
        2 => add_with_carry_u32(rn_val, value, cin),   // ADCS
        3 => add_with_carry_u32(rn_val, !value, cin),  // SBCS
        4 => add_with_carry_u32(!rn_val, value, true), // RSBS
        _ => (0, false, false),
    }
}

fn prop_arith_s_imm_w_full(
    op_kind: u8,
    name: &'static str,
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let value = arith_s_imm_w_byterep(ops[2] as u32);
    let (r, c, v) = arith_s_imm_w_compute(op_kind, pre.reg.read_reg(rn), value, pre.reg.apsr.c);
    let exp_n = (r >> 31) != 0;
    let exp_z = r == 0;
    if post.reg.read_reg(rd) != r
        || post.reg.apsr.n != exp_n
        || post.reg.apsr.z != exp_z
        || post.reg.apsr.c != c
        || post.reg.apsr.v != v
    {
        return Err(PropFailure::new(name));
    }
    Ok(())
}

fn prop_adds_imm_w(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
    prop_arith_s_imm_w_full(
        0,
        "ADDS.W imm Rd/NZCV != AddWithCarry(Rn, value, false)",
        p,
        q,
        o,
    )
}
fn prop_subs_imm_w(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
    prop_arith_s_imm_w_full(
        1,
        "SUBS.W imm Rd/NZCV != AddWithCarry(Rn, !value, true)",
        p,
        q,
        o,
    )
}
fn prop_adcs_imm_w(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
    prop_arith_s_imm_w_full(
        2,
        "ADCS.W imm Rd/NZCV != AddWithCarry(Rn, value, pre.C)",
        p,
        q,
        o,
    )
}
fn prop_sbcs_imm_w(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
    prop_arith_s_imm_w_full(
        3,
        "SBCS.W imm Rd/NZCV != AddWithCarry(Rn, !value, pre.C)",
        p,
        q,
        o,
    )
}
fn prop_rsbs_imm_w(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
    prop_arith_s_imm_w_full(
        4,
        "RSBS.W imm Rd/NZCV != AddWithCarry(!Rn, value, true)",
        p,
        q,
        o,
    )
}

fn prop_arith_s_imm_w_rn_unchanged_unless_aliased(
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
            "arith S-form imm must not modify Rn (Rd != Rn)",
        ))
    }
}

const ADDS_IMM_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd, NZCV == AddWithCarry(Rn, ThumbExpandImm(imm12), false)",
        check: PropertyCheck::Custom(prop_adds_imm_w),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_arith_s_imm_w_rn_unchanged_unless_aliased),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const SUBS_IMM_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd, NZCV == AddWithCarry(Rn, !ThumbExpandImm(imm12), true)",
        check: PropertyCheck::Custom(prop_subs_imm_w),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_arith_s_imm_w_rn_unchanged_unless_aliased),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const ADCS_IMM_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd, NZCV == AddWithCarry(Rn, value, pre.C)",
        check: PropertyCheck::Custom(prop_adcs_imm_w),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_arith_s_imm_w_rn_unchanged_unless_aliased),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const SBCS_IMM_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd, NZCV == AddWithCarry(Rn, !value, pre.C)",
        check: PropertyCheck::Custom(prop_sbcs_imm_w),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_arith_s_imm_w_rn_unchanged_unless_aliased),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const RSBS_IMM_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd, NZCV == AddWithCarry(!Rn, value, true)",
        check: PropertyCheck::Custom(prop_rsbs_imm_w),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_arith_s_imm_w_rn_unchanged_unless_aliased),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const ADDS_IMM_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "ADDS.W Rd, Rn, #imm12 (Thumb-32, T3 modified-immediate, S=1)",
    encoding: Encoding {
        base: 0x0000_F110,
        width: 4,
        operand_fields: ARITH_S_IMM_W_FIELDS,
    },
    operands: ARITH_S_IMM_W_OPERANDS,
    setup: setup_arith_s_imm_w,
    execute: execute_thumb16,
    properties: ADDS_IMM_W_PROPERTIES,
};

pub const SUBS_IMM_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "SUBS.W Rd, Rn, #imm12 (Thumb-32, T3 modified-immediate, S=1)",
    encoding: Encoding {
        base: 0x0000_F1B0,
        width: 4,
        operand_fields: ARITH_S_IMM_W_FIELDS,
    },
    operands: ARITH_S_IMM_W_OPERANDS,
    setup: setup_arith_s_imm_w,
    execute: execute_thumb16,
    properties: SUBS_IMM_W_PROPERTIES,
};

pub const ADCS_IMM_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "ADCS.W Rd, Rn, #imm12 (Thumb-32, T1 modified-immediate, S=1)",
    encoding: Encoding {
        base: 0x0000_F150,
        width: 4,
        operand_fields: ARITH_S_IMM_W_FIELDS,
    },
    operands: ARITH_S_IMM_W_OPERANDS,
    setup: setup_arith_s_imm_w,
    execute: execute_thumb16,
    properties: ADCS_IMM_W_PROPERTIES,
};

pub const SBCS_IMM_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "SBCS.W Rd, Rn, #imm12 (Thumb-32, T1 modified-immediate, S=1)",
    encoding: Encoding {
        base: 0x0000_F170,
        width: 4,
        operand_fields: ARITH_S_IMM_W_FIELDS,
    },
    operands: ARITH_S_IMM_W_OPERANDS,
    setup: setup_arith_s_imm_w,
    execute: execute_thumb16,
    properties: SBCS_IMM_W_PROPERTIES,
};

pub const RSBS_IMM_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "RSBS.W Rd, Rn, #imm12 (Thumb-32, T2 modified-immediate, S=1)",
    encoding: Encoding {
        base: 0x0000_F1D0,
        width: 4,
        operand_fields: ARITH_S_IMM_W_FIELDS,
    },
    operands: ARITH_S_IMM_W_OPERANDS,
    setup: setup_arith_s_imm_w,
    execute: execute_thumb16,
    properties: RSBS_IMM_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 132 — MOVS/MVNS/ANDS/ORRS/EORS/BICS.W imm12 S=1 rotation (6 specs)
// ---------------------------------------------------------------------------
//
// Rotation-branch (imm12 in 0x400..=0xFFF) companions to Step 130's
// S=1 byte-rep specs. Same encoding bases; only the imm12 domain and
// expected C-flag computation differ.
//
//   value = ROR(0x80 | imm12[6:0], imm12[11:7])
//
// Specs (S=1 rotation):
//   MOVS.W:  base 0x0000_F05F, Rd = ROR(value)
//   MVNS.W:  base 0x0000_F07F, Rd = !ROR(value)
//   ANDS.W:  base 0x0000_F010, Rd = Rn & ROR(value)
//   ORRS.W:  base 0x0000_F050, Rd = Rn | ROR(value)
//   EORS.W:  base 0x0000_F090, Rd = Rn ^ ROR(value)
//   BICS.W:  base 0x0000_F030, Rd = Rn & !ROR(value)
//
// Flag updates:
//   N = bit31(result), Z = (result == 0)
//   C = ROR(value)[31] (ThumbExpandImm carry_out — NOT preserved)
//   V unchanged

#[inline]
fn thumb_expand_imm_rot_s_logic(imm12: u32) -> u32 {
    let unrotated = 0x80 | (imm12 & 0x7F);
    let shift_n = (imm12 >> 7) & 0x1F;
    unrotated.rotate_right(shift_n)
}

// ===== MOVS.W / MVNS.W rotation (Rn=15 baked) =====

const MOV_MVN_S_IMM_W_ROT_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 24, width: 4 }],
    },
    OperandField {
        name: "imm12",
        bits: &[
            BitRange { lsb: 10, width: 1 },
            BitRange { lsb: 28, width: 3 },
            BitRange { lsb: 16, width: 8 },
        ],
    },
];

const MOV_MVN_S_IMM_W_ROT_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "imm12",
        kind: OperandKind::Immediate {
            min: 0x400,
            max: 0xFFF,
        },
    },
];

fn setup_mov_mvn_s_imm_w_rot(_state: &mut CpuState, _bus: &mut MockBus, _ops: &[u64]) {}

fn prop_movs_imm_w_rot_full(
    _pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let value = thumb_expand_imm_rot_s_logic(ops[1] as u32);
    let exp_c = (value >> 31) != 0;
    if post.reg.read_reg(rd) != value
        || post.reg.apsr.n != ((value >> 31) != 0)
        || post.reg.apsr.z != (value == 0)
        || post.reg.apsr.c != exp_c
    {
        return Err(PropFailure::new(
            "MOVS.W imm (rot) Rd/NZC != ROR(value) / bit31 / ==0 / value[31]",
        ));
    }
    Ok(())
}

fn prop_mvns_imm_w_rot_full(
    _pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let value = thumb_expand_imm_rot_s_logic(ops[1] as u32);
    let result = !value;
    let exp_c = (value >> 31) != 0;
    if post.reg.read_reg(rd) != result
        || post.reg.apsr.n != ((result >> 31) != 0)
        || post.reg.apsr.z != (result == 0)
        || post.reg.apsr.c != exp_c
    {
        return Err(PropFailure::new(
            "MVNS.W imm (rot) Rd/NZC != !ROR(value) / bit31 / ==0 / value[31]",
        ));
    }
    Ok(())
}

const MOVS_IMM_W_ROT_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd, NZC == (value, bit31, ==0, value[31])",
        check: PropertyCheck::Custom(prop_movs_imm_w_rot_full),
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

const MVNS_IMM_W_ROT_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd, NZC == (!value, bit31, ==0, value[31])",
        check: PropertyCheck::Custom(prop_mvns_imm_w_rot_full),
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

pub const MOVS_IMM_W_ROT: InstructionSpec<CpuState> = InstructionSpec {
    name: "MOVS.W Rd, #imm12 (Thumb-32, T2 modified-imm rotation, S=1)",
    encoding: Encoding {
        base: 0x0000_F05F,
        width: 4,
        operand_fields: MOV_MVN_S_IMM_W_ROT_FIELDS,
    },
    operands: MOV_MVN_S_IMM_W_ROT_OPERANDS,
    setup: setup_mov_mvn_s_imm_w_rot,
    execute: execute_thumb16,
    properties: MOVS_IMM_W_ROT_PROPERTIES,
};

pub const MVNS_IMM_W_ROT: InstructionSpec<CpuState> = InstructionSpec {
    name: "MVNS.W Rd, #imm12 (Thumb-32, T1 modified-imm rotation, S=1)",
    encoding: Encoding {
        base: 0x0000_F07F,
        width: 4,
        operand_fields: MOV_MVN_S_IMM_W_ROT_FIELDS,
    },
    operands: MOV_MVN_S_IMM_W_ROT_OPERANDS,
    setup: setup_mov_mvn_s_imm_w_rot,
    execute: execute_thumb16,
    properties: MVNS_IMM_W_ROT_PROPERTIES,
};

// ===== ANDS/ORRS/EORS/BICS.W rotation (Rn variable) =====

const LOGIC_S_IMM_W_ROT_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 24, width: 4 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "imm12",
        bits: &[
            BitRange { lsb: 10, width: 1 },
            BitRange { lsb: 28, width: 3 },
            BitRange { lsb: 16, width: 8 },
        ],
    },
];

const LOGIC_S_IMM_W_ROT_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rn",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "imm12",
        kind: OperandKind::Immediate {
            min: 0x400,
            max: 0xFFF,
        },
    },
    OperandDef {
        name: "init_Rn",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

fn setup_logic_s_imm_w_rot(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as u8;
    state.reg.write_reg(rn, ops[3] as u32);
}

#[inline]
fn logic_s_imm_w_rot_compute(op_kind: u8, rn_val: u32, value: u32) -> u32 {
    match op_kind {
        0 => rn_val & value,
        1 => rn_val | value,
        2 => rn_val ^ value,
        3 => rn_val & !value,
        4 => rn_val | !value,
        _ => 0,
    }
}

fn prop_logic_s_imm_w_rot_full(
    op_kind: u8,
    name: &'static str,
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let value = thumb_expand_imm_rot_s_logic(ops[2] as u32);
    let result = logic_s_imm_w_rot_compute(op_kind, pre.reg.read_reg(rn), value);
    let exp_c = (value >> 31) != 0;
    if post.reg.read_reg(rd) != result
        || post.reg.apsr.n != ((result >> 31) != 0)
        || post.reg.apsr.z != (result == 0)
        || post.reg.apsr.c != exp_c
    {
        return Err(PropFailure::new(name));
    }
    Ok(())
}

fn prop_ands_imm_w_rot(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
    prop_logic_s_imm_w_rot_full(
        0,
        "ANDS.W imm (rot) Rd/NZC != Rn & ROR(value) / NZ(result) / value[31]",
        p,
        q,
        o,
    )
}
fn prop_orrs_imm_w_rot(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
    prop_logic_s_imm_w_rot_full(
        1,
        "ORRS.W imm (rot) Rd/NZC != Rn | ROR(value) / NZ(result) / value[31]",
        p,
        q,
        o,
    )
}
fn prop_eors_imm_w_rot(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
    prop_logic_s_imm_w_rot_full(
        2,
        "EORS.W imm (rot) Rd/NZC != Rn ^ ROR(value) / NZ(result) / value[31]",
        p,
        q,
        o,
    )
}
fn prop_bics_imm_w_rot(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
    prop_logic_s_imm_w_rot_full(
        3,
        "BICS.W imm (rot) Rd/NZC != Rn & !ROR(value) / NZ(result) / value[31]",
        p,
        q,
        o,
    )
}

fn prop_logic_s_imm_w_rot_rn_unchanged(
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
            "logic S-form imm (rot) must not modify Rn (Rd != Rn)",
        ))
    }
}

const ANDS_IMM_W_ROT_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd/NZC == (Rn & ROR(value), bit31, ==0, value[31])",
        check: PropertyCheck::Custom(prop_ands_imm_w_rot),
    },
    Property {
        name: "V unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_V),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_logic_s_imm_w_rot_rn_unchanged),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const ORRS_IMM_W_ROT_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd/NZC == (Rn | ROR(value), bit31, ==0, value[31])",
        check: PropertyCheck::Custom(prop_orrs_imm_w_rot),
    },
    Property {
        name: "V unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_V),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_logic_s_imm_w_rot_rn_unchanged),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const EORS_IMM_W_ROT_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd/NZC == (Rn ^ ROR(value), bit31, ==0, value[31])",
        check: PropertyCheck::Custom(prop_eors_imm_w_rot),
    },
    Property {
        name: "V unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_V),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_logic_s_imm_w_rot_rn_unchanged),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const BICS_IMM_W_ROT_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd/NZC == (Rn & !ROR(value), bit31, ==0, value[31])",
        check: PropertyCheck::Custom(prop_bics_imm_w_rot),
    },
    Property {
        name: "V unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_V),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_logic_s_imm_w_rot_rn_unchanged),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const ANDS_IMM_W_ROT: InstructionSpec<CpuState> = InstructionSpec {
    name: "ANDS.W Rd, Rn, #imm12 (Thumb-32, T1 modified-imm rotation, S=1)",
    encoding: Encoding {
        base: 0x0000_F010,
        width: 4,
        operand_fields: LOGIC_S_IMM_W_ROT_FIELDS,
    },
    operands: LOGIC_S_IMM_W_ROT_OPERANDS,
    setup: setup_logic_s_imm_w_rot,
    execute: execute_thumb16,
    properties: ANDS_IMM_W_ROT_PROPERTIES,
};

pub const ORRS_IMM_W_ROT: InstructionSpec<CpuState> = InstructionSpec {
    name: "ORRS.W Rd, Rn, #imm12 (Thumb-32, T1 modified-imm rotation, S=1)",
    encoding: Encoding {
        base: 0x0000_F050,
        width: 4,
        operand_fields: LOGIC_S_IMM_W_ROT_FIELDS,
    },
    operands: LOGIC_S_IMM_W_ROT_OPERANDS,
    setup: setup_logic_s_imm_w_rot,
    execute: execute_thumb16,
    properties: ORRS_IMM_W_ROT_PROPERTIES,
};

pub const EORS_IMM_W_ROT: InstructionSpec<CpuState> = InstructionSpec {
    name: "EORS.W Rd, Rn, #imm12 (Thumb-32, T1 modified-imm rotation, S=1)",
    encoding: Encoding {
        base: 0x0000_F090,
        width: 4,
        operand_fields: LOGIC_S_IMM_W_ROT_FIELDS,
    },
    operands: LOGIC_S_IMM_W_ROT_OPERANDS,
    setup: setup_logic_s_imm_w_rot,
    execute: execute_thumb16,
    properties: EORS_IMM_W_ROT_PROPERTIES,
};

pub const BICS_IMM_W_ROT: InstructionSpec<CpuState> = InstructionSpec {
    name: "BICS.W Rd, Rn, #imm12 (Thumb-32, T1 modified-imm rotation, S=1)",
    encoding: Encoding {
        base: 0x0000_F030,
        width: 4,
        operand_fields: LOGIC_S_IMM_W_ROT_FIELDS,
    },
    operands: LOGIC_S_IMM_W_ROT_OPERANDS,
    setup: setup_logic_s_imm_w_rot,
    execute: execute_thumb16,
    properties: BICS_IMM_W_ROT_PROPERTIES,
};

// ===========================================================================
// ORN.W / ORNS.W #imm12 (Thumb-32 T1 modified-immediate, op4=0011, Rn != 15).
// ORN = OR NOT: Rd = Rn | !ThumbExpandImm(imm12). The only modified-immediate
// logic op whose specs were never authored (siblings AND/ORR/EOR/BIC exist);
// mirrors BIC (AND NOT). Closes the Imm:Orn structural gap. Semantics are
// proptest-verified in isa_spec_runner.rs. base F060 (S=0) / F070 (S=1).
// ===========================================================================

// --- byte-rep, non-S (base 0xF060), mirrors BIC_IMM_W ---
fn prop_orn_imm_w_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let imm12 = ops[2] as u32;
    let expected = pre.reg.read_reg(rn) | !thumb_expand_imm_simple_arith(imm12);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "ORN.W imm Rd != Rn | !ThumbExpandImm(imm12)",
        ))
    }
}

const ORN_IMM_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn | !ThumbExpandImm(imm12)",
        check: PropertyCheck::Custom(prop_orn_imm_w_result),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_arith_imm_w_rn_unchanged_unless_aliased),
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

pub const ORN_IMM_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "ORN.W Rd, Rn, #imm12 (Thumb-32, T1 modified-immediate)",
    encoding: Encoding {
        base: 0x0000_F060,
        width: 4,
        operand_fields: ARITH_IMM_W_FIELDS,
    },
    operands: ARITH_IMM_W_OPERANDS,
    setup: setup_arith_imm_w,
    execute: execute_thumb16,
    properties: ORN_IMM_W_PROPERTIES,
};

// --- byte-rep, S=1 (base 0xF070), mirrors BICS_IMM_W ---
fn prop_orns_imm_w_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let value = thumb_expand_imm_byterep(ops[2] as u32);
    let expected = logic_s_imm_w_compute(4, pre.reg.read_reg(rn), value);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "ORNS.W imm Rd != Rn | !ThumbExpandImm(imm12)",
        ))
    }
}
fn prop_orns_imm_w_n(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
    prop_logic_s_imm_w_n(4, p, q, o)
}
fn prop_orns_imm_w_z(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
    prop_logic_s_imm_w_z(4, p, q, o)
}

const ORNS_IMM_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn | !ThumbExpandImm(imm12)",
        check: PropertyCheck::Custom(prop_orns_imm_w_result),
    },
    Property {
        name: "N == bit31(result)",
        check: PropertyCheck::Custom(prop_orns_imm_w_n),
    },
    Property {
        name: "Z == (result == 0)",
        check: PropertyCheck::Custom(prop_orns_imm_w_z),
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
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_logic_s_imm_w_rn_unchanged_unless_aliased),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const ORNS_IMM_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "ORNS.W Rd, Rn, #imm12 (Thumb-32, T1 modified-immediate, S=1)",
    encoding: Encoding {
        base: 0x0000_F070,
        width: 4,
        operand_fields: LOGIC_S_IMM_W_FIELDS,
    },
    operands: LOGIC_S_IMM_W_OPERANDS,
    setup: setup_logic_s_imm_w,
    execute: execute_thumb16,
    properties: ORNS_IMM_W_PROPERTIES,
};

// --- rotation, non-S (base 0xF060), mirrors BIC_IMM_W_ROT ---
fn prop_orn_imm_w_rot_result(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let imm12 = ops[2] as u32;
    let expected = pre.reg.read_reg(rn) | !thumb_expand_imm_rot_arith(imm12);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "ORN.W imm (rot) Rd != Rn | !ROR(0x80|imm12[6:0], imm12[11:7])",
        ))
    }
}

const ORN_IMM_W_ROT_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn | !ROR(0x80|imm12[6:0], imm12[11:7])",
        check: PropertyCheck::Custom(prop_orn_imm_w_rot_result),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_arith_imm_w_rot_rn_unchanged_unless_aliased),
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

pub const ORN_IMM_W_ROT: InstructionSpec<CpuState> = InstructionSpec {
    name: "ORN.W Rd, Rn, #imm12 (Thumb-32, T1 modified-imm rotation case)",
    encoding: Encoding {
        base: 0x0000_F060,
        width: 4,
        operand_fields: ARITH_IMM_W_ROT_FIELDS,
    },
    operands: ARITH_IMM_W_ROT_OPERANDS,
    setup: setup_arith_imm_w_rot,
    execute: execute_thumb16,
    properties: ORN_IMM_W_ROT_PROPERTIES,
};

// --- rotation, S=1 (base 0xF070), mirrors BICS_IMM_W_ROT ---
fn prop_orns_imm_w_rot(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
    prop_logic_s_imm_w_rot_full(
        4,
        "ORNS.W imm (rot) Rd/NZC != Rn | !ROR(value) / NZ(result) / value[31]",
        p,
        q,
        o,
    )
}

const ORNS_IMM_W_ROT_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd/NZC == (Rn | !ROR(value), bit31, ==0, value[31])",
        check: PropertyCheck::Custom(prop_orns_imm_w_rot),
    },
    Property {
        name: "V unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_V),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_logic_s_imm_w_rot_rn_unchanged),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const ORNS_IMM_W_ROT: InstructionSpec<CpuState> = InstructionSpec {
    name: "ORNS.W Rd, Rn, #imm12 (Thumb-32, T1 modified-imm rotation, S=1)",
    encoding: Encoding {
        base: 0x0000_F070,
        width: 4,
        operand_fields: LOGIC_S_IMM_W_ROT_FIELDS,
    },
    operands: LOGIC_S_IMM_W_ROT_OPERANDS,
    setup: setup_logic_s_imm_w_rot,
    execute: execute_thumb16,
    properties: ORNS_IMM_W_ROT_PROPERTIES,
};

// ---------------------------------------------------------------------------
// Phase S-2 Step 133 — ADDS/SUBS/ADCS/SBCS/RSBS.W imm12 S=1 rotation (5 specs)
// ---------------------------------------------------------------------------
//
// Rotation-branch (imm12 in 0x400..=0xFFF) companions to Step 131's
// S=1 byte-rep arithmetic specs. Same encoding bases; only the imm12
// domain and value computation differ.
//
//   value = ROR(0x80 | imm12[6:0], imm12[11:7])
//
// Bases (S=1):
//   ADDS.W: 0x0000_F110
//   SUBS.W: 0x0000_F1B0
//   ADCS.W: 0x0000_F150
//   SBCS.W: 0x0000_F170
//   RSBS.W: 0x0000_F1D0
//
// Operations: NZCV all derived from AddWithCarry's full result, so the
// rotation branch's ThumbExpandImm carry_out is irrelevant for these
// (carry comes from the arithmetic result, not the immediate).

const ARITH_S_IMM_W_ROT_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 24, width: 4 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "imm12",
        bits: &[
            BitRange { lsb: 10, width: 1 },
            BitRange { lsb: 28, width: 3 },
            BitRange { lsb: 16, width: 8 },
        ],
    },
];

const ARITH_S_IMM_W_ROT_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rn",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "imm12",
        kind: OperandKind::Immediate {
            min: 0x400,
            max: 0xFFF,
        },
    },
    OperandDef {
        name: "init_Rn",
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

fn setup_arith_s_imm_w_rot(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as u8;
    state.reg.write_reg(rn, ops[3] as u32);
    state.reg.apsr.c = ops[4] != 0;
}

#[inline]
fn arith_s_imm_w_rot_value(imm12: u32) -> u32 {
    let unrotated = 0x80 | (imm12 & 0x7F);
    let shift_n = (imm12 >> 7) & 0x1F;
    unrotated.rotate_right(shift_n)
}

#[inline]
fn arith_s_imm_w_rot_compute(op_kind: u8, rn_val: u32, value: u32, cin: bool) -> (u32, bool, bool) {
    match op_kind {
        0 => add_with_carry_u32(rn_val, value, false),
        1 => add_with_carry_u32(rn_val, !value, true),
        2 => add_with_carry_u32(rn_val, value, cin),
        3 => add_with_carry_u32(rn_val, !value, cin),
        4 => add_with_carry_u32(!rn_val, value, true),
        _ => (0, false, false),
    }
}

fn prop_arith_s_imm_w_rot_full(
    op_kind: u8,
    name: &'static str,
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let value = arith_s_imm_w_rot_value(ops[2] as u32);
    let (r, c, v) = arith_s_imm_w_rot_compute(op_kind, pre.reg.read_reg(rn), value, pre.reg.apsr.c);
    let exp_n = (r >> 31) != 0;
    let exp_z = r == 0;
    if post.reg.read_reg(rd) != r
        || post.reg.apsr.n != exp_n
        || post.reg.apsr.z != exp_z
        || post.reg.apsr.c != c
        || post.reg.apsr.v != v
    {
        return Err(PropFailure::new(name));
    }
    Ok(())
}

fn prop_adds_imm_w_rot(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
    prop_arith_s_imm_w_rot_full(
        0,
        "ADDS.W imm (rot) Rd/NZCV != AddWithCarry(Rn, ROR(value), false)",
        p,
        q,
        o,
    )
}
fn prop_subs_imm_w_rot(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
    prop_arith_s_imm_w_rot_full(
        1,
        "SUBS.W imm (rot) Rd/NZCV != AddWithCarry(Rn, !ROR(value), true)",
        p,
        q,
        o,
    )
}
fn prop_adcs_imm_w_rot(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
    prop_arith_s_imm_w_rot_full(
        2,
        "ADCS.W imm (rot) Rd/NZCV != AddWithCarry(Rn, ROR(value), pre.C)",
        p,
        q,
        o,
    )
}
fn prop_sbcs_imm_w_rot(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
    prop_arith_s_imm_w_rot_full(
        3,
        "SBCS.W imm (rot) Rd/NZCV != AddWithCarry(Rn, !ROR(value), pre.C)",
        p,
        q,
        o,
    )
}
fn prop_rsbs_imm_w_rot(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
    prop_arith_s_imm_w_rot_full(
        4,
        "RSBS.W imm (rot) Rd/NZCV != AddWithCarry(!Rn, ROR(value), true)",
        p,
        q,
        o,
    )
}

fn prop_arith_s_imm_w_rot_rn_unchanged(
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
            "arith S-form imm (rot) must not modify Rn (Rd != Rn)",
        ))
    }
}

const ADDS_IMM_W_ROT_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd, NZCV == AddWithCarry(Rn, ROR(value), false)",
        check: PropertyCheck::Custom(prop_adds_imm_w_rot),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_arith_s_imm_w_rot_rn_unchanged),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const SUBS_IMM_W_ROT_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd, NZCV == AddWithCarry(Rn, !ROR(value), true)",
        check: PropertyCheck::Custom(prop_subs_imm_w_rot),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_arith_s_imm_w_rot_rn_unchanged),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const ADCS_IMM_W_ROT_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd, NZCV == AddWithCarry(Rn, ROR(value), pre.C)",
        check: PropertyCheck::Custom(prop_adcs_imm_w_rot),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_arith_s_imm_w_rot_rn_unchanged),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const SBCS_IMM_W_ROT_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd, NZCV == AddWithCarry(Rn, !ROR(value), pre.C)",
        check: PropertyCheck::Custom(prop_sbcs_imm_w_rot),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_arith_s_imm_w_rot_rn_unchanged),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const RSBS_IMM_W_ROT_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd, NZCV == AddWithCarry(!Rn, ROR(value), true)",
        check: PropertyCheck::Custom(prop_rsbs_imm_w_rot),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_arith_s_imm_w_rot_rn_unchanged),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const ADDS_IMM_W_ROT: InstructionSpec<CpuState> = InstructionSpec {
    name: "ADDS.W Rd, Rn, #imm12 (Thumb-32, T3 modified-imm rotation, S=1)",
    encoding: Encoding {
        base: 0x0000_F110,
        width: 4,
        operand_fields: ARITH_S_IMM_W_ROT_FIELDS,
    },
    operands: ARITH_S_IMM_W_ROT_OPERANDS,
    setup: setup_arith_s_imm_w_rot,
    execute: execute_thumb16,
    properties: ADDS_IMM_W_ROT_PROPERTIES,
};

pub const SUBS_IMM_W_ROT: InstructionSpec<CpuState> = InstructionSpec {
    name: "SUBS.W Rd, Rn, #imm12 (Thumb-32, T3 modified-imm rotation, S=1)",
    encoding: Encoding {
        base: 0x0000_F1B0,
        width: 4,
        operand_fields: ARITH_S_IMM_W_ROT_FIELDS,
    },
    operands: ARITH_S_IMM_W_ROT_OPERANDS,
    setup: setup_arith_s_imm_w_rot,
    execute: execute_thumb16,
    properties: SUBS_IMM_W_ROT_PROPERTIES,
};

pub const ADCS_IMM_W_ROT: InstructionSpec<CpuState> = InstructionSpec {
    name: "ADCS.W Rd, Rn, #imm12 (Thumb-32, T1 modified-imm rotation, S=1)",
    encoding: Encoding {
        base: 0x0000_F150,
        width: 4,
        operand_fields: ARITH_S_IMM_W_ROT_FIELDS,
    },
    operands: ARITH_S_IMM_W_ROT_OPERANDS,
    setup: setup_arith_s_imm_w_rot,
    execute: execute_thumb16,
    properties: ADCS_IMM_W_ROT_PROPERTIES,
};

pub const SBCS_IMM_W_ROT: InstructionSpec<CpuState> = InstructionSpec {
    name: "SBCS.W Rd, Rn, #imm12 (Thumb-32, T1 modified-imm rotation, S=1)",
    encoding: Encoding {
        base: 0x0000_F170,
        width: 4,
        operand_fields: ARITH_S_IMM_W_ROT_FIELDS,
    },
    operands: ARITH_S_IMM_W_ROT_OPERANDS,
    setup: setup_arith_s_imm_w_rot,
    execute: execute_thumb16,
    properties: SBCS_IMM_W_ROT_PROPERTIES,
};

pub const RSBS_IMM_W_ROT: InstructionSpec<CpuState> = InstructionSpec {
    name: "RSBS.W Rd, Rn, #imm12 (Thumb-32, T2 modified-imm rotation, S=1)",
    encoding: Encoding {
        base: 0x0000_F1D0,
        width: 4,
        operand_fields: ARITH_S_IMM_W_ROT_FIELDS,
    },
    operands: ARITH_S_IMM_W_ROT_OPERANDS,
    setup: setup_arith_s_imm_w_rot,
    execute: execute_thumb16,
    properties: RSBS_IMM_W_ROT_PROPERTIES,
};

/// Matcher wiring for this family. Co-located with the spec consts so a
/// new spec without a `MatchEntry` is visible in the same diff (S-D1;
/// a missing wiring once hid a 2.06M-word decoder-only gap).
pub const THUMB32_DATAPROC_IMM_MATCH_ENTRIES: &[MatchEntry<CpuState>] = &[
    match_entry(&MOV_IMM_W),
    match_entry(&MVN_IMM_W),
    match_entry(&AND_IMM_W),
    match_entry(&ORR_IMM_W),
    match_entry(&EOR_IMM_W),
    match_entry(&BIC_IMM_W),
    // ORN.W / ORNS.W #imm12 — newly authored (the only modified-immediate
    // logic op without specs). Closes the Imm:Orn structural gap.
    match_entry(&ORN_IMM_W),
    match_entry(&ORN_IMM_W_ROT),
    match_entry(&ORNS_IMM_W),
    match_entry(&ORNS_IMM_W_ROT),
    match_entry(&ADD_IMM_W),
    match_entry(&SUB_IMM_W),
    match_entry(&ADC_IMM_W),
    match_entry(&SBC_IMM_W),
    match_entry(&RSB_IMM_W),
    match_entry(&TST_IMM_W),
    match_entry(&TEQ_IMM_W),
    match_entry(&CMN_IMM_W),
    match_entry(&CMP_IMM_W),
    match_entry(&MOV_IMM_W_ROT),
    match_entry(&MVN_IMM_W_ROT),
    match_entry(&AND_IMM_W_ROT),
    match_entry(&ORR_IMM_W_ROT),
    match_entry(&EOR_IMM_W_ROT),
    match_entry(&BIC_IMM_W_ROT),
    match_entry(&ADD_IMM_W_ROT),
    match_entry(&SUB_IMM_W_ROT),
    match_entry(&ADC_IMM_W_ROT),
    match_entry(&SBC_IMM_W_ROT),
    match_entry(&RSB_IMM_W_ROT),
    match_entry(&TST_IMM_W_ROT),
    match_entry(&TEQ_IMM_W_ROT),
    match_entry(&CMN_IMM_W_ROT),
    match_entry(&CMP_IMM_W_ROT),
    match_entry(&MOVS_IMM_W),
    match_entry(&MVNS_IMM_W),
    match_entry(&ANDS_IMM_W),
    match_entry(&ORRS_IMM_W),
    match_entry(&EORS_IMM_W),
    match_entry(&BICS_IMM_W),
    match_entry(&ADDS_IMM_W),
    match_entry(&SUBS_IMM_W),
    match_entry(&ADCS_IMM_W),
    match_entry(&SBCS_IMM_W),
    match_entry(&RSBS_IMM_W),
    match_entry(&MOVS_IMM_W_ROT),
    match_entry(&MVNS_IMM_W_ROT),
    match_entry(&ANDS_IMM_W_ROT),
    match_entry(&ORRS_IMM_W_ROT),
    match_entry(&EORS_IMM_W_ROT),
    match_entry(&BICS_IMM_W_ROT),
    match_entry(&ADDS_IMM_W_ROT),
    match_entry(&SUBS_IMM_W_ROT),
    match_entry(&ADCS_IMM_W_ROT),
    match_entry(&SBCS_IMM_W_ROT),
    match_entry(&RSBS_IMM_W_ROT),
];
