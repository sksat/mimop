//! Thumb-16 register-offset load/store specs.
//!
//! Phase S-2 Step 74: LDR/STR/LDRB/STRB/LDRH/STRH/LDRSB/LDRSH (register
//! form, Rn + Rm). Shared helpers live in the parent module
//! (`use super::*`).

use super::*;

// ---------------------------------------------------------------------------
// Phase S-2 Step 74 — Thumb-16 Load/Store register form (8 specs)
// ---------------------------------------------------------------------------
//
// All eight share encoding `0101 op2[2:0] Rm[2:0] Rn[2:0] Rt[2:0]`:
//
// | op2 | Mnemonic | Base   | Width | Sign-ext |
// |-----|----------|--------|-------|----------|
// | 000 | STR_REG  | 0x5000 | 4 B   | n/a      |
// | 001 | STRH_REG | 0x5200 | 2 B   | n/a      |
// | 010 | STRB_REG | 0x5400 | 1 B   | n/a      |
// | 011 | LDRSB_REG| 0x5600 | 1 B   | sign     |
// | 100 | LDR_REG  | 0x5800 | 4 B   | zero     |
// | 101 | LDRH_REG | 0x5A00 | 2 B   | zero     |
// | 110 | LDRB_REG | 0x5C00 | 1 B   | zero     |
// | 111 | LDRSH_REG| 0x5E00 | 2 B   | sign     |
//
// Encoding-identical between Cortex-M0+ and M33; ported from
// soc/rp2040/src/isa_spec/load_store_reg.rs. Effective address is
// Rn + Rm (no scaling). The setup_ldst_reg_address helper handles
// the Rn == Rm aliasing case by placing the shared register at
// (pc >> 1) + offset so 2 * value lands inside the runner window
// with the correct alignment.

const LDST_REG_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rt",
        bits: &[BitRange { lsb: 0, width: 3 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 3, width: 3 }],
    },
    OperandField {
        name: "Rm",
        bits: &[BitRange { lsb: 6, width: 3 }],
    },
];

const REG_OP_RT: usize = 0;
const REG_OP_RN: usize = 1;
const REG_OP_RM: usize = 2;
const REG_OP_RM_IDX: usize = 3;
const REG_OP_ENV: usize = 4;

const REG_RN_BASE_OFFSET: u32 = 0x1000;

fn setup_ldst_reg_address(state: &mut CpuState, ops: &[u64], width_align: u32) -> u32 {
    let rn = ops[REG_OP_RN] as usize;
    let rm = ops[REG_OP_RM] as usize;
    let rm_idx = ops[REG_OP_RM_IDX] as u32;

    if rn == rm {
        let half_offset = 0x400 + (width_align >> 1);
        let v = (state.reg.pc >> 1).wrapping_add(half_offset);
        state.reg.r[rn] = v;
        v.wrapping_mul(2)
    } else {
        let rn_base = state.reg.pc.wrapping_add(REG_RN_BASE_OFFSET);
        let rm_value = rm_idx * width_align.max(1);
        state.reg.r[rn] = rn_base;
        state.reg.r[rm] = rm_value;
        rn_base.wrapping_add(rm_value)
    }
}

const LDST_REG_OPERANDS_LOAD: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "Rm",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "rm_value_index",
        kind: OperandKind::Immediate { min: 0, max: 31 },
    },
    OperandDef {
        name: "init_mem_value",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

const LDST_REG_OPERANDS_STORE: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "Rm",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "rm_value_index",
        kind: OperandKind::Immediate { min: 0, max: 31 },
    },
    OperandDef {
        name: "init_Rt",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

fn prop_reg_rn_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[REG_OP_RT] as usize;
    let rn = ops[REG_OP_RN] as usize;
    if rt == rn {
        return Ok(());
    }
    if post.reg.r[rn] == pre.reg.r[rn] {
        Ok(())
    } else {
        Err(PropFailure::new(
            "Rn must not change (load/store register form)",
        ))
    }
}

fn prop_reg_rm_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[REG_OP_RT] as usize;
    let rm = ops[REG_OP_RM] as usize;
    if rt == rm {
        return Ok(());
    }
    if post.reg.r[rm] == pre.reg.r[rm] {
        Ok(())
    } else {
        Err(PropFailure::new(
            "Rm must not change (load/store register form)",
        ))
    }
}

// ===== LDR_REG =====

fn setup_ldr_reg(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let init_mem_value = ops[REG_OP_ENV] as u32;
    let addr = setup_ldst_reg_address(state, ops, 4);
    bus.write32(&(), addr, init_mem_value)
        .expect("setup_ldr_reg: MockBus write32 must succeed");
}

fn prop_ldr_reg_result(_pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rt = ops[REG_OP_RT] as usize;
    let init_mem_value = ops[REG_OP_ENV] as u32;
    if post.reg.r[rt] == init_mem_value {
        Ok(())
    } else {
        Err(PropFailure::new("LDR reg Rt != memory[Rn + Rm]"))
    }
}

const LDR_REG_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == memory[Rn + Rm]",
        check: PropertyCheck::Custom(prop_ldr_reg_result),
    },
    Property {
        name: "Rn unchanged (unless Rt == Rn)",
        check: PropertyCheck::Custom(prop_reg_rn_unchanged_unless_aliased),
    },
    Property {
        name: "Rm unchanged (unless Rt == Rm)",
        check: PropertyCheck::Custom(prop_reg_rm_unchanged_unless_aliased),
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

pub const LDR_REG: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDR (Thumb-16, register)",
    encoding: Encoding {
        base: 0x0000_5800,
        width: 2,
        operand_fields: LDST_REG_FIELDS,
    },
    operands: LDST_REG_OPERANDS_LOAD,
    setup: setup_ldr_reg,
    execute: execute_thumb16,
    properties: LDR_REG_PROPERTIES,
};

// ===== STR_REG =====

fn setup_str_reg(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rt = ops[REG_OP_RT] as usize;
    let init_rt = ops[REG_OP_ENV] as u32;
    state.reg.r[rt] = init_rt;
    setup_ldst_reg_address(state, ops, 4);
}

fn prop_str_reg_mem_written(
    pre: &CpuState,
    _post: &CpuState,
    post_bus: &MockBus,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[REG_OP_RT] as usize;
    let rn = ops[REG_OP_RN] as usize;
    let rm = ops[REG_OP_RM] as usize;
    if rt == rn || rt == rm {
        return Ok(());
    }
    let addr = pre.reg.r[rn].wrapping_add(pre.reg.r[rm]);
    let init_rt = ops[REG_OP_ENV] as u32;
    let actual = post_bus.peek_u32(addr);
    if actual == init_rt {
        Ok(())
    } else {
        Err(PropFailure::new(
            "STR reg memory[Rn + Rm] != init_Rt (non-aliased case)",
        ))
    }
}

const STR_REG_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "Rn unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 1 },
    },
    Property {
        name: "Rm unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 2 },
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

pub const STR_REG_BUS_PROPERTIES: &[BusProperty<CpuState>] = &[BusProperty {
    name: "memory[Rn + Rm] == Rt",
    check: prop_str_reg_mem_written,
}];

pub const STR_REG: InstructionSpec<CpuState> = InstructionSpec {
    name: "STR (Thumb-16, register)",
    encoding: Encoding {
        base: 0x0000_5000,
        width: 2,
        operand_fields: LDST_REG_FIELDS,
    },
    operands: LDST_REG_OPERANDS_STORE,
    setup: setup_str_reg,
    execute: execute_thumb16,
    properties: STR_REG_PROPERTIES,
};

// ===== LDRH_REG =====

fn setup_ldrh_reg(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let init_mem_value = ops[REG_OP_ENV] as u16;
    let addr = setup_ldst_reg_address(state, ops, 2);
    bus.write16(&(), addr, init_mem_value)
        .expect("setup_ldrh_reg: MockBus write16 must succeed");
}

fn prop_ldrh_reg_result(_pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rt = ops[REG_OP_RT] as usize;
    let init_mem_value = ops[REG_OP_ENV] as u16 as u32;
    if post.reg.r[rt] == init_mem_value {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDRH reg Rt != zero_extend(memory_halfword)",
        ))
    }
}

const LDRH_REG_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == zero_extend(memory[Rn + Rm])",
        check: PropertyCheck::Custom(prop_ldrh_reg_result),
    },
    Property {
        name: "Rn unchanged (unless Rt == Rn)",
        check: PropertyCheck::Custom(prop_reg_rn_unchanged_unless_aliased),
    },
    Property {
        name: "Rm unchanged (unless Rt == Rm)",
        check: PropertyCheck::Custom(prop_reg_rm_unchanged_unless_aliased),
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

pub const LDRH_REG: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRH (Thumb-16, register)",
    encoding: Encoding {
        base: 0x0000_5A00,
        width: 2,
        operand_fields: LDST_REG_FIELDS,
    },
    operands: LDST_REG_OPERANDS_LOAD,
    setup: setup_ldrh_reg,
    execute: execute_thumb16,
    properties: LDRH_REG_PROPERTIES,
};

// ===== STRH_REG =====

fn setup_strh_reg(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rt = ops[REG_OP_RT] as usize;
    let init_rt = ops[REG_OP_ENV] as u32;
    state.reg.r[rt] = init_rt;
    setup_ldst_reg_address(state, ops, 2);
}

fn prop_strh_reg_mem_written(
    pre: &CpuState,
    _post: &CpuState,
    post_bus: &MockBus,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[REG_OP_RT] as usize;
    let rn = ops[REG_OP_RN] as usize;
    let rm = ops[REG_OP_RM] as usize;
    if rt == rn || rt == rm {
        return Ok(());
    }
    let addr = pre.reg.r[rn].wrapping_add(pre.reg.r[rm]);
    let init_rt = ops[REG_OP_ENV] as u32;
    let expected = init_rt as u16;
    let actual = post_bus.peek_u16(addr);
    if actual == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "STRH reg memory[Rn + Rm] != init_Rt[15:0]",
        ))
    }
}

const STRH_REG_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "Rn unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 1 },
    },
    Property {
        name: "Rm unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 2 },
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

pub const STRH_REG_BUS_PROPERTIES: &[BusProperty<CpuState>] = &[BusProperty {
    name: "memory[Rn + Rm] == Rt[15:0]",
    check: prop_strh_reg_mem_written,
}];

pub const STRH_REG: InstructionSpec<CpuState> = InstructionSpec {
    name: "STRH (Thumb-16, register)",
    encoding: Encoding {
        base: 0x0000_5200,
        width: 2,
        operand_fields: LDST_REG_FIELDS,
    },
    operands: LDST_REG_OPERANDS_STORE,
    setup: setup_strh_reg,
    execute: execute_thumb16,
    properties: STRH_REG_PROPERTIES,
};

// ===== LDRB_REG =====

fn setup_ldrb_reg(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let init_mem_value = ops[REG_OP_ENV] as u8;
    let addr = setup_ldst_reg_address(state, ops, 1);
    bus.write8(&(), addr, init_mem_value)
        .expect("setup_ldrb_reg: MockBus write8 must succeed");
}

fn prop_ldrb_reg_result(_pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rt = ops[REG_OP_RT] as usize;
    let init_mem_value = ops[REG_OP_ENV] as u8 as u32;
    if post.reg.r[rt] == init_mem_value {
        Ok(())
    } else {
        Err(PropFailure::new("LDRB reg Rt != zero_extend(memory_byte)"))
    }
}

const LDRB_REG_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == zero_extend(memory[Rn + Rm])",
        check: PropertyCheck::Custom(prop_ldrb_reg_result),
    },
    Property {
        name: "Rn unchanged (unless Rt == Rn)",
        check: PropertyCheck::Custom(prop_reg_rn_unchanged_unless_aliased),
    },
    Property {
        name: "Rm unchanged (unless Rt == Rm)",
        check: PropertyCheck::Custom(prop_reg_rm_unchanged_unless_aliased),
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

pub const LDRB_REG: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRB (Thumb-16, register)",
    encoding: Encoding {
        base: 0x0000_5C00,
        width: 2,
        operand_fields: LDST_REG_FIELDS,
    },
    operands: LDST_REG_OPERANDS_LOAD,
    setup: setup_ldrb_reg,
    execute: execute_thumb16,
    properties: LDRB_REG_PROPERTIES,
};

// ===== STRB_REG =====

fn setup_strb_reg(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rt = ops[REG_OP_RT] as usize;
    let init_rt = ops[REG_OP_ENV] as u32;
    state.reg.r[rt] = init_rt;
    setup_ldst_reg_address(state, ops, 1);
}

fn prop_strb_reg_mem_written(
    pre: &CpuState,
    _post: &CpuState,
    post_bus: &MockBus,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[REG_OP_RT] as usize;
    let rn = ops[REG_OP_RN] as usize;
    let rm = ops[REG_OP_RM] as usize;
    if rt == rn || rt == rm {
        return Ok(());
    }
    let addr = pre.reg.r[rn].wrapping_add(pre.reg.r[rm]);
    let init_rt = ops[REG_OP_ENV] as u32;
    let expected = init_rt as u8;
    let actual = post_bus.peek_u8(addr);
    if actual == expected {
        Ok(())
    } else {
        Err(PropFailure::new("STRB reg memory[Rn + Rm] != init_Rt[7:0]"))
    }
}

const STRB_REG_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "Rn unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 1 },
    },
    Property {
        name: "Rm unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 2 },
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

pub const STRB_REG_BUS_PROPERTIES: &[BusProperty<CpuState>] = &[BusProperty {
    name: "memory[Rn + Rm] == Rt[7:0]",
    check: prop_strb_reg_mem_written,
}];

pub const STRB_REG: InstructionSpec<CpuState> = InstructionSpec {
    name: "STRB (Thumb-16, register)",
    encoding: Encoding {
        base: 0x0000_5400,
        width: 2,
        operand_fields: LDST_REG_FIELDS,
    },
    operands: LDST_REG_OPERANDS_STORE,
    setup: setup_strb_reg,
    execute: execute_thumb16,
    properties: STRB_REG_PROPERTIES,
};

// ===== LDRSB_REG =====

fn setup_ldrsb_reg(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let init_mem_value = ops[REG_OP_ENV] as u8;
    let addr = setup_ldst_reg_address(state, ops, 1);
    bus.write8(&(), addr, init_mem_value)
        .expect("setup_ldrsb_reg: MockBus write8 must succeed");
}

fn prop_ldrsb_reg_result(_pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rt = ops[REG_OP_RT] as usize;
    let init_mem_value = ops[REG_OP_ENV] as u8 as i8 as i32 as u32;
    if post.reg.r[rt] == init_mem_value {
        Ok(())
    } else {
        Err(PropFailure::new("LDRSB reg Rt != sign_extend(memory_byte)"))
    }
}

const LDRSB_REG_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == sign_extend(memory[Rn + Rm])",
        check: PropertyCheck::Custom(prop_ldrsb_reg_result),
    },
    Property {
        name: "Rn unchanged (unless Rt == Rn)",
        check: PropertyCheck::Custom(prop_reg_rn_unchanged_unless_aliased),
    },
    Property {
        name: "Rm unchanged (unless Rt == Rm)",
        check: PropertyCheck::Custom(prop_reg_rm_unchanged_unless_aliased),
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

pub const LDRSB_REG: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRSB (Thumb-16, register)",
    encoding: Encoding {
        base: 0x0000_5600,
        width: 2,
        operand_fields: LDST_REG_FIELDS,
    },
    operands: LDST_REG_OPERANDS_LOAD,
    setup: setup_ldrsb_reg,
    execute: execute_thumb16,
    properties: LDRSB_REG_PROPERTIES,
};

// ===== LDRSH_REG =====

fn setup_ldrsh_reg(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let init_mem_value = ops[REG_OP_ENV] as u16;
    let addr = setup_ldst_reg_address(state, ops, 2);
    bus.write16(&(), addr, init_mem_value)
        .expect("setup_ldrsh_reg: MockBus write16 must succeed");
}

fn prop_ldrsh_reg_result(_pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rt = ops[REG_OP_RT] as usize;
    let init_mem_value = ops[REG_OP_ENV] as u16 as i16 as i32 as u32;
    if post.reg.r[rt] == init_mem_value {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDRSH reg Rt != sign_extend(memory_halfword)",
        ))
    }
}

const LDRSH_REG_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == sign_extend(memory[Rn + Rm])",
        check: PropertyCheck::Custom(prop_ldrsh_reg_result),
    },
    Property {
        name: "Rn unchanged (unless Rt == Rn)",
        check: PropertyCheck::Custom(prop_reg_rn_unchanged_unless_aliased),
    },
    Property {
        name: "Rm unchanged (unless Rt == Rm)",
        check: PropertyCheck::Custom(prop_reg_rm_unchanged_unless_aliased),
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

pub const LDRSH_REG: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRSH (Thumb-16, register)",
    encoding: Encoding {
        base: 0x0000_5E00,
        width: 2,
        operand_fields: LDST_REG_FIELDS,
    },
    operands: LDST_REG_OPERANDS_LOAD,
    setup: setup_ldrsh_reg,
    execute: execute_thumb16,
    properties: LDRSH_REG_PROPERTIES,
};

/// Matcher wiring for this family. Co-located with the spec consts so a
/// new spec without a `MatchEntry` is visible in the same diff (S-D1;
/// a missing wiring once hid a 2.06M-word decoder-only gap).
pub const THUMB16_LOAD_STORE_REG_MATCH_ENTRIES: &[MatchEntry<CpuState>] = &[
    match_entry(&LDR_REG),
    match_entry(&STR_REG),
    match_entry(&LDRH_REG),
    match_entry(&STRH_REG),
    match_entry(&LDRB_REG),
    match_entry(&STRB_REG),
    match_entry(&LDRSB_REG),
    match_entry(&LDRSH_REG),
];
