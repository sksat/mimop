//! Thumb-16 SP-relative / PC-relative specs.
//!
//! Phase S-2 Step 71: ADD/SUB SP imm7, ADD Rd, SP, imm8, LDR/STR
//! SP-relative, ADR. Shared helpers live in the parent module
//! (`use super::*`).

use super::*;

// ---------------------------------------------------------------------------
// Phase S-2 Step 71 — Thumb-16 SP-relative / PC-relative ADR family (5 specs)
// ---------------------------------------------------------------------------
//
// | Mnemonic     | Base   | Operation                                   |
// |--------------|--------|---------------------------------------------|
// | ADR          | 0xA000 | Rd = Align(PC + 4, 4) + imm8 * 4            |
// | ADD_SP_IMM8  | 0xA800 | Rd = SP + imm8 * 4                          |
// | ADJUST_SP_ADD| 0xB000 | SP = SP + imm7 * 4                          |
// | ADJUST_SP_SUB| 0xB080 | SP = SP - imm7 * 4                          |
// | STR_SP_IMM8  | 0x9000 | memory[SP + imm8 * 4] = Rt                  |
//
// Encoding-identical between Cortex-M0+ and M33; ported verbatim from
// soc/rp2040/src/isa_spec/sp_relative.rs. Reuses the existing
// prop_branch_sp_both_banks_unchanged / prop_branch_all_gpr_unchanged /
// prop_inactive_sp_unchanged helpers introduced for branch and stack
// ports earlier in this Phase.

const ADR_OP_RD: usize = 0;
const ADR_OP_IMM8: usize = 1;

const ADR_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 8, width: 3 }],
    },
    OperandField {
        name: "imm8",
        bits: &[BitRange { lsb: 0, width: 8 }],
    },
];

const ADR_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "imm8",
        kind: OperandKind::Immediate { min: 0, max: 255 },
    },
];

fn setup_noop_sp_rel(_state: &mut CpuState, _bus: &mut MockBus, _ops: &[u64]) {}

fn prop_adr_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[ADR_OP_RD] as usize;
    let imm8 = ops[ADR_OP_IMM8] as u32;
    let expected = pre.reg.literal_base_pc().wrapping_add(imm8 * 4);
    if post.reg.r[rd] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("ADR Rd != Align(PC + 4, 4) + imm8 * 4"))
    }
}

const ADR_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Align(PC + 4, 4) + imm8 * 4",
        check: PropertyCheck::Custom(prop_adr_result),
    },
    Property {
        name: "SP unchanged",
        check: PropertyCheck::Custom(prop_branch_sp_both_banks_unchanged),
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

pub const ADR: InstructionSpec<CpuState> = InstructionSpec {
    name: "ADR (Thumb-16, T1)",
    encoding: Encoding {
        base: 0x0000_A000,
        width: 2,
        operand_fields: ADR_FIELDS,
    },
    operands: ADR_OPERANDS,
    setup: setup_noop_sp_rel,
    execute: execute_thumb16,
    properties: ADR_PROPERTIES,
};

fn prop_add_sp_imm_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let imm8 = ops[1] as u32;
    let expected = pre.reg.sp().wrapping_add(imm8 * 4);
    if post.reg.r[rd] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("ADD Rd, SP, #imm8 result mismatch"))
    }
}

const ADD_SP_IMM8_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == SP + imm8 * 4",
        check: PropertyCheck::Custom(prop_add_sp_imm_result),
    },
    Property {
        name: "SP unchanged",
        check: PropertyCheck::Custom(prop_branch_sp_both_banks_unchanged),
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

pub const ADD_SP_IMM8: InstructionSpec<CpuState> = InstructionSpec {
    name: "ADD Rd, SP, #imm8 (Thumb-16, T1)",
    encoding: Encoding {
        base: 0x0000_A800,
        width: 2,
        operand_fields: ADR_FIELDS,
    },
    operands: ADR_OPERANDS,
    setup: setup_noop_sp_rel,
    execute: execute_thumb16,
    properties: ADD_SP_IMM8_PROPERTIES,
};

const ADJUST_SP_IMM7: usize = 0;

const ADJUST_SP_FIELDS: &[OperandField] = &[OperandField {
    name: "imm7",
    bits: &[BitRange { lsb: 0, width: 7 }],
}];

const ADJUST_SP_OPERANDS: &[OperandDef] = &[OperandDef {
    name: "imm7",
    kind: OperandKind::Immediate { min: 0, max: 127 },
}];

const ADJUST_SP_BASE_OFFSET: u32 = 0x2000;

fn setup_adjust_sp(state: &mut CpuState, _bus: &mut MockBus, _ops: &[u64]) {
    let new_sp = state.reg.pc.wrapping_add(ADJUST_SP_BASE_OFFSET);
    state.reg.set_sp(new_sp);
}

fn prop_adjust_sp_add_result(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let imm7 = ops[ADJUST_SP_IMM7] as u32;
    let expected = pre.reg.sp().wrapping_add(imm7 * 4);
    if post.reg.sp() == expected {
        Ok(())
    } else {
        Err(PropFailure::new("ADD SP, #imm7 result mismatch"))
    }
}

fn prop_adjust_sp_sub_result(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let imm7 = ops[ADJUST_SP_IMM7] as u32;
    let expected = pre.reg.sp().wrapping_sub(imm7 * 4);
    if post.reg.sp() == expected {
        Ok(())
    } else {
        Err(PropFailure::new("SUB SP, #imm7 result mismatch"))
    }
}

const ADJUST_SP_ADD_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "SP == pre.SP + imm7 * 4",
        check: PropertyCheck::Custom(prop_adjust_sp_add_result),
    },
    Property {
        name: "Inactive SP bank unchanged",
        check: PropertyCheck::Custom(prop_inactive_sp_unchanged),
    },
    Property {
        name: "r0..r12 unchanged",
        check: PropertyCheck::Custom(prop_branch_all_gpr_unchanged),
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

const ADJUST_SP_SUB_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "SP == pre.SP - imm7 * 4",
        check: PropertyCheck::Custom(prop_adjust_sp_sub_result),
    },
    Property {
        name: "Inactive SP bank unchanged",
        check: PropertyCheck::Custom(prop_inactive_sp_unchanged),
    },
    Property {
        name: "r0..r12 unchanged",
        check: PropertyCheck::Custom(prop_branch_all_gpr_unchanged),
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

pub const ADJUST_SP_ADD: InstructionSpec<CpuState> = InstructionSpec {
    name: "ADD SP, #imm7 (Thumb-16, T2)",
    encoding: Encoding {
        base: 0x0000_B000,
        width: 2,
        operand_fields: ADJUST_SP_FIELDS,
    },
    operands: ADJUST_SP_OPERANDS,
    setup: setup_adjust_sp,
    execute: execute_thumb16,
    properties: ADJUST_SP_ADD_PROPERTIES,
};

pub const ADJUST_SP_SUB: InstructionSpec<CpuState> = InstructionSpec {
    name: "SUB SP, #imm7 (Thumb-16, T1)",
    encoding: Encoding {
        base: 0x0000_B080,
        width: 2,
        operand_fields: ADJUST_SP_FIELDS,
    },
    operands: ADJUST_SP_OPERANDS,
    setup: setup_adjust_sp,
    execute: execute_thumb16,
    properties: ADJUST_SP_SUB_PROPERTIES,
};

const STR_SP_OP_RT: usize = 0;
const STR_SP_OP_IMM8: usize = 1;
const STR_SP_OP_INIT_RT: usize = 2;

const STR_SP_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rt",
        bits: &[BitRange { lsb: 8, width: 3 }],
    },
    OperandField {
        name: "imm8",
        bits: &[BitRange { lsb: 0, width: 8 }],
    },
];

const STR_SP_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "imm8",
        kind: OperandKind::Immediate { min: 0, max: 255 },
    },
    OperandDef {
        name: "init_Rt",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

const STR_SP_BASE_OFFSET: u32 = 0x2000;

fn setup_str_sp(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rt = ops[STR_SP_OP_RT] as usize;
    let init_rt = ops[STR_SP_OP_INIT_RT] as u32;
    state.reg.r[rt] = init_rt;
    let new_sp = state.reg.pc.wrapping_add(STR_SP_BASE_OFFSET);
    state.reg.set_sp(new_sp);
}

fn prop_str_sp_mem_written(
    pre: &CpuState,
    _post: &CpuState,
    post_bus: &MockBus,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let imm8 = ops[STR_SP_OP_IMM8] as u32;
    let init_rt = ops[STR_SP_OP_INIT_RT] as u32;
    let addr = pre.reg.sp().wrapping_add(imm8 * 4);
    let actual = post_bus.peek_u32(addr);
    if actual == init_rt {
        Ok(())
    } else {
        Err(PropFailure::new("STR Rt, [SP, #imm8] memory != init_Rt"))
    }
}

const STR_SP_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "SP unchanged",
        check: PropertyCheck::Custom(prop_branch_sp_both_banks_unchanged),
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

pub const STR_SP_IMM8_BUS_PROPERTIES: &[BusProperty<CpuState>] = &[BusProperty {
    name: "memory[SP + imm8 * 4] == Rt",
    check: prop_str_sp_mem_written,
}];

pub const STR_SP_IMM8: InstructionSpec<CpuState> = InstructionSpec {
    name: "STR Rt, [SP, #imm8] (Thumb-16, T2)",
    encoding: Encoding {
        base: 0x0000_9000,
        width: 2,
        operand_fields: STR_SP_FIELDS,
    },
    operands: STR_SP_OPERANDS,
    setup: setup_str_sp,
    execute: execute_thumb16,
    properties: STR_SP_PROPERTIES,
};

/// Matcher wiring for this family. Co-located with the spec consts so a
/// new spec without a `MatchEntry` is visible in the same diff (S-D1;
/// a missing wiring once hid a 2.06M-word decoder-only gap).
pub const THUMB16_SP_ADR_MATCH_ENTRIES: &[MatchEntry<CpuState>] = &[
    match_entry(&STR_SP_IMM8),
    match_entry(&ADD_SP_IMM8),
    match_entry(&ADR),
    match_entry(&ADJUST_SP_ADD),
    match_entry(&ADJUST_SP_SUB),
];
