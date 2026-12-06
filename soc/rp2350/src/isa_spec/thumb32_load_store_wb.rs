//! Thumb-32 load/store writeback specs.
//!
//! Phase S-2 Steps 139-146: LDR/STR/LDRB/LDRH/STRB/STRH/LDRSB/LDRSH.W T4
//! pre-index / post-index writeback forms, positive and negative offset.
//! Shared helpers live in the parent module (`use super::*`).

use super::*;

// ---------------------------------------------------------------------------
// Phase S-2 Step 139 — LDR.W T4 pre-index / post-index writeback (2 specs)
// ---------------------------------------------------------------------------
//
// Thumb-32 LDR.W with writeback addressing modes — first port of the
// W=1 (writeback) T4 form. The decoder rejects Rt==Rn at decode time
// (UNPREDICTABLE), so we use the disjoint-domain trick (Rt in 0..=4,
// Rn in 5..=12) to keep them distinct.
//
// Encoding (T4, S=0, U=0 in hw1, L=1):
//   hw1 = 1111 1000 0101 Rn        (size=10 word)
//   hw2 = Rt 1 P U W imm8          (bit 11 = 1)
//
// Pre-index (P=1, U=1, W=1):
//   hw2 = Rt 1 1 1 1 imm8 = (Rt << 12) | 0x0F00 | imm8
//   u32 base (Rt=0, Rn=0, imm8=0) = 0x0F00_F850
// Post-index (P=0, U=1, W=1):
//   hw2 = Rt 1 0 1 1 imm8 = (Rt << 12) | 0x0B00 | imm8
//   u32 base = 0x0B00_F850
//
// In u32:
//   - Rn   at [3:0]   (4 bits)
//   - imm8 at [23:16] (8 bits, full raw byte offset)
//   - Rt   at [31:28] (4 bits)
//
// Operations (U=1, positive offset):
//   Pre  (P=1, W=1): offset_addr = Rn + imm8; Rn ← offset_addr;
//                    Rt ← mem32[offset_addr]
//   Post (P=0, W=1): addr = Rn; Rt ← mem32[Rn]; Rn ← Rn + imm8
//
// PC += 4. No flag updates.

const LDR_WB_W_FIELDS: &[OperandField] = &[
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

const LDR_WB_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: OperandKind::Register { max: 4 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Immediate { min: 5, max: 12 },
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

const LDR_WB_W_RN_BASE_OFFSET: u32 = 0x1000;

// ===== LDR pre-index writeback =====

fn setup_ldr_pre_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let init_mem = ops[3] as u32;

    let rn_base = state.reg.pc().wrapping_add(LDR_WB_W_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;
    let addr = rn_base.wrapping_add(imm8); // pre-index address
    // Write byte-by-byte for unaligned-address support.
    for (i, b) in init_mem.to_le_bytes().iter().enumerate() {
        bus.write8(&(), addr.wrapping_add(i as u32), *b)
            .expect("setup_ldr_pre_w: MockBus write8 must succeed");
    }
}

fn prop_ldr_pre_w_rt_loaded(
    _pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let init_mem = ops[3] as u32;
    if post.reg.r[rt] == init_mem {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDR.W (pre-index) Rt != memory_word[Rn + imm8]",
        ))
    }
}

fn prop_ldr_pre_w_rn_writeback(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let expected = pre.reg.r[rn].wrapping_add(imm8);
    if post.reg.r[rn] == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDR.W (pre-index) Rn writeback != Rn + imm8",
        ))
    }
}

const LDR_PRE_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == memory_word[Rn + imm8]",
        check: PropertyCheck::Custom(prop_ldr_pre_w_rt_loaded),
    },
    Property {
        name: "Rn writeback == Rn + imm8",
        check: PropertyCheck::Custom(prop_ldr_pre_w_rn_writeback),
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

pub const LDR_PRE_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDR.W Rt, [Rn, #imm8]! (Thumb-32, T4 pre-index writeback)",
    encoding: Encoding {
        base: 0x0F00_F850,
        width: 4,
        operand_fields: LDR_WB_W_FIELDS,
    },
    operands: LDR_WB_W_OPERANDS,
    setup: setup_ldr_pre_w,
    execute: execute_thumb16,
    properties: LDR_PRE_W_PROPERTIES,
};

// ===== LDR post-index writeback =====

fn setup_ldr_post_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as usize;
    let init_mem = ops[3] as u32;

    let rn_base = state.reg.pc().wrapping_add(LDR_WB_W_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;
    // Post-index loads from Rn (pre-writeback), so write init_mem at rn_base.
    // Write byte-by-byte for unaligned-address support.
    for (i, b) in init_mem.to_le_bytes().iter().enumerate() {
        bus.write8(&(), rn_base.wrapping_add(i as u32), *b)
            .expect("setup_ldr_post_w: MockBus write8 must succeed");
    }
}

fn prop_ldr_post_w_rt_loaded(
    _pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let init_mem = ops[3] as u32;
    if post.reg.r[rt] == init_mem {
        Ok(())
    } else {
        Err(PropFailure::new("LDR.W (post-index) Rt != memory_word[Rn]"))
    }
}

fn prop_ldr_post_w_rn_writeback(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let expected = pre.reg.r[rn].wrapping_add(imm8);
    if post.reg.r[rn] == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDR.W (post-index) Rn writeback != Rn + imm8",
        ))
    }
}

const LDR_POST_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == memory_word[Rn]",
        check: PropertyCheck::Custom(prop_ldr_post_w_rt_loaded),
    },
    Property {
        name: "Rn writeback == Rn + imm8",
        check: PropertyCheck::Custom(prop_ldr_post_w_rn_writeback),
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

pub const LDR_POST_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDR.W Rt, [Rn], #imm8 (Thumb-32, T4 post-index writeback)",
    encoding: Encoding {
        base: 0x0B00_F850,
        width: 4,
        operand_fields: LDR_WB_W_FIELDS,
    },
    operands: LDR_WB_W_OPERANDS,
    setup: setup_ldr_post_w,
    execute: execute_thumb16,
    properties: LDR_POST_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 140 — STR.W T4 pre-index / post-index writeback (2 specs)
// ---------------------------------------------------------------------------
//
// Store companions to LDR_PRE_W / LDR_POST_W (Step 139). Same T4 shape
// with L=0.
//
// Bases:
//   STR.W pre-index  ([Rn, #imm8]!): 0x0F00_F840 (P=1, U=1, W=1)
//   STR.W post-index ([Rn], #imm8):  0x0B00_F840 (P=0, U=1, W=1)
//
// Operations (U=1, word-aligned imm8 = imm8_word*4):
//   Pre:  offset_addr = Rn + imm8; Rn ← offset_addr; mem32[offset_addr] = Rt
//   Post: mem32[Rn] = Rt; Rn ← Rn + imm8
//
// Disjoint-domain trick: Rt in 0..=4, Rn in 5..=12 (decoder rejects Rt==Rn
// for writeback forms).

const STR_WB_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: OperandKind::Register { max: 4 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Immediate { min: 5, max: 12 },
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

const STR_WB_W_RN_BASE_OFFSET: u32 = 0x1000;

// ===== STR pre-index writeback =====

fn setup_str_pre_w(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rt = ops[0] as usize;
    let rn = ops[1] as usize;
    let init_rt = ops[3] as u32;
    state.reg.r[rt] = init_rt;
    state.reg.r[rn] = state.reg.pc().wrapping_add(STR_WB_W_RN_BASE_OFFSET);
}

fn prop_str_pre_w_mem(
    pre: &CpuState,
    _post: &CpuState,
    post_bus: &MockBus,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let addr = pre.reg.r[rn].wrapping_add(imm8);
    let expected = pre.reg.r[rt];
    if post_bus.peek_u32(addr) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "STR.W (pre-index) memory_word[Rn + imm8] != Rt",
        ))
    }
}

fn prop_str_pre_w_rn_writeback(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let expected = pre.reg.r[rn].wrapping_add(imm8);
    if post.reg.r[rn] == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "STR.W (pre-index) Rn writeback != Rn + imm8",
        ))
    }
}

const STR_PRE_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "Rn writeback == Rn + imm8",
        check: PropertyCheck::Custom(prop_str_pre_w_rn_writeback),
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

pub const STR_PRE_W_BUS_PROPERTIES: &[BusProperty<CpuState>] = &[BusProperty {
    name: "memory_word[Rn + imm8] == Rt",
    check: prop_str_pre_w_mem,
}];

pub const STR_PRE_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "STR.W Rt, [Rn, #imm8]! (Thumb-32, T4 pre-index writeback)",
    encoding: Encoding {
        base: 0x0F00_F840,
        width: 4,
        operand_fields: LDR_WB_W_FIELDS,
    },
    operands: STR_WB_W_OPERANDS,
    setup: setup_str_pre_w,
    execute: execute_thumb16,
    properties: STR_PRE_W_PROPERTIES,
};

// ===== STR post-index writeback =====

fn setup_str_post_w(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rt = ops[0] as usize;
    let rn = ops[1] as usize;
    let init_rt = ops[3] as u32;
    state.reg.r[rt] = init_rt;
    state.reg.r[rn] = state.reg.pc().wrapping_add(STR_WB_W_RN_BASE_OFFSET);
}

fn prop_str_post_w_mem(
    pre: &CpuState,
    _post: &CpuState,
    post_bus: &MockBus,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let rn = ops[1] as usize;
    let addr = pre.reg.r[rn]; // post-index stores at Rn (pre-writeback)
    let expected = pre.reg.r[rt];
    if post_bus.peek_u32(addr) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("STR.W (post-index) memory_word[Rn] != Rt"))
    }
}

fn prop_str_post_w_rn_writeback(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let expected = pre.reg.r[rn].wrapping_add(imm8);
    if post.reg.r[rn] == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "STR.W (post-index) Rn writeback != Rn + imm8",
        ))
    }
}

const STR_POST_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "Rn writeback == Rn + imm8",
        check: PropertyCheck::Custom(prop_str_post_w_rn_writeback),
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

pub const STR_POST_W_BUS_PROPERTIES: &[BusProperty<CpuState>] = &[BusProperty {
    name: "memory_word[Rn] == Rt",
    check: prop_str_post_w_mem,
}];

pub const STR_POST_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "STR.W Rt, [Rn], #imm8 (Thumb-32, T4 post-index writeback)",
    encoding: Encoding {
        base: 0x0B00_F840,
        width: 4,
        operand_fields: LDR_WB_W_FIELDS,
    },
    operands: STR_WB_W_OPERANDS,
    setup: setup_str_post_w,
    execute: execute_thumb16,
    properties: STR_POST_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 141 — LDRB/LDRH/STRB/STRH.W T4 writeback (8 specs)
// ---------------------------------------------------------------------------
//
// Byte and halfword companions to LDR/STR pre/post writeback (Steps
// 139-140). Same T4 shape, only size and L differ.
//
// Bases (u32 = (hw2 << 16) | hw1):
//   LDRB pre:  0x0F00_F810   LDRB post:  0x0B00_F810
//   LDRH pre:  0x0F00_F830   LDRH post:  0x0B00_F830
//   STRB pre:  0x0F00_F800   STRB post:  0x0B00_F800
//   STRH pre:  0x0F00_F820   STRH post:  0x0B00_F820
//
// Disjoint-domain trick: Rt in 0..=4, Rn in 5..=12.

// ===== LDRB pre/post =====

const LDRB_WB_W_FIELDS: &[OperandField] = &[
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

const LDRB_WB_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: OperandKind::Register { max: 4 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Immediate { min: 5, max: 12 },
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

const WB_RN_BASE_OFFSET: u32 = 0x1000;

fn setup_ldrb_pre_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let init_mem = ops[3] as u8;
    let rn_base = state.reg.pc().wrapping_add(WB_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;
    let addr = rn_base.wrapping_add(imm8);
    bus.write8(&(), addr, init_mem).expect("setup_ldrb_pre_w");
}

fn setup_ldrb_post_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as usize;
    let init_mem = ops[3] as u8;
    let rn_base = state.reg.pc().wrapping_add(WB_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;
    bus.write8(&(), rn_base, init_mem)
        .expect("setup_ldrb_post_w");
}

fn prop_ldrb_wb_rt_loaded(
    _pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let init_mem = ops[3] as u32;
    if post.reg.r[rt] == init_mem {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDRB.W (writeback) Rt != zero_extend(byte)",
        ))
    }
}

fn prop_ldrb_h_wb_rn_writeback(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let expected = pre.reg.r[rn].wrapping_add(imm8);
    if post.reg.r[rn] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("LDRB/H.W (writeback) Rn != Rn + imm8"))
    }
}

const LDRB_WB_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == zero_extend(memory_byte[addr])",
        check: PropertyCheck::Custom(prop_ldrb_wb_rt_loaded),
    },
    Property {
        name: "Rn writeback == Rn + imm8",
        check: PropertyCheck::Custom(prop_ldrb_h_wb_rn_writeback),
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

pub const LDRB_PRE_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRB.W Rt, [Rn, #imm8]! (Thumb-32, T4 pre-index)",
    encoding: Encoding {
        base: 0x0F00_F810,
        width: 4,
        operand_fields: LDRB_WB_W_FIELDS,
    },
    operands: LDRB_WB_W_OPERANDS,
    setup: setup_ldrb_pre_w,
    execute: execute_thumb16,
    properties: LDRB_WB_W_PROPERTIES,
};

pub const LDRB_POST_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRB.W Rt, [Rn], #imm8 (Thumb-32, T4 post-index)",
    encoding: Encoding {
        base: 0x0B00_F810,
        width: 4,
        operand_fields: LDRB_WB_W_FIELDS,
    },
    operands: LDRB_WB_W_OPERANDS,
    setup: setup_ldrb_post_w,
    execute: execute_thumb16,
    properties: LDRB_WB_W_PROPERTIES,
};

// ===== LDRH pre/post =====

const LDRH_WB_W_FIELDS: &[OperandField] = &[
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

const LDRH_WB_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: OperandKind::Register { max: 4 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Immediate { min: 5, max: 12 },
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

fn setup_ldrh_pre_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let init_mem = ops[3] as u16;
    let rn_base = state.reg.pc().wrapping_add(WB_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;
    let addr = rn_base.wrapping_add(imm8);
    // Write byte-by-byte for unaligned-address support.
    for (i, b) in init_mem.to_le_bytes().iter().enumerate() {
        bus.write8(&(), addr.wrapping_add(i as u32), *b)
            .expect("setup_ldrh_pre_w: MockBus write8 must succeed");
    }
}

fn setup_ldrh_post_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as usize;
    let init_mem = ops[3] as u16;
    let rn_base = state.reg.pc().wrapping_add(WB_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;
    // Write byte-by-byte for unaligned-address support.
    for (i, b) in init_mem.to_le_bytes().iter().enumerate() {
        bus.write8(&(), rn_base.wrapping_add(i as u32), *b)
            .expect("setup_ldrh_post_w: MockBus write8 must succeed");
    }
}

fn prop_ldrh_wb_rt_loaded(
    _pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let init_mem = ops[3] as u32;
    if post.reg.r[rt] == init_mem {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDRH.W (writeback) Rt != zero_extend(halfword)",
        ))
    }
}

fn prop_ldrh_wb_rn_writeback(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let expected = pre.reg.r[rn].wrapping_add(imm8);
    if post.reg.r[rn] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("LDRH.W (writeback) Rn != Rn + imm8"))
    }
}

const LDRH_WB_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == zero_extend(memory_halfword[addr])",
        check: PropertyCheck::Custom(prop_ldrh_wb_rt_loaded),
    },
    Property {
        name: "Rn writeback == Rn + imm8",
        check: PropertyCheck::Custom(prop_ldrh_wb_rn_writeback),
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

pub const LDRH_PRE_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRH.W Rt, [Rn, #imm8]! (Thumb-32, T4 pre-index)",
    encoding: Encoding {
        base: 0x0F00_F830,
        width: 4,
        operand_fields: LDRH_WB_W_FIELDS,
    },
    operands: LDRH_WB_W_OPERANDS,
    setup: setup_ldrh_pre_w,
    execute: execute_thumb16,
    properties: LDRH_WB_W_PROPERTIES,
};

pub const LDRH_POST_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRH.W Rt, [Rn], #imm8 (Thumb-32, T4 post-index)",
    encoding: Encoding {
        base: 0x0B00_F830,
        width: 4,
        operand_fields: LDRH_WB_W_FIELDS,
    },
    operands: LDRH_WB_W_OPERANDS,
    setup: setup_ldrh_post_w,
    execute: execute_thumb16,
    properties: LDRH_WB_W_PROPERTIES,
};

// ===== STRB pre/post =====

const STRB_WB_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: OperandKind::Register { max: 4 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Immediate { min: 5, max: 12 },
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

fn setup_strb_wb_w(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rt = ops[0] as usize;
    let rn = ops[1] as usize;
    let init_rt = ops[3] as u32;
    state.reg.r[rt] = init_rt;
    state.reg.r[rn] = state.reg.pc().wrapping_add(WB_RN_BASE_OFFSET);
}

fn prop_strb_pre_w_mem(
    pre: &CpuState,
    _post: &CpuState,
    post_bus: &MockBus,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let addr = pre.reg.r[rn].wrapping_add(imm8);
    let expected = pre.reg.r[rt] as u8;
    if post_bus.peek_u8(addr) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "STRB.W (pre) memory_byte[Rn + imm8] != Rt[7:0]",
        ))
    }
}

fn prop_strb_post_w_mem(
    pre: &CpuState,
    _post: &CpuState,
    post_bus: &MockBus,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let rn = ops[1] as usize;
    let addr = pre.reg.r[rn];
    let expected = pre.reg.r[rt] as u8;
    if post_bus.peek_u8(addr) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("STRB.W (post) memory_byte[Rn] != Rt[7:0]"))
    }
}

fn prop_strb_h_wb_rn_writeback(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let expected = pre.reg.r[rn].wrapping_add(imm8);
    if post.reg.r[rn] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("STRB/H.W (writeback) Rn != Rn + imm8"))
    }
}

const STRB_WB_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "Rn writeback == Rn + imm8",
        check: PropertyCheck::Custom(prop_strb_h_wb_rn_writeback),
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

pub const STRB_PRE_W_BUS_PROPERTIES: &[BusProperty<CpuState>] = &[BusProperty {
    name: "memory_byte[Rn + imm8] == Rt[7:0]",
    check: prop_strb_pre_w_mem,
}];

pub const STRB_POST_W_BUS_PROPERTIES: &[BusProperty<CpuState>] = &[BusProperty {
    name: "memory_byte[Rn] == Rt[7:0]",
    check: prop_strb_post_w_mem,
}];

pub const STRB_PRE_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "STRB.W Rt, [Rn, #imm8]! (Thumb-32, T4 pre-index)",
    encoding: Encoding {
        base: 0x0F00_F800,
        width: 4,
        operand_fields: LDRB_WB_W_FIELDS,
    },
    operands: STRB_WB_W_OPERANDS,
    setup: setup_strb_wb_w,
    execute: execute_thumb16,
    properties: STRB_WB_W_PROPERTIES,
};

pub const STRB_POST_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "STRB.W Rt, [Rn], #imm8 (Thumb-32, T4 post-index)",
    encoding: Encoding {
        base: 0x0B00_F800,
        width: 4,
        operand_fields: LDRB_WB_W_FIELDS,
    },
    operands: STRB_WB_W_OPERANDS,
    setup: setup_strb_wb_w,
    execute: execute_thumb16,
    properties: STRB_WB_W_PROPERTIES,
};

// ===== STRH pre/post =====

const STRH_WB_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: OperandKind::Register { max: 4 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Immediate { min: 5, max: 12 },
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

fn setup_strh_wb_w(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rt = ops[0] as usize;
    let rn = ops[1] as usize;
    let init_rt = ops[3] as u32;
    state.reg.r[rt] = init_rt;
    state.reg.r[rn] = state.reg.pc().wrapping_add(WB_RN_BASE_OFFSET);
}

fn prop_strh_pre_w_mem(
    pre: &CpuState,
    _post: &CpuState,
    post_bus: &MockBus,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let addr = pre.reg.r[rn].wrapping_add(imm8);
    let expected = pre.reg.r[rt] as u16;
    if post_bus.peek_u16(addr) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "STRH.W (pre) memory_halfword[Rn + imm8] != Rt[15:0]",
        ))
    }
}

fn prop_strh_post_w_mem(
    pre: &CpuState,
    _post: &CpuState,
    post_bus: &MockBus,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let rn = ops[1] as usize;
    let addr = pre.reg.r[rn];
    let expected = pre.reg.r[rt] as u16;
    if post_bus.peek_u16(addr) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "STRH.W (post) memory_halfword[Rn] != Rt[15:0]",
        ))
    }
}

fn prop_strh_wb_rn_writeback(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let expected = pre.reg.r[rn].wrapping_add(imm8);
    if post.reg.r[rn] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("STRH.W (writeback) Rn != Rn + imm8"))
    }
}

const STRH_WB_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "Rn writeback == Rn + imm8",
        check: PropertyCheck::Custom(prop_strh_wb_rn_writeback),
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

pub const STRH_PRE_W_BUS_PROPERTIES: &[BusProperty<CpuState>] = &[BusProperty {
    name: "memory_halfword[Rn + imm8] == Rt[15:0]",
    check: prop_strh_pre_w_mem,
}];

pub const STRH_POST_W_BUS_PROPERTIES: &[BusProperty<CpuState>] = &[BusProperty {
    name: "memory_halfword[Rn] == Rt[15:0]",
    check: prop_strh_post_w_mem,
}];

pub const STRH_PRE_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "STRH.W Rt, [Rn, #imm8]! (Thumb-32, T4 pre-index)",
    encoding: Encoding {
        base: 0x0F00_F820,
        width: 4,
        operand_fields: LDRH_WB_W_FIELDS,
    },
    operands: STRH_WB_W_OPERANDS,
    setup: setup_strh_wb_w,
    execute: execute_thumb16,
    properties: STRH_WB_W_PROPERTIES,
};

pub const STRH_POST_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "STRH.W Rt, [Rn], #imm8 (Thumb-32, T4 post-index)",
    encoding: Encoding {
        base: 0x0B00_F820,
        width: 4,
        operand_fields: LDRH_WB_W_FIELDS,
    },
    operands: STRH_WB_W_OPERANDS,
    setup: setup_strh_wb_w,
    execute: execute_thumb16,
    properties: STRH_WB_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 142 — LDRSB / LDRSH.W T4 writeback (4 specs)
// ---------------------------------------------------------------------------
//
// Signed-load writeback companions to LDRB/LDRH (Step 141). Same T4
// shape with S=1 (sign-extend on load).
//
// Bases:
//   LDRSB.W pre  ([Rn, #imm8]!): 0x0F00_F910 (P=1, U=1, W=1)
//   LDRSB.W post ([Rn], #imm8):  0x0B00_F910 (P=0, U=1, W=1)
//   LDRSH.W pre  ([Rn, #imm8]!): 0x0F00_F930
//   LDRSH.W post ([Rn], #imm8):  0x0B00_F930
//
// Operations:
//   Pre:  offset_addr = Rn + imm8; Rn ← offset_addr;
//         Rt ← sign_extend(memN[offset_addr])
//   Post: addr = Rn; Rt ← sign_extend(memN[Rn]); Rn ← Rn + imm8
//
// LDRSH requires halfword alignment (imm8_half*2). LDRSB has no
// alignment constraint.

// ===== LDRSB pre/post (full byte imm8, no alignment) =====

const LDRSB_WB_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: OperandKind::Register { max: 4 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Immediate { min: 5, max: 12 },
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

const LDRS_WB_RN_BASE_OFFSET: u32 = 0x1000;

fn setup_ldrsb_pre_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let init_mem = ops[3] as u8;
    let rn_base = state.reg.pc().wrapping_add(LDRS_WB_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;
    let addr = rn_base.wrapping_add(imm8);
    bus.write8(&(), addr, init_mem).expect("setup_ldrsb_pre_w");
}

fn setup_ldrsb_post_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as usize;
    let init_mem = ops[3] as u8;
    let rn_base = state.reg.pc().wrapping_add(LDRS_WB_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;
    bus.write8(&(), rn_base, init_mem)
        .expect("setup_ldrsb_post_w");
}

fn prop_ldrsb_wb_rt_loaded(
    _pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let init_mem = ops[3] as u8;
    let expected = (init_mem as i8) as i32 as u32;
    if post.reg.r[rt] == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDRSB.W (writeback) Rt != sign_extend(byte)",
        ))
    }
}

fn prop_ldrsb_wb_rn_writeback(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let expected = pre.reg.r[rn].wrapping_add(imm8);
    if post.reg.r[rn] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("LDRSB.W (writeback) Rn != Rn + imm8"))
    }
}

const LDRSB_WB_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == sign_extend(memory_byte[addr])",
        check: PropertyCheck::Custom(prop_ldrsb_wb_rt_loaded),
    },
    Property {
        name: "Rn writeback == Rn + imm8",
        check: PropertyCheck::Custom(prop_ldrsb_wb_rn_writeback),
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

pub const LDRSB_PRE_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRSB.W Rt, [Rn, #imm8]! (Thumb-32, T4 pre-index)",
    encoding: Encoding {
        base: 0x0F00_F910,
        width: 4,
        operand_fields: LDRB_WB_W_FIELDS,
    },
    operands: LDRSB_WB_W_OPERANDS,
    setup: setup_ldrsb_pre_w,
    execute: execute_thumb16,
    properties: LDRSB_WB_W_PROPERTIES,
};

pub const LDRSB_POST_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRSB.W Rt, [Rn], #imm8 (Thumb-32, T4 post-index)",
    encoding: Encoding {
        base: 0x0B00_F910,
        width: 4,
        operand_fields: LDRB_WB_W_FIELDS,
    },
    operands: LDRSB_WB_W_OPERANDS,
    setup: setup_ldrsb_post_w,
    execute: execute_thumb16,
    properties: LDRSB_WB_W_PROPERTIES,
};

// ===== LDRSH pre/post (halfword-aligned imm8) =====

const LDRSH_WB_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: OperandKind::Register { max: 4 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Immediate { min: 5, max: 12 },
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

fn setup_ldrsh_pre_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let init_mem = ops[3] as u16;
    let rn_base = state.reg.pc().wrapping_add(LDRS_WB_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;
    let addr = rn_base.wrapping_add(imm8);
    // Write byte-by-byte for unaligned-address support.
    for (i, b) in init_mem.to_le_bytes().iter().enumerate() {
        bus.write8(&(), addr.wrapping_add(i as u32), *b)
            .expect("setup_ldrsh_pre_w: MockBus write8 must succeed");
    }
}

fn setup_ldrsh_post_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as usize;
    let init_mem = ops[3] as u16;
    let rn_base = state.reg.pc().wrapping_add(LDRS_WB_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;
    // Write byte-by-byte for unaligned-address support.
    for (i, b) in init_mem.to_le_bytes().iter().enumerate() {
        bus.write8(&(), rn_base.wrapping_add(i as u32), *b)
            .expect("setup_ldrsh_post_w: MockBus write8 must succeed");
    }
}

fn prop_ldrsh_wb_rt_loaded(
    _pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let init_mem = ops[3] as u16;
    let expected = (init_mem as i16) as i32 as u32;
    if post.reg.r[rt] == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDRSH.W (writeback) Rt != sign_extend(halfword)",
        ))
    }
}

fn prop_ldrsh_wb_rn_writeback(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let expected = pre.reg.r[rn].wrapping_add(imm8);
    if post.reg.r[rn] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("LDRSH.W (writeback) Rn != Rn + imm8"))
    }
}

const LDRSH_WB_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == sign_extend(memory_halfword[addr])",
        check: PropertyCheck::Custom(prop_ldrsh_wb_rt_loaded),
    },
    Property {
        name: "Rn writeback == Rn + imm8",
        check: PropertyCheck::Custom(prop_ldrsh_wb_rn_writeback),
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

pub const LDRSH_PRE_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRSH.W Rt, [Rn, #imm8]! (Thumb-32, T4 pre-index)",
    encoding: Encoding {
        base: 0x0F00_F930,
        width: 4,
        operand_fields: LDRH_WB_W_FIELDS,
    },
    operands: LDRSH_WB_W_OPERANDS,
    setup: setup_ldrsh_pre_w,
    execute: execute_thumb16,
    properties: LDRSH_WB_W_PROPERTIES,
};

pub const LDRSH_POST_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRSH.W Rt, [Rn], #imm8 (Thumb-32, T4 post-index)",
    encoding: Encoding {
        base: 0x0B00_F930,
        width: 4,
        operand_fields: LDRH_WB_W_FIELDS,
    },
    operands: LDRSH_WB_W_OPERANDS,
    setup: setup_ldrsh_post_w,
    execute: execute_thumb16,
    properties: LDRSH_WB_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 143 — LDR.W T4 negative-offset writeback (2 specs)
// ---------------------------------------------------------------------------
//
// Negative-offset companions to LDR_PRE_W / LDR_POST_W (Step 139).
// Same T4 shape with U=0 (subtract instead of add).
//
// hw2[11:8] dispatch:
//   1101 (0xD) = pre,  U=0, W=1
//   1001 (0x9) = post, U=0, W=1
//
// Bases:
//   LDR.W neg-pre  ([Rn, #-imm8]!): 0x0D00_F850
//   LDR.W neg-post ([Rn], #-imm8):  0x0900_F850
//
// Operations (U=0, word-aligned imm8 = imm8_word*4):
//   Pre:  offset_addr = Rn - imm8; Rn ← offset_addr; Rt ← mem32[offset_addr]
//   Post: addr = Rn; Rt ← mem32[Rn]; Rn ← Rn - imm8

// ===== LDR neg-pre =====

fn setup_ldr_neg_pre_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let init_mem = ops[3] as u32;
    let rn_base = state.reg.pc().wrapping_add(LDR_WB_W_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;
    let addr = rn_base.wrapping_sub(imm8);
    // Write byte-by-byte for unaligned-address support.
    for (i, b) in init_mem.to_le_bytes().iter().enumerate() {
        bus.write8(&(), addr.wrapping_add(i as u32), *b)
            .expect("setup_ldr_neg_pre_w: MockBus write8 must succeed");
    }
}

fn prop_ldr_neg_pre_w_rt_loaded(
    _pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let init_mem = ops[3] as u32;
    if post.reg.r[rt] == init_mem {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDR.W (neg-pre) Rt != memory_word[Rn - imm8]",
        ))
    }
}

fn prop_ldr_neg_pre_w_rn_writeback(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let expected = pre.reg.r[rn].wrapping_sub(imm8);
    if post.reg.r[rn] == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDR.W (neg-pre) Rn writeback != Rn - imm8",
        ))
    }
}

const LDR_NEG_PRE_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == memory_word[Rn - imm8]",
        check: PropertyCheck::Custom(prop_ldr_neg_pre_w_rt_loaded),
    },
    Property {
        name: "Rn writeback == Rn - imm8",
        check: PropertyCheck::Custom(prop_ldr_neg_pre_w_rn_writeback),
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

pub const LDR_NEG_PRE_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDR.W Rt, [Rn, #-imm8]! (Thumb-32, T4 neg-pre)",
    encoding: Encoding {
        base: 0x0D00_F850,
        width: 4,
        operand_fields: LDR_WB_W_FIELDS,
    },
    operands: LDR_WB_W_OPERANDS,
    setup: setup_ldr_neg_pre_w,
    execute: execute_thumb16,
    properties: LDR_NEG_PRE_W_PROPERTIES,
};

// ===== LDR neg-post =====

fn setup_ldr_neg_post_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as usize;
    let init_mem = ops[3] as u32;
    let rn_base = state.reg.pc().wrapping_add(LDR_WB_W_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;
    // Write byte-by-byte for unaligned-address support.
    for (i, b) in init_mem.to_le_bytes().iter().enumerate() {
        bus.write8(&(), rn_base.wrapping_add(i as u32), *b)
            .expect("setup_ldr_neg_post_w: MockBus write8 must succeed");
    }
}

fn prop_ldr_neg_post_w_rt_loaded(
    _pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let init_mem = ops[3] as u32;
    if post.reg.r[rt] == init_mem {
        Ok(())
    } else {
        Err(PropFailure::new("LDR.W (neg-post) Rt != memory_word[Rn]"))
    }
}

fn prop_ldr_neg_post_w_rn_writeback(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let expected = pre.reg.r[rn].wrapping_sub(imm8);
    if post.reg.r[rn] == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDR.W (neg-post) Rn writeback != Rn - imm8",
        ))
    }
}

const LDR_NEG_POST_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == memory_word[Rn]",
        check: PropertyCheck::Custom(prop_ldr_neg_post_w_rt_loaded),
    },
    Property {
        name: "Rn writeback == Rn - imm8",
        check: PropertyCheck::Custom(prop_ldr_neg_post_w_rn_writeback),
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

pub const LDR_NEG_POST_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDR.W Rt, [Rn], #-imm8 (Thumb-32, T4 neg-post)",
    encoding: Encoding {
        base: 0x0900_F850,
        width: 4,
        operand_fields: LDR_WB_W_FIELDS,
    },
    operands: LDR_WB_W_OPERANDS,
    setup: setup_ldr_neg_post_w,
    execute: execute_thumb16,
    properties: LDR_NEG_POST_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 144 — STR.W T4 negative-offset writeback (2 specs)
// ---------------------------------------------------------------------------
//
// Negative-offset store companions to LDR_NEG_PRE_W / LDR_NEG_POST_W
// (Step 143). Same T4 shape with L=0.
//
// Bases:
//   STR.W neg-pre  ([Rn, #-imm8]!): 0x0D00_F840 (P=1, U=0, W=1)
//   STR.W neg-post ([Rn], #-imm8):  0x0900_F840 (P=0, U=0, W=1)
//
// Operations (word-aligned imm8 = imm8_word*4):
//   Pre:  offset_addr = Rn - imm8; Rn ← offset_addr; mem32[offset_addr] = Rt
//   Post: mem32[Rn] = Rt; Rn ← Rn - imm8

fn setup_str_neg_pre_w(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rt = ops[0] as usize;
    let rn = ops[1] as usize;
    let init_rt = ops[3] as u32;
    state.reg.r[rt] = init_rt;
    state.reg.r[rn] = state.reg.pc().wrapping_add(STR_WB_W_RN_BASE_OFFSET);
}

fn prop_str_neg_pre_w_mem(
    pre: &CpuState,
    _post: &CpuState,
    post_bus: &MockBus,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let addr = pre.reg.r[rn].wrapping_sub(imm8);
    let expected = pre.reg.r[rt];
    if post_bus.peek_u32(addr) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "STR.W (neg-pre) memory_word[Rn - imm8] != Rt",
        ))
    }
}

fn prop_str_neg_pre_w_rn_writeback(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let expected = pre.reg.r[rn].wrapping_sub(imm8);
    if post.reg.r[rn] == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "STR.W (neg-pre) Rn writeback != Rn - imm8",
        ))
    }
}

const STR_NEG_PRE_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "Rn writeback == Rn - imm8",
        check: PropertyCheck::Custom(prop_str_neg_pre_w_rn_writeback),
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

pub const STR_NEG_PRE_W_BUS_PROPERTIES: &[BusProperty<CpuState>] = &[BusProperty {
    name: "memory_word[Rn - imm8] == Rt",
    check: prop_str_neg_pre_w_mem,
}];

pub const STR_NEG_PRE_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "STR.W Rt, [Rn, #-imm8]! (Thumb-32, T4 neg-pre)",
    encoding: Encoding {
        base: 0x0D00_F840,
        width: 4,
        operand_fields: LDR_WB_W_FIELDS,
    },
    operands: STR_WB_W_OPERANDS,
    setup: setup_str_neg_pre_w,
    execute: execute_thumb16,
    properties: STR_NEG_PRE_W_PROPERTIES,
};

// ===== STR neg-post =====

fn setup_str_neg_post_w(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rt = ops[0] as usize;
    let rn = ops[1] as usize;
    let init_rt = ops[3] as u32;
    state.reg.r[rt] = init_rt;
    state.reg.r[rn] = state.reg.pc().wrapping_add(STR_WB_W_RN_BASE_OFFSET);
}

fn prop_str_neg_post_w_mem(
    pre: &CpuState,
    _post: &CpuState,
    post_bus: &MockBus,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let rn = ops[1] as usize;
    let addr = pre.reg.r[rn]; // post-index stores at Rn (pre-writeback)
    let expected = pre.reg.r[rt];
    if post_bus.peek_u32(addr) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("STR.W (neg-post) memory_word[Rn] != Rt"))
    }
}

fn prop_str_neg_post_w_rn_writeback(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let expected = pre.reg.r[rn].wrapping_sub(imm8);
    if post.reg.r[rn] == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "STR.W (neg-post) Rn writeback != Rn - imm8",
        ))
    }
}

const STR_NEG_POST_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "Rn writeback == Rn - imm8",
        check: PropertyCheck::Custom(prop_str_neg_post_w_rn_writeback),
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

pub const STR_NEG_POST_W_BUS_PROPERTIES: &[BusProperty<CpuState>] = &[BusProperty {
    name: "memory_word[Rn] == Rt",
    check: prop_str_neg_post_w_mem,
}];

pub const STR_NEG_POST_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "STR.W Rt, [Rn], #-imm8 (Thumb-32, T4 neg-post)",
    encoding: Encoding {
        base: 0x0900_F840,
        width: 4,
        operand_fields: LDR_WB_W_FIELDS,
    },
    operands: STR_WB_W_OPERANDS,
    setup: setup_str_neg_post_w,
    execute: execute_thumb16,
    properties: STR_NEG_POST_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 145 — LDRB/LDRH/STRB/STRH.W T4 negative-offset writeback (8)
// ---------------------------------------------------------------------------
//
// Negative-offset companions to Step 141 (positive-offset byte/halfword
// writeback). hw2[11:8] = 0xD (neg-pre) or 0x9 (neg-post).
//
// Bases:
//   LDRB neg-pre/post:  0x0D00_F810 / 0x0900_F810
//   LDRH neg-pre/post:  0x0D00_F830 / 0x0900_F830
//   STRB neg-pre/post:  0x0D00_F800 / 0x0900_F800
//   STRH neg-pre/post:  0x0D00_F820 / 0x0900_F820
//
// Operations:
//   Pre:  offset_addr = Rn - imm8; Rn ← offset_addr; access at offset_addr
//   Post: access at Rn; Rn ← Rn - imm8

// ===== LDRB neg-pre/post =====

fn setup_ldrb_neg_pre_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let init_mem = ops[3] as u8;
    let rn_base = state.reg.pc().wrapping_add(WB_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;
    let addr = rn_base.wrapping_sub(imm8);
    bus.write8(&(), addr, init_mem)
        .expect("setup_ldrb_neg_pre_w");
}

fn setup_ldrb_neg_post_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as usize;
    let init_mem = ops[3] as u8;
    let rn_base = state.reg.pc().wrapping_add(WB_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;
    bus.write8(&(), rn_base, init_mem)
        .expect("setup_ldrb_neg_post_w");
}

fn prop_ldrb_h_neg_wb_rn_writeback(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let expected = pre.reg.r[rn].wrapping_sub(imm8);
    if post.reg.r[rn] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("LDRB/H.W (neg writeback) Rn != Rn - imm8"))
    }
}

const LDRB_NEG_WB_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == zero_extend(memory_byte[addr])",
        check: PropertyCheck::Custom(prop_ldrb_wb_rt_loaded),
    },
    Property {
        name: "Rn writeback == Rn - imm8",
        check: PropertyCheck::Custom(prop_ldrb_h_neg_wb_rn_writeback),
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

pub const LDRB_NEG_PRE_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRB.W Rt, [Rn, #-imm8]! (Thumb-32, T4 neg-pre)",
    encoding: Encoding {
        base: 0x0D00_F810,
        width: 4,
        operand_fields: LDRB_WB_W_FIELDS,
    },
    operands: LDRB_WB_W_OPERANDS,
    setup: setup_ldrb_neg_pre_w,
    execute: execute_thumb16,
    properties: LDRB_NEG_WB_W_PROPERTIES,
};

pub const LDRB_NEG_POST_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRB.W Rt, [Rn], #-imm8 (Thumb-32, T4 neg-post)",
    encoding: Encoding {
        base: 0x0900_F810,
        width: 4,
        operand_fields: LDRB_WB_W_FIELDS,
    },
    operands: LDRB_WB_W_OPERANDS,
    setup: setup_ldrb_neg_post_w,
    execute: execute_thumb16,
    properties: LDRB_NEG_WB_W_PROPERTIES,
};

// ===== LDRH neg-pre/post =====

fn setup_ldrh_neg_pre_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let init_mem = ops[3] as u16;
    let rn_base = state.reg.pc().wrapping_add(WB_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;
    let addr = rn_base.wrapping_sub(imm8);
    // Write byte-by-byte for unaligned-address support.
    for (i, b) in init_mem.to_le_bytes().iter().enumerate() {
        bus.write8(&(), addr.wrapping_add(i as u32), *b)
            .expect("setup_ldrh_neg_pre_w: MockBus write8 must succeed");
    }
}

fn setup_ldrh_neg_post_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as usize;
    let init_mem = ops[3] as u16;
    let rn_base = state.reg.pc().wrapping_add(WB_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;
    // Write byte-by-byte for unaligned-address support.
    for (i, b) in init_mem.to_le_bytes().iter().enumerate() {
        bus.write8(&(), rn_base.wrapping_add(i as u32), *b)
            .expect("setup_ldrh_neg_post_w: MockBus write8 must succeed");
    }
}

fn prop_ldrh_neg_wb_rn_writeback(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let expected = pre.reg.r[rn].wrapping_sub(imm8);
    if post.reg.r[rn] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("LDRH.W (neg writeback) Rn != Rn - imm8"))
    }
}

const LDRH_NEG_WB_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == zero_extend(memory_halfword[addr])",
        check: PropertyCheck::Custom(prop_ldrh_wb_rt_loaded),
    },
    Property {
        name: "Rn writeback == Rn - imm8",
        check: PropertyCheck::Custom(prop_ldrh_neg_wb_rn_writeback),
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

pub const LDRH_NEG_PRE_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRH.W Rt, [Rn, #-imm8]! (Thumb-32, T4 neg-pre)",
    encoding: Encoding {
        base: 0x0D00_F830,
        width: 4,
        operand_fields: LDRH_WB_W_FIELDS,
    },
    operands: LDRH_WB_W_OPERANDS,
    setup: setup_ldrh_neg_pre_w,
    execute: execute_thumb16,
    properties: LDRH_NEG_WB_W_PROPERTIES,
};

pub const LDRH_NEG_POST_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRH.W Rt, [Rn], #-imm8 (Thumb-32, T4 neg-post)",
    encoding: Encoding {
        base: 0x0900_F830,
        width: 4,
        operand_fields: LDRH_WB_W_FIELDS,
    },
    operands: LDRH_WB_W_OPERANDS,
    setup: setup_ldrh_neg_post_w,
    execute: execute_thumb16,
    properties: LDRH_NEG_WB_W_PROPERTIES,
};

// ===== STRB neg-pre/post =====

fn prop_strb_neg_pre_w_mem(
    pre: &CpuState,
    _post: &CpuState,
    post_bus: &MockBus,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let addr = pre.reg.r[rn].wrapping_sub(imm8);
    let expected = pre.reg.r[rt] as u8;
    if post_bus.peek_u8(addr) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "STRB.W (neg-pre) memory_byte[Rn - imm8] != Rt[7:0]",
        ))
    }
}

fn prop_strb_neg_post_w_mem(
    pre: &CpuState,
    _post: &CpuState,
    post_bus: &MockBus,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let rn = ops[1] as usize;
    let addr = pre.reg.r[rn];
    let expected = pre.reg.r[rt] as u8;
    if post_bus.peek_u8(addr) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "STRB.W (neg-post) memory_byte[Rn] != Rt[7:0]",
        ))
    }
}

fn prop_strb_h_neg_wb_rn_writeback(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let expected = pre.reg.r[rn].wrapping_sub(imm8);
    if post.reg.r[rn] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("STRB/H.W (neg writeback) Rn != Rn - imm8"))
    }
}

const STRB_NEG_WB_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "Rn writeback == Rn - imm8",
        check: PropertyCheck::Custom(prop_strb_h_neg_wb_rn_writeback),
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

pub const STRB_NEG_PRE_W_BUS_PROPERTIES: &[BusProperty<CpuState>] = &[BusProperty {
    name: "memory_byte[Rn - imm8] == Rt[7:0]",
    check: prop_strb_neg_pre_w_mem,
}];

pub const STRB_NEG_POST_W_BUS_PROPERTIES: &[BusProperty<CpuState>] = &[BusProperty {
    name: "memory_byte[Rn] == Rt[7:0]",
    check: prop_strb_neg_post_w_mem,
}];

pub const STRB_NEG_PRE_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "STRB.W Rt, [Rn, #-imm8]! (Thumb-32, T4 neg-pre)",
    encoding: Encoding {
        base: 0x0D00_F800,
        width: 4,
        operand_fields: LDRB_WB_W_FIELDS,
    },
    operands: STRB_WB_W_OPERANDS,
    setup: setup_strb_wb_w,
    execute: execute_thumb16,
    properties: STRB_NEG_WB_W_PROPERTIES,
};

pub const STRB_NEG_POST_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "STRB.W Rt, [Rn], #-imm8 (Thumb-32, T4 neg-post)",
    encoding: Encoding {
        base: 0x0900_F800,
        width: 4,
        operand_fields: LDRB_WB_W_FIELDS,
    },
    operands: STRB_WB_W_OPERANDS,
    setup: setup_strb_wb_w,
    execute: execute_thumb16,
    properties: STRB_NEG_WB_W_PROPERTIES,
};

// ===== STRH neg-pre/post =====

fn prop_strh_neg_pre_w_mem(
    pre: &CpuState,
    _post: &CpuState,
    post_bus: &MockBus,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let addr = pre.reg.r[rn].wrapping_sub(imm8);
    let expected = pre.reg.r[rt] as u16;
    if post_bus.peek_u16(addr) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "STRH.W (neg-pre) memory_halfword[Rn - imm8] != Rt[15:0]",
        ))
    }
}

fn prop_strh_neg_post_w_mem(
    pre: &CpuState,
    _post: &CpuState,
    post_bus: &MockBus,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let rn = ops[1] as usize;
    let addr = pre.reg.r[rn];
    let expected = pre.reg.r[rt] as u16;
    if post_bus.peek_u16(addr) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "STRH.W (neg-post) memory_halfword[Rn] != Rt[15:0]",
        ))
    }
}

fn prop_strh_neg_wb_rn_writeback(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let expected = pre.reg.r[rn].wrapping_sub(imm8);
    if post.reg.r[rn] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("STRH.W (neg writeback) Rn != Rn - imm8"))
    }
}

const STRH_NEG_WB_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "Rn writeback == Rn - imm8",
        check: PropertyCheck::Custom(prop_strh_neg_wb_rn_writeback),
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

pub const STRH_NEG_PRE_W_BUS_PROPERTIES: &[BusProperty<CpuState>] = &[BusProperty {
    name: "memory_halfword[Rn - imm8] == Rt[15:0]",
    check: prop_strh_neg_pre_w_mem,
}];

pub const STRH_NEG_POST_W_BUS_PROPERTIES: &[BusProperty<CpuState>] = &[BusProperty {
    name: "memory_halfword[Rn] == Rt[15:0]",
    check: prop_strh_neg_post_w_mem,
}];

pub const STRH_NEG_PRE_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "STRH.W Rt, [Rn, #-imm8]! (Thumb-32, T4 neg-pre)",
    encoding: Encoding {
        base: 0x0D00_F820,
        width: 4,
        operand_fields: LDRH_WB_W_FIELDS,
    },
    operands: STRH_WB_W_OPERANDS,
    setup: setup_strh_wb_w,
    execute: execute_thumb16,
    properties: STRH_NEG_WB_W_PROPERTIES,
};

pub const STRH_NEG_POST_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "STRH.W Rt, [Rn], #-imm8 (Thumb-32, T4 neg-post)",
    encoding: Encoding {
        base: 0x0900_F820,
        width: 4,
        operand_fields: LDRH_WB_W_FIELDS,
    },
    operands: STRH_WB_W_OPERANDS,
    setup: setup_strh_wb_w,
    execute: execute_thumb16,
    properties: STRH_NEG_WB_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 146 — LDRSB / LDRSH.W T4 negative-offset writeback (4 specs)
// ---------------------------------------------------------------------------
//
// Signed-load negative-offset writeback companions to Step 142.
// Same T4 shape with U=0, S=1.
//
// Bases:
//   LDRSB.W neg-pre/post: 0x0D00_F910 / 0x0900_F910
//   LDRSH.W neg-pre/post: 0x0D00_F930 / 0x0900_F930
//
// Operations:
//   Pre:  offset_addr = Rn - imm8; Rn ← offset_addr;
//         Rt ← sign_extend(memN[offset_addr])
//   Post: addr = Rn; Rt ← sign_extend(memN[Rn]); Rn ← Rn - imm8

// ===== LDRSB neg-pre/post =====

fn setup_ldrsb_neg_pre_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let init_mem = ops[3] as u8;
    let rn_base = state.reg.pc().wrapping_add(LDRS_WB_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;
    let addr = rn_base.wrapping_sub(imm8);
    bus.write8(&(), addr, init_mem)
        .expect("setup_ldrsb_neg_pre_w");
}

fn setup_ldrsb_neg_post_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as usize;
    let init_mem = ops[3] as u8;
    let rn_base = state.reg.pc().wrapping_add(LDRS_WB_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;
    bus.write8(&(), rn_base, init_mem)
        .expect("setup_ldrsb_neg_post_w");
}

fn prop_ldrsb_neg_wb_rn_writeback(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let expected = pre.reg.r[rn].wrapping_sub(imm8);
    if post.reg.r[rn] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("LDRSB.W (neg writeback) Rn != Rn - imm8"))
    }
}

const LDRSB_NEG_WB_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == sign_extend(memory_byte[addr])",
        check: PropertyCheck::Custom(prop_ldrsb_wb_rt_loaded),
    },
    Property {
        name: "Rn writeback == Rn - imm8",
        check: PropertyCheck::Custom(prop_ldrsb_neg_wb_rn_writeback),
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

pub const LDRSB_NEG_PRE_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRSB.W Rt, [Rn, #-imm8]! (Thumb-32, T4 neg-pre)",
    encoding: Encoding {
        base: 0x0D00_F910,
        width: 4,
        operand_fields: LDRB_WB_W_FIELDS,
    },
    operands: LDRSB_WB_W_OPERANDS,
    setup: setup_ldrsb_neg_pre_w,
    execute: execute_thumb16,
    properties: LDRSB_NEG_WB_W_PROPERTIES,
};

pub const LDRSB_NEG_POST_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRSB.W Rt, [Rn], #-imm8 (Thumb-32, T4 neg-post)",
    encoding: Encoding {
        base: 0x0900_F910,
        width: 4,
        operand_fields: LDRB_WB_W_FIELDS,
    },
    operands: LDRSB_WB_W_OPERANDS,
    setup: setup_ldrsb_neg_post_w,
    execute: execute_thumb16,
    properties: LDRSB_NEG_WB_W_PROPERTIES,
};

// ===== LDRSH neg-pre/post =====

fn setup_ldrsh_neg_pre_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let init_mem = ops[3] as u16;
    let rn_base = state.reg.pc().wrapping_add(LDRS_WB_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;
    let addr = rn_base.wrapping_sub(imm8);
    // Write byte-by-byte for unaligned-address support.
    for (i, b) in init_mem.to_le_bytes().iter().enumerate() {
        bus.write8(&(), addr.wrapping_add(i as u32), *b)
            .expect("setup_ldrsh_neg_pre_w: MockBus write8 must succeed");
    }
}

fn setup_ldrsh_neg_post_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as usize;
    let init_mem = ops[3] as u16;
    let rn_base = state.reg.pc().wrapping_add(LDRS_WB_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;
    // Write byte-by-byte for unaligned-address support.
    for (i, b) in init_mem.to_le_bytes().iter().enumerate() {
        bus.write8(&(), rn_base.wrapping_add(i as u32), *b)
            .expect("setup_ldrsh_neg_post_w: MockBus write8 must succeed");
    }
}

fn prop_ldrsh_neg_wb_rn_writeback(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let expected = pre.reg.r[rn].wrapping_sub(imm8);
    if post.reg.r[rn] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("LDRSH.W (neg writeback) Rn != Rn - imm8"))
    }
}

const LDRSH_NEG_WB_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == sign_extend(memory_halfword[addr])",
        check: PropertyCheck::Custom(prop_ldrsh_wb_rt_loaded),
    },
    Property {
        name: "Rn writeback == Rn - imm8",
        check: PropertyCheck::Custom(prop_ldrsh_neg_wb_rn_writeback),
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

pub const LDRSH_NEG_PRE_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRSH.W Rt, [Rn, #-imm8]! (Thumb-32, T4 neg-pre)",
    encoding: Encoding {
        base: 0x0D00_F930,
        width: 4,
        operand_fields: LDRH_WB_W_FIELDS,
    },
    operands: LDRSH_WB_W_OPERANDS,
    setup: setup_ldrsh_neg_pre_w,
    execute: execute_thumb16,
    properties: LDRSH_NEG_WB_W_PROPERTIES,
};

pub const LDRSH_NEG_POST_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRSH.W Rt, [Rn], #-imm8 (Thumb-32, T4 neg-post)",
    encoding: Encoding {
        base: 0x0900_F930,
        width: 4,
        operand_fields: LDRH_WB_W_FIELDS,
    },
    operands: LDRSH_WB_W_OPERANDS,
    setup: setup_ldrsh_neg_post_w,
    execute: execute_thumb16,
    properties: LDRSH_NEG_WB_W_PROPERTIES,
};

/// Matcher wiring for this family. Co-located with the spec consts so a
/// new spec without a `MatchEntry` is visible in the same diff (S-D1;
/// a missing wiring once hid a 2.06M-word decoder-only gap).
pub const THUMB32_LOAD_STORE_WB_MATCH_ENTRIES: &[MatchEntry<CpuState>] = &[
    match_entry(&LDR_PRE_W),
    match_entry(&LDR_POST_W),
    match_entry(&STR_PRE_W),
    match_entry(&STR_POST_W),
    match_entry(&LDRB_PRE_W),
    match_entry(&LDRB_POST_W),
    match_entry(&LDRH_PRE_W),
    match_entry(&LDRH_POST_W),
    match_entry(&STRB_PRE_W),
    match_entry(&STRB_POST_W),
    match_entry(&STRH_PRE_W),
    match_entry(&STRH_POST_W),
    match_entry(&LDRSB_PRE_W),
    match_entry(&LDRSB_POST_W),
    match_entry(&LDRSH_PRE_W),
    match_entry(&LDRSH_POST_W),
    match_entry(&LDR_NEG_PRE_W),
    match_entry(&LDR_NEG_POST_W),
    match_entry(&STR_NEG_PRE_W),
    match_entry(&STR_NEG_POST_W),
    match_entry(&LDRB_NEG_PRE_W),
    match_entry(&LDRB_NEG_POST_W),
    match_entry(&LDRH_NEG_PRE_W),
    match_entry(&LDRH_NEG_POST_W),
    match_entry(&STRB_NEG_PRE_W),
    match_entry(&STRB_NEG_POST_W),
    match_entry(&STRH_NEG_PRE_W),
    match_entry(&STRH_NEG_POST_W),
    match_entry(&LDRSB_NEG_PRE_W),
    match_entry(&LDRSB_NEG_POST_W),
    match_entry(&LDRSH_NEG_PRE_W),
    match_entry(&LDRSH_NEG_POST_W),
];
