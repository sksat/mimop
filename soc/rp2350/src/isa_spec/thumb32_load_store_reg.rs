//! Thumb-32 register-offset load/store specs.
//!
//! Phase S-2 Steps 136-138: LDR/STR/LDRB/LDRH/STRB/STRH/LDRSB/LDRSH.W
//! register form T2 (Rn + Rm << imm2). Shared helpers live in the parent
//! module (`use super::*`).

use super::*;

// ---------------------------------------------------------------------------
// Phase S-2 Step 136 — LDR.W register form T2 (M33-only)
// ---------------------------------------------------------------------------
//
// Thumb-32 LDR.W with register-offset addressing (T2 form). Same hw1
// shape as the imm forms but hw2[11]=0 selects the register form.
//
// Encoding (T2):
//   hw1 = 1111 1000 0101 Rn   (S=0, U=0, size=10 word, L=1)
//   hw2 = Rt 0 0 0 0 0 0 imm2 Rm
//
// In u32 (hw2 << 16) | hw1:
//   - Rn   at [3:0]   (4 bits)
//   - Rm   at [19:16] (4 bits)
//   - imm2 at [21:20] (2 bits, LSL shift amount, 0..=3; hw2[5:4])
//   - Rt   at [31:28] (4 bits)
//
// Base: u32 = 0x0000_F850.
//
// Operation:
//   addr = Rn + (Rm << imm2)
//   Rt   = memory_word[addr]
// Rn / Rm unchanged. PC += 4. No flag updates.
//
// Aliasing constraint: Rn != Rm is required to keep `addr` predictable.
// Rt / Rn / Rm are typed as `Immediate` with disjoint domains (encoded
// identically to Register fields, only the proptest strategy differs).
//
// Address alignment: Rm is seeded to `rm_word << 2` (always a multiple
// of 4), so `(Rm << imm2)` and hence `addr` is word-aligned for any
// imm2 in 0..=3.

const LDR_REG_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rt",
        bits: &[BitRange { lsb: 28, width: 4 }],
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
        name: "imm2",
        bits: &[BitRange { lsb: 20, width: 2 }],
    },
];

const LDR_REG_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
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
        name: "imm2",
        kind: OperandKind::Immediate { min: 0, max: 3 },
    },
    OperandDef {
        name: "rm_word",
        kind: OperandKind::Immediate { min: 0, max: 0x3F },
    },
    OperandDef {
        name: "init_mem_value",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

fn setup_ldr_reg_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm2 = ops[3] as u32;
    let init_mem = ops[5] as u32;
    let addr = seed_reg_offset_addr(state, rn, rm, imm2, (ops[4] as u32) << 2);
    for (i, b) in init_mem.to_le_bytes().iter().enumerate() {
        bus.write8(&(), addr.wrapping_add(i as u32), *b)
            .expect("setup_ldr_reg_w: MockBus write8 must succeed");
    }
}

fn prop_ldr_reg_w_result(_pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rt = ops[0] as u8;
    let init_mem = ops[5] as u32;
    if post.reg.read_reg(rt) == init_mem {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDR.W (reg) Rt != memory[Rn + (Rm << imm2)]",
        ))
    }
}

fn prop_ldr_reg_w_rn_rm_unchanged(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    if rt != rn && post.reg.read_reg(rn) != pre.reg.read_reg(rn) {
        return Err(PropFailure::new("LDR.W (reg) must not modify Rn"));
    }
    if rt != rm && post.reg.read_reg(rm) != pre.reg.read_reg(rm) {
        return Err(PropFailure::new("LDR.W (reg) must not modify Rm"));
    }
    Ok(())
}

const LDR_REG_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == memory[Rn + (Rm << imm2)]",
        check: PropertyCheck::Custom(prop_ldr_reg_w_result),
    },
    Property {
        name: "Rn / Rm unchanged (no writeback)",
        check: PropertyCheck::Custom(prop_ldr_reg_w_rn_rm_unchanged),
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

pub const LDR_REG_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDR.W Rt, [Rn, Rm, LSL #imm2] (Thumb-32, T2 register)",
    encoding: Encoding {
        base: 0x0000_F850,
        width: 4,
        operand_fields: LDR_REG_W_FIELDS,
    },
    operands: LDR_REG_W_OPERANDS,
    setup: setup_ldr_reg_w,
    execute: execute_thumb16,
    properties: LDR_REG_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 137 — STR/LDRB/LDRH/STRB/STRH.W register form T2 (5 specs)
// ---------------------------------------------------------------------------
//
// Companions to LDR_REG_W (Step 136): Thumb-32 register-offset T2 form
// for word-store and byte/halfword load/store. Same hw1 shape as the
// imm forms but hw2[11]=0 selects the register form. hw2[11:6]=000000
// is required by the decoder.
//
// Bases (u32 = (hw2 << 16) | hw1):
//   STR.W   reg: 0x0000_F840  (size=10, L=0)
//   LDRB.W  reg: 0x0000_F810  (size=00, L=1)
//   LDRH.W  reg: 0x0000_F830  (size=01, L=1)
//   STRB.W  reg: 0x0000_F800  (size=00, L=0)
//   STRH.W  reg: 0x0000_F820  (size=01, L=0)
//
// In u32:
//   - Rn   at [3:0]   (4 bits)
//   - Rm   at [19:16] (4 bits)
//   - imm2 at [21:20] (2 bits, hw2[5:4])
//   - Rt   at [31:28] (4 bits)
//
// Operations: addr = Rn + (Rm << imm2);
//   STR.W:  memory_word[addr] = Rt
//   LDRB.W: Rt = zero_extend(memory_byte[addr])
//   LDRH.W: Rt = zero_extend(memory_halfword[addr])
//   STRB.W: memory_byte[addr] = Rt[7:0]
//   STRH.W: memory_halfword[addr] = Rt[15:0]
//
// Aliasing: Rt / Rn / Rm declared with disjoint Immediate domains
// (5/9/12-style ranges) so the runner never picks Rn == Rm.

const REG_W_T2_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rt",
        bits: &[BitRange { lsb: 28, width: 4 }],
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
        name: "imm2",
        bits: &[BitRange { lsb: 20, width: 2 }],
    },
];

// ===== STR.W register form (with init_Rt for store value) =====

const STR_REG_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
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
        name: "imm2",
        kind: OperandKind::Immediate { min: 0, max: 3 },
    },
    OperandDef {
        name: "rm_word",
        kind: OperandKind::Immediate { min: 0, max: 0x3F },
    },
    OperandDef {
        name: "init_Rt",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

const REG_W_T2_RN_BASE_OFFSET: u32 = 0x1000;

/// Seed Rn (base) and Rm (scaled offset) for a register-offset access and
/// return the effective address, handling the Rn == Rm alias: a single
/// register then serves as both base and offset, so
/// `addr = v + (v << imm2) = v * (1 + 2^imm2)` — pick `v` so `addr` lands
/// mid-window (~PC + 0x1000). Computing the address from the *post-seed
/// register state* keeps every alias combination consistent with the
/// pre-state-based property checks.
fn seed_reg_offset_addr(state: &mut CpuState, rn: u8, rm: u8, imm2: u32, rm_val: u32) -> u32 {
    if rn == rm {
        let target = state
            .reg
            .pc()
            .wrapping_add(REG_W_T2_RN_BASE_OFFSET + (rm_val & 0x3F0));
        let v = target / (1 + (1u32 << imm2));
        state.reg.write_reg(rn, v);
    } else {
        state.reg.write_reg(rm, rm_val);
        state
            .reg
            .write_reg(rn, state.reg.pc().wrapping_add(REG_W_T2_RN_BASE_OFFSET));
    }
    state
        .reg
        .read_reg(rn)
        .wrapping_add(state.reg.read_reg(rm) << imm2)
}

fn setup_str_reg_w(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rt = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm2 = ops[3] as u32;
    // Seed Rt first: on Rt==Rn/Rt==Rm aliases the base/offset seed wins,
    // and the bus property derives its expectation from the pre-state.
    state.reg.write_reg(rt, ops[5] as u32);
    let _ = seed_reg_offset_addr(state, rn, rm, imm2, (ops[4] as u32) << 2);
}

fn prop_str_reg_w_mem(
    pre: &CpuState,
    _post: &CpuState,
    post_bus: &MockBus,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm2 = ops[3] as u32;
    let addr = pre
        .reg
        .read_reg(rn)
        .wrapping_add(pre.reg.read_reg(rm) << imm2);
    let expected = pre.reg.read_reg(rt);
    if post_bus.peek_u32(addr) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "STR.W (reg) memory_word[Rn + (Rm << imm2)] != Rt",
        ))
    }
}

const STR_REG_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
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

pub const STR_REG_W_BUS_PROPERTIES: &[BusProperty<CpuState>] = &[BusProperty {
    name: "memory_word[Rn + (Rm << imm2)] == Rt",
    check: prop_str_reg_w_mem,
}];

pub const STR_REG_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "STR.W Rt, [Rn, Rm, LSL #imm2] (Thumb-32, T2 register)",
    encoding: Encoding {
        base: 0x0000_F840,
        width: 4,
        operand_fields: REG_W_T2_FIELDS,
    },
    operands: STR_REG_W_OPERANDS,
    setup: setup_str_reg_w,
    execute: execute_thumb16,
    properties: STR_REG_W_PROPERTIES,
};

// ===== LDRB.W register form (byte zero-extend load) =====

const LDRB_REG_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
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
        name: "imm2",
        kind: OperandKind::Immediate { min: 0, max: 3 },
    },
    OperandDef {
        name: "rm_byte",
        kind: OperandKind::Immediate { min: 0, max: 0xFF },
    },
    OperandDef {
        name: "init_mem_byte",
        kind: OperandKind::Immediate { min: 0, max: 0xFF },
    },
];

fn setup_ldrb_reg_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm2 = ops[3] as u32;
    let init_mem = ops[5] as u8;
    let addr = seed_reg_offset_addr(state, rn, rm, imm2, ops[4] as u32);
    bus.write8(&(), addr, init_mem)
        .expect("setup_ldrb_reg_w: MockBus write8 must succeed");
}

fn prop_ldrb_reg_w_result(
    _pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as u8;
    let init_mem = ops[5] as u32;
    if post.reg.read_reg(rt) == init_mem {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDRB.W (reg) Rt != zero_extend(memory_byte[addr])",
        ))
    }
}

const LDRB_REG_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == zero_extend(memory_byte[Rn + (Rm << imm2)])",
        check: PropertyCheck::Custom(prop_ldrb_reg_w_result),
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

pub const LDRB_REG_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRB.W Rt, [Rn, Rm, LSL #imm2] (Thumb-32, T2 register)",
    encoding: Encoding {
        base: 0x0000_F810,
        width: 4,
        operand_fields: REG_W_T2_FIELDS,
    },
    operands: LDRB_REG_W_OPERANDS,
    setup: setup_ldrb_reg_w,
    execute: execute_thumb16,
    properties: LDRB_REG_W_PROPERTIES,
};

// ===== LDRH.W register form (halfword zero-extend load) =====

const LDRH_REG_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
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
        name: "imm2",
        kind: OperandKind::Immediate { min: 0, max: 3 },
    },
    OperandDef {
        name: "rm_half",
        kind: OperandKind::Immediate { min: 0, max: 0x7F },
    },
    OperandDef {
        name: "init_mem_half",
        kind: OperandKind::Immediate {
            min: 0,
            max: 0xFFFF,
        },
    },
];

fn setup_ldrh_reg_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm2 = ops[3] as u32;
    let init_mem = ops[5] as u16;
    let addr = seed_reg_offset_addr(state, rn, rm, imm2, (ops[4] as u32) << 1);
    for (i, b) in init_mem.to_le_bytes().iter().enumerate() {
        bus.write8(&(), addr.wrapping_add(i as u32), *b)
            .expect("setup_ldrh_reg_w: MockBus write8 must succeed");
    }
}

fn prop_ldrh_reg_w_result(
    _pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as u8;
    let init_mem = ops[5] as u32;
    if post.reg.read_reg(rt) == init_mem {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDRH.W (reg) Rt != zero_extend(memory_halfword[addr])",
        ))
    }
}

const LDRH_REG_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == zero_extend(memory_halfword[Rn + (Rm << imm2)])",
        check: PropertyCheck::Custom(prop_ldrh_reg_w_result),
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

pub const LDRH_REG_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRH.W Rt, [Rn, Rm, LSL #imm2] (Thumb-32, T2 register)",
    encoding: Encoding {
        base: 0x0000_F830,
        width: 4,
        operand_fields: REG_W_T2_FIELDS,
    },
    operands: LDRH_REG_W_OPERANDS,
    setup: setup_ldrh_reg_w,
    execute: execute_thumb16,
    properties: LDRH_REG_W_PROPERTIES,
};

// ===== STRB.W register form (byte store) =====

const STRB_REG_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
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
        name: "imm2",
        kind: OperandKind::Immediate { min: 0, max: 3 },
    },
    OperandDef {
        name: "rm_byte",
        kind: OperandKind::Immediate { min: 0, max: 0xFF },
    },
    OperandDef {
        name: "init_Rt",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

fn setup_strb_reg_w(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rt = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm2 = ops[3] as u32;
    // Seed Rt first: on Rt==Rn/Rt==Rm aliases the base/offset seed wins,
    // and the bus property derives its expectation from the pre-state.
    state.reg.write_reg(rt, ops[5] as u32);
    let _ = seed_reg_offset_addr(state, rn, rm, imm2, ops[4] as u32);
}

fn prop_strb_reg_w_mem(
    pre: &CpuState,
    _post: &CpuState,
    post_bus: &MockBus,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm2 = ops[3] as u32;
    let addr = pre
        .reg
        .read_reg(rn)
        .wrapping_add(pre.reg.read_reg(rm) << imm2);
    let expected = pre.reg.read_reg(rt) as u8;
    if post_bus.peek_u8(addr) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "STRB.W (reg) memory_byte[Rn + (Rm << imm2)] != Rt[7:0]",
        ))
    }
}

const STRB_REG_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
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

pub const STRB_REG_W_BUS_PROPERTIES: &[BusProperty<CpuState>] = &[BusProperty {
    name: "memory_byte[Rn + (Rm << imm2)] == Rt[7:0]",
    check: prop_strb_reg_w_mem,
}];

pub const STRB_REG_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "STRB.W Rt, [Rn, Rm, LSL #imm2] (Thumb-32, T2 register)",
    encoding: Encoding {
        base: 0x0000_F800,
        width: 4,
        operand_fields: REG_W_T2_FIELDS,
    },
    operands: STRB_REG_W_OPERANDS,
    setup: setup_strb_reg_w,
    execute: execute_thumb16,
    properties: STRB_REG_W_PROPERTIES,
};

// ===== STRH.W register form (halfword store) =====

const STRH_REG_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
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
        name: "imm2",
        kind: OperandKind::Immediate { min: 0, max: 3 },
    },
    OperandDef {
        name: "rm_half",
        kind: OperandKind::Immediate { min: 0, max: 0x7F },
    },
    OperandDef {
        name: "init_Rt",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

fn setup_strh_reg_w(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rt = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm2 = ops[3] as u32;
    // Seed Rt first: on Rt==Rn/Rt==Rm aliases the base/offset seed wins,
    // and the bus property derives its expectation from the pre-state.
    state.reg.write_reg(rt, ops[5] as u32);
    let _ = seed_reg_offset_addr(state, rn, rm, imm2, (ops[4] as u32) << 1);
}

fn prop_strh_reg_w_mem(
    pre: &CpuState,
    _post: &CpuState,
    post_bus: &MockBus,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm2 = ops[3] as u32;
    let addr = pre
        .reg
        .read_reg(rn)
        .wrapping_add(pre.reg.read_reg(rm) << imm2);
    let expected = pre.reg.read_reg(rt) as u16;
    if post_bus.peek_u16(addr) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "STRH.W (reg) memory_halfword[Rn + (Rm << imm2)] != Rt[15:0]",
        ))
    }
}

const STRH_REG_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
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

pub const STRH_REG_W_BUS_PROPERTIES: &[BusProperty<CpuState>] = &[BusProperty {
    name: "memory_halfword[Rn + (Rm << imm2)] == Rt[15:0]",
    check: prop_strh_reg_w_mem,
}];

pub const STRH_REG_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "STRH.W Rt, [Rn, Rm, LSL #imm2] (Thumb-32, T2 register)",
    encoding: Encoding {
        base: 0x0000_F820,
        width: 4,
        operand_fields: REG_W_T2_FIELDS,
    },
    operands: STRH_REG_W_OPERANDS,
    setup: setup_strh_reg_w,
    execute: execute_thumb16,
    properties: STRH_REG_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 138 — LDRSB.W / LDRSH.W register form T2 (2 specs)
// ---------------------------------------------------------------------------
//
// Signed-load companions to LDRB_REG_W / LDRH_REG_W (Step 137). Same
// T2 register-form encoding shape, only the S bit (hw1[8]) is set.
//
// Bases (u32 = (hw2 << 16) | hw1):
//   LDRSB.W reg: 0x0000_F910  (S=1, U=0, size=00, L=1)
//   LDRSH.W reg: 0x0000_F930  (S=1, U=0, size=01, L=1)
//
// Operations: addr = Rn + (Rm << imm2)
//   LDRSB.W: Rt = sign_extend(memory_byte[addr])
//   LDRSH.W: Rt = sign_extend(memory_halfword[addr])  (addr halfword-aligned)
//
// Same disjoint-domain trick as Step 136-137: Rt / Rn / Rm with
// non-overlapping ranges (5 / 9 / 12) to guarantee Rn != Rm.

const LDRSB_REG_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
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
        name: "imm2",
        kind: OperandKind::Immediate { min: 0, max: 3 },
    },
    OperandDef {
        name: "rm_byte",
        kind: OperandKind::Immediate { min: 0, max: 0xFF },
    },
    OperandDef {
        name: "init_mem_byte",
        kind: OperandKind::Immediate { min: 0, max: 0xFF },
    },
];

fn setup_ldrsb_reg_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm2 = ops[3] as u32;
    let init_mem = ops[5] as u8;
    let addr = seed_reg_offset_addr(state, rn, rm, imm2, ops[4] as u32);
    bus.write8(&(), addr, init_mem)
        .expect("setup_ldrsb_reg_w: MockBus write8 must succeed");
}

fn prop_ldrsb_reg_w_result(
    _pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as u8;
    let init_mem = ops[5] as u8;
    let expected = (init_mem as i8) as i32 as u32;
    if post.reg.read_reg(rt) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDRSB.W (reg) Rt != sign_extend(memory_byte[addr])",
        ))
    }
}

const LDRSB_REG_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == sign_extend(memory_byte[Rn + (Rm << imm2)])",
        check: PropertyCheck::Custom(prop_ldrsb_reg_w_result),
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

pub const LDRSB_REG_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRSB.W Rt, [Rn, Rm, LSL #imm2] (Thumb-32, T2 register)",
    encoding: Encoding {
        base: 0x0000_F910,
        width: 4,
        operand_fields: REG_W_T2_FIELDS,
    },
    operands: LDRSB_REG_W_OPERANDS,
    setup: setup_ldrsb_reg_w,
    execute: execute_thumb16,
    properties: LDRSB_REG_W_PROPERTIES,
};

// ===== LDRSH.W register form (halfword sign-extend load) =====

const LDRSH_REG_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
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
        name: "imm2",
        kind: OperandKind::Immediate { min: 0, max: 3 },
    },
    OperandDef {
        name: "rm_half",
        kind: OperandKind::Immediate { min: 0, max: 0x7F },
    },
    OperandDef {
        name: "init_mem_half",
        kind: OperandKind::Immediate {
            min: 0,
            max: 0xFFFF,
        },
    },
];

fn setup_ldrsh_reg_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm2 = ops[3] as u32;
    let init_mem = ops[5] as u16;
    let addr = seed_reg_offset_addr(state, rn, rm, imm2, (ops[4] as u32) << 1);
    for (i, b) in init_mem.to_le_bytes().iter().enumerate() {
        bus.write8(&(), addr.wrapping_add(i as u32), *b)
            .expect("setup_ldrsh_reg_w: MockBus write8 must succeed");
    }
}

fn prop_ldrsh_reg_w_result(
    _pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as u8;
    let init_mem = ops[5] as u16;
    let expected = (init_mem as i16) as i32 as u32;
    if post.reg.read_reg(rt) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDRSH.W (reg) Rt != sign_extend(memory_halfword[addr])",
        ))
    }
}

const LDRSH_REG_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == sign_extend(memory_halfword[Rn + (Rm << imm2)])",
        check: PropertyCheck::Custom(prop_ldrsh_reg_w_result),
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

pub const LDRSH_REG_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRSH.W Rt, [Rn, Rm, LSL #imm2] (Thumb-32, T2 register)",
    encoding: Encoding {
        base: 0x0000_F930,
        width: 4,
        operand_fields: REG_W_T2_FIELDS,
    },
    operands: LDRSH_REG_W_OPERANDS,
    setup: setup_ldrsh_reg_w,
    execute: execute_thumb16,
    properties: LDRSH_REG_W_PROPERTIES,
};

/// Matcher wiring for this family. Co-located with the spec consts so a
/// new spec without a `MatchEntry` is visible in the same diff (S-D1;
/// a missing wiring once hid a 2.06M-word decoder-only gap).
pub const THUMB32_LOAD_STORE_REG_MATCH_ENTRIES: &[MatchEntry<CpuState>] = &[
    match_entry(&LDR_REG_W),
    match_entry(&STR_REG_W),
    match_entry(&LDRB_REG_W),
    match_entry(&LDRH_REG_W),
    match_entry(&STRB_REG_W),
    match_entry(&STRH_REG_W),
    match_entry(&LDRSB_REG_W),
    match_entry(&LDRSH_REG_W),
];
