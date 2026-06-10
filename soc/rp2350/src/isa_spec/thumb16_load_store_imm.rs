//! Thumb-16 immediate-offset load/store specs.
//!
//! Phase S-2 Steps 72-73: LDR/STR imm5 word + LDRB/STRB/LDRH/STRH imm5
//! byte/halfword forms. Shared helpers live in the parent module
//! (`use super::*`).

use super::*;

// ---------------------------------------------------------------------------
// Phase S-2 Step 72 — Thumb-16 word load/store immediate (4 specs)
// ---------------------------------------------------------------------------
//
// | Mnemonic    | Base   | Operation                                       |
// |-------------|--------|-------------------------------------------------|
// | LDR_IMM5    | 0x6800 | Rt = memory[Rn + imm5*4]                        |
// | STR_IMM5    | 0x6000 | memory[Rn + imm5*4] = Rt                        |
// | LDR_LITERAL | 0x4800 | Rt = memory[Align(PC+4, 4) + imm8*4]            |
// | LDR_SP_IMM8 | 0x9800 | Rt = memory[SP + imm8*4]                        |
//
// Encoding-identical between Cortex-M0+ and M33; ported verbatim from
// soc/rp2040/src/isa_spec/load_store_imm.rs.

const LDR_IMM5_OP_RT: usize = 0;
const LDR_IMM5_OP_RN: usize = 1;
const LDR_IMM5_OP_IMM5: usize = 2;
const LDR_IMM5_OP_INIT_MEM: usize = 3;

const LDR_IMM5_RN_BASE_OFFSET: u32 = 0x1000;

fn setup_ldr_imm5(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[LDR_IMM5_OP_RN] as usize;
    let imm5 = ops[LDR_IMM5_OP_IMM5] as u32;
    let init_mem_value = ops[LDR_IMM5_OP_INIT_MEM] as u32;
    let rn_base = state.reg.pc.wrapping_add(LDR_IMM5_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;
    let effective_addr = rn_base.wrapping_add(imm5 * 4);
    bus.write32(&(), effective_addr, init_mem_value)
        .expect("setup_ldr_imm5: MockBus write32 inside the RAM window must succeed");
}

fn prop_ldr_imm5_result(_pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rt = ops[LDR_IMM5_OP_RT] as usize;
    let init_mem_value = ops[LDR_IMM5_OP_INIT_MEM] as u32;
    if post.reg.r[rt] == init_mem_value {
        Ok(())
    } else {
        Err(PropFailure::new("LDR imm5 Rt != memory[Rn + imm5*4]"))
    }
}

fn prop_ldr_imm5_rn_unchanged(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[LDR_IMM5_OP_RT] as usize;
    let rn = ops[LDR_IMM5_OP_RN] as usize;
    if rt == rn {
        return Ok(());
    }
    if post.reg.r[rn] == pre.reg.r[rn] {
        Ok(())
    } else {
        Err(PropFailure::new("LDR imm5 must not modify Rn (Rt != Rn)"))
    }
}

const LDR_IMM5_ENCODING: Encoding = Encoding {
    base: 0x0000_6800,
    width: 2,
    operand_fields: &[
        OperandField {
            name: "Rt",
            bits: &[BitRange { lsb: 0, width: 3 }],
        },
        OperandField {
            name: "Rn",
            bits: &[BitRange { lsb: 3, width: 3 }],
        },
        OperandField {
            name: "imm5",
            bits: &[BitRange { lsb: 6, width: 5 }],
        },
    ],
};

const LDR_IMM5_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "imm5",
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

const LDR_IMM5_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == memory[Rn + imm5*4]",
        check: PropertyCheck::Custom(prop_ldr_imm5_result),
    },
    Property {
        name: "Rn unchanged (unless Rt == Rn)",
        check: PropertyCheck::Custom(prop_ldr_imm5_rn_unchanged),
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

pub const LDR_IMM5: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDR (Thumb-16, imm5)",
    encoding: LDR_IMM5_ENCODING,
    operands: LDR_IMM5_OPERANDS,
    setup: setup_ldr_imm5,
    execute: execute_thumb16,
    properties: LDR_IMM5_PROPERTIES,
};

// ===== STR_IMM5 =====

const STR_IMM5_RN_BASE_OFFSET: u32 = 0x1000;
const STR_IMM5_OP_RT: usize = 0;
const STR_IMM5_OP_RN: usize = 1;
const STR_IMM5_OP_IMM5: usize = 2;
const STR_IMM5_OP_INIT_RT: usize = 3;

fn setup_str_imm5(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rt = ops[STR_IMM5_OP_RT] as usize;
    let rn = ops[STR_IMM5_OP_RN] as usize;
    let init_rt = ops[STR_IMM5_OP_INIT_RT] as u32;
    state.reg.r[rt] = init_rt;
    let rn_base = state.reg.pc.wrapping_add(STR_IMM5_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;
}

fn prop_str_imm5_mem_written(
    pre: &CpuState,
    _post: &CpuState,
    post_bus: &MockBus,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[STR_IMM5_OP_RT] as usize;
    let rn = ops[STR_IMM5_OP_RN] as usize;
    let imm5 = ops[STR_IMM5_OP_IMM5] as u32;
    let rn_base = pre.reg.r[rn];
    let effective_addr = rn_base.wrapping_add(imm5 * 4);
    let expected_stored = pre.reg.r[rt];
    let actual = post_bus.peek_u32(effective_addr);
    if actual == expected_stored {
        Ok(())
    } else {
        Err(PropFailure::new("STR imm5 memory[Rn + imm5*4] != Rt"))
    }
}

const STR_IMM5_ENCODING: Encoding = Encoding {
    base: 0x0000_6000,
    width: 2,
    operand_fields: &[
        OperandField {
            name: "Rt",
            bits: &[BitRange { lsb: 0, width: 3 }],
        },
        OperandField {
            name: "Rn",
            bits: &[BitRange { lsb: 3, width: 3 }],
        },
        OperandField {
            name: "imm5",
            bits: &[BitRange { lsb: 6, width: 5 }],
        },
    ],
};

const STR_IMM5_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "imm5",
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

const STR_IMM5_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "Rn unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 1 },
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

pub const STR_IMM5_BUS_PROPERTIES: &[BusProperty<CpuState>] = &[BusProperty {
    name: "memory[Rn + imm5*4] == Rt",
    check: prop_str_imm5_mem_written,
}];

pub const STR_IMM5: InstructionSpec<CpuState> = InstructionSpec {
    name: "STR (Thumb-16, imm5)",
    encoding: STR_IMM5_ENCODING,
    operands: STR_IMM5_OPERANDS,
    setup: setup_str_imm5,
    execute: execute_thumb16,
    properties: STR_IMM5_PROPERTIES,
};

// ===== LDR_LITERAL =====

const LDR_PC_SP_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rt",
        bits: &[BitRange { lsb: 8, width: 3 }],
    },
    OperandField {
        name: "imm8",
        bits: &[BitRange { lsb: 0, width: 8 }],
    },
];

const LDR_PC_SP_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "imm8",
        kind: OperandKind::Immediate { min: 0, max: 255 },
    },
    OperandDef {
        name: "init_mem_value",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

const LDR_PC_SP_OP_RT: usize = 0;
const LDR_PC_SP_OP_IMM8: usize = 1;
const LDR_PC_SP_OP_INIT_MEM: usize = 2;

fn setup_ldr_literal(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let imm8 = ops[LDR_PC_SP_OP_IMM8] as u32;
    let init_mem_value = ops[LDR_PC_SP_OP_INIT_MEM] as u32;
    let base_pc = state.reg.pc.wrapping_add(4) & !3;
    let effective_addr = base_pc.wrapping_add(imm8 * 4);
    bus.write32(&(), effective_addr, init_mem_value)
        .expect("setup_ldr_literal: MockBus write32 must succeed");
}

fn prop_ldr_literal_result(
    _pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[LDR_PC_SP_OP_RT] as usize;
    let init_mem_value = ops[LDR_PC_SP_OP_INIT_MEM] as u32;
    if post.reg.r[rt] == init_mem_value {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDR literal Rt != memory[Align(PC+4,4) + imm8*4]",
        ))
    }
}

const LDR_LITERAL_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == memory[Align(PC+4,4) + imm8*4]",
        check: PropertyCheck::Custom(prop_ldr_literal_result),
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

pub const LDR_LITERAL: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDR (Thumb-16, literal)",
    encoding: Encoding {
        base: 0x0000_4800,
        width: 2,
        operand_fields: LDR_PC_SP_FIELDS,
    },
    operands: LDR_PC_SP_OPERANDS,
    setup: setup_ldr_literal,
    execute: execute_thumb16,
    properties: LDR_LITERAL_PROPERTIES,
};

// ===== LDR_SP_IMM8 =====

const LDR_SP_BASE_OFFSET: u32 = 0x2000;

fn setup_ldr_sp_imm8(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let imm8 = ops[LDR_PC_SP_OP_IMM8] as u32;
    let init_mem_value = ops[LDR_PC_SP_OP_INIT_MEM] as u32;
    let sp_base = state.reg.pc.wrapping_add(LDR_SP_BASE_OFFSET);
    state.reg.set_sp(sp_base);
    let effective_addr = sp_base.wrapping_add(imm8 * 4);
    bus.write32(&(), effective_addr, init_mem_value)
        .expect("setup_ldr_sp_imm8: MockBus write32 must succeed");
}

fn prop_ldr_sp_result(_pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rt = ops[LDR_PC_SP_OP_RT] as usize;
    let init_mem_value = ops[LDR_PC_SP_OP_INIT_MEM] as u32;
    if post.reg.r[rt] == init_mem_value {
        Ok(())
    } else {
        Err(PropFailure::new("LDR [SP] Rt != memory[SP + imm8*4]"))
    }
}

fn prop_ldr_sp_sp_unchanged(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if post.reg.sp() == pre.reg.sp() {
        Ok(())
    } else {
        Err(PropFailure::new("LDR [SP] must not modify SP"))
    }
}

const LDR_SP_IMM8_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == memory[SP + imm8*4]",
        check: PropertyCheck::Custom(prop_ldr_sp_result),
    },
    Property {
        name: "SP unchanged",
        check: PropertyCheck::Custom(prop_ldr_sp_sp_unchanged),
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

pub const LDR_SP_IMM8: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDR (Thumb-16, SP+imm8)",
    encoding: Encoding {
        base: 0x0000_9800,
        width: 2,
        operand_fields: LDR_PC_SP_FIELDS,
    },
    operands: LDR_PC_SP_OPERANDS,
    setup: setup_ldr_sp_imm8,
    execute: execute_thumb16,
    properties: LDR_SP_IMM8_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 73 — Thumb-16 byte/halfword load/store immediate (4 specs)
// ---------------------------------------------------------------------------
//
// | Mnemonic | Base   | Scaling | Width  |
// |----------|--------|---------|--------|
// | LDRB     | 0x7800 | ×1     | 1 byte |
// | STRB     | 0x7000 | ×1     | 1 byte |
// | LDRH     | 0x8800 | ×2     | 2 bytes|
// | STRH     | 0x8000 | ×2     | 2 bytes|
//
// Encoding-identical between Cortex-M0+ and M33; ported from
// soc/rp2040/src/isa_spec/load_store_imm.rs.

const LDST_BH_IMM5_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rt",
        bits: &[BitRange { lsb: 0, width: 3 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 3, width: 3 }],
    },
    OperandField {
        name: "imm5",
        bits: &[BitRange { lsb: 6, width: 5 }],
    },
];

const BH_OP_RT: usize = 0;
const BH_OP_RN: usize = 1;
const BH_OP_IMM5: usize = 2;
const BH_OP_ENV: usize = 3;

const BH_RN_BASE_OFFSET: u32 = 0x1000;

fn prop_bh_rn_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[BH_OP_RT] as usize;
    let rn = ops[BH_OP_RN] as usize;
    if rt == rn {
        return Ok(());
    }
    if post.reg.r[rn] == pre.reg.r[rn] {
        Ok(())
    } else {
        Err(PropFailure::new(
            "Rn must not change (load/store byte/half)",
        ))
    }
}

// ===== LDRB Rt, [Rn, #imm5] =====

fn setup_ldrb_imm5(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[BH_OP_RN] as usize;
    let imm5 = ops[BH_OP_IMM5] as u32;
    let init_mem = ops[BH_OP_ENV] as u8;
    let rn_base = state.reg.pc.wrapping_add(BH_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;
    let addr = rn_base.wrapping_add(imm5);
    bus.write8(&(), addr, init_mem)
        .expect("setup_ldrb_imm5: MockBus write8 must succeed");
}

fn prop_ldrb_result(_pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rt = ops[BH_OP_RT] as usize;
    let init_mem = ops[BH_OP_ENV] as u32;
    if post.reg.r[rt] == init_mem {
        Ok(())
    } else {
        Err(PropFailure::new("LDRB Rt != zero_extend(memory_byte)"))
    }
}

const LDRB_IMM5_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "imm5",
        kind: OperandKind::Immediate { min: 0, max: 31 },
    },
    OperandDef {
        name: "init_mem_value",
        kind: OperandKind::Immediate { min: 0, max: 255 },
    },
];

const LDRB_IMM5_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == zero_extend(byte)",
        check: PropertyCheck::Custom(prop_ldrb_result),
    },
    Property {
        name: "Rn unchanged (unless Rt==Rn)",
        check: PropertyCheck::Custom(prop_bh_rn_unchanged_unless_aliased),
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

pub const LDRB_IMM5: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRB (Thumb-16, imm5)",
    encoding: Encoding {
        base: 0x0000_7800,
        width: 2,
        operand_fields: LDST_BH_IMM5_FIELDS,
    },
    operands: LDRB_IMM5_OPERANDS,
    setup: setup_ldrb_imm5,
    execute: execute_thumb16,
    properties: LDRB_IMM5_PROPERTIES,
};

// ===== STRB Rt, [Rn, #imm5] =====

fn setup_strb_imm5(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rt = ops[BH_OP_RT] as usize;
    let rn = ops[BH_OP_RN] as usize;
    let init_rt = ops[BH_OP_ENV] as u32;
    state.reg.r[rt] = init_rt;
    let rn_base = state.reg.pc.wrapping_add(BH_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;
}

fn prop_strb_mem_written(
    pre: &CpuState,
    _post: &CpuState,
    post_bus: &MockBus,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[BH_OP_RT] as usize;
    let rn = ops[BH_OP_RN] as usize;
    let imm5 = ops[BH_OP_IMM5] as u32;
    let rn_base = pre.reg.r[rn];
    let addr = rn_base.wrapping_add(imm5);
    let expected = (pre.reg.r[rt] & 0xFF) as u8;
    let actual = post_bus.peek_u8(addr);
    if actual == expected {
        Ok(())
    } else {
        Err(PropFailure::new("STRB memory_byte != Rt & 0xFF"))
    }
}

const STRB_IMM5_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "imm5",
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

const STRB_IMM5_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "Rn unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 1 },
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

pub const STRB_IMM5_BUS_PROPERTIES: &[BusProperty<CpuState>] = &[BusProperty {
    name: "memory_byte == Rt & 0xFF",
    check: prop_strb_mem_written,
}];

pub const STRB_IMM5: InstructionSpec<CpuState> = InstructionSpec {
    name: "STRB (Thumb-16, imm5)",
    encoding: Encoding {
        base: 0x0000_7000,
        width: 2,
        operand_fields: LDST_BH_IMM5_FIELDS,
    },
    operands: STRB_IMM5_OPERANDS,
    setup: setup_strb_imm5,
    execute: execute_thumb16,
    properties: STRB_IMM5_PROPERTIES,
};

// ===== LDRH Rt, [Rn, #imm5] =====

fn setup_ldrh_imm5(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[BH_OP_RN] as usize;
    let imm5 = ops[BH_OP_IMM5] as u32;
    let init_mem = ops[BH_OP_ENV] as u16;
    let rn_base = state.reg.pc.wrapping_add(BH_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;
    let addr = rn_base.wrapping_add(imm5 * 2);
    bus.write16(&(), addr, init_mem)
        .expect("setup_ldrh_imm5: MockBus write16 must succeed");
}

fn prop_ldrh_result(_pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rt = ops[BH_OP_RT] as usize;
    let init_mem = ops[BH_OP_ENV] as u32;
    if post.reg.r[rt] == init_mem {
        Ok(())
    } else {
        Err(PropFailure::new("LDRH Rt != zero_extend(memory_halfword)"))
    }
}

const LDRH_IMM5_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "imm5",
        kind: OperandKind::Immediate { min: 0, max: 31 },
    },
    OperandDef {
        name: "init_mem_value",
        kind: OperandKind::Immediate { min: 0, max: 65535 },
    },
];

const LDRH_IMM5_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == zero_extend(halfword)",
        check: PropertyCheck::Custom(prop_ldrh_result),
    },
    Property {
        name: "Rn unchanged (unless Rt==Rn)",
        check: PropertyCheck::Custom(prop_bh_rn_unchanged_unless_aliased),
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

pub const LDRH_IMM5: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRH (Thumb-16, imm5)",
    encoding: Encoding {
        base: 0x0000_8800,
        width: 2,
        operand_fields: LDST_BH_IMM5_FIELDS,
    },
    operands: LDRH_IMM5_OPERANDS,
    setup: setup_ldrh_imm5,
    execute: execute_thumb16,
    properties: LDRH_IMM5_PROPERTIES,
};

// ===== STRH Rt, [Rn, #imm5] =====

fn setup_strh_imm5(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rt = ops[BH_OP_RT] as usize;
    let rn = ops[BH_OP_RN] as usize;
    let init_rt = ops[BH_OP_ENV] as u32;
    state.reg.r[rt] = init_rt;
    let rn_base = state.reg.pc.wrapping_add(BH_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;
}

fn prop_strh_mem_written(
    pre: &CpuState,
    _post: &CpuState,
    post_bus: &MockBus,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[BH_OP_RT] as usize;
    let rn = ops[BH_OP_RN] as usize;
    let imm5 = ops[BH_OP_IMM5] as u32;
    let rn_base = pre.reg.r[rn];
    let addr = rn_base.wrapping_add(imm5 * 2);
    let expected = (pre.reg.r[rt] & 0xFFFF) as u16;
    let actual = post_bus.peek_u16(addr);
    if actual == expected {
        Ok(())
    } else {
        Err(PropFailure::new("STRH memory_half != Rt & 0xFFFF"))
    }
}

const STRH_IMM5_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "imm5",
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

const STRH_IMM5_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "Rn unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 1 },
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

pub const STRH_IMM5_BUS_PROPERTIES: &[BusProperty<CpuState>] = &[BusProperty {
    name: "memory_half == Rt & 0xFFFF",
    check: prop_strh_mem_written,
}];

pub const STRH_IMM5: InstructionSpec<CpuState> = InstructionSpec {
    name: "STRH (Thumb-16, imm5)",
    encoding: Encoding {
        base: 0x0000_8000,
        width: 2,
        operand_fields: LDST_BH_IMM5_FIELDS,
    },
    operands: STRH_IMM5_OPERANDS,
    setup: setup_strh_imm5,
    execute: execute_thumb16,
    properties: STRH_IMM5_PROPERTIES,
};

/// Matcher wiring for this family. Co-located with the spec consts so a
/// new spec without a `MatchEntry` is visible in the same diff (S-D1;
/// a missing wiring once hid a 2.06M-word decoder-only gap).
pub const THUMB16_LOAD_STORE_IMM_MATCH_ENTRIES: &[MatchEntry<CpuState>] = &[
    match_entry(&LDR_IMM5),
    match_entry(&STR_IMM5),
    match_entry(&LDRB_IMM5),
    match_entry(&STRB_IMM5),
    match_entry(&LDRH_IMM5),
    match_entry(&STRH_IMM5),
    match_entry(&LDR_SP_IMM8),
    match_entry(&LDR_LITERAL),
];
