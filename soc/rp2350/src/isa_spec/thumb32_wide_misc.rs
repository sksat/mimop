//! Thumb-32 wide-immediate and bit-field specs.
//!
//! Phase S-2 Steps 79-83: ADDW/SUBW #imm12, MOVW/MOVT #imm16, SDIV/UDIV,
//! UBFX/SBFX, BFI/BFC. Shared helpers live in the parent module
//! (`use super::*`).

use super::*;

// ---------------------------------------------------------------------------
// Phase S-2 Step 79 — ADDW / SUBW Rd, Rn, #imm12 (Thumb-32, M33-only)
// ---------------------------------------------------------------------------
//
// M3+/M33-specific Thumb-32 plain-binary-immediate add/sub. No flags.
//
// Encoding (T4 in ARMv8-M ARM):
//   hw1 = `1111 0i10 0op5 0 Rn`   (op5 = 00000 ADDW, 01010 SUBW)
//   hw2 = `0 imm3 Rd imm8`
//   imm12 = i : imm3 : imm8
//
// In u32 (hw2 << 16) | hw1:
//   - Rn at [3:0]      (4 bits)
//   - i at bit 10      (high bit of imm12)
//   - imm8 at [23:16]  (low 8 bits of imm12)
//   - Rd at [27:24]    (4 bits)
//   - imm3 at [30:28]  (middle 3 bits of imm12)
//
// Bases (u32):
//   ADDW: 0x0000_F200
//   SUBW: 0x0000_F2A0
//
// Operation:
//   ADDW: Rd = Rn + ZeroExtend(imm12, 32)
//   SUBW: Rd = Rn - ZeroExtend(imm12, 32)
// No flag updates; PC += 4. Rn = 15 forms ADR T3/T4 (executor uses
// literal_base_pc()) but we restrict the operand domain to r0..=r12 to
// keep PC/SP/LR semantics out of scope.

const ADDW_FIELDS: &[OperandField] = &[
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
        // MSB-first across the runner's split-field assembler:
        //   imm12[11]    → bit 10
        //   imm12[10:8]  → bits [30:28]
        //   imm12[7:0]   → bits [23:16]
        bits: &[
            BitRange { lsb: 10, width: 1 },
            BitRange { lsb: 28, width: 3 },
            BitRange { lsb: 16, width: 8 },
        ],
    },
];

const ADDW_OPERANDS: &[OperandDef] = &[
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
        kind: OperandKind::Immediate { min: 0, max: 0xFFF },
    },
    OperandDef {
        name: "init_Rn",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

fn setup_addw_subw(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    // write_reg (not direct r[] indexing): the domain includes LR (r14),
    // which lives outside the r[0..=12] array.
    let rn = ops[1] as u8;
    state.reg.write_reg(rn, ops[3] as u32);
}

fn prop_addw_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let imm12 = ops[2] as u32;
    let expected = pre.reg.read_reg(rn).wrapping_add(imm12);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("ADDW Rd != Rn + imm12"))
    }
}

fn prop_subw_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let imm12 = ops[2] as u32;
    let expected = pre.reg.read_reg(rn).wrapping_sub(imm12);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("SUBW Rd != Rn - imm12"))
    }
}

fn prop_addw_subw_rn_unchanged_unless_aliased(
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
        Err(PropFailure::new("ADDW/SUBW must not modify Rn (Rd != Rn)"))
    }
}

const ADDW_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn + imm12",
        check: PropertyCheck::Custom(prop_addw_result),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_addw_subw_rn_unchanged_unless_aliased),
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

const SUBW_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn - imm12",
        check: PropertyCheck::Custom(prop_subw_result),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_addw_subw_rn_unchanged_unless_aliased),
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

pub const ADDW: InstructionSpec<CpuState> = InstructionSpec {
    name: "ADDW Rd, Rn, #imm12 (Thumb-32, T4)",
    encoding: Encoding {
        base: 0x0000_F200,
        width: 4,
        operand_fields: ADDW_FIELDS,
    },
    operands: ADDW_OPERANDS,
    setup: setup_addw_subw,
    execute: execute_thumb16,
    properties: ADDW_PROPERTIES,
};

pub const SUBW: InstructionSpec<CpuState> = InstructionSpec {
    name: "SUBW Rd, Rn, #imm12 (Thumb-32, T4)",
    encoding: Encoding {
        base: 0x0000_F2A0,
        width: 4,
        operand_fields: ADDW_FIELDS,
    },
    operands: ADDW_OPERANDS,
    setup: setup_addw_subw,
    execute: execute_thumb16,
    properties: SUBW_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 80 — MOVW / MOVT Rd, #imm16 (Thumb-32, M33-only)
// ---------------------------------------------------------------------------
//
// M3+/M33-specific Thumb-32 16-bit immediate moves.
//
// Encoding (T3):
//   hw1 = `1111 0i10 0op5 imm4`  (op5 = 00100 MOVW, 01100 MOVT)
//   hw2 = `0 imm3 Rd imm8`
//   imm16 = imm4 : i : imm3 : imm8
//
// Note: in MOVW/MOVT the hw1 [3:0] field which decodes as "Rn" for
// ADDW/SUBW is repurposed as imm4 (the high 4 bits of imm16).
//
// In u32 (hw2 << 16) | hw1, imm16 is split:
//   - imm16[15:12] (= imm4) at u32 [3:0]
//   - imm16[11]    (= i)    at u32 bit 10
//   - imm16[10:8]  (= imm3) at u32 [30:28]
//   - imm16[7:0]   (= imm8) at u32 [23:16]
//   - Rd                    at u32 [27:24]
//
// Bases (u32):
//   MOVW: 0x0000_F240  (hw1 = 0xF240, op5 bit 6 set)
//   MOVT: 0x0000_F2C0  (hw1 = 0xF2C0, op5 bits 7+6 set)
//
// Operations:
//   MOVW: Rd = ZeroExtend(imm16, 32)
//   MOVT: Rd[31:16] = imm16; Rd[15:0] preserved
// No flag updates; PC += 4. The init_Rd env operand seeds Rd before
// execute so MOVT's "preserve low halfword" property has a non-trivial
// pre-state to compare against.

const MOVW_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 24, width: 4 }],
    },
    OperandField {
        name: "imm16",
        // MSB-first split: imm4 (high 4 bits) → low 4 bits of u32,
        // i (bit 11) → u32 bit 10, imm3 → [30:28], imm8 → [23:16].
        bits: &[
            BitRange { lsb: 0, width: 4 },
            BitRange { lsb: 10, width: 1 },
            BitRange { lsb: 28, width: 3 },
            BitRange { lsb: 16, width: 8 },
        ],
    },
];

const MOVW_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "imm16",
        kind: OperandKind::Immediate {
            min: 0,
            max: 0xFFFF,
        },
    },
    OperandDef {
        name: "init_Rd",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

fn setup_movw_movt(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    // write_reg (not direct r[] indexing): the domain includes LR (r14),
    // which lives outside the r[0..=12] array.
    let rd = ops[0] as u8;
    state.reg.write_reg(rd, ops[2] as u32);
}

fn prop_movw_result(_pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let imm16 = ops[1] as u32;
    if post.reg.read_reg(rd) == imm16 {
        Ok(())
    } else {
        Err(PropFailure::new("MOVW Rd != ZeroExtend(imm16)"))
    }
}

fn prop_movt_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    // MOVT reads Rd's PRE-value: the low halfword is preserved, so the
    // expected value is built from pre.Rd.
    let rd = ops[0] as u8;
    let imm16 = ops[1] as u32;
    let expected = (pre.reg.read_reg(rd) & 0x0000_FFFF) | (imm16 << 16);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "MOVT Rd != (pre.Rd & 0xFFFF) | (imm16 << 16)",
        ))
    }
}

const MOVW_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == ZeroExtend(imm16)",
        check: PropertyCheck::Custom(prop_movw_result),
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

const MOVT_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd[31:16] == imm16, Rd[15:0] preserved",
        check: PropertyCheck::Custom(prop_movt_result),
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

pub const MOVW: InstructionSpec<CpuState> = InstructionSpec {
    name: "MOVW Rd, #imm16 (Thumb-32, T3)",
    encoding: Encoding {
        base: 0x0000_F240,
        width: 4,
        operand_fields: MOVW_FIELDS,
    },
    operands: MOVW_OPERANDS,
    setup: setup_movw_movt,
    execute: execute_thumb16,
    properties: MOVW_PROPERTIES,
};

pub const MOVT: InstructionSpec<CpuState> = InstructionSpec {
    name: "MOVT Rd, #imm16 (Thumb-32, T1)",
    encoding: Encoding {
        base: 0x0000_F2C0,
        width: 4,
        operand_fields: MOVW_FIELDS,
    },
    operands: MOVW_OPERANDS,
    setup: setup_movw_movt,
    execute: execute_thumb16,
    properties: MOVT_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 81 — SDIV / UDIV Rd, Rn, Rm (Thumb-32, M33-only)
// ---------------------------------------------------------------------------
//
// M33-specific Thumb-32 integer divide. No flags.
//
// Encoding:
//   hw1 = 1111 1011 10x1 Rn   (x bit 5: 0 = SDIV, 1 = UDIV)
//   hw2 = 1111 Rd 1111 Rm
//
// In u32 (hw2 << 16) | hw1:
//   - Rn at [3:0]
//   - Rm at [19:16]   (hw2 [3:0])
//   - Rd at [27:24]   (hw2 [11:8])
//
// Bases:
//   SDIV: 0xF0F0_FB90
//   UDIV: 0xF0F0_FBB0
//
// Operation (per ARMv8-M ARM):
//   SDIV: Rd = Rn / Rm (signed truncation toward zero); Rm == 0 → 0;
//         INT_MIN / -1 → INT_MIN (wrapping).
//   UDIV: Rd = Rn / Rm (unsigned); Rm == 0 → 0.
// CCR.DIV_0_TRP UsageFault is not modeled here.
// PC += 4. No flag updates.

const SDIV_FIELDS: &[OperandField] = &[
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

const SDIV_OPERANDS: &[OperandDef] = &[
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

fn setup_sdiv_udiv(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    // Seed Rn first, Rm last so under Rn==Rm aliasing the value is well-defined.
    // write_reg (not direct r[] indexing): the domain includes LR (r14),
    // which lives outside the r[0..=12] array.
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    state.reg.write_reg(rn, ops[3] as u32);
    state.reg.write_reg(rm, ops[4] as u32);
}

fn prop_sdiv_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let n = pre.reg.read_reg(rn) as i32;
    let m = pre.reg.read_reg(rm) as i32;
    let expected = if m == 0 { 0 } else { n.wrapping_div(m) } as u32;
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "SDIV Rd != Rn / Rm (signed; 0 on div-by-zero, wrap on INT_MIN/-1)",
        ))
    }
}

fn prop_udiv_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let n = pre.reg.read_reg(rn);
    let m = pre.reg.read_reg(rm);
    let expected = if m == 0 { 0 } else { n / m };
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "UDIV Rd != Rn / Rm (unsigned; 0 on div-by-zero)",
        ))
    }
}

fn prop_div_rn_unchanged_unless_aliased(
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
        Err(PropFailure::new("SDIV/UDIV must not modify Rn (Rd != Rn)"))
    }
}

fn prop_div_rm_unchanged_unless_aliased(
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
        Err(PropFailure::new("SDIV/UDIV must not modify Rm (Rd != Rm)"))
    }
}

const SDIV_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == sdiv(Rn, Rm)",
        check: PropertyCheck::Custom(prop_sdiv_result),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_div_rn_unchanged_unless_aliased),
    },
    Property {
        name: "Rm unchanged (unless Rd == Rm)",
        check: PropertyCheck::Custom(prop_div_rm_unchanged_unless_aliased),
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

const UDIV_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == udiv(Rn, Rm)",
        check: PropertyCheck::Custom(prop_udiv_result),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_div_rn_unchanged_unless_aliased),
    },
    Property {
        name: "Rm unchanged (unless Rd == Rm)",
        check: PropertyCheck::Custom(prop_div_rm_unchanged_unless_aliased),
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

pub const SDIV: InstructionSpec<CpuState> = InstructionSpec {
    name: "SDIV Rd, Rn, Rm (Thumb-32)",
    encoding: Encoding {
        base: 0xF0F0_FB90,
        width: 4,
        operand_fields: SDIV_FIELDS,
    },
    operands: SDIV_OPERANDS,
    setup: setup_sdiv_udiv,
    execute: execute_thumb16,
    properties: SDIV_PROPERTIES,
};

pub const UDIV: InstructionSpec<CpuState> = InstructionSpec {
    name: "UDIV Rd, Rn, Rm (Thumb-32)",
    encoding: Encoding {
        base: 0xF0F0_FBB0,
        width: 4,
        operand_fields: SDIV_FIELDS,
    },
    operands: SDIV_OPERANDS,
    setup: setup_sdiv_udiv,
    execute: execute_thumb16,
    properties: UDIV_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 82 — UBFX / SBFX (Thumb-32 bit field extract, M33-only)
// ---------------------------------------------------------------------------
//
// M33-specific Thumb-32 bit-field extract.
//
// Encoding:
//   hw1 = 1111 0011 op5 0 Rn   (op5 = 10100 SBFX, 11100 UBFX)
//   hw2 = 0 imm3 Rd imm2 0 widthm1
//   lsb = imm3 : imm2  (5 bits)
//   width = widthm1 + 1 (1..=32)
//
// In u32 (hw2 << 16) | hw1:
//   - Rn at [3:0]            (4 bits)
//   - imm2 at [23:22]        (low 2 bits of lsb)
//   - widthm1 at [20:16]     (5 bits)
//   - Rd at [27:24]          (4 bits)
//   - imm3 at [30:28]        (high 3 bits of lsb)
//
// Bases (op5 dispatch + bit 9 always 1):
//   SBFX: 0xF340 (bit 8 + bit 6 → 0x140)
//   UBFX: 0xF3C0 (bit 8 + 7 + 6 → 0x1C0)
//   ⇒ u32 base SBFX = 0x0000_F340, UBFX = 0x0000_F3C0
//
// Operand domain (widened S-4 follow-up ②): lsb is 0..=31 and widthm1 is
// 0..=31 — the full architectural field domain. ARM ARM says
// `lsb + widthm1 > 31` is UNPREDICTABLE; the matcher rejects those
// encodings via [`ubfx_sbfx_guard`] so the spec only claims the
// architecturally-valid (lsb+width<=32) region. The proptest runner does
// not consult the guard, so it will occasionally generate UNPREDICTABLE
// (lsb, widthm1) combos — that is safe here because the prop is
// computed against the same deterministic formula as the executor (no
// shift-overflow risk: lsb<=31, width<=32), so the property holds for
// every (lsb, widthm1) in 0..=31 × 0..=31.

const UBFX_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 24, width: 4 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "lsb",
        // MSB-first: high 3 bits (imm3) at [30:28], low 2 bits (imm2) at [23:22].
        bits: &[
            BitRange { lsb: 28, width: 3 },
            BitRange { lsb: 22, width: 2 },
        ],
    },
    OperandField {
        name: "widthm1",
        bits: &[BitRange { lsb: 16, width: 5 }],
    },
];

const UBFX_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rn",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "lsb",
        kind: OperandKind::Immediate { min: 0, max: 31 },
    },
    OperandDef {
        name: "widthm1",
        kind: OperandKind::Immediate { min: 0, max: 31 },
    },
    OperandDef {
        name: "init_Rn",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

/// Matcher guard for UBFX/SBFX: rejects `lsb + widthm1 > 31` encodings
/// (UNPREDICTABLE per ARMv8-M ARM A6.7.131/A6.7.169). Operand order:
/// `[Rd, Rn, lsb, widthm1, ...]` — see [`UBFX_OPERANDS`].
fn ubfx_sbfx_guard(ops: &[u64]) -> bool {
    let lsb = ops[2];
    let widthm1 = ops[3];
    lsb + widthm1 <= 31
}

fn setup_ubfx_sbfx(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    // write_reg (not direct r[] indexing): the domain includes LR (r14),
    // which lives outside the r[0..=12] array.
    let rn = ops[1] as u8;
    state.reg.write_reg(rn, ops[4] as u32);
}

#[inline]
fn bf_mask(width: u32) -> u32 {
    if width == 0 {
        0
    } else if width == 32 {
        u32::MAX
    } else {
        (1u32 << width) - 1
    }
}

fn prop_ubfx_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let lsb = ops[2] as u32;
    let width = (ops[3] as u32) + 1;
    let value = pre.reg.read_reg(rn);
    let expected = (value >> lsb) & bf_mask(width);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "UBFX Rd != (Rn >> lsb) & ((1 << width) - 1)",
        ))
    }
}

fn prop_sbfx_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let lsb = ops[2] as u32;
    let width = (ops[3] as u32) + 1;
    let value = pre.reg.read_reg(rn);
    let extracted = (value >> lsb) & bf_mask(width);
    let sign_bit = 1u32 << (width - 1);
    let expected = if extracted & sign_bit != 0 {
        extracted | !bf_mask(width)
    } else {
        extracted
    };
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "SBFX Rd != sign_extend((Rn >> lsb) & mask, width)",
        ))
    }
}

fn prop_bfx_rn_unchanged_unless_aliased(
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
        Err(PropFailure::new("UBFX/SBFX must not modify Rn (Rd != Rn)"))
    }
}

const UBFX_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == (Rn >> lsb) & ((1 << width) - 1)",
        check: PropertyCheck::Custom(prop_ubfx_result),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_bfx_rn_unchanged_unless_aliased),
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

const SBFX_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == sign_extend((Rn >> lsb) & mask, width)",
        check: PropertyCheck::Custom(prop_sbfx_result),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_bfx_rn_unchanged_unless_aliased),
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

pub const UBFX: InstructionSpec<CpuState> = InstructionSpec {
    name: "UBFX Rd, Rn, #lsb, #width (Thumb-32)",
    encoding: Encoding {
        base: 0x0000_F3C0,
        width: 4,
        operand_fields: UBFX_FIELDS,
    },
    operands: UBFX_OPERANDS,
    setup: setup_ubfx_sbfx,
    execute: execute_thumb16,
    properties: UBFX_PROPERTIES,
};

pub const SBFX: InstructionSpec<CpuState> = InstructionSpec {
    name: "SBFX Rd, Rn, #lsb, #width (Thumb-32)",
    encoding: Encoding {
        base: 0x0000_F340,
        width: 4,
        operand_fields: UBFX_FIELDS,
    },
    operands: UBFX_OPERANDS,
    setup: setup_ubfx_sbfx,
    execute: execute_thumb16,
    properties: SBFX_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 83 — BFI / BFC (Thumb-32 bit-field insert/clear, M33-only)
// ---------------------------------------------------------------------------
//
// M33-specific Thumb-32 bit-field insert/clear.
//
// Encoding:
//   hw1 = 1111 0011 0110 Rn   (op5 = 10110, Rn = 15 → BFC; Rn ≠ 15 → BFI)
//   hw2 = 0 imm3 Rd imm2 0 msb
//   lsb = imm3 : imm2  (5 bits)
//   width = msb - lsb + 1
//
// In u32 (hw2 << 16) | hw1:
//   - Rn at [3:0]            (BFC: fixed 15; BFI: r0..=r12)
//   - Rd at [27:24]
//   - imm3 at [30:28]        (high 3 bits of lsb)
//   - imm2 at [23:22]        (low 2 bits of lsb)
//   - msb at [20:16]
//
// Bases (op5 = 10110 → bits 8 + 6 + 5 set, plus bit 9 always 1):
//   BFI: 0x0000_F360
//   BFC: 0x0000_F36F  (Rn = 15 baked in)
//
// Operand domain (widened S-4 follow-up ②):
//   lsb in 0..=31, msb in 0..=31 — the full architectural field domain.
//   ARM ARM requires `msb >= lsb` (msb<lsb is UNPREDICTABLE); the
//   decoder enforces this by returning Undefined for msb<lsb (see
//   `decode_data_proc_plain_imm`), and the matcher guard
//   [`bfi_bfc_guard`] mirrors the constraint so the spec only claims
//   `msb >= lsb` encodings.
//
//   The proptest runner does not consult the matcher guard, so it can
//   generate `msb < lsb` operand combos. To keep the runner panic-free,
//   BFI/BFC use the [`execute_thumb16_tolerate_undefined`] adapter
//   (advances PC on Undefined exception) and the prop functions return
//   `Ok(())` for `msb < lsb` (no spec claim in the UNPREDICTABLE region).
//
// Operations:
//   BFI: Rd[lsb..lsb+width] := Rn[0..width]; other Rd bits preserved.
//   BFC: Rd[lsb..lsb+width] := 0; other Rd bits preserved.
// PC += 4. No flag updates.

#[inline]
fn bf_mask_at(lsb: u32, width: u32) -> u32 {
    let low = if width == 32 {
        u32::MAX
    } else {
        (1u32 << width) - 1
    };
    low << lsb
}

/// Matcher guard for BFI: rejects `msb < lsb` encodings (UNPREDICTABLE
/// per ARMv8-M ARM A6.7.7; also decoded as Undefined by
/// `decode_data_proc_plain_imm`). Operand order:
/// `[Rd, Rn, lsb, msb, ...]`.
fn bfi_guard(ops: &[u64]) -> bool {
    let lsb = ops[2];
    let msb = ops[3];
    msb >= lsb
}

/// Matcher guard for BFC: same as [`bfi_guard`] but the BFC operand
/// vector omits `Rn` (Rn=15 is baked into the BFC base), so `lsb`/`msb`
/// shift down by one index. Order: `[Rd, lsb, msb, ...]`.
fn bfc_guard(ops: &[u64]) -> bool {
    let lsb = ops[1];
    let msb = ops[2];
    msb >= lsb
}

/// Execute adapter for BFI/BFC after the lsb/msb widen: tolerates an
/// `Undefined` decode (the runner can generate `msb < lsb` operand
/// combos because the strategy is the cartesian product of the per-
/// operand domains; the matcher guard rejects them but the runner
/// doesn't see the guard). On `Undefined`, advance PC by 4 manually so
/// the `PcAdvanceBytes(4)` property still holds; props that compute
/// `msb - lsb + 1` must early-return `Ok` for `msb < lsb` (no spec
/// claim in the UNPREDICTABLE region).
fn execute_thumb16_bfi_bfc(state: &mut CpuState, bus: &mut MockBus) {
    let pc_before = state.reg.pc();
    match execute_one(state, bus, &()) {
        Ok(()) => {}
        Err(crate::cpu::execute::CpuError::UndefinedInstruction { .. }) => {
            state.reg.set_pc(pc_before.wrapping_add(4));
        }
        Err(e) => panic!("unexpected execute error for BFI/BFC runner: {e:?}"),
    }
}

// ===== BFI =====

const BFI_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 24, width: 4 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "lsb",
        bits: &[
            BitRange { lsb: 28, width: 3 }, // imm3 (high 3 bits)
            BitRange { lsb: 22, width: 2 }, // imm2 (low 2 bits)
        ],
    },
    OperandField {
        name: "msb",
        bits: &[BitRange { lsb: 16, width: 5 }],
    },
];

const BFI_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rn",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "lsb",
        kind: OperandKind::Immediate { min: 0, max: 31 },
    },
    OperandDef {
        name: "msb",
        kind: OperandKind::Immediate { min: 0, max: 31 },
    },
    OperandDef {
        name: "init_Rd",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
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

fn setup_bfi(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    // write_reg (not direct r[] indexing): the domain includes LR (r14),
    // which lives outside the r[0..=12] array.
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    // Seed Rd FIRST, then Rn — under Rd == Rn aliasing the Rn write
    // wins and we get a single-source-of-truth value in the shared
    // register. The spec property reads pre Rn for the source, so
    // aliasing is handled uniformly.
    state.reg.write_reg(rd, ops[4] as u32);
    state.reg.write_reg(rn, ops[5] as u32);
}

fn prop_bfi_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let lsb = ops[2] as u32;
    let msb = ops[3] as u32;
    // msb < lsb is UNPREDICTABLE (decoded as Undefined); the matcher
    // guard rejects these encodings — make no spec claim here so the
    // proptest runner can sweep the widened (lsb, msb) cartesian
    // product safely.
    if msb < lsb {
        return Ok(());
    }
    let width = msb - lsb + 1;
    // BFI reads BOTH Rn (insert source) and Rd's PRE-value (bits outside
    // [lsb..=msb] are preserved).
    let src = pre.reg.read_reg(rn);
    let dst = pre.reg.read_reg(rd);
    let mask = bf_mask_at(lsb, width);
    let bits = ((src & bf_mask_at(0, width)) << lsb) & mask;
    let expected = (dst & !mask) | bits;
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "BFI Rd[lsb..lsb+width] != Rn[0..width] (other bits preserved)",
        ))
    }
}

fn prop_bfi_rn_unchanged_unless_aliased(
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
        Err(PropFailure::new("BFI must not modify Rn (Rd != Rn)"))
    }
}

const BFI_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd[lsb..lsb+width] == Rn[0..width], other bits preserved",
        check: PropertyCheck::Custom(prop_bfi_result),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_bfi_rn_unchanged_unless_aliased),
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

pub const BFI: InstructionSpec<CpuState> = InstructionSpec {
    name: "BFI Rd, Rn, #lsb, #width (Thumb-32)",
    encoding: Encoding {
        base: 0x0000_F360,
        width: 4,
        operand_fields: BFI_FIELDS,
    },
    operands: BFI_OPERANDS,
    setup: setup_bfi,
    execute: execute_thumb16_bfi_bfc,
    properties: BFI_PROPERTIES,
};

// ===== BFC =====

const BFC_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 24, width: 4 }],
    },
    OperandField {
        name: "lsb",
        bits: &[
            BitRange { lsb: 28, width: 3 },
            BitRange { lsb: 22, width: 2 },
        ],
    },
    OperandField {
        name: "msb",
        bits: &[BitRange { lsb: 16, width: 5 }],
    },
];

const BFC_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "lsb",
        kind: OperandKind::Immediate { min: 0, max: 31 },
    },
    OperandDef {
        name: "msb",
        kind: OperandKind::Immediate { min: 0, max: 31 },
    },
    OperandDef {
        name: "init_Rd",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

fn setup_bfc(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    // write_reg (not direct r[] indexing): the domain includes LR (r14),
    // which lives outside the r[0..=12] array.
    let rd = ops[0] as u8;
    state.reg.write_reg(rd, ops[3] as u32);
}

fn prop_bfc_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let lsb = ops[1] as u32;
    let msb = ops[2] as u32;
    // See `prop_bfi_result`: UNPREDICTABLE region, no claim.
    if msb < lsb {
        return Ok(());
    }
    let width = msb - lsb + 1;
    // BFC reads Rd's PRE-value: bits outside [lsb..=msb] are preserved.
    let dst = pre.reg.read_reg(rd);
    let mask = bf_mask_at(lsb, width);
    let expected = dst & !mask;
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "BFC Rd[lsb..lsb+width] != 0 (other bits preserved)",
        ))
    }
}

const BFC_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd[lsb..lsb+width] == 0, other bits preserved",
        check: PropertyCheck::Custom(prop_bfc_result),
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

pub const BFC: InstructionSpec<CpuState> = InstructionSpec {
    name: "BFC Rd, #lsb, #width (Thumb-32)",
    encoding: Encoding {
        base: 0x0000_F36F,
        width: 4,
        operand_fields: BFC_FIELDS,
    },
    operands: BFC_OPERANDS,
    setup: setup_bfc,
    execute: execute_thumb16_bfi_bfc,
    properties: BFC_PROPERTIES,
};

/// Matcher wiring for this family. Co-located with the spec consts so a
/// new spec without a `MatchEntry` is visible in the same diff (S-D1;
/// a missing wiring once hid a 2.06M-word decoder-only gap).
pub const THUMB32_WIDE_MISC_MATCH_ENTRIES: &[MatchEntry<CpuState>] = &[
    match_entry(&ADDW),
    match_entry(&SUBW),
    match_entry(&MOVW),
    match_entry(&MOVT),
    match_entry(&SDIV),
    match_entry(&UDIV),
    // The lsb/widthm1 fields are widened to the full 0..=31 architectural
    // domain; the guard rejects the UNPREDICTABLE `lsb + widthm1 > 31`
    // slice so the spec only claims the well-defined region (S-4
    // follow-up ②).
    match_entry_with_guard(&UBFX, ubfx_sbfx_guard),
    match_entry_with_guard(&SBFX, ubfx_sbfx_guard),
    // BFI/BFC: lsb and msb are widened to the full 0..=31 domain; the
    // guard rejects `msb < lsb` (UNPREDICTABLE / Undefined per decoder).
    match_entry_with_guard(&BFI, bfi_guard),
    match_entry_with_guard(&BFC, bfc_guard),
];
