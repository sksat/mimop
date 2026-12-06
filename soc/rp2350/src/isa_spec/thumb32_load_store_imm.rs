//! Thumb-32 immediate-offset load/store specs.
//!
//! Phase S-2 Steps 100-105 (T3 positive imm12 word/byte/half/signed loads
//! and stores + LDR.W literal T2) and Steps 122-125 (T4 negative-offset
//! imm8 families) plus the LDRT/STRT unprivileged family and its
//! `ldrt_family_load_properties!` macro. Shared helpers live in the parent
//! module (`use super::*`).

use super::*;

// ---------------------------------------------------------------------------
// Phase S-2 Step 100 — LDR.W (immediate, T3) — Thumb-32 word load (M33-only)
// ---------------------------------------------------------------------------
//
// Wide-form LDR with positive 12-bit unsigned offset, no writeback.
//
// Encoding (T3):
//   hw1 = 1111 1000 1101 Rn    (S=0, U=1, size=10 word, L=1 load)
//   hw2 = Rt imm12              (Rt at [15:12], imm12 at [11:0])
//
// Effective address: Rn + imm12 (byte offset, no scaling).
//
// In u32 (hw2 << 16) | hw1:
//   - Rn at [3:0]      (4 bits)
//   - imm12 at [27:16] (12 bits, low 2 forced to 0 → word-aligned)
//   - Rt at [31:28]    (4 bits)
//
// Base: u32 = 0x0000_F8D0.
//
// The imm12 field carries the raw 12-bit byte offset — any alignment.
//
// Operation:
//   Rt = memory_word[Rn + imm12]
// Rn unchanged (no writeback). PC += 4. No flag updates.

const LDR_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rt",
        bits: &[BitRange { lsb: 28, width: 4 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "imm12",
        bits: &[BitRange { lsb: 16, width: 12 }],
    },
];

const LDR_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rn",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "imm12",
        kind: OperandKind::Immediate { min: 0, max: 4095 },
    },
    OperandDef {
        name: "init_mem_value",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

const LDR_W_RN_BASE_OFFSET: u32 = 0x1000;

fn setup_ldr_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as u8;
    let imm12 = ops[2] as u32;
    let init_mem = ops[3] as u32;
    let rn_base = state.reg.pc().wrapping_add(LDR_W_RN_BASE_OFFSET);
    state.reg.write_reg(rn, rn_base);
    let addr = rn_base.wrapping_add(imm12);
    // Write byte-by-byte so unaligned addresses (imm12 not ≡ 0 mod 4) work
    // with the aligned-only MockBus (the executor uses read32_any which
    // reassembles from byte reads).
    for (i, b) in init_mem.to_le_bytes().iter().enumerate() {
        bus.write8(&(), addr.wrapping_add(i as u32), *b)
            .expect("setup_ldr_w: MockBus write8 must succeed");
    }
}

fn prop_ldr_w_result(_pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rt = ops[0] as u8;
    let init_mem = ops[3] as u32;
    if post.reg.read_reg(rt) == init_mem {
        Ok(())
    } else {
        Err(PropFailure::new("LDR.W Rt != memory[Rn + imm12]"))
    }
}

fn prop_ldr_w_rn_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as u8;
    let rn = ops[1] as u8;
    if rt == rn {
        return Ok(());
    }
    if post.reg.read_reg(rn) == pre.reg.read_reg(rn) {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDR.W must not modify Rn (no writeback in T3)",
        ))
    }
}

const LDR_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == memory[Rn + imm12]",
        check: PropertyCheck::Custom(prop_ldr_w_result),
    },
    Property {
        name: "Rn unchanged (T3 no writeback, unless Rt == Rn)",
        check: PropertyCheck::Custom(prop_ldr_w_rn_unchanged_unless_aliased),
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

pub const LDR_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDR.W Rt, [Rn, #imm12] (Thumb-32, T3)",
    encoding: Encoding {
        base: 0x0000_F8D0,
        width: 4,
        operand_fields: LDR_W_FIELDS,
    },
    operands: LDR_W_OPERANDS,
    setup: setup_ldr_w,
    execute: execute_thumb16,
    properties: LDR_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 101 — STR.W T3 wide-form word store (M33-only)
// ---------------------------------------------------------------------------
//
// Companion to Step 100's LDR.W. Same encoding shape (positive 12-bit
// unsigned offset, no writeback) with L=0.
//
// Encoding (T3):
//   hw1 = 1111 1000 1100 Rn   (S=0, U=1, size=10 word, L=0)
//   hw2 = Rt imm12
//
// In u32: Rn at [3:0], imm12 at [27:16] (full 12-bit raw byte offset),
// Rt at [31:28].
//
// Base: 0x0000_F8C0.
//
// Operation:
//   memory_word[Rn + imm12] = Rt
// Rt and Rn unchanged. PC += 4. No flag updates.

const STR_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rt",
        bits: &[BitRange { lsb: 28, width: 4 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "imm12",
        bits: &[BitRange { lsb: 16, width: 12 }],
    },
];

const STR_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rn",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "imm12",
        kind: OperandKind::Immediate { min: 0, max: 4095 },
    },
    OperandDef {
        name: "init_Rt",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

const STR_W_RN_BASE_OFFSET: u32 = 0x1000;

fn setup_str_w(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rt = ops[0] as u8;
    let rn = ops[1] as u8;
    let init_rt = ops[3] as u32;
    // Rt first, then Rn — under Rt == Rn aliasing the Rn write wins and
    // the shared register holds rn_base; the bus property reads
    // pre.read_reg(rt) (post-setup snapshot) for the expected stored value,
    // so aliasing is handled uniformly.
    state.reg.write_reg(rt, init_rt);
    let rn_base = state.reg.pc().wrapping_add(STR_W_RN_BASE_OFFSET);
    state.reg.write_reg(rn, rn_base);
}

fn prop_str_w_mem_written(
    pre: &CpuState,
    _post: &CpuState,
    post_bus: &MockBus,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as u8;
    let rn = ops[1] as u8;
    let imm12 = ops[2] as u32;
    let rn_base = pre.reg.read_reg(rn);
    let addr = rn_base.wrapping_add(imm12);
    let expected = pre.reg.read_reg(rt);
    let actual = post_bus.peek_u32(addr);
    if actual == expected {
        Ok(())
    } else {
        Err(PropFailure::new("STR.W memory_word[Rn + imm12] != Rt"))
    }
}

const STR_W_PROPERTIES: &[Property<CpuState>] = &[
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const STR_W_BUS_PROPERTIES: &[BusProperty<CpuState>] = &[BusProperty {
    name: "memory_word[Rn + imm12] == Rt",
    check: prop_str_w_mem_written,
}];

pub const STR_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "STR.W Rt, [Rn, #imm12] (Thumb-32, T3)",
    encoding: Encoding {
        base: 0x0000_F8C0,
        width: 4,
        operand_fields: STR_W_FIELDS,
    },
    operands: STR_W_OPERANDS,
    setup: setup_str_w,
    execute: execute_thumb16,
    properties: STR_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 102 — LDRB.W / STRB.W T3 byte load/store (M33-only)
// ---------------------------------------------------------------------------
//
// Thumb-32 byte forms of the T3 load/store family. Same encoding
// shape as LDR.W / STR.W (Steps 100/101) but with size = 00.
//
// Encoding (T3):
//   hw1 = 1111 1000 0 U 00 L Rn
//   hw2 = Rt imm12
//
// With U=1, S=0:
//   LDRB.W (L=1): hw1 base = 0xF890, Rt != 15 (Rt=15 is the PLD hint)
//   STRB.W (L=0): hw1 base = 0xF880
//
// In u32 (hw2 << 16) | hw1:
//   - Rn at [3:0]
//   - imm12 at [27:16]   (full 12 bits, no alignment for byte access)
//   - Rt at [31:28]
//
// Operations:
//   LDRB.W: Rt = zero_extend(memory_byte[Rn + imm12])
//   STRB.W: memory_byte[Rn + imm12] = Rt & 0xFF
// PC += 4. No flag updates.

const LDRB_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rt",
        bits: &[BitRange { lsb: 28, width: 4 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "imm12",
        bits: &[BitRange { lsb: 16, width: 12 }],
    },
];

const LDRB_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rn",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "imm12",
        kind: OperandKind::Immediate { min: 0, max: 4095 },
    },
    OperandDef {
        name: "init_mem_byte",
        kind: OperandKind::Immediate { min: 0, max: 255 },
    },
];

const LDRB_W_RN_BASE_OFFSET: u32 = 0x1000;

fn setup_ldrb_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as u8;
    let imm12 = ops[2] as u32;
    let init_mem = ops[3] as u8;
    let rn_base = state.reg.pc().wrapping_add(LDRB_W_RN_BASE_OFFSET);
    state.reg.write_reg(rn, rn_base);
    let addr = rn_base.wrapping_add(imm12);
    bus.write8(&(), addr, init_mem)
        .expect("setup_ldrb_w: MockBus write8 must succeed");
}

fn prop_ldrb_w_result(_pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rt = ops[0] as u8;
    let init_mem = ops[3] as u32; // zero-extended u8
    if post.reg.read_reg(rt) == init_mem {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDRB.W Rt != zero_extend(memory_byte[Rn + imm12])",
        ))
    }
}

fn prop_ldrb_w_rn_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as u8;
    let rn = ops[1] as u8;
    if rt == rn {
        return Ok(());
    }
    if post.reg.read_reg(rn) == pre.reg.read_reg(rn) {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDRB.W must not modify Rn (T3 no writeback, unless Rt == Rn)",
        ))
    }
}

const LDRB_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == zero_extend(memory_byte[Rn + imm12])",
        check: PropertyCheck::Custom(prop_ldrb_w_result),
    },
    Property {
        name: "Rn unchanged (T3 no writeback, unless Rt == Rn)",
        check: PropertyCheck::Custom(prop_ldrb_w_rn_unchanged_unless_aliased),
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

pub const LDRB_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRB.W Rt, [Rn, #imm12] (Thumb-32, T3)",
    encoding: Encoding {
        base: 0x0000_F890,
        width: 4,
        operand_fields: LDRB_W_FIELDS,
    },
    operands: LDRB_W_OPERANDS,
    setup: setup_ldrb_w,
    execute: execute_thumb16,
    properties: LDRB_W_PROPERTIES,
};

// ===== STRB.W T3 =====

const STRB_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rn",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "imm12",
        kind: OperandKind::Immediate { min: 0, max: 4095 },
    },
    OperandDef {
        name: "init_Rt",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

const STRB_W_RN_BASE_OFFSET: u32 = 0x1000;

fn setup_strb_w(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rt = ops[0] as u8;
    let rn = ops[1] as u8;
    let init_rt = ops[3] as u32;
    state.reg.write_reg(rt, init_rt);
    let rn_base = state.reg.pc().wrapping_add(STRB_W_RN_BASE_OFFSET);
    state.reg.write_reg(rn, rn_base);
}

fn prop_strb_w_mem_written(
    pre: &CpuState,
    _post: &CpuState,
    post_bus: &MockBus,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as u8;
    let rn = ops[1] as u8;
    let imm12 = ops[2] as u32;
    let rn_base = pre.reg.read_reg(rn);
    let addr = rn_base.wrapping_add(imm12);
    let expected = (pre.reg.read_reg(rt) & 0xFF) as u8;
    let actual = post_bus.peek_u8(addr);
    if actual == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "STRB.W memory_byte[Rn + imm12] != Rt & 0xFF",
        ))
    }
}

const STRB_W_PROPERTIES: &[Property<CpuState>] = &[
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const STRB_W_BUS_PROPERTIES: &[BusProperty<CpuState>] = &[BusProperty {
    name: "memory_byte[Rn + imm12] == Rt & 0xFF",
    check: prop_strb_w_mem_written,
}];

pub const STRB_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "STRB.W Rt, [Rn, #imm12] (Thumb-32, T3)",
    encoding: Encoding {
        base: 0x0000_F880,
        width: 4,
        operand_fields: LDRB_W_FIELDS,
    },
    operands: STRB_W_OPERANDS,
    setup: setup_strb_w,
    execute: execute_thumb16,
    properties: STRB_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 103 — LDRH.W / STRH.W T3 halfword load/store (M33-only)
// ---------------------------------------------------------------------------
//
// Thumb-32 halfword forms of the T3 load/store family. Same encoding
// shape as LDR.W / STR.W (Steps 100/101) and LDRB.W / STRB.W
// (Step 102) but with size = 01.
//
// Encoding (T3, S=0, U=1):
//   hw1 = 1111 1000 0 1 01 L Rn
//   LDRH.W (L=1): hw1 base = 0xF8B0
//   STRH.W (L=0): hw1 base = 0xF8A0
//
// In u32 (hw2 << 16) | hw1:
//   - Rn at [3:0]
//   - imm12 at [27:16]   (full 12-bit raw byte offset)
//   - Rt at [31:28]
//
// Operations:
//   LDRH.W: Rt = zero_extend(memory_half[Rn + imm12])
//   STRH.W: memory_half[Rn + imm12] = Rt & 0xFFFF
// PC += 4. No flag updates.

const LDRH_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rt",
        bits: &[BitRange { lsb: 28, width: 4 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "imm12",
        bits: &[BitRange { lsb: 16, width: 12 }],
    },
];

const LDRH_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rn",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "imm12",
        kind: OperandKind::Immediate { min: 0, max: 4095 },
    },
    OperandDef {
        name: "init_mem_half",
        kind: OperandKind::Immediate { min: 0, max: 65535 },
    },
];

const LDRH_W_RN_BASE_OFFSET: u32 = 0x1000;

fn setup_ldrh_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as u8;
    let imm12 = ops[2] as u32;
    let init_mem = ops[3] as u16;
    let rn_base = state.reg.pc().wrapping_add(LDRH_W_RN_BASE_OFFSET);
    state.reg.write_reg(rn, rn_base);
    let addr = rn_base.wrapping_add(imm12);
    // Write byte-by-byte for unaligned-address support.
    for (i, b) in init_mem.to_le_bytes().iter().enumerate() {
        bus.write8(&(), addr.wrapping_add(i as u32), *b)
            .expect("setup_ldrh_w: MockBus write8 must succeed");
    }
}

fn prop_ldrh_w_result(_pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rt = ops[0] as u8;
    let init_mem = ops[3] as u32; // zero-extended u16
    if post.reg.read_reg(rt) == init_mem {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDRH.W Rt != zero_extend(memory_half[Rn + imm12])",
        ))
    }
}

fn prop_ldrh_w_rn_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as u8;
    let rn = ops[1] as u8;
    if rt == rn {
        return Ok(());
    }
    if post.reg.read_reg(rn) == pre.reg.read_reg(rn) {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDRH.W must not modify Rn (T3 no writeback, unless Rt == Rn)",
        ))
    }
}

const LDRH_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == zero_extend(memory_half[Rn + imm12])",
        check: PropertyCheck::Custom(prop_ldrh_w_result),
    },
    Property {
        name: "Rn unchanged (T3 no writeback, unless Rt == Rn)",
        check: PropertyCheck::Custom(prop_ldrh_w_rn_unchanged_unless_aliased),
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

pub const LDRH_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRH.W Rt, [Rn, #imm12] (Thumb-32, T3)",
    encoding: Encoding {
        base: 0x0000_F8B0,
        width: 4,
        operand_fields: LDRH_W_FIELDS,
    },
    operands: LDRH_W_OPERANDS,
    setup: setup_ldrh_w,
    execute: execute_thumb16,
    properties: LDRH_W_PROPERTIES,
};

// ===== STRH.W T3 =====

const STRH_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rn",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "imm12",
        kind: OperandKind::Immediate { min: 0, max: 4095 },
    },
    OperandDef {
        name: "init_Rt",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

const STRH_W_RN_BASE_OFFSET: u32 = 0x1000;

fn setup_strh_w(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rt = ops[0] as u8;
    let rn = ops[1] as u8;
    let init_rt = ops[3] as u32;
    state.reg.write_reg(rt, init_rt);
    let rn_base = state.reg.pc().wrapping_add(STRH_W_RN_BASE_OFFSET);
    state.reg.write_reg(rn, rn_base);
}

fn prop_strh_w_mem_written(
    pre: &CpuState,
    _post: &CpuState,
    post_bus: &MockBus,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as u8;
    let rn = ops[1] as u8;
    let imm12 = ops[2] as u32;
    let rn_base = pre.reg.read_reg(rn);
    let addr = rn_base.wrapping_add(imm12);
    let expected = (pre.reg.read_reg(rt) & 0xFFFF) as u16;
    let actual = post_bus.peek_u16(addr);
    if actual == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "STRH.W memory_half[Rn + imm12] != Rt & 0xFFFF",
        ))
    }
}

const STRH_W_PROPERTIES: &[Property<CpuState>] = &[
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const STRH_W_BUS_PROPERTIES: &[BusProperty<CpuState>] = &[BusProperty {
    name: "memory_half[Rn + imm12] == Rt & 0xFFFF",
    check: prop_strh_w_mem_written,
}];

pub const STRH_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "STRH.W Rt, [Rn, #imm12] (Thumb-32, T3)",
    encoding: Encoding {
        base: 0x0000_F8A0,
        width: 4,
        operand_fields: LDRH_W_FIELDS,
    },
    operands: STRH_W_OPERANDS,
    setup: setup_strh_w,
    execute: execute_thumb16,
    properties: STRH_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 104 — LDRSB.W / LDRSH.W T3 signed byte/half load (M33-only)
// ---------------------------------------------------------------------------
//
// Thumb-32 sign-extending load forms of the T3 family. Same encoding
// shape as LDR.W / LDRB.W / LDRH.W (Steps 100/102/103) but with S = 1
// (sign-extend on load). Rounds out the T3 load coverage: word, byte
// (zero-extend), halfword (zero-extend), byte (sign-extend), halfword
// (sign-extend).
//
// Encoding (T3):
//   hw1 = 1111 1001 size 1 Rn   (S=1, U=1, L=1)
//   hw2 = Rt imm12
//
// LDRSB.W (size=00): hw1 base = 0xF990   (Rt != 15; Rt=15 is the PLI hint)
// LDRSH.W (size=01): hw1 base = 0xF9B0
//
// Operations:
//   LDRSB.W: Rt = sign_extend(memory_byte[Rn + imm12])
//   LDRSH.W: Rt = sign_extend(memory_half[Rn + imm12])  (halfword-aligned)
// PC += 4. No flag updates.

// ===== LDRSB.W =====

const LDRSB_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rt",
        bits: &[BitRange { lsb: 28, width: 4 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "imm12",
        bits: &[BitRange { lsb: 16, width: 12 }],
    },
];

const LDRSB_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rn",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "imm12",
        kind: OperandKind::Immediate { min: 0, max: 4095 },
    },
    OperandDef {
        name: "init_mem_byte",
        kind: OperandKind::Immediate { min: 0, max: 255 },
    },
];

const LDRS_W_RN_BASE_OFFSET: u32 = 0x1000;

fn setup_ldrsb_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as u8;
    let imm12 = ops[2] as u32;
    let init_mem = ops[3] as u8;
    let rn_base = state.reg.pc().wrapping_add(LDRS_W_RN_BASE_OFFSET);
    state.reg.write_reg(rn, rn_base);
    let addr = rn_base.wrapping_add(imm12);
    bus.write8(&(), addr, init_mem)
        .expect("setup_ldrsb_w: MockBus write8 must succeed");
}

fn prop_ldrsb_w_result(_pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rt = ops[0] as u8;
    let init_mem = ops[3] as u8 as i8 as i32 as u32; // sign-extend byte → u32
    if post.reg.read_reg(rt) == init_mem {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDRSB.W Rt != sign_extend(memory_byte[Rn + imm12])",
        ))
    }
}

fn prop_ldrs_w_rn_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as u8;
    let rn = ops[1] as u8;
    if rt == rn {
        return Ok(());
    }
    if post.reg.read_reg(rn) == pre.reg.read_reg(rn) {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDRSB.W/LDRSH.W must not modify Rn (T3 no writeback, unless Rt == Rn)",
        ))
    }
}

const LDRSB_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == sign_extend(memory_byte[Rn + imm12])",
        check: PropertyCheck::Custom(prop_ldrsb_w_result),
    },
    Property {
        name: "Rn unchanged (unless Rt == Rn)",
        check: PropertyCheck::Custom(prop_ldrs_w_rn_unchanged_unless_aliased),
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

pub const LDRSB_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRSB.W Rt, [Rn, #imm12] (Thumb-32, T3)",
    encoding: Encoding {
        base: 0x0000_F990,
        width: 4,
        operand_fields: LDRSB_W_FIELDS,
    },
    operands: LDRSB_W_OPERANDS,
    setup: setup_ldrsb_w,
    execute: execute_thumb16,
    properties: LDRSB_W_PROPERTIES,
};

// ===== LDRSH.W =====

const LDRSH_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rt",
        bits: &[BitRange { lsb: 28, width: 4 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "imm12",
        bits: &[BitRange { lsb: 16, width: 12 }],
    },
];

const LDRSH_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rn",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "imm12",
        kind: OperandKind::Immediate { min: 0, max: 4095 },
    },
    OperandDef {
        name: "init_mem_half",
        kind: OperandKind::Immediate { min: 0, max: 65535 },
    },
];

fn setup_ldrsh_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as u8;
    let imm12 = ops[2] as u32;
    let init_mem = ops[3] as u16;
    let rn_base = state.reg.pc().wrapping_add(LDRS_W_RN_BASE_OFFSET);
    state.reg.write_reg(rn, rn_base);
    let addr = rn_base.wrapping_add(imm12);
    // Write byte-by-byte for unaligned-address support.
    for (i, b) in init_mem.to_le_bytes().iter().enumerate() {
        bus.write8(&(), addr.wrapping_add(i as u32), *b)
            .expect("setup_ldrsh_w: MockBus write8 must succeed");
    }
}

fn prop_ldrsh_w_result(_pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rt = ops[0] as u8;
    let init_mem = ops[3] as u16 as i16 as i32 as u32; // sign-extend halfword → u32
    if post.reg.read_reg(rt) == init_mem {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDRSH.W Rt != sign_extend(memory_half[Rn + imm12])",
        ))
    }
}

const LDRSH_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == sign_extend(memory_half[Rn + imm12])",
        check: PropertyCheck::Custom(prop_ldrsh_w_result),
    },
    Property {
        name: "Rn unchanged (unless Rt == Rn)",
        check: PropertyCheck::Custom(prop_ldrs_w_rn_unchanged_unless_aliased),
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

pub const LDRSH_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRSH.W Rt, [Rn, #imm12] (Thumb-32, T3)",
    encoding: Encoding {
        base: 0x0000_F9B0,
        width: 4,
        operand_fields: LDRSH_W_FIELDS,
    },
    operands: LDRSH_W_OPERANDS,
    setup: setup_ldrsh_w,
    execute: execute_thumb16,
    properties: LDRSH_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 105 — LDR.W (literal, T2) — Thumb-32 PC-relative load (M33)
// ---------------------------------------------------------------------------
//
// Thumb-32 wide-form PC-relative literal word load. Same group as the
// Step 100 LDR.W (T3 immediate) but with Rn = PC = 15 (encoded into the
// base) and the 12-bit offset interpreted as positive (U = 1) or
// negative (U = 0). This spec covers the U = 1 form.
//
// Encoding (T2, U=1):
//   hw1 = 1111 1000 1101 1111   = 0xF8DF
//   hw2 = Rt imm12
//
// Effective address: Align(PC, 4) + imm12 = literal_base_pc() + imm12.
// The imm12 field carries the raw 12-bit byte offset — any alignment.
//
// In u32 (hw2 << 16) | hw1:
//   - imm12 at [27:16] (full 12-bit raw byte offset)
//   - Rt at [31:28]
//
// Base: u32 = 0x0000_F8DF.
//
// Operation:
//   Rt = memory_word[literal_base_pc() + imm12]
// PC += 4. No flag updates. No register-bank changes (Rn = 15 is
// implicit PC, not r15).

const LDR_LITERAL_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rt",
        bits: &[BitRange { lsb: 28, width: 4 }],
    },
    OperandField {
        name: "imm12",
        bits: &[BitRange { lsb: 16, width: 12 }],
    },
];

const LDR_LITERAL_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "imm12",
        kind: OperandKind::Immediate { min: 0, max: 4095 },
    },
    OperandDef {
        name: "init_mem_value",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

fn setup_ldr_literal_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let imm12 = ops[1] as u32;
    let init_mem = ops[2] as u32;
    let base = state.reg.literal_base_pc();
    let addr = base.wrapping_add(imm12);
    // Write byte-by-byte so unaligned addresses (imm12 not ≡ 0 mod 4) work
    // with the aligned-only MockBus (the executor uses read32_any which
    // reassembles from byte reads).
    for (i, b) in init_mem.to_le_bytes().iter().enumerate() {
        bus.write8(&(), addr.wrapping_add(i as u32), *b)
            .expect("setup_ldr_literal_w: MockBus write8 must succeed");
    }
}

fn prop_ldr_literal_w_result(
    _pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as u8;
    let init_mem = ops[2] as u32;
    if post.reg.read_reg(rt) == init_mem {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDR.W literal Rt != memory_word[Align(PC,4) + imm12]",
        ))
    }
}

const LDR_LITERAL_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == memory_word[Align(PC, 4) + imm12]",
        check: PropertyCheck::Custom(prop_ldr_literal_w_result),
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

pub const LDR_LITERAL_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDR.W Rt, [PC, #imm12] (Thumb-32, T2 literal)",
    encoding: Encoding {
        base: 0x0000_F8DF,
        width: 4,
        operand_fields: LDR_LITERAL_W_FIELDS,
    },
    operands: LDR_LITERAL_W_OPERANDS,
    setup: setup_ldr_literal_w,
    execute: execute_thumb16,
    properties: LDR_LITERAL_W_PROPERTIES,
};

// ===========================================================================
// LDRB_LITERAL_W / LDRH_LITERAL_W / LDRSB_LITERAL_W / LDRSH_LITERAL_W
//
// Thumb-32 PC-relative literal loads for byte/halfword/signed-byte/signed-half.
// These are the Rn=15 cases of decode_load_store_single for ops Ldrb/Ldrh/
// Ldrsb/Ldrsh (U=1, positive offset only, mirroring LDR_LITERAL_W).
//
// hw1 layout (bits[15:9]=1111100, Rn=1111=PC):
//   LDRB  (S=0, U=1, size=00, L=1): hw1 = 0xF89F  base u32 = 0x0000_F89F
//   LDRH  (S=0, U=1, size=01, L=1): hw1 = 0xF8BF  base u32 = 0x0000_F8BF
//   LDRSB (S=1, U=1, size=00, L=1): hw1 = 0xF99F  base u32 = 0x0000_F99F
//   LDRSH (S=1, U=1, size=01, L=1): hw1 = 0xF9BF  base u32 = 0x0000_F9BF
//
// hw2 = Rt : imm12 (16 bits). Effective address: Align(PC,4) + imm12.
// For halfword loads imm12 must be even; the spec encodes imm12_half at
// u32[27:17] (11 bits, multiply by 2 in setup). Byte loads accept any imm12.
//
// Operations (U=1 — positive offset form):
//   LDRB:  Rt = zero_extend(memory_byte[literal_base_pc() + imm12])
//   LDRH:  Rt = zero_extend(memory_half[literal_base_pc() + imm12])
//   LDRSB: Rt = sign_extend(memory_byte[literal_base_pc() + imm12])
//   LDRSH: Rt = sign_extend(memory_half[literal_base_pc() + imm12])
// PC += 4. No flag updates. No register-bank changes (Rn=15 is implicit PC).
// ===========================================================================

// ---------------------------------------------------------------------------
// LDRB_LITERAL_W — zero-extend byte, PC-relative
// ---------------------------------------------------------------------------

const LDRB_LITERAL_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rt",
        bits: &[BitRange { lsb: 28, width: 4 }],
    },
    OperandField {
        name: "imm12",
        bits: &[BitRange { lsb: 16, width: 12 }],
    },
];

const LDRB_LITERAL_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "imm12",
        kind: OperandKind::Immediate { min: 0, max: 4095 },
    },
    OperandDef {
        name: "init_mem_byte",
        kind: OperandKind::Immediate { min: 0, max: 255 },
    },
];

fn setup_ldrb_literal_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let imm12 = ops[1] as u32;
    let init_mem = ops[2] as u8;
    let base = state.reg.literal_base_pc();
    let addr = base.wrapping_add(imm12);
    bus.write8(&(), addr, init_mem)
        .expect("setup_ldrb_literal_w: MockBus write8 must succeed");
}

fn prop_ldrb_literal_w_result(
    _pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as u8;
    let init_mem = ops[2] as u32; // zero-extended u8
    if post.reg.read_reg(rt) == init_mem {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDRB.W literal Rt != zero_extend(memory_byte[Align(PC,4) + imm12])",
        ))
    }
}

const LDRB_LITERAL_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == zero_extend(memory_byte[Align(PC, 4) + imm12])",
        check: PropertyCheck::Custom(prop_ldrb_literal_w_result),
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

pub const LDRB_LITERAL_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRB.W Rt, [PC, #imm12] (Thumb-32, T1 literal, zero-extend byte)",
    encoding: Encoding {
        base: 0x0000_F89F,
        width: 4,
        operand_fields: LDRB_LITERAL_W_FIELDS,
    },
    operands: LDRB_LITERAL_W_OPERANDS,
    setup: setup_ldrb_literal_w,
    execute: execute_thumb16,
    properties: LDRB_LITERAL_W_PROPERTIES,
};

// ---------------------------------------------------------------------------
// LDRH_LITERAL_W — zero-extend halfword, PC-relative
// ---------------------------------------------------------------------------
//
// imm12 must be halfword-aligned. Encode as imm12_half at u32[27:17] (11
// bits); setup multiplies by 2. This mirrors the pattern in LDRH_W.

const LDRH_LITERAL_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rt",
        bits: &[BitRange { lsb: 28, width: 4 }],
    },
    OperandField {
        name: "imm12",
        bits: &[BitRange { lsb: 16, width: 12 }],
    },
];

const LDRH_LITERAL_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "imm12",
        kind: OperandKind::Immediate { min: 0, max: 4095 },
    },
    OperandDef {
        name: "init_mem_half",
        kind: OperandKind::Immediate { min: 0, max: 65535 },
    },
];

fn setup_ldrh_literal_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let imm12 = ops[1] as u32;
    let init_mem = ops[2] as u16;
    let base = state.reg.literal_base_pc();
    let addr = base.wrapping_add(imm12);
    // Byte-wise write: the address may be unaligned (full imm12 domain)
    // and MockBus write16 is aligned-only.
    for (i, b) in init_mem.to_le_bytes().iter().enumerate() {
        bus.write8(&(), addr.wrapping_add(i as u32), *b)
            .expect("setup_ldrh_literal_w: MockBus write8 must succeed");
    }
}

fn prop_ldrh_literal_w_result(
    _pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as u8;
    let init_mem = ops[2] as u32; // zero-extended u16
    if post.reg.read_reg(rt) == init_mem {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDRH.W literal Rt != zero_extend(memory_half[Align(PC,4) + imm12])",
        ))
    }
}

const LDRH_LITERAL_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == zero_extend(memory_half[Align(PC, 4) + imm12])",
        check: PropertyCheck::Custom(prop_ldrh_literal_w_result),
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

pub const LDRH_LITERAL_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRH.W Rt, [PC, #imm12] (Thumb-32, T1 literal, zero-extend halfword)",
    encoding: Encoding {
        base: 0x0000_F8BF,
        width: 4,
        operand_fields: LDRH_LITERAL_W_FIELDS,
    },
    operands: LDRH_LITERAL_W_OPERANDS,
    setup: setup_ldrh_literal_w,
    execute: execute_thumb16,
    properties: LDRH_LITERAL_W_PROPERTIES,
};

// ---------------------------------------------------------------------------
// LDRSB_LITERAL_W — sign-extend byte, PC-relative
// ---------------------------------------------------------------------------

const LDRSB_LITERAL_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rt",
        bits: &[BitRange { lsb: 28, width: 4 }],
    },
    OperandField {
        name: "imm12",
        bits: &[BitRange { lsb: 16, width: 12 }],
    },
];

const LDRSB_LITERAL_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "imm12",
        kind: OperandKind::Immediate { min: 0, max: 4095 },
    },
    OperandDef {
        name: "init_mem_byte",
        kind: OperandKind::Immediate { min: 0, max: 255 },
    },
];

fn setup_ldrsb_literal_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let imm12 = ops[1] as u32;
    let init_mem = ops[2] as u8;
    let base = state.reg.literal_base_pc();
    let addr = base.wrapping_add(imm12);
    bus.write8(&(), addr, init_mem)
        .expect("setup_ldrsb_literal_w: MockBus write8 must succeed");
}

fn prop_ldrsb_literal_w_result(
    _pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as u8;
    let init_mem = ops[2] as u8 as i8 as i32 as u32; // sign-extend byte → u32
    if post.reg.read_reg(rt) == init_mem {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDRSB.W literal Rt != sign_extend(memory_byte[Align(PC,4) + imm12])",
        ))
    }
}

const LDRSB_LITERAL_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == sign_extend(memory_byte[Align(PC, 4) + imm12])",
        check: PropertyCheck::Custom(prop_ldrsb_literal_w_result),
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

pub const LDRSB_LITERAL_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRSB.W Rt, [PC, #imm12] (Thumb-32, T1 literal, sign-extend byte)",
    encoding: Encoding {
        base: 0x0000_F99F,
        width: 4,
        operand_fields: LDRSB_LITERAL_W_FIELDS,
    },
    operands: LDRSB_LITERAL_W_OPERANDS,
    setup: setup_ldrsb_literal_w,
    execute: execute_thumb16,
    properties: LDRSB_LITERAL_W_PROPERTIES,
};

// ---------------------------------------------------------------------------
// LDRSH_LITERAL_W — sign-extend halfword, PC-relative
// ---------------------------------------------------------------------------
//
// imm12 must be halfword-aligned. Encode as imm12_half at u32[27:17] (11
// bits); setup multiplies by 2. This mirrors the pattern in LDRSH_W.

const LDRSH_LITERAL_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rt",
        bits: &[BitRange { lsb: 28, width: 4 }],
    },
    OperandField {
        name: "imm12",
        bits: &[BitRange { lsb: 16, width: 12 }],
    },
];

const LDRSH_LITERAL_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "imm12",
        kind: OperandKind::Immediate { min: 0, max: 4095 },
    },
    OperandDef {
        name: "init_mem_half",
        kind: OperandKind::Immediate { min: 0, max: 65535 },
    },
];

fn setup_ldrsh_literal_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let imm12 = ops[1] as u32;
    let init_mem = ops[2] as u16;
    let base = state.reg.literal_base_pc();
    let addr = base.wrapping_add(imm12);
    // Byte-wise write: the address may be unaligned (full imm12 domain)
    // and MockBus write16 is aligned-only.
    for (i, b) in init_mem.to_le_bytes().iter().enumerate() {
        bus.write8(&(), addr.wrapping_add(i as u32), *b)
            .expect("setup_ldrsh_literal_w: MockBus write8 must succeed");
    }
}

fn prop_ldrsh_literal_w_result(
    _pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as u8;
    let init_mem = ops[2] as u16 as i16 as i32 as u32; // sign-extend halfword → u32
    if post.reg.read_reg(rt) == init_mem {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDRSH.W literal Rt != sign_extend(memory_half[Align(PC,4) + imm12])",
        ))
    }
}

const LDRSH_LITERAL_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == sign_extend(memory_half[Align(PC, 4) + imm12])",
        check: PropertyCheck::Custom(prop_ldrsh_literal_w_result),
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

pub const LDRSH_LITERAL_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRSH.W Rt, [PC, #imm12] (Thumb-32, T1 literal, sign-extend halfword)",
    encoding: Encoding {
        base: 0x0000_F9BF,
        width: 4,
        operand_fields: LDRSH_LITERAL_W_FIELDS,
    },
    operands: LDRSH_LITERAL_W_OPERANDS,
    setup: setup_ldrsh_literal_w,
    execute: execute_thumb16,
    properties: LDRSH_LITERAL_W_PROPERTIES,
};

// ---------------------------------------------------------------------------
// Phase S-2 Step 122 — LDR.W T4 negative-offset (M33-only)
// ---------------------------------------------------------------------------
//
// Companion to LDR.W T3 (Step 100), covering the T4 imm8+PUW encoding
// for the offset-addressing case with U=0 (negative offset). T3 only
// expresses positive 12-bit unsigned offsets; T4 with P=1, W=0, U=0
// gives access to subtractive offsets in [-255, 0]. Pre/post-indexed
// (W=1) variants are deferred — they require Rt != Rn at decode time
// which the operand framework can't enforce.
//
// Encoding (T4, P=1, U=0, W=0):
//   hw1 = 1111 1000 0101 Rn   (S=0, U=0, size=10 word, L=1)
//   hw2 = Rt 1 1 0 0 imm8     (bit 11=1, P=1, U=0, W=0)
//
// In u32 (hw2 << 16) | hw1:
//   - Rn at [3:0]      (4 bits)
//   - imm8 at [23:16]  (8 bits, low 2 forced 0 → word-aligned offset)
//   - Rt at [31:28]    (4 bits)
//
// Base: u32 = 0x0C00_F850.
//
// The imm8 field carries the raw 8-bit byte offset — any alignment.
// Load address is Rn - imm8.
//
// Operation:
//   Rt = memory_word[Rn - imm8]
// Rn unchanged (P=1, W=0 → offset addressing, no writeback).
// PC += 4. No flag updates.

const LDR_NEG_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rt",
        bits: &[BitRange { lsb: 28, width: 4 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "imm8",
        bits: &[BitRange { lsb: 16, width: 8 }],
    },
];

const LDR_NEG_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rn",
        kind: T32_REG_NO_SP,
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

const LDR_NEG_W_RN_BASE_OFFSET: u32 = 0x1000;

fn setup_ldr_neg_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as u8;
    let imm8 = ops[2] as u32;
    let init_mem = ops[3] as u32;
    let rn_base = state.reg.pc().wrapping_add(LDR_NEG_W_RN_BASE_OFFSET);
    state.reg.write_reg(rn, rn_base);
    let addr = rn_base.wrapping_sub(imm8);
    // Write byte-by-byte for unaligned-address support.
    for (i, b) in init_mem.to_le_bytes().iter().enumerate() {
        bus.write8(&(), addr.wrapping_add(i as u32), *b)
            .expect("setup_ldr_neg_w: MockBus write8 must succeed");
    }
}

fn prop_ldr_neg_w_result(_pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rt = ops[0] as u8;
    let init_mem = ops[3] as u32;
    if post.reg.read_reg(rt) == init_mem {
        Ok(())
    } else {
        Err(PropFailure::new("LDR.W (neg) Rt != memory[Rn - imm8]"))
    }
}

fn prop_ldr_neg_w_rn_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as u8;
    let rn = ops[1] as u8;
    if rt == rn {
        return Ok(());
    }
    if post.reg.read_reg(rn) == pre.reg.read_reg(rn) {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDR.W (neg) must not modify Rn (T4 P=1 W=0 has no writeback)",
        ))
    }
}

const LDR_NEG_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == memory[Rn - imm8]",
        check: PropertyCheck::Custom(prop_ldr_neg_w_result),
    },
    Property {
        name: "Rn unchanged (T4 P=1 W=0 no writeback, unless Rt == Rn)",
        check: PropertyCheck::Custom(prop_ldr_neg_w_rn_unchanged_unless_aliased),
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

pub const LDR_NEG_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDR.W Rt, [Rn, #-imm8] (Thumb-32, T4 negative offset)",
    encoding: Encoding {
        base: 0x0C00_F850,
        width: 4,
        operand_fields: LDR_NEG_W_FIELDS,
    },
    operands: LDR_NEG_W_OPERANDS,
    setup: setup_ldr_neg_w,
    execute: execute_thumb16,
    properties: LDR_NEG_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 123 — LDRB.W / LDRH.W T4 negative-offset (2 specs)
// ---------------------------------------------------------------------------
//
// Companions to LDR_NEG_W (Step 122). Same T4 encoding shape with size
// dictating byte (00) or halfword (01) load. Negative offset (U=0)
// without writeback (P=1, W=0).
//
// Encoding (T4, P=1, U=0, W=0):
//   hw1 = 1111 1000 0 0 size 1 Rn   (S=0, U=0, size, L=1)
//   hw2 = Rt 1 1 0 0 imm8           (bit 11=1, P=1, U=0, W=0)
//
// Bases (u32 = (hw2 << 16) | hw1):
//   LDRB.W (size=00): 0x0C00_F810
//   LDRH.W (size=01): 0x0C00_F830
//
// In u32:
//   - Rn at [3:0]      (4 bits)
//   - imm8 at [23:16]  (8 bits; LDRH halfword-aligns via imm8_half * 2)
//   - Rt at [31:28]    (4 bits)
//
// Operations:
//   LDRB.W: Rt = zero_extend(memory_byte[Rn - imm8])
//   LDRH.W: Rt = zero_extend(memory_halfword[Rn - imm8])  (imm8 even)
// Rn unchanged (P=1 W=0). PC += 4. No flag updates.

const LDRB_NEG_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rt",
        bits: &[BitRange { lsb: 28, width: 4 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "imm8",
        bits: &[BitRange { lsb: 16, width: 8 }],
    },
];

const LDRB_NEG_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rn",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "imm8",
        kind: OperandKind::Immediate { min: 0, max: 255 },
    },
    OperandDef {
        name: "init_mem_byte",
        kind: OperandKind::Immediate { min: 0, max: 255 },
    },
];

const LDRB_NEG_W_RN_BASE_OFFSET: u32 = 0x1000;

fn setup_ldrb_neg_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as u8;
    let imm8 = ops[2] as u32;
    let init_mem = ops[3] as u8;
    let rn_base = state.reg.pc().wrapping_add(LDRB_NEG_W_RN_BASE_OFFSET);
    state.reg.write_reg(rn, rn_base);
    let addr = rn_base.wrapping_sub(imm8);
    bus.write8(&(), addr, init_mem)
        .expect("setup_ldrb_neg_w: MockBus write8 must succeed");
}

fn prop_ldrb_neg_w_result(
    _pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as u8;
    let init_mem = ops[3] as u32;
    if post.reg.read_reg(rt) == init_mem {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDRB.W (neg) Rt != zero_extend(memory_byte[Rn - imm8])",
        ))
    }
}

fn prop_ldrb_neg_w_rn_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as u8;
    let rn = ops[1] as u8;
    if rt == rn {
        return Ok(());
    }
    if post.reg.read_reg(rn) == pre.reg.read_reg(rn) {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDRB.W (neg) must not modify Rn (T4 P=1 W=0, unless Rt == Rn)",
        ))
    }
}

const LDRB_NEG_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == zero_extend(memory_byte[Rn - imm8])",
        check: PropertyCheck::Custom(prop_ldrb_neg_w_result),
    },
    Property {
        name: "Rn unchanged (T4 P=1 W=0, unless Rt == Rn)",
        check: PropertyCheck::Custom(prop_ldrb_neg_w_rn_unchanged_unless_aliased),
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

pub const LDRB_NEG_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRB.W Rt, [Rn, #-imm8] (Thumb-32, T4 negative offset)",
    encoding: Encoding {
        base: 0x0C00_F810,
        width: 4,
        operand_fields: LDRB_NEG_W_FIELDS,
    },
    operands: LDRB_NEG_W_OPERANDS,
    setup: setup_ldrb_neg_w,
    execute: execute_thumb16,
    properties: LDRB_NEG_W_PROPERTIES,
};

// ===== LDRH.W T4 negative offset =====

const LDRH_NEG_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rt",
        bits: &[BitRange { lsb: 28, width: 4 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    // Full 8-bit raw byte offset field.
    OperandField {
        name: "imm8",
        bits: &[BitRange { lsb: 16, width: 8 }],
    },
];

const LDRH_NEG_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rn",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "imm8",
        kind: OperandKind::Immediate { min: 0, max: 255 },
    },
    OperandDef {
        name: "init_mem_half",
        kind: OperandKind::Immediate {
            min: 0,
            max: 0xFFFF,
        },
    },
];

const LDRH_NEG_W_RN_BASE_OFFSET: u32 = 0x1000;

fn setup_ldrh_neg_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as u8;
    let imm8 = ops[2] as u32;
    let init_mem = ops[3] as u16;
    let rn_base = state.reg.pc().wrapping_add(LDRH_NEG_W_RN_BASE_OFFSET);
    state.reg.write_reg(rn, rn_base);
    let addr = rn_base.wrapping_sub(imm8);
    // Write byte-by-byte for unaligned-address support.
    for (i, b) in init_mem.to_le_bytes().iter().enumerate() {
        bus.write8(&(), addr.wrapping_add(i as u32), *b)
            .expect("setup_ldrh_neg_w: MockBus write8 must succeed");
    }
}

fn prop_ldrh_neg_w_result(
    _pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as u8;
    let init_mem = ops[3] as u32;
    if post.reg.read_reg(rt) == init_mem {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDRH.W (neg) Rt != zero_extend(memory_halfword[Rn - imm8])",
        ))
    }
}

fn prop_ldrh_neg_w_rn_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as u8;
    let rn = ops[1] as u8;
    if rt == rn {
        return Ok(());
    }
    if post.reg.read_reg(rn) == pre.reg.read_reg(rn) {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDRH.W (neg) must not modify Rn (T4 P=1 W=0, unless Rt == Rn)",
        ))
    }
}

const LDRH_NEG_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == zero_extend(memory_halfword[Rn - imm8])",
        check: PropertyCheck::Custom(prop_ldrh_neg_w_result),
    },
    Property {
        name: "Rn unchanged (T4 P=1 W=0, unless Rt == Rn)",
        check: PropertyCheck::Custom(prop_ldrh_neg_w_rn_unchanged_unless_aliased),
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

pub const LDRH_NEG_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRH.W Rt, [Rn, #-imm8] (Thumb-32, T4 negative offset)",
    encoding: Encoding {
        base: 0x0C00_F830,
        width: 4,
        operand_fields: LDRH_NEG_W_FIELDS,
    },
    operands: LDRH_NEG_W_OPERANDS,
    setup: setup_ldrh_neg_w,
    execute: execute_thumb16,
    properties: LDRH_NEG_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 124 — LDRSB.W / LDRSH.W T4 negative-offset (2 specs)
// ---------------------------------------------------------------------------
//
// Signed-load companions to LDRB_NEG_W / LDRH_NEG_W (Step 123). Same
// T4 encoding shape but with S=1 (sign-extend on load). Negative offset
// (U=0) without writeback (P=1, W=0).
//
// Encoding (T4, S=1, U=0, P=1, W=0):
//   hw1 = 1111 1001 0 0 size 1 Rn   (S=1, U=0, size, L=1)
//   hw2 = Rt 1 1 0 0 imm8           (bit 11=1, P=1, U=0, W=0)
//
// Bases (u32 = (hw2 << 16) | hw1):
//   LDRSB.W (size=00): 0x0C00_F910
//   LDRSH.W (size=01): 0x0C00_F930
//
// In u32:
//   - Rn at [3:0]      (4 bits)
//   - imm8 at [23:16]  (8 bits; LDRSH halfword-aligns via imm8_half*2)
//   - Rt at [31:28]    (4 bits)
//
// Operations:
//   LDRSB.W: Rt = sign_extend(memory_byte[Rn - imm8])
//   LDRSH.W: Rt = sign_extend(memory_halfword[Rn - imm8])  (imm8 even)
// Rn unchanged (P=1 W=0). PC += 4. No flag updates.

const LDRSB_NEG_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rt",
        bits: &[BitRange { lsb: 28, width: 4 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "imm8",
        bits: &[BitRange { lsb: 16, width: 8 }],
    },
];

const LDRSB_NEG_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rn",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "imm8",
        kind: OperandKind::Immediate { min: 0, max: 255 },
    },
    OperandDef {
        name: "init_mem_byte",
        kind: OperandKind::Immediate { min: 0, max: 255 },
    },
];

const LDRSB_NEG_W_RN_BASE_OFFSET: u32 = 0x1000;

fn setup_ldrsb_neg_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as u8;
    let imm8 = ops[2] as u32;
    let init_mem = ops[3] as u8;
    let rn_base = state.reg.pc().wrapping_add(LDRSB_NEG_W_RN_BASE_OFFSET);
    state.reg.write_reg(rn, rn_base);
    let addr = rn_base.wrapping_sub(imm8);
    bus.write8(&(), addr, init_mem)
        .expect("setup_ldrsb_neg_w: MockBus write8 must succeed");
}

fn prop_ldrsb_neg_w_result(
    _pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as u8;
    let init_mem = ops[3] as u8;
    let expected = (init_mem as i8) as i32 as u32;
    if post.reg.read_reg(rt) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDRSB.W (neg) Rt != sign_extend(memory_byte[Rn - imm8])",
        ))
    }
}

fn prop_ldrsb_neg_w_rn_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as u8;
    let rn = ops[1] as u8;
    if rt == rn {
        return Ok(());
    }
    if post.reg.read_reg(rn) == pre.reg.read_reg(rn) {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDRSB.W (neg) must not modify Rn (T4 P=1 W=0, unless Rt == Rn)",
        ))
    }
}

const LDRSB_NEG_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == sign_extend(memory_byte[Rn - imm8])",
        check: PropertyCheck::Custom(prop_ldrsb_neg_w_result),
    },
    Property {
        name: "Rn unchanged (T4 P=1 W=0, unless Rt == Rn)",
        check: PropertyCheck::Custom(prop_ldrsb_neg_w_rn_unchanged_unless_aliased),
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

pub const LDRSB_NEG_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRSB.W Rt, [Rn, #-imm8] (Thumb-32, T4 negative offset)",
    encoding: Encoding {
        base: 0x0C00_F910,
        width: 4,
        operand_fields: LDRSB_NEG_W_FIELDS,
    },
    operands: LDRSB_NEG_W_OPERANDS,
    setup: setup_ldrsb_neg_w,
    execute: execute_thumb16,
    properties: LDRSB_NEG_W_PROPERTIES,
};

// ===== LDRSH.W T4 negative offset =====

const LDRSH_NEG_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rt",
        bits: &[BitRange { lsb: 28, width: 4 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "imm8",
        bits: &[BitRange { lsb: 16, width: 8 }],
    },
];

const LDRSH_NEG_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rn",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "imm8",
        kind: OperandKind::Immediate { min: 0, max: 255 },
    },
    OperandDef {
        name: "init_mem_half",
        kind: OperandKind::Immediate {
            min: 0,
            max: 0xFFFF,
        },
    },
];

const LDRSH_NEG_W_RN_BASE_OFFSET: u32 = 0x1000;

fn setup_ldrsh_neg_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as u8;
    let imm8 = ops[2] as u32;
    let init_mem = ops[3] as u16;
    let rn_base = state.reg.pc().wrapping_add(LDRSH_NEG_W_RN_BASE_OFFSET);
    state.reg.write_reg(rn, rn_base);
    let addr = rn_base.wrapping_sub(imm8);
    // Write byte-by-byte for unaligned-address support.
    for (i, b) in init_mem.to_le_bytes().iter().enumerate() {
        bus.write8(&(), addr.wrapping_add(i as u32), *b)
            .expect("setup_ldrsh_neg_w: MockBus write8 must succeed");
    }
}

fn prop_ldrsh_neg_w_result(
    _pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as u8;
    let init_mem = ops[3] as u16;
    let expected = (init_mem as i16) as i32 as u32;
    if post.reg.read_reg(rt) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDRSH.W (neg) Rt != sign_extend(memory_halfword[Rn - imm8])",
        ))
    }
}

fn prop_ldrsh_neg_w_rn_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as u8;
    let rn = ops[1] as u8;
    if rt == rn {
        return Ok(());
    }
    if post.reg.read_reg(rn) == pre.reg.read_reg(rn) {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDRSH.W (neg) must not modify Rn (T4 P=1 W=0, unless Rt == Rn)",
        ))
    }
}

const LDRSH_NEG_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == sign_extend(memory_halfword[Rn - imm8])",
        check: PropertyCheck::Custom(prop_ldrsh_neg_w_result),
    },
    Property {
        name: "Rn unchanged (T4 P=1 W=0, unless Rt == Rn)",
        check: PropertyCheck::Custom(prop_ldrsh_neg_w_rn_unchanged_unless_aliased),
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

pub const LDRSH_NEG_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRSH.W Rt, [Rn, #-imm8] (Thumb-32, T4 negative offset)",
    encoding: Encoding {
        base: 0x0C00_F930,
        width: 4,
        operand_fields: LDRSH_NEG_W_FIELDS,
    },
    operands: LDRSH_NEG_W_OPERANDS,
    setup: setup_ldrsh_neg_w,
    execute: execute_thumb16,
    properties: LDRSH_NEG_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 125 — STR.W / STRB.W / STRH.W T4 negative-offset (3 specs)
// ---------------------------------------------------------------------------
//
// Store-side mirror of the T4 negative-offset load family
// (LDR/LDRB/LDRH, Steps 122-123). Same hw1 shape with L=0 (store).
//
// Encoding (T4 store, S=0, U=0, P=1, W=0):
//   hw1 = 1111 1000 0 0 size 0 Rn   (S=0, U=0, size, L=0)
//   hw2 = Rt 1 1 0 0 imm8           (bit 11=1, P=1, U=0, W=0)
//
// Bases (u32 = (hw2 << 16) | hw1):
//   STR.W  (size=10, word):     0x0C00_F840
//   STRB.W (size=00, byte):     0x0C00_F800
//   STRH.W (size=01, halfword): 0x0C00_F820
//
// Operations (Rn unchanged, no writeback):
//   STR.W:  memory_word[Rn - imm8] = Rt           (imm8 word-aligned)
//   STRB.W: memory_byte[Rn - imm8] = Rt[7:0]
//   STRH.W: memory_halfword[Rn - imm8] = Rt[15:0] (imm8 halfword-aligned)
// PC += 4. No flag updates.

// ===== STR.W T4 negative offset =====

const STR_NEG_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rt",
        bits: &[BitRange { lsb: 28, width: 4 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    // Full 8-bit raw byte offset field.
    OperandField {
        name: "imm8",
        bits: &[BitRange { lsb: 16, width: 8 }],
    },
];

const STR_NEG_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rn",
        kind: T32_REG_NO_SP,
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

const STR_NEG_W_RN_BASE_OFFSET: u32 = 0x1000;

fn setup_str_neg_w(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rt = ops[0] as u8;
    let rn = ops[1] as u8;
    let init_rt = ops[3] as u32;
    state.reg.write_reg(rt, init_rt);
    let rn_base = state.reg.pc().wrapping_add(STR_NEG_W_RN_BASE_OFFSET);
    state.reg.write_reg(rn, rn_base);
}

fn prop_str_neg_w_mem_written(
    pre: &CpuState,
    _post: &CpuState,
    post_bus: &MockBus,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as u8;
    let rn = ops[1] as u8;
    let imm8 = ops[2] as u32;
    let rn_base = pre.reg.read_reg(rn);
    let addr = rn_base.wrapping_sub(imm8);
    let expected = pre.reg.read_reg(rt);
    let actual = post_bus.peek_u32(addr);
    if actual == expected {
        Ok(())
    } else {
        Err(PropFailure::new("STR.W (neg) memory_word[Rn - imm8] != Rt"))
    }
}

const STR_NEG_W_PROPERTIES: &[Property<CpuState>] = &[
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const STR_NEG_W_BUS_PROPERTIES: &[BusProperty<CpuState>] = &[BusProperty {
    name: "memory_word[Rn - imm8] == Rt",
    check: prop_str_neg_w_mem_written,
}];

pub const STR_NEG_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "STR.W Rt, [Rn, #-imm8] (Thumb-32, T4 negative offset)",
    encoding: Encoding {
        base: 0x0C00_F840,
        width: 4,
        operand_fields: STR_NEG_W_FIELDS,
    },
    operands: STR_NEG_W_OPERANDS,
    setup: setup_str_neg_w,
    execute: execute_thumb16,
    properties: STR_NEG_W_PROPERTIES,
};

// ===== STRB.W T4 negative offset =====

const STRB_NEG_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rt",
        bits: &[BitRange { lsb: 28, width: 4 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "imm8",
        bits: &[BitRange { lsb: 16, width: 8 }],
    },
];

const STRB_NEG_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rn",
        kind: T32_REG_NO_SP,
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

const STRB_NEG_W_RN_BASE_OFFSET: u32 = 0x1000;

fn setup_strb_neg_w(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rt = ops[0] as u8;
    let rn = ops[1] as u8;
    let init_rt = ops[3] as u32;
    state.reg.write_reg(rt, init_rt);
    let rn_base = state.reg.pc().wrapping_add(STRB_NEG_W_RN_BASE_OFFSET);
    state.reg.write_reg(rn, rn_base);
}

fn prop_strb_neg_w_mem_written(
    pre: &CpuState,
    _post: &CpuState,
    post_bus: &MockBus,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as u8;
    let rn = ops[1] as u8;
    let imm8 = ops[2] as u32;
    let rn_base = pre.reg.read_reg(rn);
    let addr = rn_base.wrapping_sub(imm8);
    let expected = pre.reg.read_reg(rt) as u8;
    let actual = post_bus.peek_u8(addr);
    if actual == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "STRB.W (neg) memory_byte[Rn - imm8] != Rt[7:0]",
        ))
    }
}

const STRB_NEG_W_PROPERTIES: &[Property<CpuState>] = &[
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const STRB_NEG_W_BUS_PROPERTIES: &[BusProperty<CpuState>] = &[BusProperty {
    name: "memory_byte[Rn - imm8] == Rt[7:0]",
    check: prop_strb_neg_w_mem_written,
}];

pub const STRB_NEG_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "STRB.W Rt, [Rn, #-imm8] (Thumb-32, T4 negative offset)",
    encoding: Encoding {
        base: 0x0C00_F800,
        width: 4,
        operand_fields: STRB_NEG_W_FIELDS,
    },
    operands: STRB_NEG_W_OPERANDS,
    setup: setup_strb_neg_w,
    execute: execute_thumb16,
    properties: STRB_NEG_W_PROPERTIES,
};

// ===== STRH.W T4 negative offset =====

const STRH_NEG_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rt",
        bits: &[BitRange { lsb: 28, width: 4 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    // Full 8-bit raw byte offset field.
    OperandField {
        name: "imm8",
        bits: &[BitRange { lsb: 16, width: 8 }],
    },
];

const STRH_NEG_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rn",
        kind: T32_REG_NO_SP,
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

const STRH_NEG_W_RN_BASE_OFFSET: u32 = 0x1000;

fn setup_strh_neg_w(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rt = ops[0] as u8;
    let rn = ops[1] as u8;
    let init_rt = ops[3] as u32;
    state.reg.write_reg(rt, init_rt);
    let rn_base = state.reg.pc().wrapping_add(STRH_NEG_W_RN_BASE_OFFSET);
    state.reg.write_reg(rn, rn_base);
}

fn prop_strh_neg_w_mem_written(
    pre: &CpuState,
    _post: &CpuState,
    post_bus: &MockBus,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as u8;
    let rn = ops[1] as u8;
    let imm8 = ops[2] as u32;
    let rn_base = pre.reg.read_reg(rn);
    let addr = rn_base.wrapping_sub(imm8);
    let expected = pre.reg.read_reg(rt) as u16;
    let actual = post_bus.peek_u16(addr);
    if actual == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "STRH.W (neg) memory_halfword[Rn - imm8] != Rt[15:0]",
        ))
    }
}

const STRH_NEG_W_PROPERTIES: &[Property<CpuState>] = &[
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const STRH_NEG_W_BUS_PROPERTIES: &[BusProperty<CpuState>] = &[BusProperty {
    name: "memory_halfword[Rn - imm8] == Rt[15:0]",
    check: prop_strh_neg_w_mem_written,
}];

pub const STRH_NEG_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "STRH.W Rt, [Rn, #-imm8] (Thumb-32, T4 negative offset)",
    encoding: Encoding {
        base: 0x0C00_F820,
        width: 4,
        operand_fields: STRH_NEG_W_FIELDS,
    },
    operands: STRH_NEG_W_OPERANDS,
    setup: setup_strh_neg_w,
    execute: execute_thumb16,
    properties: STRH_NEG_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// LDRT/STRT family — T4 P=1,U=1,W=0 unprivileged load/store (8 specs)
// ---------------------------------------------------------------------------
//
// Per ARMv7-M A7.7.66 / ARMv8-M Mainline, the T4 bit pattern with
// P=1,U=1,W=0 is "SEE LDRT": the *unprivileged* load/store family
// (LDRT/STRT/LDRBT/STRBT/LDRHT/STRHT/LDRSBT/LDRSHT), positive imm8
// offset, no writeback. These are real instructions — real M33 silicon
// executes them. The decoder maps them to `LoadStoreImm { index: true,
// wback: false, unpriv: true }`: the executor performs the access as
// unprivileged (`BusAccessor::set_access_mode`), which only the RP2350
// MPU decorator observes (`crate::mpu`). On the specs' plain `MockBus`
// the data semantics are those of the offset form.
//
// Encoding (T4, P=1, U=1, W=0):
//   hw1 = 1111 100 S 0 size L Rn    (U_hw1=0 selects the T4/T2 group)
//   hw2 = Rt 1 1 1 0 imm8           (bit 11=1, P=1, U=1, W=0)
//
// Bases (u32 = (hw2 << 16) | hw1) — the NEG_W bases with hw2 U=1:
//   LDRT   (word load):   0x0E00_F850     STRT  (word store): 0x0E00_F840
//   LDRBT  (byte load):   0x0E00_F810     STRBT (byte store): 0x0E00_F800
//   LDRHT  (half load):   0x0E00_F830     STRHT (half store): 0x0E00_F820
//   LDRSBT (S=1 byte):    0x0E00_F910
//   LDRSHT (S=1 half):    0x0E00_F930
//
// Field/operand layouts are bit-identical to the `_NEG_W` family, so the
// `*_NEG_W_FIELDS` / `*_NEG_W_OPERANDS` consts are reused; only the base
// (U bit) and the offset *sign* in setup/properties differ. Word/half
// specs keep the aligned-only imm domain the `_NEG_W` family uses (the
// imm-widen pass will lift both families together).

const LDRT_RN_BASE_OFFSET: u32 = 0x1000;

fn setup_ldrt(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as u8;
    let imm8 = ops[2] as u32;
    let init_mem = ops[3] as u32;
    let rn_base = state.reg.pc().wrapping_add(LDRT_RN_BASE_OFFSET);
    state.reg.write_reg(rn, rn_base);
    let addr = rn_base.wrapping_add(imm8);
    // Write byte-by-byte for unaligned-address support.
    for (i, b) in init_mem.to_le_bytes().iter().enumerate() {
        bus.write8(&(), addr.wrapping_add(i as u32), *b)
            .expect("setup_ldrt: MockBus write8 must succeed");
    }
}

fn setup_ldrbt(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as u8;
    let imm8 = ops[2] as u32;
    let init_mem = ops[3] as u8;
    let rn_base = state.reg.pc().wrapping_add(LDRT_RN_BASE_OFFSET);
    state.reg.write_reg(rn, rn_base);
    let addr = rn_base.wrapping_add(imm8);
    bus.write8(&(), addr, init_mem)
        .expect("setup_ldrbt: MockBus write8 must succeed");
}

fn setup_ldrht(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as u8;
    let imm8 = ops[2] as u32;
    let init_mem = ops[3] as u16;
    let rn_base = state.reg.pc().wrapping_add(LDRT_RN_BASE_OFFSET);
    state.reg.write_reg(rn, rn_base);
    let addr = rn_base.wrapping_add(imm8);
    // Write byte-by-byte for unaligned-address support.
    for (i, b) in init_mem.to_le_bytes().iter().enumerate() {
        bus.write8(&(), addr.wrapping_add(i as u32), *b)
            .expect("setup_ldrht: MockBus write8 must succeed");
    }
}

/// Shared Rn-stability property for the five LDRT-family loads
/// (T4 P=1 W=0 — no writeback).
fn prop_ldrt_family_rn_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as u8;
    let rn = ops[1] as u8;
    if rt == rn {
        return Ok(());
    }
    if post.reg.read_reg(rn) == pre.reg.read_reg(rn) {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDRT-family must not modify Rn (T4 P=1 W=0, unless Rt == Rn)",
        ))
    }
}

fn prop_ldrt_result(_pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rt = ops[0] as u8;
    let init_mem = ops[3] as u32;
    if post.reg.read_reg(rt) == init_mem {
        Ok(())
    } else {
        Err(PropFailure::new("LDRT Rt != memory[Rn + imm8]"))
    }
}

fn prop_ldrbt_result(_pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rt = ops[0] as u8;
    let init_mem = ops[3] as u32;
    if post.reg.read_reg(rt) == init_mem {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDRBT Rt != zero_extend(memory_byte[Rn + imm8])",
        ))
    }
}

fn prop_ldrht_result(_pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rt = ops[0] as u8;
    let init_mem = ops[3] as u32;
    if post.reg.read_reg(rt) == init_mem {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDRHT Rt != zero_extend(memory_halfword[Rn + imm8])",
        ))
    }
}

fn prop_ldrsbt_result(_pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rt = ops[0] as u8;
    let init_mem = ops[3] as u8;
    let expected = (init_mem as i8) as i32 as u32;
    if post.reg.read_reg(rt) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDRSBT Rt != sign_extend(memory_byte[Rn + imm8])",
        ))
    }
}

fn prop_ldrsht_result(_pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rt = ops[0] as u8;
    let init_mem = ops[3] as u16;
    let expected = (init_mem as i16) as i32 as u32;
    if post.reg.read_reg(rt) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDRSHT Rt != sign_extend(memory_halfword[Rn + imm8])",
        ))
    }
}

macro_rules! ldrt_family_load_properties {
    ($props:ident, $result_name:expr, $result_fn:ident) => {
        const $props: &[Property<CpuState>] = &[
            Property {
                name: $result_name,
                check: PropertyCheck::Custom($result_fn),
            },
            Property {
                name: "Rn unchanged (T4 P=1 W=0, unless Rt == Rn)",
                check: PropertyCheck::Custom(prop_ldrt_family_rn_unchanged_unless_aliased),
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

ldrt_family_load_properties!(LDRT_PROPERTIES, "Rt == memory[Rn + imm8]", prop_ldrt_result);
ldrt_family_load_properties!(
    LDRBT_PROPERTIES,
    "Rt == zero_extend(memory_byte[Rn + imm8])",
    prop_ldrbt_result
);
ldrt_family_load_properties!(
    LDRHT_PROPERTIES,
    "Rt == zero_extend(memory_halfword[Rn + imm8])",
    prop_ldrht_result
);
ldrt_family_load_properties!(
    LDRSBT_PROPERTIES,
    "Rt == sign_extend(memory_byte[Rn + imm8])",
    prop_ldrsbt_result
);
ldrt_family_load_properties!(
    LDRSHT_PROPERTIES,
    "Rt == sign_extend(memory_halfword[Rn + imm8])",
    prop_ldrsht_result
);

pub const LDRT: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRT Rt, [Rn, #imm8] (Thumb-32, T4 P1U1W0 unprivileged)",
    encoding: Encoding {
        base: 0x0E00_F850,
        width: 4,
        operand_fields: LDR_NEG_W_FIELDS,
    },
    operands: LDR_NEG_W_OPERANDS,
    setup: setup_ldrt,
    execute: execute_thumb16,
    properties: LDRT_PROPERTIES,
};

pub const LDRBT: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRBT Rt, [Rn, #imm8] (Thumb-32, T4 P1U1W0 unprivileged)",
    encoding: Encoding {
        base: 0x0E00_F810,
        width: 4,
        operand_fields: LDRB_NEG_W_FIELDS,
    },
    operands: LDRB_NEG_W_OPERANDS,
    setup: setup_ldrbt,
    execute: execute_thumb16,
    properties: LDRBT_PROPERTIES,
};

pub const LDRHT: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRHT Rt, [Rn, #imm8] (Thumb-32, T4 P1U1W0 unprivileged)",
    encoding: Encoding {
        base: 0x0E00_F830,
        width: 4,
        operand_fields: LDRH_NEG_W_FIELDS,
    },
    operands: LDRH_NEG_W_OPERANDS,
    setup: setup_ldrht,
    execute: execute_thumb16,
    properties: LDRHT_PROPERTIES,
};

pub const LDRSBT: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRSBT Rt, [Rn, #imm8] (Thumb-32, T4 P1U1W0 unprivileged)",
    encoding: Encoding {
        base: 0x0E00_F910,
        width: 4,
        operand_fields: LDRSB_NEG_W_FIELDS,
    },
    operands: LDRSB_NEG_W_OPERANDS,
    setup: setup_ldrbt,
    execute: execute_thumb16,
    properties: LDRSBT_PROPERTIES,
};

pub const LDRSHT: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRSHT Rt, [Rn, #imm8] (Thumb-32, T4 P1U1W0 unprivileged)",
    encoding: Encoding {
        base: 0x0E00_F930,
        width: 4,
        operand_fields: LDRSH_NEG_W_FIELDS,
    },
    operands: LDRSH_NEG_W_OPERANDS,
    setup: setup_ldrht,
    execute: execute_thumb16,
    properties: LDRSHT_PROPERTIES,
};

// --- stores: setups only seed registers, so the `_NEG_W` setups are
// --- reused verbatim; only the bus property (addr = Rn + imm) differs.

fn prop_strt_mem_written(
    pre: &CpuState,
    _post: &CpuState,
    post_bus: &MockBus,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as u8;
    let rn = ops[1] as u8;
    let imm8 = ops[2] as u32;
    let addr = pre.reg.read_reg(rn).wrapping_add(imm8);
    if post_bus.peek_u32(addr) == pre.reg.read_reg(rt) {
        Ok(())
    } else {
        Err(PropFailure::new("STRT memory_word[Rn + imm8] != Rt"))
    }
}

fn prop_strbt_mem_written(
    pre: &CpuState,
    _post: &CpuState,
    post_bus: &MockBus,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as u8;
    let rn = ops[1] as u8;
    let imm8 = ops[2] as u32;
    let addr = pre.reg.read_reg(rn).wrapping_add(imm8);
    if post_bus.peek_u8(addr) == pre.reg.read_reg(rt) as u8 {
        Ok(())
    } else {
        Err(PropFailure::new("STRBT memory_byte[Rn + imm8] != Rt[7:0]"))
    }
}

fn prop_strht_mem_written(
    pre: &CpuState,
    _post: &CpuState,
    post_bus: &MockBus,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as u8;
    let rn = ops[1] as u8;
    let imm8 = ops[2] as u32;
    let addr = pre.reg.read_reg(rn).wrapping_add(imm8);
    if post_bus.peek_u16(addr) == pre.reg.read_reg(rt) as u16 {
        Ok(())
    } else {
        Err(PropFailure::new(
            "STRHT memory_halfword[Rn + imm8] != Rt[15:0]",
        ))
    }
}

pub const STRT_BUS_PROPERTIES: &[BusProperty<CpuState>] = &[BusProperty {
    name: "memory_word[Rn + imm8] == Rt",
    check: prop_strt_mem_written,
}];

pub const STRBT_BUS_PROPERTIES: &[BusProperty<CpuState>] = &[BusProperty {
    name: "memory_byte[Rn + imm8] == Rt[7:0]",
    check: prop_strbt_mem_written,
}];

pub const STRHT_BUS_PROPERTIES: &[BusProperty<CpuState>] = &[BusProperty {
    name: "memory_halfword[Rn + imm8] == Rt[15:0]",
    check: prop_strht_mem_written,
}];

pub const STRT: InstructionSpec<CpuState> = InstructionSpec {
    name: "STRT Rt, [Rn, #imm8] (Thumb-32, T4 P1U1W0 unprivileged)",
    encoding: Encoding {
        base: 0x0E00_F840,
        width: 4,
        operand_fields: STR_NEG_W_FIELDS,
    },
    operands: STR_NEG_W_OPERANDS,
    setup: setup_str_neg_w,
    execute: execute_thumb16,
    properties: STR_NEG_W_PROPERTIES,
};

pub const STRBT: InstructionSpec<CpuState> = InstructionSpec {
    name: "STRBT Rt, [Rn, #imm8] (Thumb-32, T4 P1U1W0 unprivileged)",
    encoding: Encoding {
        base: 0x0E00_F800,
        width: 4,
        operand_fields: STRB_NEG_W_FIELDS,
    },
    operands: STRB_NEG_W_OPERANDS,
    setup: setup_strb_neg_w,
    execute: execute_thumb16,
    properties: STRB_NEG_W_PROPERTIES,
};

pub const STRHT: InstructionSpec<CpuState> = InstructionSpec {
    name: "STRHT Rt, [Rn, #imm8] (Thumb-32, T4 P1U1W0 unprivileged)",
    encoding: Encoding {
        base: 0x0E00_F820,
        width: 4,
        operand_fields: STRH_NEG_W_FIELDS,
    },
    operands: STRH_NEG_W_OPERANDS,
    setup: setup_strh_neg_w,
    execute: execute_thumb16,
    properties: STRH_NEG_W_PROPERTIES,
};

// ===========================================================================
// LDR/LDRB/LDRH/LDRSB/LDRSH_LITERAL_NEG_W — U=0 (negative offset) literal
//
// The Rn=15, U=0 cases of decode_load_store_single: effective address is
// Align(PC,4) − imm12. hw1 bases are the U=1 literal bases with bit7 (U)
// cleared:
//
//   LDR   (S=0, size=10): hw1 = 0xF85F   LDRB  (S=0, size=00): 0xF81F
//   LDRH  (S=0, size=01): hw1 = 0xF83F   LDRSB (S=1, size=00): 0xF91F
//   LDRSH (S=1, size=01): hw1 = 0xF93F
//
// # Runner geometry: PC relocation
//
// The runner places the instruction at the RAM-window base with PC on it,
// so a *negative* PC-relative offset would underflow the MockBus window.
// Setup therefore relocates: it copies the 4 instruction bytes the runner
// wrote at the window base up to base + 0x2000 and points PC there, which
// keeps Align(PC,4) − imm12 inside the window for the whole imm12 domain.
//
// # imm12 domain starts at 8 (annotated)
//
// For imm12 in 1..8 the loaded bytes overlap the instruction's own
// encoding (a real architectural self-read!), so setup's seeded memory
// value would corrupt the instruction before fetch. Those 8 imm values
// are excluded from the domain and accounted via
// `ImmediateRangeNarrowing` on the MatchEntry.
// ===========================================================================

const LIT_NEG_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rt",
        bits: &[BitRange { lsb: 28, width: 4 }],
    },
    OperandField {
        name: "imm12",
        bits: &[BitRange { lsb: 16, width: 12 }],
    },
];

/// Copy the instruction the runner placed at the window base up to
/// base + 0x2000 and point PC there (see the family comment). Returns
/// the new `literal_base_pc()` for address computation.
fn relocate_pc_for_negative_literal(state: &mut CpuState, bus: &mut MockBus) -> u32 {
    let old_pc = state.reg.pc();
    let new_pc = old_pc.wrapping_add(0x2000);
    for i in 0..4u32 {
        let b = bus
            .read8(&(), old_pc.wrapping_add(i))
            .expect("relocate: read instruction byte");
        bus.write8(&(), new_pc.wrapping_add(i), b)
            .expect("relocate: write instruction byte");
    }
    state.reg.set_pc(new_pc);
    state.reg.literal_base_pc()
}

fn setup_ldr_literal_neg_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let imm12 = ops[1] as u32;
    let init_mem = ops[2] as u32;
    let base = relocate_pc_for_negative_literal(state, bus);
    let addr = base.wrapping_sub(imm12);
    for (i, b) in init_mem.to_le_bytes().iter().enumerate() {
        bus.write8(&(), addr.wrapping_add(i as u32), *b)
            .expect("setup_ldr_literal_neg_w: MockBus write8 must succeed");
    }
}

fn setup_ldrb_literal_neg_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let imm12 = ops[1] as u32;
    let init_mem = ops[2] as u8;
    let base = relocate_pc_for_negative_literal(state, bus);
    bus.write8(&(), base.wrapping_sub(imm12), init_mem)
        .expect("setup_ldrb_literal_neg_w: MockBus write8 must succeed");
}

fn setup_ldrh_literal_neg_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let imm12 = ops[1] as u32;
    let init_mem = ops[2] as u16;
    let base = relocate_pc_for_negative_literal(state, bus);
    let addr = base.wrapping_sub(imm12);
    for (i, b) in init_mem.to_le_bytes().iter().enumerate() {
        bus.write8(&(), addr.wrapping_add(i as u32), *b)
            .expect("setup_ldrh_literal_neg_w: MockBus write8 must succeed");
    }
}

fn prop_ldr_literal_neg_w_result(
    _pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as u8;
    let init_mem = ops[2] as u32;
    if post.reg.read_reg(rt) == init_mem {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDR.W literal Rt != memory_word[Align(PC,4) - imm12]",
        ))
    }
}

fn prop_ldrb_literal_neg_w_result(
    _pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as u8;
    let init_mem = ops[2] as u32; // zero-extended u8
    if post.reg.read_reg(rt) == init_mem {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDRB.W literal Rt != zero_extend(memory_byte[Align(PC,4) - imm12])",
        ))
    }
}

fn prop_ldrh_literal_neg_w_result(
    _pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as u8;
    let init_mem = ops[2] as u32; // zero-extended u16
    if post.reg.read_reg(rt) == init_mem {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDRH.W literal Rt != zero_extend(memory_half[Align(PC,4) - imm12])",
        ))
    }
}

fn prop_ldrsb_literal_neg_w_result(
    _pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as u8;
    let expected = ops[2] as u8 as i8 as i32 as u32;
    if post.reg.read_reg(rt) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDRSB.W literal Rt != sign_extend(memory_byte[Align(PC,4) - imm12])",
        ))
    }
}

fn prop_ldrsh_literal_neg_w_result(
    _pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as u8;
    let expected = ops[2] as u16 as i16 as i32 as u32;
    if post.reg.read_reg(rt) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDRSH.W literal Rt != sign_extend(memory_half[Align(PC,4) - imm12])",
        ))
    }
}

macro_rules! lit_neg_properties {
    ($name:ident, $display:expr, $result_prop:ident) => {
        const $name: &[Property<CpuState>] = &[
            Property {
                name: $display,
                check: PropertyCheck::Custom($result_prop),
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

lit_neg_properties!(
    LDR_LITERAL_NEG_W_PROPERTIES,
    "Rt == memory_word[Align(PC, 4) - imm12]",
    prop_ldr_literal_neg_w_result
);
lit_neg_properties!(
    LDRB_LITERAL_NEG_W_PROPERTIES,
    "Rt == zero_extend(memory_byte[Align(PC, 4) - imm12])",
    prop_ldrb_literal_neg_w_result
);
lit_neg_properties!(
    LDRH_LITERAL_NEG_W_PROPERTIES,
    "Rt == zero_extend(memory_half[Align(PC, 4) - imm12])",
    prop_ldrh_literal_neg_w_result
);
lit_neg_properties!(
    LDRSB_LITERAL_NEG_W_PROPERTIES,
    "Rt == sign_extend(memory_byte[Align(PC, 4) - imm12])",
    prop_ldrsb_literal_neg_w_result
);
lit_neg_properties!(
    LDRSH_LITERAL_NEG_W_PROPERTIES,
    "Rt == sign_extend(memory_half[Align(PC, 4) - imm12])",
    prop_ldrsh_literal_neg_w_result
);

macro_rules! lit_neg_operands {
    ($name:ident, $init_name:literal, $init_max:expr) => {
        const $name: &[OperandDef] = &[
            OperandDef {
                name: "Rt",
                kind: T32_REG_NO_SP,
            },
            // min 8: smaller offsets self-read the instruction encoding
            // (see family comment); accounted via ImmediateRangeNarrowing.
            OperandDef {
                name: "imm12",
                kind: OperandKind::Immediate { min: 8, max: 4095 },
            },
            OperandDef {
                name: $init_name,
                kind: OperandKind::Immediate {
                    min: 0,
                    max: $init_max,
                },
            },
        ];
    };
}

lit_neg_operands!(
    LDR_LITERAL_NEG_W_OPERANDS,
    "init_mem_value",
    u32::MAX as u64
);
lit_neg_operands!(LDRB_LITERAL_NEG_W_OPERANDS, "init_mem_byte", 255);
lit_neg_operands!(LDRH_LITERAL_NEG_W_OPERANDS, "init_mem_half", 65535);
lit_neg_operands!(LDRSB_LITERAL_NEG_W_OPERANDS, "init_mem_byte", 255);
lit_neg_operands!(LDRSH_LITERAL_NEG_W_OPERANDS, "init_mem_half", 65535);

thumb32_spec!(
    LDR_LITERAL_NEG_W,
    "LDR.W Rt, [PC, #-imm12] (Thumb-32, T2 literal)",
    0x0000_F85F,
    LIT_NEG_W_FIELDS,
    LDR_LITERAL_NEG_W_OPERANDS,
    setup_ldr_literal_neg_w,
    LDR_LITERAL_NEG_W_PROPERTIES
);
thumb32_spec!(
    LDRB_LITERAL_NEG_W,
    "LDRB.W Rt, [PC, #-imm12] (Thumb-32, T1 literal, zero-extend byte)",
    0x0000_F81F,
    LIT_NEG_W_FIELDS,
    LDRB_LITERAL_NEG_W_OPERANDS,
    setup_ldrb_literal_neg_w,
    LDRB_LITERAL_NEG_W_PROPERTIES
);
thumb32_spec!(
    LDRH_LITERAL_NEG_W,
    "LDRH.W Rt, [PC, #-imm12] (Thumb-32, T1 literal, zero-extend half)",
    0x0000_F83F,
    LIT_NEG_W_FIELDS,
    LDRH_LITERAL_NEG_W_OPERANDS,
    setup_ldrh_literal_neg_w,
    LDRH_LITERAL_NEG_W_PROPERTIES
);
thumb32_spec!(
    LDRSB_LITERAL_NEG_W,
    "LDRSB.W Rt, [PC, #-imm12] (Thumb-32, T1 literal, sign-extend byte)",
    0x0000_F91F,
    LIT_NEG_W_FIELDS,
    LDRSB_LITERAL_NEG_W_OPERANDS,
    setup_ldrb_literal_neg_w,
    LDRSB_LITERAL_NEG_W_PROPERTIES
);
thumb32_spec!(
    LDRSH_LITERAL_NEG_W,
    "LDRSH.W Rt, [PC, #-imm12] (Thumb-32, T1 literal, sign-extend half)",
    0x0000_F93F,
    LIT_NEG_W_FIELDS,
    LDRSH_LITERAL_NEG_W_OPERANDS,
    setup_ldrh_literal_neg_w,
    LDRSH_LITERAL_NEG_W_PROPERTIES
);

/// Matcher wiring for this family. Co-located with the spec consts so a
/// new spec without a `MatchEntry` is visible in the same diff (S-D1;
/// a missing wiring once hid a 2.06M-word decoder-only gap).
pub const THUMB32_LOAD_STORE_IMM_MATCH_ENTRIES: &[MatchEntry<CpuState>] = &[
    match_entry_annotated(
        &LDR_LITERAL_NEG_W,
        &[CoverageGapReason::ImmediateRangeNarrowing { operand: "imm12" }],
    ),
    match_entry_annotated(
        &LDRB_LITERAL_NEG_W,
        &[CoverageGapReason::ImmediateRangeNarrowing { operand: "imm12" }],
    ),
    match_entry_annotated(
        &LDRH_LITERAL_NEG_W,
        &[CoverageGapReason::ImmediateRangeNarrowing { operand: "imm12" }],
    ),
    match_entry_annotated(
        &LDRSB_LITERAL_NEG_W,
        &[CoverageGapReason::ImmediateRangeNarrowing { operand: "imm12" }],
    ),
    match_entry_annotated(
        &LDRSH_LITERAL_NEG_W,
        &[CoverageGapReason::ImmediateRangeNarrowing { operand: "imm12" }],
    ),
    match_entry(&LDR_W),
    match_entry(&STR_W),
    match_entry(&LDRB_W),
    match_entry(&STRB_W),
    match_entry(&LDRH_W),
    match_entry(&STRH_W),
    match_entry(&LDRSB_W),
    match_entry(&LDRSH_W),
    match_entry(&LDR_LITERAL_W),
    // LDRT/STRT family — T4 P1U1W0 unprivileged load/store. Real
    // instructions (ARM "SEE LDRT"); identical semantics to the plain
    // offset form under the privileged-only model. See THUMB32_COVERAGE.md.
    match_entry(&LDRT),
    match_entry(&LDRBT),
    match_entry(&LDRHT),
    match_entry(&LDRSBT),
    match_entry(&LDRSHT),
    match_entry(&STRT),
    match_entry(&STRBT),
    match_entry(&STRHT),
    match_entry(&LDRB_LITERAL_W),
    match_entry(&LDRH_LITERAL_W),
    match_entry(&LDRSB_LITERAL_W),
    match_entry(&LDRSH_LITERAL_W),
    match_entry(&LDR_NEG_W),
    match_entry(&LDRB_NEG_W),
    match_entry(&LDRH_NEG_W),
    match_entry(&LDRSB_NEG_W),
    match_entry(&LDRSH_NEG_W),
    match_entry(&STR_NEG_W),
    match_entry(&STRB_NEG_W),
    match_entry(&STRH_NEG_W),
];
